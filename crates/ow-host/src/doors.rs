//! Owner: lane I1 (`lane/i1-sanctuary-doors`) & lane STORY-B2 (`lane/story-b2-interactive-story-gates-switches`).
//! Interactive door, story gate, switch, fuse box, story pickup, and cannon turret controller:
//! - discovers door `Engine.InterpActor` placements from a loaded [`Scene`], tracks animated open/close state with
//!   smoothstep easing, lockable story/barrier gates (`DoorLockState`), and tag-addressed Kismet/story door control;
//! - resolves player aim prompts within `PLAYER_INTERACTION_DISTANCE` (`350 uu`), emits per-frame GPU placement
//!   transform updates and collision source toggles, and surfaces audio cues for Track 2;
//! - tracks interactive early-game story switches, destructible fuse boxes, quest pickups, and cannon turrets
//!   (`StoryInteractablesState`) and links their events directly into [`DoorsState`].
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-08-11-sanctuary-interactive-doors.md`.
//!
//! **UNVERIFIED host stand-in.** Door classification heuristics, swing/slide travel extents derived from local
//! mesh bounds, travel duration (`0.85 s`), collision toggle threshold (`0.35`), aim-cone tolerances, and early-game
//! seeded story interactable placements/stats are clean-room host stand-ins (the game drives doors and switches
//! through Kismet/Matinee `SeqAct_Interp` / `InterpTrackMove` tracks and `WillowInteractiveObject` links); every
//! heuristic rule and fallback placement here remains **UNVERIFIED** in the running game.

use ow_assets::movement::collide::{CollisionWorld, Shape};
use ow_assets::movement::geom::V3;
use ow_assets::movement::level::LevelCollision;
use ow_assets::scene::{ExportKey, MeshStatus, Placement, Scene};
use ow_core::{DetMap, DetSet};
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};

use crate::draw::world_affine;
use crate::frame::{Affine, ToEngine, rotator_axes};

/// Maximum interaction distance (uu), matching `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` (`350 uu`).
pub const DOOR_INTERACT_DISTANCE: f64 = PLAYER_INTERACTION_DISTANCE as f64;

/// Default open/close travel duration in seconds (**UNVERIFIED** host stand-in).
pub const DEFAULT_DOOR_TRAVEL_SECONDS: f32 = 0.85;

/// Cooked Matinee duration (seconds) for Captain Flynt's `WillowElevator_1` vertical lift (`+292 uu`;
/// host-tuned audio sync remains **UNVERIFIED** in the running game).
pub const FLYNT_ELEVATOR_DURATION_SEC: f32 = 2.01;

/// Cooked Matinee vertical travel distance (uu) for Captain Flynt's `WillowElevator_1` lift.
pub const FLYNT_ELEVATOR_TRAVEL_UU: f32 = 292.0;

/// Cooked Matinee duration (seconds) for Boom/Bewm's drawbridge gate (host-tuned audio sync remains
/// **UNVERIFIED** in the running game).
pub const BOOM_DRAWBRIDGE_DURATION_SEC: f32 = 12.05;

/// Cooked Matinee duration (seconds) for Three Horns Divide's Sanctuary outer gate (host-tuned
/// audio sync remains **UNVERIFIED** in the running game).
pub const THREE_HORNS_SANCTUARY_GATE_DURATION_SEC: f32 = 6.0;

/// Maximum number of undrained edge-triggered door/elevator audio events retained in
/// `DoorsState::pending_edge_audio` (oldest events are evicted first so sessions without an active
/// audio consumer never grow unboundedly; **UNVERIFIED** host safety cap).
pub const MAX_PENDING_EDGE_AUDIO_EVENTS: usize = 64;

/// Maximum single tick step accepted by [`DoorsState::step_with_rider_carry`] (seconds) to avoid
/// elevator/door teleportation on frame stalls (**UNVERIFIED** host safety clamp, matching
/// `camera::MAX_IMPULSE_DT_SEC`).
pub const MAX_DOOR_STEP_DT_SEC: f32 = 0.25;

/// Normalized progress threshold above which a door's collision source is disabled (**UNVERIFIED** host stand-in).
pub const COLLISION_OPEN_THRESHOLD: f32 = 0.35;

/// Duration (seconds) of the damped rattle/jiggle feedback impulse when a player tries a locked
/// door or energized barrier (**UNVERIFIED** host tuning).
pub const LOCKED_BOUNCE_DURATION_SEC: f32 = 0.28;

/// Linear rattle amplitude (uu) along a sliding door's travel axis when locked (**UNVERIFIED** host tuning).
pub const LOCKED_BOUNCE_AMPLITUDE_UU: f32 = 3.5;

/// Angular rattle amplitude (radians, ~1.8 deg) for a hinged door when locked (**UNVERIFIED** host tuning).
pub const LOCKED_BOUNCE_ANGLE_RAD: f32 = 0.032;

/// Number of damped sinusoidal rattle cycles per [`LockedBounce`] impulse (**UNVERIFIED** host tuning).
pub const LOCKED_BOUNCE_CYCLES: f32 = 3.0;

/// Transient damped rattle/jiggle feedback impulse triggered when a player tries to open a
/// mission-locked door (such as Claptrap's exit gate or Sanctuary's gate; **UNVERIFIED** host tuning).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LockedBounce {
    pub elapsed: f32,
    pub duration: f32,
    pub amplitude_scale: f32,
}

impl LockedBounce {
    /// Starts a fresh locked-door rattle impulse.
    pub fn trigger() -> Self {
        Self {
            elapsed: 0.0,
            duration: LOCKED_BOUNCE_DURATION_SEC,
            amplitude_scale: 1.0,
        }
    }

    /// True while this rattle impulse is still animating.
    pub fn is_active(&self) -> bool {
        self.duration.is_finite()
            && self.duration > 0.0
            && self.elapsed.is_finite()
            && self.elapsed >= 0.0
            && self.elapsed < self.duration
            && self.amplitude_scale.is_finite()
            && self.amplitude_scale > 0.0
    }

    /// Advances the impulse by `dt` seconds (clamped and finite-guarded). Returns `true` when the
    /// bounce state changed this tick (either animating or just settling to rest).
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.is_active() || !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        let next = self.elapsed + dt.min(MAX_DOOR_STEP_DT_SEC);
        if !next.is_finite() || next >= self.duration {
            *self = Self::default();
        } else {
            self.elapsed = next;
        }
        true
    }

    /// Evaluates the signed damped sinusoidal rattle factor in `-1.0..=1.0` (`0.0` when inactive).
    pub fn sample_factor(&self) -> f32 {
        if !self.is_active() {
            return 0.0;
        }
        let u = (self.elapsed / self.duration).clamp(0.0, 1.0);
        let env = (1.0 - u) * (1.0 - u);
        let phase = f64::from(u) * f64::from(LOCKED_BOUNCE_CYCLES) * std::f64::consts::TAU;
        let out = (sin_f64(phase) as f32) * env * self.amplitude_scale.clamp(0.0, 1.0);
        if out.is_finite() { out.clamp(-1.0, 1.0) } else { 0.0 }
    }
}

/// Default hinged swing angle (90 degrees in radians; **UNVERIFIED** host stand-in).
pub const DEFAULT_HINGE_OPEN_RAD: f32 = std::f32::consts::FRAC_PI_2;

/// Minimum cosine between camera forward and vector to door bounds for cone fallback (~20 degrees; **UNVERIFIED**).
const AIM_CONE_COS_MIN: f64 = 0.94;

/// Minimum cosine between camera forward and vector to a story interactable for cone aim (~23 deg; **UNVERIFIED**).
const STORY_INTERACT_AIM_CONE_COS_MIN: f64 = 0.92;

/// Default spherical hit/aim radius (uu) for story switches, fuse boxes, pickups, and turrets (**UNVERIFIED**).
const DEFAULT_STORY_HIT_RADIUS_UU: f32 = 42.0;

/// Padding (uu) applied around door world AABBs during aim ray tests so thin door leaves are easy to target.
const AIM_AABB_PAD: f64 = 10.0;

/// Maximum single world-space dimension (uu) for a candidate door (allows large Southern Shelf
/// corrugated/Flynt gates and long doors up to `1600 uu` while filtering out giant sky/ship/bridge
/// walls; **UNVERIFIED** host calibration).
const MAX_DOOR_WORLD_EXTENT: f64 = 1600.0;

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

/// Edge-triggered door, gate, and elevator audio event emitted strictly on state transitions or
/// locked-attempt refusals — never repeated per tick while animating (**UNVERIFIED** host stand-in
/// awaiting live Wwise event binding).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorEdgeAudioEvent {
    /// Door, gate, drawbridge, or cabinet started opening (`Closed|Closing -> Opening`).
    DoorOpen,
    /// Door, gate, drawbridge, or cabinet started closing (`Open|Opening -> Closing`).
    DoorClose,
    /// Player attempted to operate a locked door or energized barrier.
    LockedRattle,
    /// Elevator platform began moving (`Closed|Open -> Opening|Closing`).
    ElevatorStart,
    /// Elevator platform reached an endpoint (`Opening -> Open` or `Closing -> Closed`).
    ElevatorArrive,
}

/// Lock or barrier state gating player and script interaction on a [`Door`] (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DoorLockState {
    /// Door can be opened and closed normally.
    #[default]
    Unlocked,
    /// Door is locked by a story beat or Kismet trigger until unlocked remotely via [`DoorsState::unlock_by_tag`].
    LockedByStory { reason: String },
    /// Door is blocked by an energized barrier linked to a destructible fuse box (`fuse_box_id`) while `active`.
    PoweredBarrier { fuse_box_id: String, active: bool },
}

impl DoorLockState {
    /// True when this lock state currently blocks opening the door.
    pub fn is_blocked(&self) -> bool {
        match self {
            DoorLockState::Unlocked => false,
            DoorLockState::LockedByStory { .. } => true,
            DoorLockState::PoweredBarrier { active, .. } => *active,
        }
    }

    /// True when the door is currently free to open.
    pub fn is_unlocked(&self) -> bool {
        !self.is_blocked()
    }

    /// Human-readable reason while blocked, or `None` when unlocked.
    pub fn lock_reason(&self) -> Option<&str> {
        match self {
            DoorLockState::Unlocked => None,
            DoorLockState::LockedByStory { reason } => Some(reason.as_str()),
            DoorLockState::PoweredBarrier { active: true, .. } => Some("Power Required"),
            DoorLockState::PoweredBarrier { active: false, .. } => None,
        }
    }
}

/// Outcome of attempting to toggle a door, keeping locked refusal distinct from `Open` / `Close` audio cues
/// without breaking existing exhaustive `DoorAudioCue` consumers.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorToggleOutcome {
    /// Door started opening.
    Opened,
    /// Door started closing.
    Closed,
    /// Door refused to open because it is locked by story or blocked by an active powered barrier.
    Locked,
}

impl DoorToggleOutcome {
    /// Maps an open/close transition to its [`DoorAudioCue`], returning `None` when the door refused as locked.
    pub fn audio_cue(self) -> Option<DoorAudioCue> {
        match self {
            DoorToggleOutcome::Opened => Some(DoorAudioCue::Open),
            DoorToggleOutcome::Closed => Some(DoorAudioCue::Close),
            DoorToggleOutcome::Locked => None,
        }
    }

    /// True when the toggle was refused because the door is locked or barrier-blocked.
    pub fn is_locked(self) -> bool {
        matches!(self, DoorToggleOutcome::Locked)
    }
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

/// Output of [`DoorsState::step_with_rider_carry`], pairing transform/collision updates with any
/// platform carry delta applied to a player standing on a moving elevator deck (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DoorStepResult {
    pub updates: Vec<DoorTransformUpdate>,
    pub rider_carry_delta: V3,
    pub carried_door_index: Option<usize>,
}

/// Static or dynamic mesh placement inset inside a [`Door`] (such as a circular porthole window,
/// security eye, glass pane, handle, or padlock) that moves and toggles collision in lockstep with
/// its parent door (**UNVERIFIED** host heuristic).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DoorAttachment {
    pub key: ExportKey,
    /// Attachment transform relative to its parent door's local rest frame (`att_rest * door_rest^-1`).
    pub local_in_door: Affine,
    pub collision_source: Option<u32>,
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
    /// Lock or powered-barrier gating state (defaults to [`DoorLockState::Unlocked`]).
    pub lock_state: DoorLockState,
    /// Optional deterministic story/Kismet tag for remote unlock/open/close control (defaults to `None`).
    pub story_tag: Option<String>,
    /// Inset child placements (e.g. door porthole glass/ring) that move and toggle collision with this door.
    pub attachments: Vec<DoorAttachment>,
}

/// Sanitizes a door progress value into `0.0..=1.0`, falling back cleanly on non-finite values.
#[inline]
fn sanitize_progress(p: f32, fallback: f32) -> f32 {
    if p.is_finite() { p.clamp(0.0, 1.0) } else { fallback }
}

#[inline]
fn finite_f32_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[inline]
fn finite_f64_non_neg(v: f64) -> f64 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

impl Door {
    /// Constructs a synthetic sliding door for integration tests and deterministic host fixtures.
    pub fn synthetic_sliding(
        key: ExportKey,
        path: impl Into<String>,
        pos: [f32; 3],
        delta_local: [f32; 3],
        travel_seconds: f32,
        lock_state: DoorLockState,
        story_tag: Option<String>,
        collision_source: Option<u32>,
    ) -> Self {
        let pos = pos.map(|c| finite_f32_or(c, 0.0));
        let delta_local = delta_local.map(|c| finite_f32_or(c, 0.0));
        let travel_seconds = if travel_seconds.is_finite() && travel_seconds > 0.05 {
            travel_seconds
        } else {
            DEFAULT_DOOR_TRAVEL_SECONDS
        };
        let local_min = [-40.0, -40.0, 0.0];
        let local_max = [40.0, 40.0, 180.0];
        let world_min = [pos[0] + local_min[0], pos[1] + local_min[1], pos[2] + local_min[2]];
        let world_max = [pos[0] + local_max[0], pos[1] + local_max[1], pos[2] + local_max[2]];
        Self {
            key,
            path: path.into(),
            mesh: "SynthDoorMesh".to_string(),
            display_name: "Door".to_string(),
            rest_affine: Affine {
                rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                translation: [f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])],
            },
            local_min,
            local_max,
            motion: DoorMotion::Slide { delta_local },
            travel_seconds,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source,
            collision_enabled: true,
            world_min,
            world_max,
            rest_world_min: world_min,
            rest_world_max: world_max,
            lock_state,
            story_tag,
            attachments: Vec::new(),
        }
    }

    /// Constructs a synthetic vertical elevator platform (e.g. Captain Flynt's ship lift on
    /// `SouthernShelf_P`) whose collision stays permanently enabled while moving and carrying
    /// riders (`UNVERIFIED` host fixture).
    pub fn synthetic_elevator(
        key: ExportKey,
        path: impl Into<String>,
        pos: [f32; 3],
        half_extents_xy: [f32; 2],
        deck_thickness_z: f32,
        travel_z: f32,
        travel_seconds: f32,
        story_tag: Option<String>,
        collision_source: Option<u32>,
    ) -> Self {
        let pos = pos.map(|c| finite_f32_or(c, 0.0));
        let hx = finite_f32_or(half_extents_xy[0], 20.0).abs().max(20.0);
        let hy = finite_f32_or(half_extents_xy[1], 20.0).abs().max(20.0);
        let hz = finite_f32_or(deck_thickness_z, 4.0).abs().max(4.0);
        let travel_z = finite_f32_or(travel_z, 0.0);
        let travel_seconds = if travel_seconds.is_finite() && travel_seconds > 0.05 {
            travel_seconds
        } else {
            DEFAULT_DOOR_TRAVEL_SECONDS
        };
        let local_min = [-hx, -hy, -hz];
        let local_max = [hx, hy, 0.0];
        let world_min = [pos[0] + local_min[0], pos[1] + local_min[1], pos[2] + local_min[2]];
        let world_max = [pos[0] + local_max[0], pos[1] + local_max[1], pos[2] + local_max[2]];
        Self {
            key,
            path: path.into(),
            mesh: "PanelHousePlatform".to_string(),
            display_name: "Elevator".to_string(),
            rest_affine: Affine {
                rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                translation: [f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])],
            },
            local_min,
            local_max,
            motion: DoorMotion::Slide {
                delta_local: [0.0, 0.0, travel_z],
            },
            travel_seconds,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source,
            collision_enabled: true,
            world_min,
            world_max,
            rest_world_min: world_min,
            rest_world_max: world_max,
            lock_state: DoorLockState::Unlocked,
            story_tag,
            attachments: Vec::new(),
        }
    }

    /// True when this door is currently blocked by a story lock or active powered barrier.
    pub fn is_locked(&self) -> bool {
        self.lock_state.is_blocked()
    }

    /// Builder helper setting [`Self::lock_state`].
    pub fn with_lock_state(mut self, lock_state: DoorLockState) -> Self {
        self.lock_state = lock_state;
        self
    }

    /// Builder helper setting [`Self::story_tag`].
    pub fn with_story_tag(mut self, tag: impl Into<String>) -> Self {
        let tag = tag.into();
        self.story_tag = if tag.trim().is_empty() { None } else { Some(tag) };
        self
    }

    /// Evaluates the door's world affine transform at normalized eased progress `eased` in `0.0..=1.0`
    /// (non-finite `eased` sanitizes to `0.0`).
    pub fn affine_at(&self, eased: f32) -> Affine {
        let t = if eased.is_finite() {
            f64::from(eased.clamp(0.0, 1.0))
        } else {
            0.0
        };
        let local_motion = match self.motion {
            DoorMotion::Hinged {
                pivot_local,
                axis_local,
                open_angle_rad,
            } => {
                let angle = if open_angle_rad.is_finite() {
                    f64::from(open_angle_rad) * t
                } else {
                    0.0
                };
                rotation_around_pivot(pivot_local, axis_local, angle)
            }
            DoorMotion::Slide { delta_local } => {
                let dx = if delta_local[0].is_finite() { f64::from(delta_local[0]) * t } else { 0.0 };
                let dy = if delta_local[1].is_finite() { f64::from(delta_local[1]) * t } else { 0.0 };
                let dz = if delta_local[2].is_finite() { f64::from(delta_local[2]) * t } else { 0.0 };
                Affine {
                    rows: Affine::IDENTITY.rows,
                    translation: [dx, dy, dz],
                }
            }
        };
        let out = local_motion.then(&self.rest_affine);
        if out.is_finite() {
            out
        } else if self.rest_affine.is_finite() {
            self.rest_affine
        } else {
            Affine::IDENTITY
        }
    }

    /// Evaluates the door's column-major 4x4 engine world matrix at eased progress `eased`.
    pub fn world_matrix_at(&self, eased: f32) -> [[f32; 4]; 4] {
        self.affine_at(eased).to_engine().cols
    }

    /// Current column-major 4x4 engine world matrix using smoothstep easing of [`Self::progress`].
    pub fn current_world_matrix(&self) -> [[f32; 4]; 4] {
        self.world_matrix_at(smoothstep(self.progress))
    }

    /// Returns smooth S-curve (`smoothstep`) eased door progress in `0.0..=1.0` (**UNVERIFIED**).
    pub fn eased_progress(&self) -> f32 {
        smoothstep(self.progress)
    }

    /// True once the door has traveled far enough that its collision volume is passable
    /// (`progress >= COLLISION_OPEN_THRESHOLD`; **UNVERIFIED** host threshold so players neither
    /// snag on nearly-open doors nor clip through closed ones).
    pub fn is_collision_open(&self) -> bool {
        self.progress.is_finite() && self.progress >= COLLISION_OPEN_THRESHOLD
    }

    /// Evaluates the door's world affine transform with an optional signed [`LockedBounce`] rattle
    /// factor in `-1.0..=1.0` applied on top of `eased` progress (**UNVERIFIED** host tuning).
    pub fn affine_at_with_bounce(&self, eased: f32, bounce_factor: f32) -> Affine {
        let b = if bounce_factor.is_finite() {
            f64::from(bounce_factor.clamp(-1.0, 1.0))
        } else {
            0.0
        };
        if b.abs() <= 1e-6 {
            return self.affine_at(eased);
        }
        let t = if eased.is_finite() {
            f64::from(eased.clamp(0.0, 1.0))
        } else {
            0.0
        };
        let local_motion = match self.motion {
            DoorMotion::Hinged {
                pivot_local,
                axis_local,
                open_angle_rad,
            } => {
                let base_angle = if open_angle_rad.is_finite() {
                    f64::from(open_angle_rad) * t
                } else {
                    0.0
                };
                let angle = base_angle + f64::from(LOCKED_BOUNCE_ANGLE_RAD) * b;
                rotation_around_pivot(pivot_local, axis_local, angle)
            }
            DoorMotion::Slide { delta_local } => {
                let dx = if delta_local[0].is_finite() { f64::from(delta_local[0]) } else { 0.0 };
                let dy = if delta_local[1].is_finite() { f64::from(delta_local[1]) } else { 0.0 };
                let dz = if delta_local[2].is_finite() { f64::from(delta_local[2]) } else { 0.0 };
                let len_sq = dx * dx + dy * dy + dz * dz;
                let len = if len_sq.is_finite() && len_sq > 0.0 {
                    sqrt_f64(len_sq)
                } else {
                    0.0
                };
                let (nx, ny, nz) = if len.is_finite() && len > 1e-6 {
                    (dx / len, dy / len, dz / len)
                } else {
                    (1.0, 0.0, 0.0)
                };
                let offset = f64::from(LOCKED_BOUNCE_AMPLITUDE_UU) * b;
                Affine {
                    rows: Affine::IDENTITY.rows,
                    translation: [dx * t + nx * offset, dy * t + ny * offset, dz * t + nz * offset],
                }
            }
        };
        let out = local_motion.then(&self.rest_affine);
        if out.is_finite() {
            out
        } else if self.rest_affine.is_finite() {
            self.rest_affine
        } else {
            Affine::IDENTITY
        }
    }

    /// Evaluates the world-space rigid/affine delta transform (`rest_affine^-1 * affine_at(eased)`)
    /// mapping rest-pose world brush vertices to this door's live animated pose for
    /// [`crate::movement::level::LevelCollision::set_source_transform`] (Wave G2-1; **UNVERIFIED**).
    pub fn delta_affine_at(&self, eased: f32) -> Option<Affine> {
        let inv = invert_affine_3x4(&self.rest_affine)?;
        let delta = inv.then(&self.affine_at(eased));
        delta.is_finite().then_some(delta)
    }

    /// Current world-space collision delta transform at `smoothstep(self.progress)`.
    pub fn current_collision_delta_affine(&self) -> Option<Affine> {
        self.delta_affine_at(smoothstep(self.progress))
    }

    /// Interaction prompt shown when the player aims at this door.
    pub fn prompt_text(&self) -> String {
        match &self.lock_state {
            DoorLockState::LockedByStory { reason } => {
                let trimmed = reason.trim();
                if trimmed.is_empty() {
                    "[LOCKED]".to_string()
                } else {
                    format!("[LOCKED] {trimmed}")
                }
            }
            DoorLockState::PoweredBarrier { active: true, .. } => {
                "[LOCKED] Power Required".to_string()
            }
            DoorLockState::Unlocked | DoorLockState::PoweredBarrier { active: false, .. } => {
                if self.phase.is_open_or_opening() {
                    format!("[E] Close {}", self.display_name)
                } else {
                    format!("[E] Open {}", self.display_name)
                }
            }
        }
    }

    /// Context-specific `[E]` interaction prompt derived from door class, cooked object naming,
    /// lock state, and travel phase (**UNVERIFIED** host stand-in).
    ///
    /// Covers elevators (`"[E] Activate Elevator"` / `"[E] Call Elevator"` / `"Elevator Moving"`),
    /// levers/switches/buttons (`"[E] Pull Lever"` / `"[E] Flip Switch"` / `"[E] Press Button"`),
    /// power-core sockets (`"[E] Insert Power Core"`), Claptrap's ship transition
    /// (`"[E] Board Ship"`), level travel portals (`"[E] Travel to <Destination>"`), locked doors
    /// (`"[E] Locked — <Reason>"`), and standard doors/gates/drawbridges/cabinets.
    pub fn context_prompt_text(&self) -> String {
        if let Some(reason) = self.lock_state.lock_reason() {
            let trimmed = reason.trim();
            return if trimmed.is_empty() {
                "[E] Locked".to_string()
            } else {
                format!("[E] Locked \u{2014} {trimmed}")
            };
        }

        let path_low = self.path.to_ascii_lowercase();
        let mesh_low = self.mesh.to_ascii_lowercase();
        let name_low = self.display_name.to_ascii_lowercase();

        // 1. Elevators (`WillowElevator_*`, `PanelHousePlatform`, `DoorInteractivityClass::Elevator`).
        if classify_door_interactivity(self) == DoorInteractivityClass::Elevator
            || path_low.contains("willowelevator")
            || name_low.contains("elevator")
        {
            return match self.phase {
                DoorPhase::Opening(_) | DoorPhase::Closing(_) => "Elevator Moving".to_string(),
                DoorPhase::Open => "[E] Call Elevator".to_string(),
                DoorPhase::Closed => "[E] Activate Elevator".to_string(),
            };
        }

        // 2. Power-core sockets / conduits (Three Horns / Sanctuary).
        if path_low.contains("powercore")
            || path_low.contains("power_core")
            || path_low.contains("core_socket")
            || path_low.contains("conduit")
            || name_low.contains("power core")
            || mesh_low.contains("powercore")
        {
            return "[E] Insert Power Core".to_string();
        }

        // 3. Claptrap's boat / ship transition (`SouthernShelf_P` -> `Ice_P`).
        if path_low.contains("shiptoice")
            || path_low.contains("ship_to_ice")
            || path_low.contains("boardship")
            || path_low.contains("board_ship")
            || path_low.contains("claptrapship")
            || name_low.contains("board ship")
        {
            return "[E] Board Ship".to_string();
        }

        // 4. Switches / Levers / Buttons / Circuit Breakers.
        if path_low.contains("lever")
            || name_low.contains("lever")
            || path_low.contains("hoist")
            || name_low.contains("hoist")
        {
            return "[E] Pull Lever".to_string();
        }
        if path_low.contains("button") || name_low.contains("button") {
            return "[E] Press Button".to_string();
        }
        if path_low.contains("switch")
            || path_low.contains("breaker")
            || name_low.contains("switch")
            || name_low.contains("breaker")
        {
            return "[E] Flip Switch".to_string();
        }

        // 5. Level travel gates / portals.
        if name_low.starts_with("travel to ") {
            return format!("[E] {}", self.display_name.trim());
        }
        if let Some(rest) = name_low.strip_prefix("[e] travel to ") {
            let dest = self
                .display_name
                .trim()
                .get(("[e] travel to ".len())..)
                .unwrap_or(rest)
                .trim();
            return format!("[E] Travel to {dest}");
        }

        // 6. Standard doors / gates / drawbridges / cabinets.
        match self.phase {
            DoorPhase::Opening(_) => "Opening...".to_string(),
            DoorPhase::Closing(_) => "Closing...".to_string(),
            DoorPhase::Open => {
                if name_low.contains("cabinet")
                    || mesh_low.contains("cabinet")
                    || mesh_low.contains("locker")
                {
                    "[E] Close Cabinet".to_string()
                } else if name_low.contains("drawbridge") || mesh_low.contains("drawbridge") {
                    "[E] Raise Drawbridge".to_string()
                } else if name_low.contains("gate") || mesh_low.contains("gate") {
                    "[E] Close Gate".to_string()
                } else {
                    format!("[E] Close {}", self.display_name)
                }
            }
            DoorPhase::Closed => {
                if name_low.contains("cabinet")
                    || mesh_low.contains("cabinet")
                    || mesh_low.contains("locker")
                {
                    "[E] Open Cabinet".to_string()
                } else if name_low.contains("drawbridge") || mesh_low.contains("drawbridge") {
                    "[E] Lower Drawbridge".to_string()
                } else if name_low.contains("gate") || mesh_low.contains("gate") {
                    "[E] Open Gate".to_string()
                } else {
                    format!("[E] Open {}", self.display_name)
                }
            }
        }
    }

    /// True when `source` belongs either to this door leaf or to one of its attached inset meshes.
    pub fn owns_collision_source(&self, source: u32) -> bool {
        self.collision_source == Some(source)
            || self.attachments.iter().any(|att| att.collision_source == Some(source))
    }

    fn refresh_world_bounds(&mut self, affine: &Affine) {
        if !affine.is_finite() {
            return;
        }
        let (wmin, wmax) = transform_aabb(self.local_min, self.local_max, affine);
        if wmin.iter().chain(&wmax).all(|c| c.is_finite()) {
            self.world_min = wmin;
            self.world_max = wmax;
        }
    }
}

/// Real-game door ownership and player-usability classification (grounded in live
/// `oracle_v1/glacial_world_truth.json` and read-only cooked `Glacial_Dynamic`,
/// `SouthernShelf_Dynamic`, `Ice_Dynamic`, and `Sanctuary_Dynamic` package inspection;
/// host fallback heuristics remain **UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorInteractivityClass {
    /// Genuine player-usable door (`bCanBeUsedByPlayer == true`, not Kismet-owned, not story-locked).
    PlayerUsable,
    /// Driven by Kismet / Matinee (`SeqVar_Object` / `SeqVar_ObjectList` -> `SeqAct_Interp` /
    /// `SeqAct_Toggle`) or story triggers; never surfaces `[E] Open` and never opens on player `[E]`.
    KismetScripted,
    /// Elevator or lift platform/door (`PanelHousePlatform`, `*Elevator*`, `*Lift*`); operated solely
    /// by switches/levers, never by pressing `[E]` on the platform/door itself.
    Elevator,
    /// Powered barrier, switch-driven retracting door, Hyperion barge door, container door, or
    /// compound gate (`CorrugatedGate*`, `FlyntMainGate*`, `BugBuildings*Door`, `DropshipDoor*`,
    /// `HyperionContainerDoor`); controlled by switches, fuse boxes, or story beats.
    SwitchOrPowerGate,
    /// Non-interactive world obstacle or decorative door prop (`SlateBoulder*`, Bank `Vault`,
    /// non-colliding cinematic prop, `NonInteractive`, or `bCanBeUsedByPlayer == false`).
    NonInteractive,
}

impl DoorInteractivityClass {
    /// True only for genuine player-usable doors that may show `[E] Open` and toggle on `[E]`.
    pub const fn allows_player_use(self) -> bool {
        matches!(self, Self::PlayerUsable)
    }
}

/// Classifies a discovered [`Door`] into its default [`DoorInteractivityClass`] from mesh/path
/// category before optional cooked Kismet ownership inspection (**UNVERIFIED** host heuristic).
pub fn classify_door_interactivity(door: &Door) -> DoorInteractivityClass {
    let mesh_lower = door.mesh.to_ascii_lowercase();
    let mesh_short = mesh_lower.rsplit('.').next().unwrap_or(&mesh_lower);
    let path_lower = door.path.to_ascii_lowercase();

    if door.display_name == "Boulder"
        || mesh_lower.contains("slateboulder")
        || mesh_short == "vault"
        || mesh_lower.contains("prop_bank.meshes.vault")
        || path_lower.contains("noninteractive")
        || path_lower.contains("non_interactive")
    {
        return DoorInteractivityClass::NonInteractive;
    }

    if mesh_short.contains("panelhouseplatform")
        || mesh_short.contains("elevator")
        || mesh_short.contains("lift")
    {
        return DoorInteractivityClass::Elevator;
    }

    if mesh_lower.contains("doggydoor") {
        return DoorInteractivityClass::KismetScripted;
    }

    if mesh_lower.contains("hyperioncontainerdoor")
        || mesh_lower.contains("dropshipdoor")
        || mesh_lower.contains("flyntmaingate")
        || mesh_lower.contains("corrugatedgate")
        || mesh_lower.contains("bugbuildingsdoor")
        || mesh_lower.contains("bugbuildingslongdoor")
        || mesh_lower.contains("sanctuarygate")
        || mesh_lower.contains("transitionwall")
    {
        return DoorInteractivityClass::SwitchOrPowerGate;
    }

    DoorInteractivityClass::PlayerUsable
}

/// Per-door player interaction and locked-prompt visibility policy stored by [`DoorsState`]
/// (**UNVERIFIED** host heuristic: genuine player-usable doors allow `[E]`, while Kismet-driven,
/// elevator, switch/power-gate, and non-interactive doors disable player `[E]` toggling).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DoorInteractionPolicy {
    class: DoorInteractivityClass,
    player_interactive: bool,
    show_locked_prompt: bool,
}

impl Default for DoorInteractionPolicy {
    fn default() -> Self {
        Self {
            class: DoorInteractivityClass::PlayerUsable,
            player_interactive: true,
            show_locked_prompt: true,
        }
    }
}

fn default_policy_for_door(door: &Door) -> DoorInteractionPolicy {
    let class = classify_door_interactivity(door);
    match class {
        DoorInteractivityClass::PlayerUsable => DoorInteractionPolicy {
            class,
            player_interactive: true,
            show_locked_prompt: true,
        },
        DoorInteractivityClass::KismetScripted
        | DoorInteractivityClass::Elevator
        | DoorInteractivityClass::SwitchOrPowerGate => DoorInteractionPolicy {
            class,
            player_interactive: false,
            show_locked_prompt: door.story_tag.is_some(),
        },
        DoorInteractivityClass::NonInteractive => DoorInteractionPolicy {
            class,
            player_interactive: false,
            show_locked_prompt: false,
        },
    }
}

/// Maximum number of streaming sublevel packages scanned per [`DoorsState::from_scene`] call.
const MAX_OWNERSHIP_SCAN_PACKAGES: usize = 64;

/// Maximum outer / `Base` / `Attached` chain hops walked when resolving actor ownership.
const MAX_OWNERSHIP_CHAIN_HOPS: usize = 8;

struct DoorKismetArrayTyper;

impl props::ArrayTyper for DoorKismetArrayTyper {
    fn element(
        &self,
        scope: &props::ArrayScope<'_>,
        property: &str,
    ) -> Option<props::ElementType> {
        if scope.path.is_empty() {
            if property.eq_ignore_ascii_case("ObjList")
                || property.eq_ignore_ascii_case("Targets")
                || property.eq_ignore_ascii_case("Attached")
                || property.eq_ignore_ascii_case("GeneratedEvents")
                || property.eq_ignore_ascii_case("InterpGroups")
                || property.eq_ignore_ascii_case("InterpTracks")
            {
                return Some(props::ElementType::Object);
            }
            if property.eq_ignore_ascii_case("VariableLinks") {
                return Some(props::ElementType::Struct("SeqVarLink".to_string()));
            }
            return None;
        }
        if scope.owner.eq_ignore_ascii_case("SeqVarLink")
            && property.eq_ignore_ascii_case("LinkedVariables")
        {
            return Some(props::ElementType::Object);
        }
        None
    }
}

fn is_door_owner_actor_export(pkg: &Package, export_idx: i32) -> bool {
    let Ok(obj) = pkg.object(export_idx) else {
        return false;
    };
    pkg.path_of(obj.class)
        .is_ok_and(|cls| cls == "Engine.InterpActor" || cls == "WillowGame.WillowInteractiveObject")
}

/// Walks `obj.outer` upward (bounded) to resolve the owning `Engine.InterpActor` or
/// `WillowGame.WillowInteractiveObject` export for a placement or component export.
fn resolve_owning_door_actor(pkg: &Package, export_idx: i32) -> Option<i32> {
    let mut cur = export_idx;
    for _ in 0..MAX_OWNERSHIP_CHAIN_HOPS {
        if cur <= 0 {
            return None;
        }
        if is_door_owner_actor_export(pkg, cur) {
            return Some(cur);
        }
        let Ok(obj) = pkg.object(cur) else {
            return None;
        };
        if obj.outer <= 0 || obj.outer == cur {
            return None;
        }
        cur = obj.outer;
    }
    None
}

fn read_ownership_props(
    pkg: &Package,
    export_idx: i32,
    actor_first: bool,
) -> Option<Vec<props::PropEntry>> {
    let prefixes = if actor_first {
        [
            PropertyPrefix::PlacedActor.bytes(),
            PropertyPrefix::Ordinary.bytes(),
            PropertyPrefix::Component.bytes(),
        ]
    } else {
        [
            PropertyPrefix::Ordinary.bytes(),
            PropertyPrefix::PlacedActor.bytes(),
            PropertyPrefix::Component.bytes(),
        ]
    };
    for prefix in prefixes {
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix, &DoorKismetArrayTyper) {
            return Some(stream.entries);
        }
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix, &NoArrayTypes) {
            return Some(stream.entries);
        }
    }
    None
}

fn prop_text_value(entry: &props::PropEntry) -> Option<&str> {
    match &entry.value {
        PropValue::Str(s) if !s.is_empty() => Some(s.as_str()),
        PropValue::Name(s) if !s.is_empty() && !s.eq_ignore_ascii_case("None") => Some(s.as_str()),
        _ => None,
    }
}

/// Dynamically scanned per-package `Engine.InterpActor` / `WillowInteractiveObject` door ownership,
/// cross-sublevel Kismet link, attachment, and usability flags.
#[derive(Default)]
struct CookedDoorOwnershipScan {
    /// Local actor exports (`target > 0` in THIS package) owned by Kismet (`SeqVar_Object`,
    /// `SeqVar_ObjectList`, `SeqAct_Interp`, `SeqAct_Toggle`, `SeqAct_ToggleHidden`,
    /// `SeqAct_ChangeCollision`, `SeqAct_ApplyBehavior`, `WillowSeqAct_*`, or attached parent).
    kismet_owned: DetSet<i32>,
    /// Cross-package import paths (`target < 0` resolved via `pkg.path_of(target)`, lowercased)
    /// owned by Kismet in another streaming sublevel (includes the target package prefix so
    /// unrelated sublevels sharing `InterpActor_0` never falsely collide).
    cross_kismet_paths: DetSet<String>,
    /// `VarName` (lowercased) -> local actor export indices declared on `SeqVar_Object` /
    /// `SeqVar_ObjectList` inside this package, for cross-sublevel `SeqVar_Named` resolution.
    named_var_actors: DetMap<String, Vec<i32>>,
    /// `FindVarName` (lowercased) consumed by `SeqVar_Named` inside any Kismet op in this package.
    named_var_consumers: DetSet<String>,
    /// Local attachment graph (`child_actor -> parent_actors`) from `Base` / `Attached` properties,
    /// so gates attached to a Kismet-driven parent mover inherit Kismet ownership.
    attached_parents: DetMap<i32, DetSet<i32>>,
    /// Local actor exports with `bCanBeUsedByPlayer == false`, `bCanBeUsed == false`, or a
    /// `NonInteractive` / `NoUse` tag.
    non_usable: DetSet<i32>,
    /// Local actor exports carrying cooked `bIsInitiallyOpen == true`.
    initially_open: DetSet<i32>,
    /// Local actor exports referenced as `Originator` of an enabled `SeqEvent_Used` /
    /// `WillowSeqEvent_Used` (kept distinct from Kismet-driven `SeqAct_Interp` doors).
    used_event_originators: DetSet<i32>,
    /// Streaming sublevel `PackageName`s discovered on `LevelStreaming*` exports in this package.
    streaming_sublevels: Vec<String>,
}

/// Records an object reference from a Kismet variable or action onto `scan`.
fn record_kismet_target_ref(
    pkg: &Package,
    target: i32,
    var_name: Option<&str>,
    scan: &mut CookedDoorOwnershipScan,
) {
    if target > 0 {
        if let Some(owner) = resolve_owning_door_actor(pkg, target) {
            scan.kismet_owned.insert(owner);
            if let Some(vn) = var_name {
                scan.named_var_actors
                    .entry(vn.to_ascii_lowercase())
                    .or_default()
                    .push(owner);
            }
        }
    } else if target < 0
        && let Ok(path) = pkg.path_of(target)
    {
        let low = path.to_ascii_lowercase();
        if !low.is_empty() {
            scan.cross_kismet_paths.insert(low);
        }
    }
}

/// Propagates `kismet_owned` across `attached_parents` (`Base` / `Attached` chains) inside a single
/// scanned package (bounded fixed-point).
fn propagate_attached_kismet_ownership(scan: &mut CookedDoorOwnershipScan) {
    if scan.attached_parents.is_empty() || scan.kismet_owned.is_empty() {
        return;
    }
    for _ in 0..MAX_OWNERSHIP_CHAIN_HOPS {
        let mut newly_owned = Vec::new();
        for (&child, parents) in &scan.attached_parents {
            if !scan.kismet_owned.contains(&child)
                && parents.iter().any(|p| scan.kismet_owned.contains(p))
            {
                newly_owned.push(child);
            }
        }
        if newly_owned.is_empty() {
            break;
        }
        for child in newly_owned {
            scan.kismet_owned.insert(child);
        }
    }
}

/// Dynamically inspects a cooked level `.upk` package read-only for `Engine.InterpActor` and
/// `WillowGame.WillowInteractiveObject` door exports owned by Kismet (`SeqVar_Object`,
/// `SeqVar_ObjectList`, `SeqVar_Named`, `SeqAct_Interp` with `InterpData`, `SeqAct_Toggle`,
/// `SeqAct_ToggleHidden`, `SeqAct_ChangeCollision`, `SeqAct_ApplyBehavior`, `WillowSeqAct_*`,
/// `Base`/`Attached` chains), `SeqEvent_Used` originators, `LevelStreaming*` sublevels, or
/// explicit usability / initial-state flags (`bCanBeUsedByPlayer`, `bCanBeUsed`,
/// `bIsInitiallyOpen`, `Tag`). Zero hardcoded export indices or map coordinates (`AGENTS.md`
/// Rule 1).
fn scan_package_kismet_door_ownership(pkg: &Package) -> CookedDoorOwnershipScan {
    let mut scan = CookedDoorOwnershipScan::default();

    // Pass 1: index `SeqVar_Object`, `SeqVar_ObjectList`, `SeqVar_Named`, `LevelStreaming*`, and
    // actor metadata (`Base`/`Attached`, usability, `bIsInitiallyOpen`).
    let mut seq_var_local_targets: DetMap<i32, Vec<i32>> = DetMap::new();
    let mut seq_var_cross_targets: DetMap<i32, Vec<String>> = DetMap::new();
    let mut seq_var_named_lookup: DetMap<i32, String> = DetMap::new();

    for idx in 1..=(pkg.exports.len() as i32) {
        let Ok(obj) = pkg.object(idx) else {
            continue;
        };
        let Ok(cls) = pkg.path_of(obj.class) else {
            continue;
        };
        let leaf = cls.rsplit('.').next().unwrap_or(&cls);

        if leaf.starts_with("LevelStreaming") {
            if let Some(entries) = read_ownership_props(pkg, idx, false) {
                for entry in &entries {
                    if entry.name.eq_ignore_ascii_case("PackageName")
                        && let Some(sub) = prop_text_value(entry)
                    {
                        scan.streaming_sublevels.push(sub.to_string());
                    }
                }
            }
        } else if cls == "Engine.SeqVar_Object" {
            if let Some(entries) = read_ownership_props(pkg, idx, false) {
                let var_name = entries
                    .iter()
                    .find(|e| e.name.eq_ignore_ascii_case("VarName"))
                    .and_then(prop_text_value);
                for entry in &entries {
                    if entry.name.eq_ignore_ascii_case("ObjValue")
                        && let PropValue::Object(target) = entry.value
                        && target != 0
                    {
                        record_kismet_target_ref(pkg, target, var_name, &mut scan);
                        if target > 0 {
                            if let Some(owner) = resolve_owning_door_actor(pkg, target) {
                                seq_var_local_targets.entry(idx).or_default().push(owner);
                            }
                        } else if let Ok(path) = pkg.path_of(target) {
                            seq_var_cross_targets
                                .entry(idx)
                                .or_default()
                                .push(path.to_ascii_lowercase());
                        }
                    }
                }
            }
        } else if cls == "Engine.SeqVar_ObjectList" {
            if let Some(entries) = read_ownership_props(pkg, idx, false) {
                let var_name = entries
                    .iter()
                    .find(|e| e.name.eq_ignore_ascii_case("VarName"))
                    .and_then(prop_text_value);
                for entry in &entries {
                    if entry.name.eq_ignore_ascii_case("ObjList")
                        && let PropValue::Array(items) = &entry.value
                    {
                        for item in items {
                            if let PropValue::Object(target) = *item
                                && target != 0
                            {
                                record_kismet_target_ref(pkg, target, var_name, &mut scan);
                                if target > 0 {
                                    if let Some(owner) = resolve_owning_door_actor(pkg, target) {
                                        seq_var_local_targets.entry(idx).or_default().push(owner);
                                    }
                                } else if let Ok(path) = pkg.path_of(target) {
                                    seq_var_cross_targets
                                        .entry(idx)
                                        .or_default()
                                        .push(path.to_ascii_lowercase());
                                }
                            }
                        }
                    }
                }
            }
        } else if cls == "Engine.SeqVar_Named" {
            if let Some(entries) = read_ownership_props(pkg, idx, false) {
                for entry in &entries {
                    if entry.name.eq_ignore_ascii_case("FindVarName")
                        && let Some(find_name) = prop_text_value(entry)
                    {
                        let low = find_name.to_ascii_lowercase();
                        seq_var_named_lookup.insert(idx, low.clone());
                        scan.named_var_consumers.insert(low);
                    }
                }
            }
        } else if cls == "Engine.InterpActor" || cls == "WillowGame.WillowInteractiveObject" {
            if let Some(entries) = read_ownership_props(pkg, idx, true) {
                for entry in &entries {
                    if (entry.name.eq_ignore_ascii_case("bCanBeUsedByPlayer")
                        || entry.name.eq_ignore_ascii_case("bCanBeUsed"))
                        && matches!(entry.value, PropValue::Bool(false))
                    {
                        scan.non_usable.insert(idx);
                    } else if entry.name.eq_ignore_ascii_case("bIsInitiallyOpen")
                        && matches!(entry.value, PropValue::Bool(true))
                    {
                        scan.initially_open.insert(idx);
                    } else if entry.name.eq_ignore_ascii_case("Tag")
                        && let Some(tag) = prop_text_value(entry)
                    {
                        let low = tag.to_ascii_lowercase();
                        if low.contains("noninteractive")
                            || low.contains("non_interactive")
                            || low.contains("nouse")
                        {
                            scan.non_usable.insert(idx);
                        }
                    } else if entry.name.eq_ignore_ascii_case("Base")
                        && let PropValue::Object(base_ref) = entry.value
                        && base_ref > 0
                        && base_ref != idx
                        && let Some(parent_owner) = resolve_owning_door_actor(pkg, base_ref)
                    {
                        scan.attached_parents
                            .entry(idx)
                            .or_default()
                            .insert(parent_owner);
                    } else if entry.name.eq_ignore_ascii_case("Attached")
                        && let PropValue::Array(items) = &entry.value
                    {
                        for item in items {
                            if let PropValue::Object(child_ref) = *item
                                && child_ref > 0
                                && child_ref != idx
                                && let Some(child_owner) = resolve_owning_door_actor(pkg, child_ref)
                            {
                                scan.attached_parents
                                    .entry(child_owner)
                                    .or_default()
                                    .insert(idx);
                            }
                        }
                    }
                }
            }
        }
    }

    // Pass 2: inspect `SeqAct_*` / `WillowSeqAct_*` / `GearboxSeqAct_*` (`Targets`,
    // `VariableLinks`, `SeqAct_Interp` `InterpData` tracks, `SeqAct_Toggle`, etc.) and
    // `SeqEvent_Used` / `WillowSeqEvent_Used`.
    for idx in 1..=(pkg.exports.len() as i32) {
        let Ok(obj) = pkg.object(idx) else {
            continue;
        };
        let Ok(cls) = pkg.path_of(obj.class) else {
            continue;
        };
        let leaf = cls.rsplit('.').next().unwrap_or(&cls);

        if leaf == "SeqEvent_Used" || leaf.ends_with("SeqEvent_Used") {
            if let Some(entries) = read_ownership_props(pkg, idx, false) {
                let enabled = entries
                    .iter()
                    .find(|e| e.name.eq_ignore_ascii_case("bEnabled"))
                    .and_then(|e| match e.value {
                        PropValue::Bool(b) => Some(b),
                        _ => None,
                    })
                    .unwrap_or(true);
                if enabled {
                    for entry in &entries {
                        if entry.name.eq_ignore_ascii_case("Originator")
                            && let PropValue::Object(orig) = entry.value
                            && orig > 0
                            && let Some(owner) = resolve_owning_door_actor(pkg, orig)
                        {
                            scan.used_event_originators.insert(owner);
                        }
                    }
                }
            }
        } else if leaf.starts_with("SeqAct_")
            || leaf.starts_with("WillowSeqAct_")
            || leaf.starts_with("GearboxSeqAct_")
        {
            let Some(entries) = read_ownership_props(pkg, idx, false) else {
                continue;
            };
            for entry in &entries {
                if entry.name.eq_ignore_ascii_case("Targets")
                    && let PropValue::Array(items) = &entry.value
                {
                    for item in items {
                        if let PropValue::Object(target) = *item
                            && target != 0
                        {
                            record_kismet_target_ref(pkg, target, None, &mut scan);
                        }
                    }
                } else if entry.name.eq_ignore_ascii_case("VariableLinks")
                    && let PropValue::Array(vlinks) = &entry.value
                {
                    for vlink in vlinks {
                        let PropValue::Struct { fields, .. } = vlink else {
                            continue;
                        };
                        let link_desc = fields
                            .iter()
                            .find(|f| f.name.eq_ignore_ascii_case("LinkDesc"))
                            .and_then(prop_text_value)
                            .unwrap_or("");
                        let Some(PropValue::Array(linked)) = fields
                            .iter()
                            .find(|f| f.name.eq_ignore_ascii_case("LinkedVariables"))
                            .map(|f| &f.value)
                        else {
                            continue;
                        };
                        for lv in linked {
                            let PropValue::Object(vref) = *lv else {
                                continue;
                            };
                            if vref == 0 {
                                continue;
                            }
                            if vref < 0 {
                                record_kismet_target_ref(pkg, vref, None, &mut scan);
                                continue;
                            }
                            if let Some(owners) = seq_var_local_targets.get(&vref) {
                                for &owner in owners {
                                    scan.kismet_owned.insert(owner);
                                }
                            }
                            if let Some(cross_paths) = seq_var_cross_targets.get(&vref) {
                                for cp in cross_paths {
                                    scan.cross_kismet_paths.insert(cp.clone());
                                }
                            }
                            if let Some(find_name) = seq_var_named_lookup.get(&vref) {
                                scan.named_var_consumers.insert(find_name.clone());
                            }
                            // Direct actor reference stored in `VariableLinks` (or `InterpData` check).
                            if !link_desc.eq_ignore_ascii_case("Data")
                                && let Some(owner) = resolve_owning_door_actor(pkg, vref)
                            {
                                scan.kismet_owned.insert(owner);
                            }
                        }
                    }
                }
            }
        }
    }

    // Resolve intra-package `SeqVar_Named` references and `Base`/`Attached` parent ownership.
    let local_named_consumers: Vec<String> = scan.named_var_consumers.iter().cloned().collect();
    for consumer in &local_named_consumers {
        if let Some(owners) = scan.named_var_actors.get(consumer) {
            for &owner in owners {
                scan.kismet_owned.insert(owner);
            }
        }
    }
    propagate_attached_kismet_ownership(&mut scan);

    scan
}

fn strip_upk_ext_ascii(name: &str) -> &str {
    let bytes = name.as_bytes();
    if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".upk") {
        &name[..name.len() - 4]
    } else {
        name
    }
}

/// Returns true when a cross-package import path (from `target < 0` in another sublevel) names
/// `actor_path_low` inside package `pkg_low` without matching unrelated sublevels that happen to
/// reuse `TheWorld.PersistentLevel.InterpActor_<N>`.
fn cross_kismet_path_matches(
    cross_paths: &DetSet<String>,
    pkg_low: &str,
    actor_path_low: &str,
) -> bool {
    if cross_paths.is_empty() || pkg_low.is_empty() || actor_path_low.is_empty() {
        return false;
    }
    let qualified = format!("{pkg_low}.{actor_path_low}");
    if cross_paths.contains(&qualified) {
        return true;
    }
    if let Some(leaf) = actor_path_low.rsplit('.').next() {
        let short_qualified = format!("{pkg_low}.{leaf}");
        if cross_paths.contains(&short_qualified) {
            return true;
        }
        let prefix = format!("{pkg_low}.");
        let suffix = format!(".{leaf}");
        return cross_paths
            .iter()
            .any(|p| p.starts_with(&prefix) && p.ends_with(&suffix));
    }
    false
}

/// Applies cooked Kismet ownership, initial-open state, strict closed collision invariants, and
/// explicit non-usability metadata from ALL streaming sublevel packages (`*_P`, `*_Dynamic`,
/// `*_Px`, etc.) onto `doors` and `interactivity`.
fn apply_cooked_kismet_door_ownership(
    scene: &Scene,
    collision: &LevelCollision,
    doors: &mut [Door],
    interactivity: &mut [DoorInteractionPolicy],
) {
    let has_collision_world = !collision.world.brushes().is_empty();

    for (door, policy) in doors.iter_mut().zip(interactivity.iter_mut()) {
        // Every door starts strictly closed with solid collision until cooked `bIsInitiallyOpen`
        // or an explicit Kismet/story command opens it (never half-open on spawn).
        door.phase = DoorPhase::Closed;
        door.progress = 0.0;
        door.collision_enabled = true;

        if has_collision_world && door.collision_source.is_none() && policy.class.allows_player_use()
        {
            // On a populated collision world, a non-colliding `InterpActor` door prop (e.g.
            // decorative bank vaults or Episode 8 cinematic door props) is never player-usable.
            policy.class = DoorInteractivityClass::NonInteractive;
            policy.player_interactive = false;
            policy.show_locked_prompt = false;
        }
    }

    if doors.is_empty() {
        return;
    }

    let cooked = &scene.assets.tfc_root;
    if !cooked.is_dir() {
        return;
    }

    // BFS across ALL streaming sublevels (`scene.levels` + `scene.map_name` + transitive
    // `LevelStreaming*` `PackageName`s) so Kismet ops living in a sublevel with zero doors
    // (`*_P`, `*_Dynamic`, `*_Px`, `*_Combat`, etc.) are never missed.
    let mut pkg_queue: Vec<String> = Vec::new();
    if !scene.map.trim().is_empty() {
        pkg_queue.push(scene.map.trim().to_string());
    }
    for lvl in &scene.levels {
        if !lvl.name.trim().is_empty() {
            pkg_queue.push(lvl.name.trim().to_string());
        }
    }

    let mut seen_stems: DetSet<String> = DetSet::new();
    let mut scans_by_stem: DetMap<String, CookedDoorOwnershipScan> = DetMap::new();
    let mut level_comp_to_owner: DetMap<u32, (String, DetMap<i32, (i32, String)>)> = DetMap::new();

    let mut door_levels: DetMap<String, Vec<u32>> = DetMap::new();
    for (lvl_idx, lvl) in scene.levels.iter().enumerate() {
        let stem = strip_upk_ext_ascii(lvl.name.trim()).to_ascii_lowercase();
        if !stem.is_empty() {
            door_levels.entry(stem).or_default().push(lvl_idx as u32);
        }
    }

    let mut cursor = 0usize;
    while cursor < pkg_queue.len() && scans_by_stem.len() < MAX_OWNERSHIP_SCAN_PACKAGES {
        let raw = pkg_queue[cursor].clone();
        cursor += 1;
        let base = strip_upk_ext_ascii(raw.trim());
        if base.is_empty() {
            continue;
        }
        let stem_low = base.to_ascii_lowercase();
        if !seen_stems.insert(stem_low.clone()) {
            continue;
        }
        let upk_name = format!("{base}.upk");
        let resolved = ow_core::install::resolve(cooked, &upk_name)
            .ok()
            .flatten()
            .or_else(|| {
                let direct = cooked.join(&upk_name);
                direct.is_file().then_some(direct)
            });
        let Some(upk_path) = resolved else {
            continue;
        };
        let Ok(pkg) = Package::load(&upk_path) else {
            continue;
        };

        let scan = scan_package_kismet_door_ownership(&pkg);
        for sub in &scan.streaming_sublevels {
            if pkg_queue.len() >= MAX_OWNERSHIP_SCAN_PACKAGES.saturating_mul(4) {
                break;
            }
            if !sub.trim().is_empty() {
                pkg_queue.push(sub.clone());
            }
        }

        if let Some(lvl_indices) = door_levels.get(&stem_low) {
            for &lvl_idx in lvl_indices {
                let mut comp_to_owner: DetMap<i32, (i32, String)> = DetMap::new();
                for door in doors.iter() {
                    if door.key.level == lvl_idx
                        && let Some(owner) = resolve_owning_door_actor(&pkg, door.key.export)
                    {
                        let actor_path_low = pkg
                            .path_of(owner)
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        comp_to_owner.insert(door.key.export, (owner, actor_path_low));
                    }
                }
                level_comp_to_owner.insert(lvl_idx, (stem_low.clone(), comp_to_owner));
            }
        }

        scans_by_stem.insert(stem_low, scan);
    }

    // Cross-sublevel resolution pass:
    // 1) Union `cross_kismet_paths` (negative imports) and `named_var_consumers` (`SeqVar_Named`).
    // 2) Propagate cross-sublevel `SeqVar_Named` consumers into matching `named_var_actors`,
    //    then re-propagate `Base`/`Attached` chains inside every sublevel.
    let mut all_cross_kismet_paths: DetSet<String> = DetSet::new();
    let mut all_named_var_consumers: DetSet<String> = DetSet::new();
    for scan in scans_by_stem.values() {
        for p in &scan.cross_kismet_paths {
            all_cross_kismet_paths.insert(p.clone());
        }
        for name in &scan.named_var_consumers {
            all_named_var_consumers.insert(name.clone());
        }
    }
    for scan in scans_by_stem.values_mut() {
        for consumer in &all_named_var_consumers {
            if let Some(owners) = scan.named_var_actors.get(consumer) {
                for &owner in owners {
                    scan.kismet_owned.insert(owner);
                }
            }
        }
        propagate_attached_kismet_ownership(scan);
    }

    for (door, policy) in doors.iter_mut().zip(interactivity.iter_mut()) {
        let Some((stem_low, comp_to_owner)) = level_comp_to_owner.get(&door.key.level) else {
            continue;
        };
        let Some(scan) = scans_by_stem.get(stem_low) else {
            continue;
        };
        let Some((owner_actor, actor_path_low)) = comp_to_owner.get(&door.key.export) else {
            continue;
        };

        if scan.initially_open.contains(owner_actor) && !door.is_locked() {
            door.phase = DoorPhase::Open;
            door.progress = 1.0;
            door.collision_enabled = false;
            let open_affine = door.affine_at(1.0);
            door.refresh_world_bounds(&open_affine);
        }

        let is_kismet_owned = scan.kismet_owned.contains(owner_actor)
            || cross_kismet_path_matches(&all_cross_kismet_paths, stem_low, actor_path_low);

        if scan.non_usable.contains(owner_actor) {
            policy.class = DoorInteractivityClass::NonInteractive;
            policy.player_interactive = false;
            policy.show_locked_prompt = false;
            continue;
        }

        if is_kismet_owned {
            if policy.class.allows_player_use() {
                policy.class = DoorInteractivityClass::KismetScripted;
            }
            policy.player_interactive = false;
            policy.show_locked_prompt =
                policy.class != DoorInteractivityClass::NonInteractive && door.story_tag.is_some();
        }
    }
}

/// Interactive door controller state owned by [`crate::play::PlayWorld`].
#[derive(Debug, Clone, Default)]
pub struct DoorsState {
    doors: Vec<Door>,
    interactivity: Vec<DoorInteractionPolicy>,
    locked_bounces: Vec<LockedBounce>,
    aimed: Option<usize>,
    active_prompt: Option<String>,
    pending_edge_audio: Vec<(ExportKey, DoorEdgeAudioEvent)>,
}

impl DoorsState {
    /// Empty controller (zero interactive doors).
    pub fn empty() -> Self {
        Self::default()
    }

    /// Discovers interactive door `Engine.InterpActor` placements from `scene` and maps each to its optional
    /// collision source in `collision` (**UNVERIFIED** host heuristic). Also attaches inset window/porthole/glass
    /// placements nested inside a door's closed bounds so they swing and toggle collision with their door,
    /// and classifies Kismet-scripted, elevator, switch/power-gate, and non-interactive doors as non-player-usable.
    pub fn from_scene(scene: &Scene, collision: &LevelCollision) -> Self {
        let mut doors = Vec::new();
        for (&key, placement) in scene.placements.iter() {
            if let Some(door) = build_door(scene, Some(collision), key, placement) {
                doors.push(door);
            }
        }
        attach_door_insets(scene, Some(collision), &mut doors);
        let mut interactivity: Vec<DoorInteractionPolicy> =
            doors.iter().map(default_policy_for_door).collect();
        apply_cooked_kismet_door_ownership(scene, collision, &mut doors, &mut interactivity);
        let locked_bounces = vec![LockedBounce::default(); doors.len()];
        Self {
            doors,
            interactivity,
            locked_bounces,
            aimed: None,
            active_prompt: None,
            pending_edge_audio: Vec::new(),
        }
    }

    /// Constructs a controller from a caller-provided list of doors (for unit tests).
    pub fn from_doors(doors: Vec<Door>) -> Self {
        let interactivity = doors.iter().map(default_policy_for_door).collect();
        let locked_bounces = vec![LockedBounce::default(); doors.len()];
        Self {
            doors,
            interactivity,
            locked_bounces,
            aimed: None,
            active_prompt: None,
            pending_edge_audio: Vec::new(),
        }
    }

    /// Drains all edge-triggered audio events queued since the last drain (empty while idle or
    /// continuing to animate between endpoints; **UNVERIFIED** host stand-in).
    pub fn drain_edge_audio_events(&mut self) -> Vec<(ExportKey, DoorEdgeAudioEvent)> {
        std::mem::take(&mut self.pending_edge_audio)
    }

    /// Returns a non-destructive snapshot of queued edge-triggered audio events.
    pub fn peek_edge_audio_events(&self) -> &[(ExportKey, DoorEdgeAudioEvent)] {
        &self.pending_edge_audio
    }

    fn push_edge_audio(&mut self, key: ExportKey, event: DoorEdgeAudioEvent) {
        Self::push_edge_audio_into(&mut self.pending_edge_audio, key, event);
    }

    fn push_edge_audio_into(
        queue: &mut Vec<(ExportKey, DoorEdgeAudioEvent)>,
        key: ExportKey,
        event: DoorEdgeAudioEvent,
    ) {
        if queue.len() >= MAX_PENDING_EDGE_AUDIO_EVENTS {
            let excess = queue.len() + 1 - MAX_PENDING_EDGE_AUDIO_EVENTS;
            queue.drain(0..excess);
        }
        queue.push((key, event));
    }

    fn policy_at(&self, idx: usize) -> DoorInteractionPolicy {
        self.interactivity.get(idx).copied().unwrap_or_default()
    }

    fn is_door_aimable(&self, idx: usize) -> bool {
        let Some(door) = self.doors.get(idx) else {
            return false;
        };
        let policy = self.policy_at(idx);
        if policy.class == DoorInteractivityClass::NonInteractive || door.display_name == "Boulder"
        {
            return false;
        }
        policy.player_interactive || (policy.show_locked_prompt && door.is_locked())
    }

    /// Returns the classified [`DoorInteractivityClass`] for door `idx`, if in bounds.
    pub fn door_interactivity_class(&self, idx: usize) -> Option<DoorInteractivityClass> {
        (idx < self.doors.len()).then(|| self.policy_at(idx).class)
    }

    /// Returns whether door `idx` allows direct player `[E]` open/close interaction.
    pub fn is_player_interactive(&self, idx: usize) -> bool {
        idx < self.doors.len()
            && self.policy_at(idx).class != DoorInteractivityClass::NonInteractive
            && self.policy_at(idx).player_interactive
    }

    /// Returns whether door `idx` surfaces a `[LOCKED] ...` aim prompt while locked.
    pub fn shows_locked_prompt(&self, idx: usize) -> bool {
        idx < self.doors.len() && self.policy_at(idx).show_locked_prompt
    }

    /// Applies an explicit `bCanBeUsedByPlayer` override to door `idx`: setting `false` marks the
    /// door non-usable (suppressing `[E] Open` and refusing `[E]`), while `true` enables direct
    /// player interaction on non-locked doors (`UNVERIFIED` host policy).
    pub fn set_can_be_used_by_player(&mut self, idx: usize, can_be_used: bool) {
        if let Some(policy) = self.interactivity.get_mut(idx) {
            if can_be_used {
                policy.class = DoorInteractivityClass::PlayerUsable;
                policy.player_interactive = true;
                policy.show_locked_prompt = true;
            } else {
                policy.class = DoorInteractivityClass::NonInteractive;
                policy.player_interactive = false;
                policy.show_locked_prompt = false;
            }
            self.refresh_aimed_prompt();
        }
    }

    /// Sets `player_interactive` and `show_locked_prompt` on door `idx`.
    pub fn set_player_interactive(
        &mut self,
        idx: usize,
        interactive: bool,
        show_locked_prompt: bool,
    ) {
        if let Some(policy) = self.interactivity.get_mut(idx) {
            if interactive && policy.class == DoorInteractivityClass::NonInteractive {
                policy.class = DoorInteractivityClass::PlayerUsable;
            }
            policy.player_interactive = interactive;
            policy.show_locked_prompt = show_locked_prompt;
            self.refresh_aimed_prompt();
        }
    }

    /// Sets `player_interactive` on every discovered door (`UNVERIFIED` host policy).
    pub fn set_all_player_interactive(&mut self, interactive: bool) {
        for policy in &mut self.interactivity {
            if interactive && policy.class == DoorInteractivityClass::NonInteractive {
                policy.class = DoorInteractivityClass::PlayerUsable;
            }
            policy.player_interactive = interactive;
        }
        self.refresh_aimed_prompt();
    }

    /// Sets `player_interactive` and `show_locked_prompt` on all doors matching `tag`
    /// (ASCII case-insensitive; `UNVERIFIED` host policy).
    pub fn set_player_interactive_by_tag(
        &mut self,
        tag: &str,
        interactive: bool,
        show_locked_prompt: bool,
    ) {
        if tag.trim().is_empty() {
            return;
        }
        let mut changed = false;
        for (door, policy) in self.doors.iter().zip(self.interactivity.iter_mut()) {
            if door
                .story_tag
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(tag))
            {
                if interactive && policy.class == DoorInteractivityClass::NonInteractive {
                    policy.class = DoorInteractivityClass::PlayerUsable;
                }
                policy.player_interactive = interactive;
                policy.show_locked_prompt = show_locked_prompt;
                changed = true;
            }
        }
        if changed {
            self.refresh_aimed_prompt();
        }
    }

    /// Disables direct player `[E]` toggling on all doors while preserving `[LOCKED] ...` prompts
    /// ONLY on story-tagged progression doors with `display_name != "Boulder"` and
    /// `class != NonInteractive` while locked, so players never `[E]`-open unbound scripted doors
    /// or re-close Claptrap's unlocked doors (`UNVERIFIED` host policy).
    pub fn set_story_doors_non_interactive(&mut self) {
        for (door, policy) in self.doors.iter().zip(self.interactivity.iter_mut()) {
            if policy.class == DoorInteractivityClass::PlayerUsable {
                policy.class = DoorInteractivityClass::KismetScripted;
            }
            policy.player_interactive = false;
            policy.show_locked_prompt = door.story_tag.is_some()
                && door.display_name != "Boulder"
                && policy.class != DoorInteractivityClass::NonInteractive;
        }
        self.refresh_aimed_prompt();
    }

    /// Remotely opens or closes door `idx` for Kismet/story scripts regardless of player `[E]`
    /// interactivity, while still refusing to open a locked door (`UNVERIFIED` host helper).
    pub fn set_open_index(&mut self, idx: usize, open: bool) -> Option<DoorAudioCue> {
        let is_elevator = self.policy_at(idx).class == DoorInteractivityClass::Elevator;
        let door = self.doors.get_mut(idx)?;
        let key = door.key;
        let cue = if open {
            if door.is_locked() {
                return None;
            }
            if matches!(door.phase, DoorPhase::Closed | DoorPhase::Closing(_)) {
                let safe_p = sanitize_progress(door.progress, 0.0);
                door.progress = safe_p;
                door.phase = DoorPhase::Opening(safe_p);
                Some(DoorAudioCue::Open)
            } else {
                None
            }
        } else if matches!(door.phase, DoorPhase::Open | DoorPhase::Opening(_)) {
            let safe_p = sanitize_progress(door.progress, 1.0);
            door.progress = safe_p;
            door.phase = DoorPhase::Closing(safe_p);
            Some(DoorAudioCue::Close)
        } else {
            None
        };
        if let Some(emitted) = cue {
            let edge = if is_elevator {
                DoorEdgeAudioEvent::ElevatorStart
            } else {
                match emitted {
                    DoorAudioCue::Open => DoorEdgeAudioEvent::DoorOpen,
                    DoorAudioCue::Close => DoorEdgeAudioEvent::DoorClose,
                }
            };
            self.push_edge_audio(key, edge);
            self.refresh_aimed_prompt();
        }
        cue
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

    pub fn doors_mut(&mut self) -> &mut [Door] {
        &mut self.doors
    }

    /// Looks up the first door matching `tag` (ASCII case-insensitive).
    pub fn door_by_tag(&self, tag: &str) -> Option<&Door> {
        if tag.trim().is_empty() {
            return None;
        }
        self.doors
            .iter()
            .find(|d| d.story_tag.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(tag)))
    }

    /// Returns `(collision_source, delta_affine)` for the animated door (or door attachment)
    /// identified by `key` so [`crate::movement::level::LevelCollision::set_source_transform`]
    /// tracks live door motion (Wave G2-1; **UNVERIFIED**).
    pub fn collision_delta_for_key(&self, key: ExportKey) -> Option<(u32, Affine)> {
        for door in &self.doors {
            if door.key == key {
                let src = door.collision_source?;
                return Some((src, door.current_collision_delta_affine()?));
            }
            for att in &door.attachments {
                if att.key == key {
                    let src = att.collision_source?;
                    return Some((src, door.current_collision_delta_affine()?));
                }
            }
        }
        None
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

    /// Triggers a damped [`LockedBounce`] rattle feedback impulse on door `idx` if it is currently
    /// locked (**UNVERIFIED** host feedback). Returns `true` when triggered.
    pub fn trigger_locked_bounce(&mut self, idx: usize) -> bool {
        let Some(door) = self.doors.get(idx) else {
            return false;
        };
        if !door.is_locked() {
            return false;
        }
        if self.locked_bounces.len() < self.doors.len() {
            self.locked_bounces.resize(self.doors.len(), LockedBounce::default());
        }
        if let Some(bounce) = self.locked_bounces.get_mut(idx) {
            *bounce = LockedBounce::trigger();
        }
        let key = door.key;
        self.push_edge_audio(key, DoorEdgeAudioEvent::LockedRattle);
        true
    }

    /// Triggers a damped [`LockedBounce`] rattle impulse on every locked door matching `tag`
    /// (ASCII case-insensitive; **UNVERIFIED**). Returns how many doors rattled.
    pub fn trigger_locked_bounce_by_tag(&mut self, tag: &str) -> usize {
        if tag.trim().is_empty() {
            return 0;
        }
        if self.locked_bounces.len() < self.doors.len() {
            self.locked_bounces.resize(self.doors.len(), LockedBounce::default());
        }
        let mut count = 0usize;
        for idx in 0..self.doors.len() {
            let Some(door) = self.doors.get(idx) else {
                continue;
            };
            let matched = door
                .story_tag
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(tag));
            if matched && door.is_locked() {
                let key = door.key;
                if let Some(bounce) = self.locked_bounces.get_mut(idx) {
                    *bounce = LockedBounce::trigger();
                }
                self.push_edge_audio(key, DoorEdgeAudioEvent::LockedRattle);
                count += 1;
            }
        }
        count
    }

    /// Current signed rattle factor in `-1.0..=1.0` for door `idx` (`0.0` when idle or out of bounds).
    pub fn locked_bounce_factor(&self, idx: usize) -> f32 {
        self.locked_bounces
            .get(idx)
            .map_or(0.0, LockedBounce::sample_factor)
    }

    /// True if any door is currently playing a [`LockedBounce`] rattle feedback impulse.
    pub fn has_active_locked_bounce(&self) -> bool {
        self.locked_bounces.iter().any(LockedBounce::is_active)
    }

    /// Returns whether door `idx`'s collision volume is currently passable. Elevators always
    /// remain solid so standing players never fall through the deck (**UNVERIFIED**).
    pub fn is_door_collision_open(&self, idx: usize) -> bool {
        let Some(door) = self.doors.get(idx) else {
            return false;
        };
        if self.policy_at(idx).class == DoorInteractivityClass::Elevator {
            return false;
        }
        door.is_collision_open()
    }

    /// Evaluates door `idx`'s current column-major 4x4 engine world matrix combining smoothstep
    /// open/close easing and any active [`LockedBounce`] rattle feedback (**UNVERIFIED**).
    pub fn door_matrix_with_feedback(&self, idx: usize) -> Option<[[f32; 4]; 4]> {
        let door = self.doors.get(idx)?;
        let bounce = self.locked_bounce_factor(idx);
        Some(door.affine_at_with_bounce(door.eased_progress(), bounce).to_engine().cols)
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
        if !fwd.iter().all(|c| c.is_finite()) {
            self.aimed = None;
            self.active_prompt = None;
            return None;
        }
        let mut best_ray: Option<(f64, usize)> = None;
        let mut best_cone: Option<(f64, usize)> = None;

        for (idx, door) in self.doors.iter().enumerate() {
            if !self.is_door_aimable(idx) {
                continue;
            }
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
                    let len = if len_sq.is_finite() { sqrt_f64(len_sq) } else { 0.0 };
                    !len.is_finite()
                        || len <= 1e-3
                        || (to_c[0] * fwd[0] + to_c[1] * fwd[1] + to_c[2] * fwd[2]) / len > 0.25
                } else {
                    true
                };
                if inside_ok {
                    let target_pt = if dist > 1e-4 {
                        [eye[0] + fwd[0] * dist, eye[1] + fwd[1] * dist, eye[2] + fwd[2] * dist]
                    } else {
                        center
                    };
                    if !is_occluded_by_wall(world, eye, target_pt, door)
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
                    && !is_occluded_by_wall(world, eye, closest, door)
                    && best_cone.is_none_or(|(best_d, _)| dist < best_d)
                {
                    best_cone = Some((dist, idx));
                }
            }
        }

        let winner = best_ray.or(best_cone).map(|(_, idx)| idx);
        self.aimed = winner;
        self.active_prompt = winner.and_then(|idx| self.doors.get(idx).map(Door::prompt_text));
        self.active_prompt.clone()
    }

    /// Attempts to toggle the currently aimed door, keeping [`DoorToggleOutcome::Locked`] distinct from open/close.
    pub fn try_toggle_aimed(&mut self) -> Option<DoorToggleOutcome> {
        let idx = self.aimed?;
        self.try_toggle_index(idx)
    }

    /// Attempts to toggle door `idx`, refusing to open when non-interactive, locked, or blocked by
    /// an active powered barrier.
    pub fn try_toggle_index(&mut self, idx: usize) -> Option<DoorToggleOutcome> {
        if !self.is_player_interactive(idx) {
            return None;
        }
        let is_elevator = self.policy_at(idx).class == DoorInteractivityClass::Elevator;
        let door = self.doors.get_mut(idx)?;
        let key = door.key;
        if door.is_locked() {
            if self.aimed == Some(idx) {
                self.active_prompt = Some(door.prompt_text());
            }
            if let Some(bounce) = self.locked_bounces.get_mut(idx) {
                *bounce = LockedBounce::trigger();
            }
            self.push_edge_audio(key, DoorEdgeAudioEvent::LockedRattle);
            return Some(DoorToggleOutcome::Locked);
        }
        let outcome = match door.phase {
            DoorPhase::Closed | DoorPhase::Closing(_) => {
                let safe_p = sanitize_progress(door.progress, 0.0);
                door.progress = safe_p;
                door.phase = DoorPhase::Opening(safe_p);
                DoorToggleOutcome::Opened
            }
            DoorPhase::Open | DoorPhase::Opening(_) => {
                let safe_p = sanitize_progress(door.progress, 1.0);
                door.progress = safe_p;
                door.phase = DoorPhase::Closing(safe_p);
                DoorToggleOutcome::Closed
            }
        };
        if self.aimed == Some(idx) {
            self.active_prompt = Some(door.prompt_text());
        }
        let edge = if is_elevator {
            DoorEdgeAudioEvent::ElevatorStart
        } else {
            match outcome {
                DoorToggleOutcome::Opened => DoorEdgeAudioEvent::DoorOpen,
                DoorToggleOutcome::Closed => DoorEdgeAudioEvent::DoorClose,
                DoorToggleOutcome::Locked => DoorEdgeAudioEvent::LockedRattle,
            }
        };
        self.push_edge_audio(key, edge);
        Some(outcome)
    }

    /// Toggles the currently aimed door between opening and closing, returning the audio cue if a door toggled.
    /// Locked, non-interactive, or barrier-blocked doors refuse to open and return `None`.
    pub fn toggle_aimed(&mut self) -> Option<DoorAudioCue> {
        self.try_toggle_aimed().and_then(DoorToggleOutcome::audio_cue)
    }

    /// Programmatically toggles door `idx` between opening and closing (e.g. animation tests and
    /// Kismet helpers), returning the audio cue emitted. Locked or barrier-blocked doors refuse to
    /// open and return `None`; player `[E]` interaction goes through [`Self::toggle_aimed`] /
    /// [`Self::try_toggle_index`], which enforce [`DoorInteractivityClass`].
    pub fn toggle_index(&mut self, idx: usize) -> Option<DoorAudioCue> {
        let is_open_or_opening = self.doors.get(idx)?.phase.is_open_or_opening();
        self.set_open_index(idx, !is_open_or_opening)
    }

    /// Unlocks all doors matching `tag` (ASCII case-insensitive), returning how many blocked doors were unlocked.
    pub fn unlock_by_tag(&mut self, tag: &str) -> usize {
        if tag.trim().is_empty() {
            return 0;
        }
        let mut unlocked = 0usize;
        for door in &mut self.doors {
            if door.story_tag.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(tag)) {
                match &mut door.lock_state {
                    DoorLockState::LockedByStory { .. } => {
                        door.lock_state = DoorLockState::Unlocked;
                        unlocked += 1;
                    }
                    DoorLockState::PoweredBarrier { active, .. } => {
                        if *active {
                            *active = false;
                            unlocked += 1;
                        }
                    }
                    DoorLockState::Unlocked => {}
                }
            }
        }
        if unlocked > 0 {
            self.refresh_aimed_prompt();
        }
        unlocked
    }

    /// Applies `lock_state` to all closed/closing doors matching `tag` (ASCII case-insensitive),
    /// returning how many doors were updated.
    ///
    /// Already-opened or opening doors are never re-locked by a blocked `lock_state` (matching
    /// [`Self::bind_nearest_story_door`]'s invariant).
    pub fn lock_by_tag(&mut self, tag: &str, lock_state: DoorLockState) -> usize {
        if tag.trim().is_empty() {
            return 0;
        }
        let blocks = lock_state.is_blocked();
        let mut matched = 0usize;
        for door in &mut self.doors {
            if door.story_tag.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(tag)) {
                if blocks && door.phase.is_open_or_opening() {
                    continue;
                }
                door.lock_state = lock_state.clone();
                matched += 1;
            }
        }
        if matched > 0 {
            self.refresh_aimed_prompt();
        }
        matched
    }

    /// Disables all active [`DoorLockState::PoweredBarrier`] gates linked to `fuse_box_id` (ASCII case-insensitive),
    /// returning how many barriers were powered down.
    pub fn disable_barrier_by_fuse_box(&mut self, fuse_box_id: &str) -> usize {
        if fuse_box_id.trim().is_empty() {
            return 0;
        }
        let mut disabled = 0usize;
        for door in &mut self.doors {
            if let DoorLockState::PoweredBarrier {
                fuse_box_id: id,
                active,
            } = &mut door.lock_state
                && *active
                && id.eq_ignore_ascii_case(fuse_box_id)
            {
                *active = false;
                disabled += 1;
            }
        }
        if disabled > 0 {
            self.refresh_aimed_prompt();
        }
        disabled
    }

    /// Remotely opens or closes all doors matching `tag` (ASCII case-insensitive) for Kismet/story scripts.
    /// Opening respects lock state (locked doors remain closed until unlocked via [`Self::unlock_by_tag`]);
    /// closing is always allowed. Returns every audio cue emitted by state transitions.
    pub fn set_open_by_tag(&mut self, tag: &str, open: bool) -> Vec<DoorAudioCue> {
        if tag.trim().is_empty() {
            return Vec::new();
        }
        let mut cues = Vec::new();
        for idx in 0..self.doors.len() {
            let is_elevator = self.policy_at(idx).class == DoorInteractivityClass::Elevator;
            let Some(door) = self.doors.get_mut(idx) else {
                continue;
            };
            if !door.story_tag.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(tag)) {
                continue;
            }
            let key = door.key;
            if open {
                if door.is_locked() {
                    continue;
                }
                if matches!(door.phase, DoorPhase::Closed | DoorPhase::Closing(_)) {
                    let safe_p = sanitize_progress(door.progress, 0.0);
                    door.progress = safe_p;
                    door.phase = DoorPhase::Opening(safe_p);
                    cues.push(DoorAudioCue::Open);
                    let edge = if is_elevator {
                        DoorEdgeAudioEvent::ElevatorStart
                    } else {
                        DoorEdgeAudioEvent::DoorOpen
                    };
                    self.push_edge_audio(key, edge);
                }
            } else if matches!(door.phase, DoorPhase::Open | DoorPhase::Opening(_)) {
                let safe_p = sanitize_progress(door.progress, 1.0);
                door.progress = safe_p;
                door.phase = DoorPhase::Closing(safe_p);
                cues.push(DoorAudioCue::Close);
                let edge = if is_elevator {
                    DoorEdgeAudioEvent::ElevatorStart
                } else {
                    DoorEdgeAudioEvent::DoorClose
                };
                self.push_edge_audio(key, edge);
            }
        }
        if !cues.is_empty() {
            self.refresh_aimed_prompt();
        }
        cues
    }

    /// Toggles every door matching `tag` (ASCII case-insensitive), ignoring locks (used by
    /// repeatable levers such as Captain Flynt's ship elevator switch; `UNVERIFIED`).
    pub fn toggle_by_tag(&mut self, tag: &str) -> Vec<DoorAudioCue> {
        let needle = tag.trim();
        if needle.is_empty() {
            return Vec::new();
        }
        let target_open = self
            .doors
            .iter()
            .find(|d| {
                d.story_tag
                    .as_deref()
                    .is_some_and(|t| t.eq_ignore_ascii_case(needle))
            })
            .is_some_and(|d| !d.phase.is_open_or_opening());
        let mut cues = Vec::new();
        for idx in 0..self.doors.len() {
            let is_elevator = self.policy_at(idx).class == DoorInteractivityClass::Elevator;
            let Some(door) = self.doors.get_mut(idx) else {
                continue;
            };
            if !door
                .story_tag
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(needle))
            {
                continue;
            }
            let key = door.key;
            if target_open {
                if matches!(door.phase, DoorPhase::Closed | DoorPhase::Closing(_)) {
                    let safe_p = sanitize_progress(door.progress, 0.0);
                    door.progress = safe_p;
                    door.phase = DoorPhase::Opening(safe_p);
                    cues.push(DoorAudioCue::Open);
                    let edge = if is_elevator {
                        DoorEdgeAudioEvent::ElevatorStart
                    } else {
                        DoorEdgeAudioEvent::DoorOpen
                    };
                    self.push_edge_audio(key, edge);
                }
            } else if matches!(door.phase, DoorPhase::Open | DoorPhase::Opening(_)) {
                let safe_p = sanitize_progress(door.progress, 1.0);
                door.progress = safe_p;
                door.phase = DoorPhase::Closing(safe_p);
                cues.push(DoorAudioCue::Close);
                let edge = if is_elevator {
                    DoorEdgeAudioEvent::ElevatorStart
                } else {
                    DoorEdgeAudioEvent::DoorClose
                };
                self.push_edge_audio(key, edge);
            }
        }
        if !cues.is_empty() {
            self.refresh_aimed_prompt();
        }
        cues
    }

    /// Binds `story_tag` and `lock_state` onto the nearest untagged discovered door whose rest
    /// bounding-box center lies within `max_radius_uu` of `anchor_uu` (**UNVERIFIED** host binding).
    ///
    /// Idempotent: if any door already has `story_tag` (ASCII case-insensitive), returns `true`
    /// without rebinding or altering existing doors (preserving explicit test/Kismet door tags).
    pub fn bind_nearest_story_door(
        &mut self,
        anchor_uu: [f32; 3],
        max_radius_uu: f32,
        story_tag: &str,
        lock_state: DoorLockState,
    ) -> bool {
        let trimmed = story_tag.trim();
        if trimmed.is_empty()
            || !anchor_uu.iter().all(|c| c.is_finite())
            || !max_radius_uu.is_finite()
            || max_radius_uu <= 0.0
        {
            return false;
        }
        if self.door_by_tag(trimmed).is_some() {
            return true;
        }
        let max_r_sq = f64::from(max_radius_uu) * f64::from(max_radius_uu);
        let require_closed = lock_state.is_blocked();
        let mut best: Option<(usize, f64)> = None;
        for (idx, door) in self.doors.iter().enumerate() {
            if door.story_tag.is_some() {
                continue;
            }
            if require_closed && door.phase.is_open_or_opening() {
                continue;
            }
            let cx = 0.5 * (f64::from(door.rest_world_min[0]) + f64::from(door.rest_world_max[0]));
            let cy = 0.5 * (f64::from(door.rest_world_min[1]) + f64::from(door.rest_world_max[1]));
            let cz = 0.5 * (f64::from(door.rest_world_min[2]) + f64::from(door.rest_world_max[2]));
            let dx = cx - f64::from(anchor_uu[0]);
            let dy = cy - f64::from(anchor_uu[1]);
            let dz = cz - f64::from(anchor_uu[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            if !d2.is_finite() || d2 > max_r_sq {
                continue;
            }
            if best.is_none_or(|(_, bd2)| d2 < bd2) {
                best = Some((idx, d2));
            }
        }
        let Some((idx, _)) = best else {
            return false;
        };
        let Some(door) = self.doors.get_mut(idx) else {
            return false;
        };
        door.story_tag = Some(trimmed.to_string());
        if !door.phase.is_open_or_opening() {
            door.lock_state = lock_state;
        }
        let is_boulder = door.display_name == "Boulder";
        if let Some(policy) = self.interactivity.get_mut(idx)
            && policy.class != DoorInteractivityClass::NonInteractive
            && !is_boulder
        {
            policy.show_locked_prompt = true;
        }
        self.refresh_aimed_prompt();
        true
    }

    fn refresh_aimed_prompt(&mut self) {
        if let Some(idx) = self.aimed {
            if self.is_door_aimable(idx)
                && let Some(door) = self.doors.get(idx)
            {
                self.active_prompt = Some(door.prompt_text());
            } else {
                self.aimed = None;
                self.active_prompt = None;
            }
        }
    }

    /// Advances all animating doors by `dt` seconds and resolves collision toggling safely against the player's
    /// location and shape (never re-enabling collision while the player overlaps the closed doorway bounds).
    pub fn step(&mut self, dt: f32, player_location: V3, player_shape: &Shape) -> Vec<DoorTransformUpdate> {
        self.step_with_rider_carry(dt, player_location, player_shape)
            .updates
    }

    /// Advances all animating doors and elevators by `dt` seconds after evaluating any supplied
    /// [`DoorPassageHoldGuard`] anti-pinch sensors against `occupants` (player & companions).
    ///
    /// Whenever an occupant holds a non-elevator, unlocked doorway open while the door is closing,
    /// the door immediately reverses to [`DoorPhase::Opening`] (emitting a single
    /// [`DoorEdgeAudioEvent::DoorOpen`] edge cue) so closing panels never trap or pinch occupants
    /// (**UNVERIFIED** host anti-pinch/clearance rule).
    pub fn step_with_passage_guards(
        &mut self,
        dt: f32,
        player_location: V3,
        player_shape: &Shape,
        occupants: &[DoorPassageOccupant],
        guards: &mut [DoorPassageHoldGuard],
    ) -> DoorStepResult {
        for guard in guards.iter_mut() {
            let decision = guard.evaluate(dt, occupants);
            if !decision.hold_open {
                continue;
            }
            let target_key = guard.door_key();
            for idx in 0..self.doors.len() {
                if self.policy_at(idx).class == DoorInteractivityClass::Elevator {
                    continue;
                }
                let Some(door) = self.doors.get_mut(idx) else {
                    continue;
                };
                if door.key != target_key || door.is_locked() {
                    continue;
                }
                if matches!(door.phase, DoorPhase::Closing(_)) {
                    let safe_p = sanitize_progress(door.progress, 0.0);
                    door.progress = safe_p;
                    door.phase = DoorPhase::Opening(safe_p);
                    self.push_edge_audio(target_key, DoorEdgeAudioEvent::DoorOpen);
                }
                break;
            }
        }
        self.step_with_rider_carry(dt, player_location, player_shape)
    }

    /// Advances all animating doors and elevators by `dt` seconds, keeping elevator platform
    /// collision permanently enabled across `0.0..=1.0` travel and computing the exact
    /// `rider_carry_delta` for a player standing atop a moving elevator deck (`UNVERIFIED`).
    pub fn step_with_rider_carry(
        &mut self,
        dt: f32,
        player_location: V3,
        player_shape: &Shape,
    ) -> DoorStepResult {
        if self.doors.is_empty()
            || !dt.is_finite()
            || dt <= 0.0
            || !player_location.iter().all(|c| c.is_finite())
        {
            return DoorStepResult {
                updates: Vec::new(),
                rider_carry_delta: [0.0, 0.0, 0.0],
                carried_door_index: None,
            };
        }
        let (player_radius, player_half_height) = match *player_shape {
            Shape::Cylinder { radius, half_height }
            | Shape::Capsule { radius, half_height } => (
                finite_f64_non_neg(radius),
                finite_f64_non_neg(half_height),
            ),
            _ => (0.0, 0.0),
        };
        let player_feet_z = player_location[2] - player_half_height;
        let mut rider_carry_delta = [0.0, 0.0, 0.0];
        let mut carried_door_index = None;
        let mut updates = Vec::new();
        for idx in 0..self.doors.len() {
            let is_elevator = self.policy_at(idx).class == DoorInteractivityClass::Elevator;
            let Some(door) = self.doors.get_mut(idx) else {
                continue;
            };
            let prev_min = door.world_min;
            let prev_max = door.world_max;
            let duration = if door.travel_seconds.is_finite() && door.travel_seconds > 1e-4 {
                door.travel_seconds
            } else {
                DEFAULT_DOOR_TRAVEL_SECONDS
            };
            // Clamp frame-stall dt only on elevators so riders are never teleported vertically;
            // non-elevator doors keep their existing single-step fast-forward contract (`step(2.0)`).
            let eff_dt = if is_elevator {
                dt.min(MAX_DOOR_STEP_DT_SEC)
            } else {
                dt
            };
            let delta = eff_dt / duration;
            let mut moved = false;

            let door_key = door.key;
            let mut arrived_elevator = false;
            match door.phase {
                DoorPhase::Opening(p) => {
                    let safe_p = if p.is_finite() { p.clamp(0.0, 1.0) } else { 0.0 };
                    let next = (safe_p + delta).min(1.0);
                    door.progress = next;
                    door.phase = if next >= 1.0 {
                        if is_elevator {
                            arrived_elevator = true;
                        }
                        DoorPhase::Open
                    } else {
                        DoorPhase::Opening(next)
                    };
                    moved = true;
                }
                DoorPhase::Closing(p) => {
                    let safe_p = if p.is_finite() { p.clamp(0.0, 1.0) } else { 1.0 };
                    let next = (safe_p - delta).max(0.0);
                    door.progress = next;
                    door.phase = if next <= 0.0 {
                        if is_elevator {
                            arrived_elevator = true;
                        }
                        DoorPhase::Closed
                    } else {
                        DoorPhase::Closing(next)
                    };
                    moved = true;
                }
                DoorPhase::Open => {
                    if !door.progress.is_finite() || (door.progress - 1.0).abs() > 1e-6 {
                        door.progress = 1.0;
                        moved = true;
                    }
                }
                DoorPhase::Closed => {
                    if !door.progress.is_finite() || door.progress.abs() > 1e-6 {
                        door.progress = 0.0;
                        moved = true;
                    }
                }
            }
            if arrived_elevator {
                Self::push_edge_audio_into(
                    &mut self.pending_edge_audio,
                    door_key,
                    DoorEdgeAudioEvent::ElevatorArrive,
                );
            }

            // Vertical/platform elevators MUST keep collision enabled throughout their entire
            // travel range (`0.0..=1.0`) so standing players never fall through the deck!
            let want_collision = if is_elevator {
                true
            } else if door.progress >= COLLISION_OPEN_THRESHOLD {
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

            let bounce_changed = if let Some(bounce) = self.locked_bounces.get_mut(idx) {
                if !door.is_locked() && bounce.is_active() {
                    *bounce = LockedBounce::default();
                    true
                } else {
                    bounce.step(dt)
                }
            } else {
                false
            };
            let bounce_factor = self
                .locked_bounces
                .get(idx)
                .map_or(0.0, LockedBounce::sample_factor);

            if moved || collision_changed || bounce_changed {
                let affine = door.affine_at_with_bounce(smoothstep(door.progress), bounce_factor);
                if affine.is_finite() {
                    if moved {
                        door.refresh_world_bounds(&affine);
                        if is_elevator
                            && carried_door_index.is_none()
                            && prev_min.iter().chain(&prev_max).all(|c| c.is_finite())
                            && door.world_min.iter().chain(&door.world_max).all(|c| c.is_finite())
                        {
                            let prev_top = f64::from(prev_max[2]);
                            let pad = player_radius + 4.0;
                            let on_deck_xy = player_location[0] >= f64::from(prev_min[0]) - pad
                                && player_location[0] <= f64::from(prev_max[0]) + pad
                                && player_location[1] >= f64::from(prev_min[1]) - pad
                                && player_location[1] <= f64::from(prev_max[1]) + pad;
                            let dz_from_top = player_feet_z - prev_top;
                            let new_top = f64::from(door.world_max[2]);
                            let step_dz = new_top - prev_top;
                            let downward_grace = step_dz.min(0.0).abs() + 24.0;
                            if on_deck_xy
                                && dz_from_top.is_finite()
                                && step_dz.is_finite()
                                && dz_from_top >= -12.0
                                && dz_from_top <= downward_grace
                            {
                                let prev_cx =
                                    0.5 * (f64::from(prev_min[0]) + f64::from(prev_max[0]));
                                let prev_cy =
                                    0.5 * (f64::from(prev_min[1]) + f64::from(prev_max[1]));
                                let new_cx = 0.5
                                    * (f64::from(door.world_min[0]) + f64::from(door.world_max[0]));
                                let new_cy = 0.5
                                    * (f64::from(door.world_min[1]) + f64::from(door.world_max[1]));
                                let cdx = new_cx - prev_cx;
                                let cdy = new_cy - prev_cy;
                                if cdx.is_finite() && cdy.is_finite() && step_dz.is_finite() {
                                    rider_carry_delta = [cdx, cdy, step_dz];
                                    carried_door_index = Some(idx);
                                }
                            }
                        }
                    }
                    updates.push(DoorTransformUpdate {
                        key: door.key,
                        world_matrix: affine.to_engine().cols,
                        collision_source: door.collision_source,
                        collision_enabled: door.collision_enabled,
                    });
                    for att in &door.attachments {
                        let att_affine = att.local_in_door.then(&affine);
                        if att_affine.is_finite() {
                            updates.push(DoorTransformUpdate {
                                key: att.key,
                                world_matrix: att_affine.to_engine().cols,
                                collision_source: att.collision_source,
                                collision_enabled: door.collision_enabled,
                            });
                        }
                    }
                }
            }
        }
        self.refresh_aimed_prompt();
        DoorStepResult {
            updates,
            rider_carry_delta,
            carried_door_index,
        }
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

/// C2-continuous smootherstep ease-in-out `t^3 * (t * (6t - 15) + 10)` clamped to `0..=1`
/// (non-finite inputs map to `0.0`; **UNVERIFIED** door animation curve helper).
pub fn smootherstep(t: f32) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    let x = t.clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

/// Heuristic check: is `placement` an interactive door `Engine.InterpActor` or
/// `WillowGame.WillowInteractiveObject` door/gate? (**UNVERIFIED** host heuristic).
pub fn is_door_candidate(placement: &Placement) -> bool {
    let is_interp_actor = placement.owner_class == "Engine.InterpActor";
    let is_interactive_obj = placement.owner_class == "WillowGame.WillowInteractiveObject"
        || placement.owner_class.ends_with(".WillowInteractiveObject");
    if (!is_interp_actor && !is_interactive_obj) || placement.is_hidden() {
        return false;
    }
    let mesh_lower = placement.mesh.to_ascii_lowercase();
    let path_lower = placement.path.to_ascii_lowercase();

    let mesh_short = mesh_lower.rsplit('.').next().unwrap_or(&mesh_lower);

    // For `WillowInteractiveObject` placements, strictly exclude loot containers, weapon lockers,
    // vending machines, buttons, switches, and piles so only true doors/gates match.
    if is_interactive_obj {
        const IO_EXCLUDE: &[&str] = &[
            "locker",
            "chest",
            "crate",
            "box",
            "safe",
            "vending",
            "button",
            "switch",
            "lever",
            "pile",
            "toilet",
            "dumpster",
            "mailbox",
            "cabinet",
            "fasttravel",
            "catcharide",
            "bank",
            "stash",
            "vendor",
        ];
        if IO_EXCLUDE
            .iter()
            .any(|kw| mesh_short.contains(kw) || path_lower.contains(kw))
        {
            return false;
        }
    }

    // Strictly exclude UI/menu backdrop meshes (e.g. `FX_Shared_Mesh.Meshes.FlashMenuBackground`)
    // from interactive door discovery regardless of actor/path naming (lane W2-AI-DOORS; UNVERIFIED).
    if mesh_lower.contains("flashmenubackground") {
        return false;
    }

    // Explicit door-specific override checked BEFORE generic "ship"/"dropship" exclusions so barge
    // front doors (`DropshipDoorFront`) remain discoverable while `DropshipDoorBottom` and frames
    // stay excluded (UNVERIFIED heuristic).
    if mesh_short.contains("dropshipdoorfront") {
        return !mesh_short.contains("frame") && !mesh_short.contains("bottom");
    }

    // Explicit elevator/lift override checked BEFORE generic "ship"/"panel" exclusions so ship/cargo
    // elevator platforms and gates (including Captain Flynt's `PanelHousePlatform` elevator on
    // `SouthernShelf_P`) remain discoverable while frames, forklifts, signs, lights, and wall
    // panels stay excluded (UNVERIFIED heuristic).
    if (mesh_short.contains("panelhouseplatform") && !mesh_short.contains("frame"))
        || ((mesh_short.contains("elevator") || mesh_short.contains("lift"))
            && !mesh_short.contains("frame")
            && !mesh_short.contains("forklift")
            && !mesh_short.contains("sign")
            && !mesh_short.contains("light")
            && !mesh_short.contains("lamp")
            && !mesh_short.contains("panel"))
    {
        return true;
    }

    // Exclusions: giant sky/ship/windmill/fan/sign/light/crane/elevator/prop/menu-backdrop movers
    // and corrugated wall panels (`CorrugatePanel_03` must not match `"gate"`).
    const EXCLUDE: &[&str] = &[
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
        "corrugatepanel",
        "panel",
        "flashmenubackground",
    ];
    if EXCLUDE
        .iter()
        .any(|kw| mesh_short.contains(kw) || path_lower.contains(kw))
    {
        return false;
    }

    const INCLUDE: &[&str] = &[
        "door",
        "gate",
        "hatch",
        "shutter",
        "vault",
        "garage",
        "rollup",
        "cellbars",
        "cell_bars",
        "slateboulder",
    ];
    INCLUDE
        .iter()
        .any(|kw| mesh_lower.contains(kw) || path_lower.contains(kw))
}

fn build_door(
    scene: &Scene,
    collision: Option<&LevelCollision>,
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
    let max_allowed_ext = if placement.mesh.to_ascii_lowercase().contains("slateboulder") {
        3_000.0
    } else {
        MAX_DOOR_WORLD_EXTENT
    };
    if !max_ext.is_finite() || !(MIN_DOOR_WORLD_EXTENT..=max_allowed_ext).contains(&max_ext) {
        return None;
    }

    let motion = infer_door_motion(&placement.mesh, local_min, local_max, &rest_affine);
    let display_name = derive_door_display_name(&placement.mesh);
    let collision_source = collision.and_then(|c| c.placement_source(&key));
    // Unconditionally exclude non-colliding `HyperionContainerDoor` cinematic debris movers so
    // flying debris is never discovered as a door (UNVERIFIED heuristic). Colliding instances
    // (`InterpActor_2`) stay discoverable for scripted control with `player_interactive = false`.
    if collision_source.is_none()
        && placement
            .mesh
            .to_ascii_lowercase()
            .contains("hyperioncontainerdoor")
    {
        return None;
    }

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
        lock_state: DoorLockState::Unlocked,
        story_tag: None,
        attachments: Vec::new(),
    })
}

/// Returns the set of placement [`ExportKey`]s attached as inset children (e.g. porthole windows/glass)
/// of discovered interactive doors in `scene`, so [`crate::draw::DrawPlan`] marks them dynamic for live
/// GPU transform updates (**UNVERIFIED** host heuristic).
pub fn door_attachment_keys(scene: &Scene) -> DetSet<ExportKey> {
    let mut doors = Vec::new();
    for (&key, placement) in scene.placements.iter() {
        if let Some(door) = build_door(scene, None, key, placement) {
            doors.push(door);
        }
    }
    if doors.is_empty() {
        return DetSet::new();
    }
    attach_door_insets(scene, None, &mut doors);
    let mut keys = DetSet::new();
    for door in &doors {
        for att in &door.attachments {
            keys.insert(att.key);
        }
    }
    keys
}

/// Row-vector inverse of a non-singular 3x4 affine transform `p' = p * M + t`.
fn invert_affine_3x4(a: &Affine) -> Option<Affine> {
    let det = a.determinant();
    if !det.is_finite() || det.abs() <= 1e-9 {
        return None;
    }
    let inv_det = 1.0 / det;
    let m = a.rows;
    let inv_rows = [
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * inv_det,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv_det,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv_det,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * inv_det,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv_det,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv_det,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * inv_det,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv_det,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv_det,
        ],
    ];
    let t = a.translation;
    let inv_translation = [
        -(t[0] * inv_rows[0][0] + t[1] * inv_rows[1][0] + t[2] * inv_rows[2][0]),
        -(t[0] * inv_rows[0][1] + t[1] * inv_rows[1][1] + t[2] * inv_rows[2][1]),
        -(t[0] * inv_rows[0][2] + t[1] * inv_rows[1][2] + t[2] * inv_rows[2][2]),
    ];
    let inv = Affine {
        rows: inv_rows,
        translation: inv_translation,
    };
    inv.is_finite().then_some(inv)
}

/// Discovers smaller non-structural placements nested inside each door's closed AABB (such as
/// Claptrap's circular porthole eye/glass in `Glacial_Dynamic`) and attaches them so they swing
/// and toggle collision with their parent door (**UNVERIFIED** host heuristic).
fn attach_door_insets(scene: &Scene, collision: Option<&LevelCollision>, doors: &mut [Door]) {
    if doors.is_empty() {
        return;
    }
    const STRUCTURAL_EXCLUDE: [&str; 29] = [
        "frame",
        "wall",
        "floor",
        "ground",
        "terrain",
        "arch",
        "pillar",
        "column",
        "pipe",
        "trim",
        "roof",
        "ceiling",
        "stair",
        "step",
        "ramp",
        "rug",
        "carpet",
        "doormat",
        "sill",
        "threshold",
        "jamb",
        "lintel",
        "casing",
        "beam",
        "girder",
        "post",
        "support",
        "railing",
        "fence",
    ];
    const MIN_ATTACHMENT_EXTENT_UU: f64 = 4.0;
    const MAX_ATTACHMENT_RATIO: f64 = 0.85;
    const CENTER_PAD_UU: f64 = 4.0;
    /// Widened center pad (uu) for nested `Engine.InterpActor` door-face insets (e.g., mounted signs
    /// offset slightly from the door leaf face; UNVERIFIED host calibration).
    const INTERP_CENTER_PAD_UU: f64 = 24.0;
    const FACE_SLACK_UU: f64 = 24.0;
    /// Face slack (uu) paired with `INTERP_CENTER_PAD_UU` so thin door-face `Engine.InterpActor` signs
    /// whose center sits within `24 uu` are not clipped by their own half-thickness (UNVERIFIED).
    const INTERP_FACE_SLACK_UU: f64 = 36.0;
    /// Maximum distance (uu) from a `DropshipDoorFront` door center to attach a hidden `CollisionCube`
    /// blocker `Engine.InterpActor` so its collision disables when the barge door opens (UNVERIFIED).
    const BARGE_BLOCKER_RADIUS_UU: f64 = 520.0;
    const STATIC_INSET_KEYWORDS: [&str; 13] = [
        "glass",
        "window",
        "porthole",
        "eye",
        "sign",
        "lock",
        "handle",
        "knob",
        "grate",
        "panel",
        "screen",
        "plate",
        "lens",
    ];

    let mut door_keys = DetSet::new();
    let mut door_meta: Vec<Option<(Affine, f64, [f64; 3], [f64; 3], [f64; 3], bool)>> =
        Vec::with_capacity(doors.len());
    for door in doors.iter() {
        door_keys.insert(door.key);
        let lo = [
            f64::from(door.rest_world_min[0].min(door.rest_world_max[0])),
            f64::from(door.rest_world_min[1].min(door.rest_world_max[1])),
            f64::from(door.rest_world_min[2].min(door.rest_world_max[2])),
        ];
        let hi = [
            f64::from(door.rest_world_min[0].max(door.rest_world_max[0])),
            f64::from(door.rest_world_min[1].max(door.rest_world_max[1])),
            f64::from(door.rest_world_min[2].max(door.rest_world_max[2])),
        ];
        let max_ext = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]);
        let center = [
            0.5 * (lo[0] + hi[0]),
            0.5 * (lo[1] + hi[1]),
            0.5 * (lo[2] + hi[2]),
        ];
        let is_dropship_door_front = door.mesh.to_ascii_lowercase().contains("dropshipdoorfront");
        door_meta.push(
            invert_affine_3x4(&door.rest_affine)
                .map(|inv| (inv, max_ext, lo, hi, center, is_dropship_door_front)),
        );
    }

    for (&key, placement) in scene.placements.iter() {
        if door_keys.contains(&key) {
            continue;
        }
        let mesh_lower = placement.mesh.to_ascii_lowercase();
        let mesh_short = mesh_lower.rsplit('.').next().unwrap_or(&mesh_lower);
        let is_interp_inset = placement.owner_class == "Engine.InterpActor";

        // Attach hidden `Common_Meshes.CollisionCube` `Engine.InterpActor` blockers (`bHidden=True`,
        // `bCollideActors=True`) near `DropshipDoorFront` doors so their collision source disables
        // automatically when the barge front door opens (UNVERIFIED host heuristic).
        if placement.is_hidden() {
            if !is_interp_inset || !mesh_lower.contains("collisioncube") {
                continue;
            }
            let col_src = collision.and_then(|c| c.placement_source(&key));
            if collision.is_some() && col_src.is_none() {
                continue;
            }
            let Some(att_affine) = world_affine(&placement.pose) else {
                continue;
            };
            let c = if let Some((lmin, lmax)) = mesh_local_bounds(scene, &placement.mesh) {
                let (wmin_f, wmax_f) = transform_aabb(lmin, lmax, &att_affine);
                [
                    0.5 * (f64::from(wmin_f[0]) + f64::from(wmax_f[0])),
                    0.5 * (f64::from(wmin_f[1]) + f64::from(wmax_f[1])),
                    0.5 * (f64::from(wmin_f[2]) + f64::from(wmax_f[2])),
                ]
            } else {
                att_affine.translation
            };
            let max_r_sq = BARGE_BLOCKER_RADIUS_UU * BARGE_BLOCKER_RADIUS_UU;
            let mut best: Option<(f64, usize, Affine)> = None;
            for (idx, meta) in door_meta.iter().enumerate() {
                let Some((rest_inv, _, _, _, dcenter, is_dropship_door_front)) = meta else {
                    continue;
                };
                if !*is_dropship_door_front {
                    continue;
                }
                let dx = c[0] - dcenter[0];
                let dy = c[1] - dcenter[1];
                let dz = c[2] - dcenter[2];
                let dist_sq = dx * dx + dy * dy + dz * dz;
                if !dist_sq.is_finite() || dist_sq > max_r_sq {
                    continue;
                }
                if best.is_none_or(|(best_d2, _, _)| dist_sq < best_d2) {
                    let local_in_door = att_affine.then(rest_inv);
                    if local_in_door.is_finite() {
                        best = Some((dist_sq, idx, local_in_door));
                    }
                }
            }
            if let Some((_, door_idx, local_in_door)) = best
                && let Some(door) = doors.get_mut(door_idx)
            {
                door.attachments.push(DoorAttachment {
                    key,
                    local_in_door,
                    collision_source: col_src,
                });
            }
            continue;
        }

        if STRUCTURAL_EXCLUDE.iter().any(|kw| mesh_short.contains(kw)) {
            continue;
        }
        // Always allow nested `Engine.InterpActor` movers (e.g. `Char_ClapTrap.Meshes.ClapTrapEye`,
        // door-mounted signs); for non-InterpActor static placements require an explicit inset
        // keyword so nearby wall props (batteries, pipes, machines) never attach accidentally.
        if !is_interp_inset && !STATIC_INSET_KEYWORDS.iter().any(|kw| mesh_short.contains(kw)) {
            continue;
        }
        let Some(att_affine) = world_affine(&placement.pose) else {
            continue;
        };
        let Some((lmin, lmax)) = mesh_local_bounds(scene, &placement.mesh) else {
            continue;
        };
        let (wmin_f, wmax_f) = transform_aabb(lmin, lmax, &att_affine);
        let wmin = [
            f64::from(wmin_f[0].min(wmax_f[0])),
            f64::from(wmin_f[1].min(wmax_f[1])),
            f64::from(wmin_f[2].min(wmax_f[2])),
        ];
        let wmax = [
            f64::from(wmin_f[0].max(wmax_f[0])),
            f64::from(wmin_f[1].max(wmax_f[1])),
            f64::from(wmin_f[2].max(wmax_f[2])),
        ];
        let att_max_ext = (wmax[0] - wmin[0])
            .max(wmax[1] - wmin[1])
            .max(wmax[2] - wmin[2]);
        if !att_max_ext.is_finite() || att_max_ext < MIN_ATTACHMENT_EXTENT_UU {
            continue;
        }
        let c = [
            0.5 * (wmin[0] + wmax[0]),
            0.5 * (wmin[1] + wmax[1]),
            0.5 * (wmin[2] + wmax[2]),
        ];
        let center_pad = if is_interp_inset {
            INTERP_CENTER_PAD_UU
        } else {
            CENTER_PAD_UU
        };
        let face_slack = if is_interp_inset {
            INTERP_FACE_SLACK_UU
        } else {
            FACE_SLACK_UU
        };

        let mut best: Option<(f64, usize, Affine)> = None;
        for (idx, meta) in door_meta.iter().enumerate() {
            let Some((rest_inv, door_max_ext, dlo, dhi, dcenter, _)) = meta else {
                continue;
            };
            if att_max_ext > door_max_ext * MAX_ATTACHMENT_RATIO {
                continue;
            }
            let center_inside = (0..3).all(|k| {
                c[k] >= dlo[k] - center_pad && c[k] <= dhi[k] + center_pad
            });
            if !center_inside {
                continue;
            }
            let faces_bounded = (0..3).all(|k| {
                wmin[k] >= dlo[k] - face_slack && wmax[k] <= dhi[k] + face_slack
            });
            if !faces_bounded {
                continue;
            }
            let dx = c[0] - dcenter[0];
            let dy = c[1] - dcenter[1];
            let dz = c[2] - dcenter[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if best.is_none_or(|(best_d2, _, _)| dist_sq < best_d2) {
                let local_in_door = att_affine.then(rest_inv);
                if local_in_door.is_finite() {
                    best = Some((dist_sq, idx, local_in_door));
                }
            }
        }

        if let Some((_, door_idx, local_in_door)) = best
            && let Some(door) = doors.get_mut(door_idx)
        {
            door.attachments.push(DoorAttachment {
                key,
                local_in_door,
                collision_source: collision.and_then(|c| c.placement_source(&key)),
            });
        }
    }
}

/// Derives a clean player-facing name from a door mesh path (e.g. `"Garage Door"`, `"Gate"`, `"Door"`).
pub fn derive_door_display_name(mesh: &str) -> String {
    let lower = mesh.to_ascii_lowercase();
    if lower.contains("slateboulder") {
        "Boulder".to_string()
    } else if lower.contains("garage") || lower.contains("rollup") {
        "Garage Door".to_string()
    } else if lower.contains("cellbars") || lower.contains("cell_bars") {
        "Cell Gate".to_string()
    } else if lower.contains("shutter") {
        "Shutter".to_string()
    } else if lower.contains("hatch") {
        "Hatch".to_string()
    } else if lower.contains("vault") {
        "Vault Door".to_string()
    } else if lower.contains("drawbridge") {
        "Drawbridge".to_string()
    } else if lower.contains("cabinet") || lower.contains("locker") {
        "Cabinet".to_string()
    } else if lower.contains("elevator")
        || lower.contains("lift")
        || lower.contains("panelhouseplatform")
    {
        "Elevator".to_string()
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

    // Downward-retracting doors & story-cleared canyon boulders (`BugBuildingsDoor`,
    // `BugBuildingsLongDoor`, and `SlateBoulder` Frostbite Crevasse blockade; UNVERIFIED calibration).
    if lower.contains("bugbuildingsdoor")
        || lower.contains("bugbuildingslongdoor")
        || lower.contains("slateboulder")
    {
        let (up_axis, sign, span) = local_up_axis(rest_affine, [dx, dy, dz]);
        let mut delta_local = [0.0f32; 3];
        let mult = if lower.contains("slateboulder") { 1.15 } else { 0.96 };
        delta_local[up_axis] = -sign * span * mult;
        return DoorMotion::Slide { delta_local };
    }

    // Vertical-slide doors: shutters, garages, rollups, hatches, blast doors, `FlyntMainGate`,
    // `HyperionContainerDoor`, and non-cellbar, non-sliding gates (UNVERIFIED calibration).
    let is_cellbars = lower.contains("cellbars") || lower.contains("cell_bars");
    let vertical_keyword = lower.contains("garage")
        || lower.contains("rollup")
        || lower.contains("shutter")
        || lower.contains("hatch")
        || lower.contains("blast")
        || lower.contains("elevator")
        || lower.contains("lift")
        || lower.contains("panelhouseplatform")
        || lower.contains("flyntmaingate")
        || lower.contains("hyperioncontainerdoor")
        || (lower.contains("gate")
            && !is_cellbars
            && !lower.contains("sliding")
            && !lower.contains("slide"));
    if vertical_keyword {
        // Slide upward along the local axis most aligned with world +Z by ~88% of its span along that axis.
        // For thin horizontal elevator platforms (`PanelHousePlatform`), enforce a floor-to-deck
        // travel distance (~384 uu) instead of only the platform's slab thickness (`UNVERIFIED`).
        let (up_axis, sign, span) = local_up_axis(rest_affine, [dx, dy, dz]);
        let travel = if lower.contains("panelhouseplatform") {
            (span * 0.88).max(384.0)
        } else if lower.contains("hyperioncontainerdoor") {
            span * 0.92
        } else {
            span * 0.88
        };
        let mut delta_local = [0.0f32; 3];
        delta_local[up_axis] = sign * travel;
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

    // Horizontal sliding doors (e.g., sliding cell bars, `NewHavenDoor`, `DropshipDoorFront`,
    // `TransitionWallBase`): slide laterally along the wider horizontal axis (UNVERIFIED calibration).
    if lower.contains("sliding")
        || lower.contains("slide")
        || lower.contains("newhavendoor")
        || lower.contains("dropshipdoorfront")
        || lower.contains("dropshipdoor")
        || lower.contains("transitionwall")
    {
        let w_min = local_min[width_axis];
        let w_max = local_max[width_axis];
        let span = (w_max - w_min).abs();
        let dir = if w_min.abs() > w_max.abs() { 1.0 } else { -1.0 };
        let factor = if lower.contains("dropshipdoor") { 0.90 } else { 0.88 };
        let mut delta_local = [0.0f32; 3];
        delta_local[width_axis] = dir * span * factor;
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
    let mut any_finite = false;
    for i in 0..8 {
        let p = [
            f64::from(if i & 1 == 0 { local_min[0] } else { local_max[0] }),
            f64::from(if i & 2 == 0 { local_min[1] } else { local_max[1] }),
            f64::from(if i & 4 == 0 { local_min[2] } else { local_max[2] }),
        ];
        if !p.iter().all(|c| c.is_finite()) {
            continue;
        }
        let wp = affine.point(p);
        if !wp.iter().all(|c| c.is_finite()) {
            continue;
        }
        any_finite = true;
        for k in 0..3 {
            wmin[k] = wmin[k].min(wp[k]);
            wmax[k] = wmax[k].max(wp[k]);
        }
    }
    if !any_finite {
        return ([0.0; 3], [0.0; 3]);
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
    let out = Affine {
        rows,
        translation: [p[0] - rp[0], p[1] - rp[1], p[2] - rp[2]],
    };
    if out.is_finite() { out } else { Affine::IDENTITY }
}

/// True when a solid wall brush (not belonging to `door` or its inset attachments) blocks the ray from `eye` to `target`.
fn is_occluded_by_wall(
    world: &CollisionWorld,
    eye: V3,
    target: V3,
    door: &Door,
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
    !door.owns_collision_source(brush.source)
}

/// Ray-vs-AABB slab intersection distance in `[0.0, max_dist]`.
fn ray_aabb_distance(origin: V3, dir: V3, lo: V3, hi: V3, max_dist: f64) -> Option<f64> {
    if !max_dist.is_finite() || max_dist.is_sign_negative()
        || !origin.iter().chain(&dir).chain(&lo).chain(&hi).all(|c| c.is_finite())
    {
        return None;
    }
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
    if !player_location.iter().chain(&ext).all(|c| c.is_finite())
        || !lo.iter().chain(&hi).all(|c| c.is_finite())
    {
        return false;
    }
    const MARGIN: f64 = 6.0;
    for k in 0..3 {
        let e = ext[k].max(0.0);
        let p_lo = player_location[k] - e - MARGIN;
        let p_hi = player_location[k] + e + MARGIN;
        let b_lo = f64::from(lo[k].min(hi[k]));
        let b_hi = f64::from(lo[k].max(hi[k]));
        if p_hi < b_lo || p_lo > b_hi {
            return false;
        }
    }
    true
}

// =============================================================================================================
// Story switches, destructible fuse boxes, quest pickups, and cannon turrets (lane STORY-B2, UNVERIFIED stand-in)
// =============================================================================================================

/// Category of an interactive early-game story prop tracked by [`StoryInteractablesState`]
/// (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoryInteractableKind {
    /// Lever, breaker, or power switch operated with `[E]` to toggle power and unlock a linked gate.
    PowerSwitch,
    /// Shootable or meleeable electrical fuse box (e.g., Liar's Berg electric barrier lock) destroyed by weapon damage.
    DestructibleFuseBox,
    /// One-shot `[E]` story quest object (e.g., Claptrap's Eye, Gun Cabinet, Power Core).
    StoryPickupObject,
    /// Interactive or hostile destructible cannon turret (e.g., Boom Bewm's Big Bertha or shipyard breach cannon).
    CannonTurret,
}

/// Lifecycle state of a [`StoryInteractable`] (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoryInteractableState {
    /// Available for `[E]` use (`PowerSwitch` unflipped or `StoryPickupObject` uncollected).
    Ready,
    /// Operated via `[E]` (`PowerSwitch` flipped on).
    Activated,
    /// Undamaged destructible (`DestructibleFuseBox` or `CannonTurret` with `health > 0`).
    Intact,
    /// One-shot story pickup already collected (idempotent: cannot be collected a second time).
    Collected,
    /// Destructible fuse box or cannon turret reduced to `0` HP.
    Destroyed,
}

/// Firing-arc and cooldown configuration for a [`StoryInteractableKind::CannonTurret`] (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurretState {
    /// Turret horizontal facing yaw in degrees (`0.0` = `+X`, `90.0` = `+Y`).
    pub facing_yaw_deg: f32,
    /// Total horizontal fire arc in degrees (clamped to `0.0..=360.0`; half-arc on each side of `facing_yaw_deg`).
    pub fire_arc_deg: f32,
    /// Maximum engagement distance in uu.
    pub fire_range_uu: f32,
    /// Minimum seconds between consecutive shots.
    pub fire_interval_s: f32,
    /// Remaining cooldown seconds before the turret can fire again.
    pub cooldown_remaining_s: f32,
    /// True when the player can operate the turret with `[E]` (e.g., shipyard cannon); false for hostile turrets.
    pub player_operable: bool,
}

impl TurretState {
    /// Creates a new turret state ready to fire (`cooldown_remaining_s == 0.0`).
    pub fn new(
        facing_yaw_deg: f32,
        fire_arc_deg: f32,
        fire_range_uu: f32,
        fire_interval_s: f32,
        player_operable: bool,
    ) -> Self {
        Self {
            facing_yaw_deg: if facing_yaw_deg.is_finite() { facing_yaw_deg } else { 0.0 },
            fire_arc_deg: if fire_arc_deg.is_finite() {
                fire_arc_deg.clamp(0.0, 360.0)
            } else {
                90.0
            },
            fire_range_uu: if fire_range_uu.is_finite() && fire_range_uu > 0.0 {
                fire_range_uu
            } else {
                1200.0
            },
            fire_interval_s: if fire_interval_s.is_finite() && fire_interval_s >= 0.0 {
                fire_interval_s
            } else {
                2.5
            },
            cooldown_remaining_s: 0.0,
            player_operable,
        }
    }
}

/// One interactive story switch, destructible fuse box, quest pickup, or cannon turret (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StoryInteractable {
    pub id: String,
    pub display_name: String,
    pub prompt_override: Option<String>,
    pub kind: StoryInteractableKind,
    pub state: StoryInteractableState,
    pub position_uu: [f32; 3],
    pub hit_radius_uu: f32,
    pub health: f32,
    pub max_health: f32,
    pub target_door_tag: Option<String>,
    pub auto_open_door: bool,
    pub item_tag: Option<String>,
    pub repeatable: bool,
    pub turret: Option<TurretState>,
}

impl StoryInteractable {
    /// Creates a `[E]`-operable [`StoryInteractableKind::PowerSwitch`] starting in [`StoryInteractableState::Ready`].
    pub fn power_switch(
        id: impl Into<String>,
        display_name: impl Into<String>,
        position_uu: [f32; 3],
        target_door_tag: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            display_name: display_name.into(),
            prompt_override: None,
            kind: StoryInteractableKind::PowerSwitch,
            state: StoryInteractableState::Ready,
            position_uu,
            hit_radius_uu: DEFAULT_STORY_HIT_RADIUS_UU,
            health: 0.0,
            max_health: 0.0,
            target_door_tag,
            auto_open_door: false,
            item_tag: None,
            repeatable: false,
            turret: None,
        }
    }

    /// Creates a weapon-damageable [`StoryInteractableKind::DestructibleFuseBox`] starting in
    /// [`StoryInteractableState::Intact`].
    pub fn destructible_fuse_box(
        id: impl Into<String>,
        display_name: impl Into<String>,
        position_uu: [f32; 3],
        max_health: f32,
        target_door_tag: Option<String>,
    ) -> Self {
        let hp = if max_health.is_finite() && max_health > 0.0 {
            max_health
        } else {
            100.0
        };
        let auto_open_door = target_door_tag.is_some();
        Self {
            id: id.into(),
            display_name: display_name.into(),
            prompt_override: None,
            kind: StoryInteractableKind::DestructibleFuseBox,
            state: StoryInteractableState::Intact,
            position_uu,
            hit_radius_uu: DEFAULT_STORY_HIT_RADIUS_UU,
            health: hp,
            max_health: hp,
            target_door_tag,
            auto_open_door,
            item_tag: None,
            repeatable: false,
            turret: None,
        }
    }

    /// Creates a one-shot `[E]` [`StoryInteractableKind::StoryPickupObject`] starting in
    /// [`StoryInteractableState::Ready`].
    pub fn story_pickup(
        id: impl Into<String>,
        display_name: impl Into<String>,
        position_uu: [f32; 3],
        item_tag: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            display_name: display_name.into(),
            prompt_override: None,
            kind: StoryInteractableKind::StoryPickupObject,
            state: StoryInteractableState::Ready,
            position_uu,
            hit_radius_uu: DEFAULT_STORY_HIT_RADIUS_UU,
            health: 0.0,
            max_health: 0.0,
            target_door_tag: None,
            auto_open_door: false,
            item_tag,
            repeatable: false,
            turret: None,
        }
    }

    /// Creates a destructible (and optionally player-operable) [`StoryInteractableKind::CannonTurret`]
    /// starting in [`StoryInteractableState::Intact`].
    pub fn cannon_turret(
        id: impl Into<String>,
        display_name: impl Into<String>,
        position_uu: [f32; 3],
        max_health: f32,
        turret: TurretState,
    ) -> Self {
        let hp = if max_health.is_finite() && max_health > 0.0 {
            max_health
        } else {
            400.0
        };
        Self {
            id: id.into(),
            display_name: display_name.into(),
            prompt_override: None,
            kind: StoryInteractableKind::CannonTurret,
            state: StoryInteractableState::Intact,
            position_uu,
            hit_radius_uu: 64.0,
            health: hp,
            max_health: hp,
            target_door_tag: None,
            auto_open_door: false,
            item_tag: None,
            repeatable: false,
            turret: Some(turret),
        }
    }

    pub fn with_prompt(mut self, prompt: impl Into<String>) -> Self {
        let prompt = prompt.into();
        self.prompt_override = if prompt.trim().is_empty() { None } else { Some(prompt) };
        self
    }

    /// Returns the bloom-ready HDR emissive RGB tint for a [`StoryInteractableKind::PowerSwitch`]
    /// breaker dome (`Some([0.18, 2.2, 0.35])` emerald green when ready/unflipped vs
    /// `Some([2.0, 0.14, 0.10])` crimson red when flipped/activated), or `None` for other kinds
    /// (**UNVERIFIED** host stand-in).
    pub const fn power_switch_emissive_rgb(&self) -> Option<[f32; 3]> {
        if !matches!(self.kind, StoryInteractableKind::PowerSwitch) {
            return None;
        }
        let activated = matches!(self.state, StoryInteractableState::Activated);
        Some(button_emissive_rgb(activated))
    }

    pub fn with_target_door_tag(mut self, tag: impl Into<String>) -> Self {
        let tag = tag.into();
        self.target_door_tag = if tag.trim().is_empty() { None } else { Some(tag) };
        self
    }

    pub fn with_auto_open_door(mut self, auto_open: bool) -> Self {
        self.auto_open_door = auto_open;
        self
    }

    pub fn with_hit_radius(mut self, radius_uu: f32) -> Self {
        if radius_uu.is_finite() && radius_uu > 0.0 {
            self.hit_radius_uu = radius_uu;
        }
        self
    }

    pub fn with_repeatable(mut self, repeatable: bool) -> Self {
        self.repeatable = repeatable;
        self
    }

    /// True when the player can currently press `[E]` on this object.
    pub fn is_use_interactable(&self) -> bool {
        match self.kind {
            StoryInteractableKind::PowerSwitch => {
                self.state == StoryInteractableState::Ready
                    || (self.repeatable && self.state == StoryInteractableState::Activated)
            }
            StoryInteractableKind::StoryPickupObject => self.state == StoryInteractableState::Ready,
            StoryInteractableKind::CannonTurret => {
                self.state == StoryInteractableState::Intact
                    && self.turret.is_some_and(|t| {
                        t.player_operable
                            && t.cooldown_remaining_s.is_finite()
                            && t.cooldown_remaining_s <= 0.0
                    })
            }
            StoryInteractableKind::DestructibleFuseBox => false,
        }
    }

    /// True when this object can currently take weapon or melee damage.
    pub fn is_destructible_intact(&self) -> bool {
        matches!(
            self.kind,
            StoryInteractableKind::DestructibleFuseBox | StoryInteractableKind::CannonTurret
        ) && self.state == StoryInteractableState::Intact
            && self.health.is_finite()
            && self.health > 0.0
    }

    /// Authentic `[E]` interaction prompt shown when aimed, or `None` when not currently usable.
    pub fn prompt_text(&self) -> Option<String> {
        if !self.is_use_interactable() {
            return None;
        }
        if let Some(custom) = &self.prompt_override {
            return Some(custom.clone());
        }
        match self.kind {
            StoryInteractableKind::PowerSwitch => {
                let id_low = self.id.to_ascii_lowercase();
                let name_low = self.display_name.to_ascii_lowercase();
                if id_low.contains("power_core")
                    || id_low.contains("powercore")
                    || id_low.contains("core_socket")
                    || name_low.contains("power core")
                    || name_low.contains("conduit")
                {
                    Some("[E] Insert Power Core".to_string())
                } else if name_low.contains("lever") || id_low.contains("lever") || id_low.contains("hoist") {
                    if name_low.contains("lever") {
                        Some(format!("[E] Pull {}", self.display_name))
                    } else {
                        Some("[E] Pull Lever".to_string())
                    }
                } else if name_low.contains("button") || id_low.contains("button") {
                    if name_low.contains("button") {
                        Some(format!("[E] Press {}", self.display_name))
                    } else {
                        Some("[E] Press Button".to_string())
                    }
                } else if name_low.contains("switch") || name_low.contains("breaker") {
                    Some(format!("[E] Flip {}", self.display_name))
                } else {
                    Some("[E] Flip Switch".to_string())
                }
            }
            StoryInteractableKind::StoryPickupObject => {
                let id_low = self.id.to_ascii_lowercase();
                let name_low = self.display_name.to_ascii_lowercase();
                if (id_low.contains("socket")
                    || id_low.contains("conduit")
                    || id_low.contains("receptacle")
                    || name_low.contains("socket")
                    || name_low.contains("conduit"))
                    && (id_low.contains("core") || name_low.contains("core"))
                {
                    Some("[E] Insert Power Core".to_string())
                } else {
                    Some(format!("[E] Pick Up {}", self.display_name))
                }
            }
            StoryInteractableKind::CannonTurret => Some(format!("[E] Fire {}", self.display_name)),
            StoryInteractableKind::DestructibleFuseBox => None,
        }
    }

    /// True when this intact turret is off cooldown and `target_pos` lies within its range and horizontal fire arc.
    pub fn turret_can_fire_at(&self, target_pos: [f32; 3]) -> bool {
        if self.kind != StoryInteractableKind::CannonTurret
            || self.state != StoryInteractableState::Intact
        {
            return false;
        }
        let Some(turret) = self.turret else {
            return false;
        };
        if !turret.cooldown_remaining_s.is_finite()
            || turret.cooldown_remaining_s > 0.0
            || !turret.fire_range_uu.is_finite()
            || turret.fire_range_uu <= 0.0
            || !turret.fire_arc_deg.is_finite()
            || turret.fire_arc_deg <= 0.0
            || !turret.facing_yaw_deg.is_finite()
            || !self.position_uu.iter().all(|c| c.is_finite())
            || !target_pos.iter().all(|c| c.is_finite())
        {
            return false;
        }
        let dx = f64::from(target_pos[0]) - f64::from(self.position_uu[0]);
        let dy = f64::from(target_pos[1]) - f64::from(self.position_uu[1]);
        let dz = f64::from(target_pos[2]) - f64::from(self.position_uu[2]);
        let dist_sq = dx * dx + dy * dy + dz * dz;
        let max_range = f64::from(turret.fire_range_uu);
        if !dist_sq.is_finite() || dist_sq <= 1e-6 || dist_sq > max_range * max_range {
            return false;
        }
        let arc = f64::from(turret.fire_arc_deg.clamp(0.0, 360.0));
        if arc >= 360.0 {
            return true;
        }
        let horiz_sq = dx * dx + dy * dy;
        if horiz_sq <= 1e-9 {
            return true;
        }
        let horiz_len = sqrt_f64(horiz_sq);
        let yaw_rad = f64::from(turret.facing_yaw_deg) * (std::f64::consts::PI / 180.0);
        let fwd_x = cos_f64(yaw_rad);
        let fwd_y = sin_f64(yaw_rad);
        let cos_angle = (dx * fwd_x + dy * fwd_y) / horiz_len;
        let min_cos = cos_f64((arc * 0.5) * (std::f64::consts::PI / 180.0));
        cos_angle.is_finite() && cos_angle >= min_cos
    }
}

/// Typed event emitted when a [`StoryInteractable`] is activated, destroyed, collected, or fired.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum StoryInteractEvent {
    /// A `PowerSwitch` was flipped via `[E]`.
    Activated {
        id: String,
        kind: StoryInteractableKind,
        target_door_tag: Option<String>,
        auto_open_door: bool,
    },
    /// A `DestructibleFuseBox` or `CannonTurret` reached `0` HP.
    Destroyed {
        id: String,
        kind: StoryInteractableKind,
        target_door_tag: Option<String>,
        auto_open_door: bool,
    },
    /// A `StoryPickupObject` was collected via `[E]`.
    Collected {
        id: String,
        item_tag: Option<String>,
        target_door_tag: Option<String>,
    },
    /// A `CannonTurret` fired a shot (via `[E]` operation or hostile fire-arc step).
    TurretFired {
        id: String,
        origin: [f32; 3],
        target_door_tag: Option<String>,
    },
}

/// Controller for interactive early-game story switches, fuse boxes, quest pickups, and cannon turrets
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Default)]
pub struct StoryInteractablesState {
    items: Vec<StoryInteractable>,
    aimed: Option<usize>,
    active_prompt: Option<String>,
}

impl StoryInteractablesState {
    /// Empty controller (zero story interactables).
    pub fn empty() -> Self {
        Self::default()
    }

    /// Constructs a controller from caller-provided story interactables.
    pub fn from_items(items: Vec<StoryInteractable>) -> Self {
        Self {
            items,
            aimed: None,
            active_prompt: None,
        }
    }

    pub fn push(&mut self, item: StoryInteractable) {
        self.items.push(item);
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items(&self) -> &[StoryInteractable] {
        &self.items
    }

    pub fn items_mut(&mut self) -> &mut [StoryInteractable] {
        &mut self.items
    }

    /// Looks up an interactable by `id` (ASCII case-insensitive).
    pub fn get_by_id(&self, id: &str) -> Option<&StoryInteractable> {
        if id.trim().is_empty() {
            return None;
        }
        self.items.iter().find(|it| it.id.eq_ignore_ascii_case(id))
    }

    pub fn aimed_index(&self) -> Option<usize> {
        self.aimed
    }

    pub fn aimed_item(&self) -> Option<&StoryInteractable> {
        self.aimed.and_then(|idx| self.items.get(idx))
    }

    pub fn active_prompt(&self) -> Option<&str> {
        self.active_prompt.as_deref()
    }

    /// Finds the closest aimed `[E]`-usable story switch, pickup, or player-operable turret within `max_dist_uu`
    /// using ray-sphere hit preference plus a forward view-cone fallback, and returns its prompt string.
    pub fn update_aim(&mut self, eye: V3, rotation: Rotator, max_dist_uu: f64) -> Option<String> {
        if self.items.is_empty()
            || !eye.iter().all(|c| c.is_finite())
            || !max_dist_uu.is_finite()
            || max_dist_uu <= 0.0
        {
            self.aimed = None;
            self.active_prompt = None;
            return None;
        }

        let [fwd, _, _] = rotator_axes(rotation);
        if !fwd.iter().all(|c| c.is_finite()) {
            self.aimed = None;
            self.active_prompt = None;
            return None;
        }
        let mut best_ray: Option<(f64, usize)> = None;
        let mut best_cone: Option<(f64, usize)> = None;

        for (idx, item) in self.items.iter().enumerate() {
            if !item.is_use_interactable() || !item.position_uu.iter().all(|c| c.is_finite()) {
                continue;
            }
            let center = [
                f64::from(item.position_uu[0]),
                f64::from(item.position_uu[1]),
                f64::from(item.position_uu[2]),
            ];
            let radius = if item.hit_radius_uu.is_finite() && item.hit_radius_uu > 0.0 {
                f64::from(item.hit_radius_uu).max(12.0)
            } else {
                f64::from(DEFAULT_STORY_HIT_RADIUS_UU)
            };

            if let Some(dist) = ray_sphere_distance(eye, fwd, center, radius, max_dist_uu) {
                let inside_ok = if dist <= 1e-4 {
                    let dx = center[0] - eye[0];
                    let dy = center[1] - eye[1];
                    let dz = center[2] - eye[2];
                    let len_sq = dx * dx + dy * dy + dz * dz;
                    let len = if len_sq.is_finite() { sqrt_f64(len_sq) } else { 0.0 };
                    !len.is_finite()
                        || len <= 1e-3
                        || (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / len > 0.25
                } else {
                    true
                };
                if inside_ok && best_ray.is_none_or(|(best_d, _)| dist < best_d) {
                    best_ray = Some((dist, idx));
                    continue;
                }
            }

            let dx = center[0] - eye[0];
            let dy = center[1] - eye[1];
            let dz = center[2] - eye[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq <= max_dist_uu * max_dist_uu && dist_sq > 1e-6 {
                let dist = sqrt_f64(dist_sq);
                let cos_angle = (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist;
                if cos_angle >= STORY_INTERACT_AIM_CONE_COS_MIN
                    && best_cone.is_none_or(|(best_d, _)| dist < best_d)
                {
                    best_cone = Some((dist, idx));
                }
            }
        }

        let winner = best_ray.or(best_cone).map(|(_, idx)| idx);
        self.aimed = winner;
        self.active_prompt = winner.and_then(|idx| self.items.get(idx).and_then(StoryInteractable::prompt_text));
        self.active_prompt.clone()
    }

    /// Consumes a `[E]` interaction on the currently aimed story interactable, returning its emitted event.
    pub fn interact_aimed(&mut self) -> Option<StoryInteractEvent> {
        let idx = self.aimed?;
        self.interact_index(idx)
    }

    /// Consumes a `[E]` interaction on the interactable matching `id` (ASCII case-insensitive).
    pub fn interact_by_id(&mut self, id: &str) -> Option<StoryInteractEvent> {
        if id.trim().is_empty() {
            return None;
        }
        let idx = self.items.iter().position(|it| it.id.eq_ignore_ascii_case(id))?;
        self.interact_index(idx)
    }

    /// Convenience helper: consumes `[E]` on the currently aimed interactable and immediately applies any
    /// resulting unlock/open transitions to `doors`.
    pub fn interact_aimed_with_doors(
        &mut self,
        doors: &mut DoorsState,
    ) -> Option<(StoryInteractEvent, Vec<DoorAudioCue>)> {
        let event = self.interact_aimed()?;
        let cues = apply_events_to_doors(std::slice::from_ref(&event), doors);
        Some((event, cues))
    }

    fn interact_index(&mut self, idx: usize) -> Option<StoryInteractEvent> {
        let item = self.items.get_mut(idx)?;
        if !item.is_use_interactable() {
            if self.aimed == Some(idx) {
                self.aimed = None;
                self.active_prompt = None;
            }
            return None;
        }

        let event = match item.kind {
            StoryInteractableKind::PowerSwitch => {
                if item.state == StoryInteractableState::Ready {
                    item.state = StoryInteractableState::Activated;
                } else if item.repeatable {
                    item.state = StoryInteractableState::Ready;
                }
                StoryInteractEvent::Activated {
                    id: item.id.clone(),
                    kind: item.kind,
                    target_door_tag: item.target_door_tag.clone(),
                    auto_open_door: item.auto_open_door,
                }
            }
            StoryInteractableKind::StoryPickupObject => {
                item.state = StoryInteractableState::Collected;
                StoryInteractEvent::Collected {
                    id: item.id.clone(),
                    item_tag: item.item_tag.clone(),
                    target_door_tag: item.target_door_tag.clone(),
                }
            }
            StoryInteractableKind::CannonTurret => {
                if let Some(turret) = &mut item.turret {
                    turret.cooldown_remaining_s = turret.fire_interval_s.max(0.0);
                }
                StoryInteractEvent::TurretFired {
                    id: item.id.clone(),
                    origin: item.position_uu,
                    target_door_tag: item.target_door_tag.clone(),
                }
            }
            StoryInteractableKind::DestructibleFuseBox => return None,
        };

        if self.aimed == Some(idx) {
            if let Some(prompt) = item.prompt_text() {
                self.active_prompt = Some(prompt);
            } else {
                self.aimed = None;
                self.active_prompt = None;
            }
        }
        Some(event)
    }

    /// Applies direct weapon or melee damage to the destructible interactable matching `id` (ASCII case-insensitive).
    /// Rejects non-finite, zero, or negative `damage`. Emits [`StoryInteractEvent::Destroyed`] when health reaches `0`.
    pub fn apply_damage(&mut self, id: &str, damage: f32) -> Option<StoryInteractEvent> {
        if id.trim().is_empty() || !damage.is_finite() || damage <= 0.0 {
            return None;
        }
        let idx = self.items.iter().position(|it| it.id.eq_ignore_ascii_case(id))?;
        let item = self.items.get_mut(idx)?;
        let event = Self::damage_item(item, damage);
        if event.is_some() && self.aimed == Some(idx) {
            self.aimed = None;
            self.active_prompt = None;
        }
        event
    }

    /// Applies projectile or splash hit damage at `hit_pos` within `radius_uu` (plus each target's `hit_radius_uu`)
    /// to intact [`StoryInteractableKind::DestructibleFuseBox`] and [`StoryInteractableKind::CannonTurret`] props.
    /// Rejects non-finite coordinates, negative radii, and non-finite or non-positive damage.
    pub fn apply_projectile_hit(
        &mut self,
        hit_pos: [f32; 3],
        radius_uu: f32,
        damage: f32,
    ) -> Vec<StoryInteractEvent> {
        if !hit_pos.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu < 0.0
            || !damage.is_finite()
            || damage <= 0.0
        {
            return Vec::new();
        }
        let mut events = Vec::new();
        let mut clear_aim = false;
        for (idx, item) in self.items.iter_mut().enumerate() {
            if !item.is_destructible_intact() || !item.position_uu.iter().all(|c| c.is_finite()) {
                continue;
            }
            let item_r = if item.hit_radius_uu.is_finite() && item.hit_radius_uu > 0.0 {
                f64::from(item.hit_radius_uu)
            } else {
                0.0
            };
            let eff_r = f64::from(radius_uu) + item_r;
            let dx = f64::from(hit_pos[0]) - f64::from(item.position_uu[0]);
            let dy = f64::from(hit_pos[1]) - f64::from(item.position_uu[1]);
            let dz = f64::from(hit_pos[2]) - f64::from(item.position_uu[2]);
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq.is_finite()
                && dist_sq <= eff_r * eff_r
                && let Some(ev) = Self::damage_item(item, damage)
            {
                if self.aimed == Some(idx) {
                    clear_aim = true;
                }
                events.push(ev);
            }
        }
        if clear_aim {
            self.aimed = None;
            self.active_prompt = None;
        }
        events
    }

    fn damage_item(item: &mut StoryInteractable, damage: f32) -> Option<StoryInteractEvent> {
        if !item.is_destructible_intact() || !damage.is_finite() || damage <= 0.0 {
            return None;
        }
        item.health = (item.health - damage).max(0.0);
        if item.health <= 0.0 {
            item.state = StoryInteractableState::Destroyed;
            Some(StoryInteractEvent::Destroyed {
                id: item.id.clone(),
                kind: item.kind,
                target_door_tag: item.target_door_tag.clone(),
                auto_open_door: item.auto_open_door,
            })
        } else {
            None
        }
    }

    /// Advances all intact [`StoryInteractableKind::CannonTurret`] cooldowns by `dt` seconds and fires hostile
    /// turrets whose arc and range cover `hostile_target`.
    pub fn step_turrets(
        &mut self,
        dt: f32,
        hostile_target: Option<[f32; 3]>,
    ) -> Vec<StoryInteractEvent> {
        if self.items.is_empty() || !dt.is_finite() || dt <= 0.0 {
            return Vec::new();
        }
        let mut events = Vec::new();
        for item in &mut self.items {
            if item.kind != StoryInteractableKind::CannonTurret
                || item.state != StoryInteractableState::Intact
            {
                continue;
            }
            if let Some(turret) = &mut item.turret {
                if turret.cooldown_remaining_s.is_finite() {
                    turret.cooldown_remaining_s = (turret.cooldown_remaining_s - dt).max(0.0);
                } else {
                    turret.cooldown_remaining_s = 0.0;
                }
            }
            if let Some(target) = hostile_target
                && item.turret.is_some_and(|t| !t.player_operable)
                && item.turret_can_fire_at(target)
            {
                if let Some(turret) = &mut item.turret {
                    turret.cooldown_remaining_s = turret.fire_interval_s.max(0.0);
                }
                events.push(StoryInteractEvent::TurretFired {
                    id: item.id.clone(),
                    origin: item.position_uu,
                    // Hostile turret shots must never unlock/open their own boss gate; only
                    // player-operated breach shots or turret destruction unlock linked gates.
                    target_door_tag: None,
                });
            }
        }
        events
    }

    /// Applies story interactable events to `doors`, automatically disabling powered barriers when fuse boxes are
    /// destroyed and unlocking/opening linked gates when switches are flipped or cannons breach a barrier.
    pub fn apply_events_to_doors(
        events: &[StoryInteractEvent],
        doors: &mut DoorsState,
    ) -> Vec<DoorAudioCue> {
        apply_events_to_doors(events, doors)
    }
}

/// Applies [`StoryInteractEvent`] records to `doors`, unlocking story gates, disabling fuse-box powered barriers,
/// and triggering smooth open transitions for auto-opening or cannon-breached gates.
pub fn apply_events_to_doors(
    events: &[StoryInteractEvent],
    doors: &mut DoorsState,
) -> Vec<DoorAudioCue> {
    let mut cues = Vec::new();
    for event in events {
        match event {
            StoryInteractEvent::Activated {
                target_door_tag,
                auto_open_door,
                ..
            } => {
                if let Some(tag) = target_door_tag {
                    doors.unlock_by_tag(tag);
                    if *auto_open_door {
                        cues.extend(doors.set_open_by_tag(tag, true));
                    }
                }
            }
            StoryInteractEvent::Destroyed {
                id,
                kind,
                target_door_tag,
                auto_open_door,
            } => {
                if *kind == StoryInteractableKind::DestructibleFuseBox {
                    doors.disable_barrier_by_fuse_box(id);
                }
                if let Some(tag) = target_door_tag {
                    doors.unlock_by_tag(tag);
                    if *auto_open_door {
                        cues.extend(doors.set_open_by_tag(tag, true));
                    }
                }
            }
            StoryInteractEvent::Collected {
                target_door_tag, ..
            } => {
                if let Some(tag) = target_door_tag {
                    doors.unlock_by_tag(tag);
                }
            }
            StoryInteractEvent::TurretFired {
                target_door_tag, ..
            } => {
                if let Some(tag) = target_door_tag {
                    doors.unlock_by_tag(tag);
                    cues.extend(doors.set_open_by_tag(tag, true));
                }
            }
        }
    }
    cues
}

/// Seeds fallback early-game interactive story props for a map stem when Kismet bindings are not yet wired
/// (**UNVERIFIED** host stand-in positions and stats; keyed by `GlacialIntro_P`, `Glacial_P`,
/// `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P`).
pub fn seed_early_game_story_interactables(map_stem: &str) -> StoryInteractablesState {
    let lower = map_stem.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".upk").unwrap_or(&lower);
    let canonical = match stem {
        "glacialintro_p" | "glacialintro" | "glacial_p" | "glacial" | "windshearwaste" => {
            "glacial_p"
        }
        "southernshelf_p" | "southernshelf" => "southernshelf_p",
        "ice_p" | "ice" | "threehornsdivide_p" | "threehornsdivide" => "ice_p",
        "sanctuary_p" | "sanctuary" => "sanctuary_p",
        _ => return StoryInteractablesState::empty(),
    };

    let items = match canonical {
        "glacial_p" => vec![
            // UNVERIFIED host stand-in positions aligned with early-game campaign waypoints.
            StoryInteractable::power_switch(
                "claptrap_place_switch",
                "Breaker",
                [180.0, 40.0, 120.0],
                Some("claptrap_place_gate".to_string()),
            )
            .with_prompt("[E] Flip Breaker")
            .with_auto_open_door(true),
            StoryInteractable::story_pickup(
                "pistol_cabinet",
                "Gun Cabinet",
                [360.0, 120.0, 120.0],
                Some("starter_pistol".to_string()),
            )
            .with_prompt("[E] Open Gun Cabinet"),
            StoryInteractable::story_pickup(
                "claptrap_eye",
                "Claptrap's Eye",
                [1450.0, -240.0, 140.0],
                Some("claptrap_eye".to_string()),
            )
            .with_prompt("[E] Pick Up Claptrap's Eye"),
        ],
        "southernshelf_p" => vec![
            // UNVERIFIED host stand-in positions for Liar's Berg, Boom Bewm, and Flynt's ship.
            StoryInteractable::destructible_fuse_box(
                "liars_berg_fuse_box",
                "Electric Fence Fuse Box",
                [1350.0, 320.0, 190.0],
                100.0,
                Some("liars_berg_barrier".to_string()),
            )
            .with_auto_open_door(true),
            StoryInteractable::power_switch(
                "town_power_switch",
                "Breaker",
                [1920.0, 510.0, 180.0],
                Some("liars_berg_gate".to_string()),
            )
            .with_prompt("[E] Flip Breaker")
            .with_auto_open_door(true),
            StoryInteractable::cannon_turret(
                "big_bertha_turret",
                "Big Bertha",
                [2850.0, 740.0, 220.0],
                450.0,
                TurretState::new(180.0, 120.0, 1800.0, 2.5, false),
            )
            .with_target_door_tag("boom_bewm_gate")
            .with_auto_open_door(true),
            StoryInteractable::cannon_turret(
                "shipyard_cannon",
                "Shipyard Cannon",
                [3100.0, 820.0, 220.0],
                500.0,
                TurretState::new(0.0, 90.0, 1600.0, 3.0, true),
            )
            .with_prompt("[E] Fire Cannon")
            .with_target_door_tag("flynt_ship_gate")
            .with_auto_open_door(true),
            StoryInteractable::power_switch(
                "flynt_ship_lift_switch",
                "Ship Lift",
                [4100.0, 1020.0, 260.0],
                Some("flynt_ship_lift".to_string()),
            )
            .with_prompt("[E] Activate Ship Lift")
            .with_auto_open_door(true)
            .with_repeatable(true),
            StoryInteractable::power_switch(
                "claptrap_barge_travel",
                "Claptrap's Barge",
                [4650.0, 1180.0, 280.0],
                None,
            )
            .with_prompt("[E] Travel to Three Horns - Divide"),
        ],
        "ice_p" => vec![
            // UNVERIFIED host stand-in positions for Three Horns Divide power core & barrier.
            StoryInteractable::story_pickup(
                "three_horns_power_core",
                "Power Core",
                [1200.0, -450.0, 160.0],
                Some("power_core".to_string()),
            )
            .with_prompt("[E] Pick Up Power Core")
            .with_target_door_tag("three_horns_gate"),
            StoryInteractable::power_switch(
                "three_horns_power_core_socket",
                "Power Core Socket",
                [980.0, -180.0, 150.0],
                Some("catch_a_ride_unlock".to_string()),
            )
            .with_prompt("[E] Insert Power Core")
            .with_auto_open_door(true),
            StoryInteractable::destructible_fuse_box(
                "three_horns_fuse_box",
                "Barrier Fuse Box",
                [1680.0, -220.0, 170.0],
                120.0,
                Some("three_horns_barrier".to_string()),
            ),
            StoryInteractable::power_switch(
                "sanctuary_main_gate_buzzer",
                "Sanctuary Gate Buzzer",
                [2450.0, 420.0, 165.0],
                Some("sanctuary_main_gate".to_string()),
            )
            .with_prompt("[E] Open Sanctuary Gate")
            .with_auto_open_door(true),
        ],
        "sanctuary_p" => vec![
            // UNVERIFIED host stand-in positions for Sanctuary main gate controls.
            StoryInteractable::story_pickup(
                "sanctuary_power_core_socket",
                "Power Core",
                [-2950.0, 180.0, 140.0],
                Some("sanctuary_power_core".to_string()),
            )
            .with_prompt("[E] Insert Power Core")
            .with_target_door_tag("sanctuary_main_gate"),
            StoryInteractable::power_switch(
                "sanctuary_gate_switch",
                "Main Gate Switch",
                [-3200.0, 120.0, 140.0],
                Some("sanctuary_main_gate".to_string()),
            )
            .with_prompt("[E] Open Main Gate")
            .with_auto_open_door(true),
        ],
        _ => Vec::new(),
    };

    StoryInteractablesState::from_items(items)
}

/// Ray-vs-sphere nearest intersection distance in `[0.0, max_dist]`.
fn ray_sphere_distance(
    origin: V3,
    dir: V3,
    center: V3,
    radius: f64,
    max_dist: f64,
) -> Option<f64> {
    if !radius.is_finite() || radius.is_sign_negative()
        || !max_dist.is_finite() || max_dist.is_sign_negative()
        || !origin.iter().chain(&dir).chain(&center).all(|c| c.is_finite())
    {
        return None;
    }
    let oc = [
        origin[0] - center[0],
        origin[1] - center[1],
        origin[2] - center[2],
    ];
    let b = oc[0] * dir[0] + oc[1] * dir[1] + oc[2] * dir[2];
    let c = oc[0] * oc[0] + oc[1] * oc[1] + oc[2] * oc[2] - radius * radius;
    if c <= 0.0 {
        return Some(0.0);
    }
    if b > 0.0 {
        return None;
    }
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let t = -b - sqrt_f64(disc);
    (t >= 0.0 && t <= max_dist).then_some(t)
}

/// Bloom-ready HDR linear emissive RGB tint for a ready/unflipped power breaker button dome
/// (emerald green; **UNVERIFIED** host stand-in).
pub const GENERIC_BUTTON_READY_EMISSIVE_RGB: [f32; 3] = [0.18, 2.2, 0.35];

/// Bloom-ready HDR linear emissive RGB tint for a flipped/locked power breaker button dome
/// (crimson red; **UNVERIFIED** host stand-in).
pub const GENERIC_BUTTON_FLIPPED_EMISSIVE_RGB: [f32; 3] = [2.0, 0.14, 0.10];

/// Returns the bloom-ready HDR linear emissive RGB tint for a power breaker / `GenericButton` dome:
/// emerald green (`[0.18, 2.2, 0.35]`) when ready/unflipped (`activated == false`) vs crimson red
/// (`[2.0, 0.14, 0.10]`) when flipped/locked (`activated == true`; **UNVERIFIED** host stand-in).
pub const fn button_emissive_rgb(activated: bool) -> [f32; 3] {
    if activated {
        GENERIC_BUTTON_FLIPPED_EMISSIVE_RGB
    } else {
        GENERIC_BUTTON_READY_EMISSIVE_RGB
    }
}

/// Live ready/flipped visual state for a [`GenericButtonSlot`] power breaker switch, identifying
/// which dome bulb (`ButtonGreen` vs `ButtonRed`) is active/hidden along with its bloom-ready HDR
/// linear emissive RGB tint (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GenericButtonVisualState {
    /// Bulb placement key currently visible (`green_key` when ready, `red_key` when flipped).
    pub active_key: ExportKey,
    /// Opposite bulb placement key currently hidden (`red_key` when ready, `green_key` when flipped).
    pub hidden_key: ExportKey,
    /// `false` when ready/unflipped (emerald green), `true` when flipped/locked (crimson red).
    pub activated: bool,
    /// Bloom-ready HDR linear emissive RGB tint (`button_emissive_rgb(activated)`).
    pub emissive_rgb: [f32; 3],
}

impl GenericButtonVisualState {
    /// True when the breaker button is ready/unflipped (emerald green).
    pub const fn is_ready(self) -> bool {
        !self.activated
    }

    /// True when the breaker button has been flipped/locked (crimson red).
    pub const fn is_flipped(self) -> bool {
        self.activated
    }
}

/// Paired red and green bulb placements of a synthesized `GenericButton` switch, capturing their
/// keys and rest transforms so callers can swap red <-> green glowing bulbs via [`DoorTransformUpdate`]
/// (**UNVERIFIED** host helper).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GenericButtonSlot {
    pub red_key: ExportKey,
    pub green_key: ExportKey,
    pub red_rest_affine: Affine,
    pub green_rest_affine: Affine,
}

impl GenericButtonSlot {
    /// Resolves the live [`GenericButtonVisualState`] for this breaker button slot (`false` =
    /// ready/unflipped emerald green, `true` = flipped/locked crimson red; **UNVERIFIED**).
    pub const fn visual_state(&self, activated: bool) -> GenericButtonVisualState {
        let (active_key, hidden_key) = if activated {
            (self.red_key, self.green_key)
        } else {
            (self.green_key, self.red_key)
        };
        GenericButtonVisualState {
            active_key,
            hidden_key,
            activated,
            emissive_rgb: button_emissive_rgb(activated),
        }
    }

    /// Emits `[red_update, green_update]` showing the green bulb at rest when ready
    /// (`activated == false`) and swapping to the red bulb when flipped (`activated == true`;
    /// **UNVERIFIED** host stand-in).
    pub fn bulb_transform_updates(&self, activated: bool) -> [DoorTransformUpdate; 2] {
        const HIDDEN_MATRIX: [[f32; 4]; 4] = [
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let (red_matrix, green_matrix) = if activated {
            (self.red_rest_affine.to_engine().cols, HIDDEN_MATRIX)
        } else {
            (HIDDEN_MATRIX, self.green_rest_affine.to_engine().cols)
        };
        [
            DoorTransformUpdate {
                key: self.red_key,
                world_matrix: red_matrix,
                collision_source: None,
                collision_enabled: false,
            },
            DoorTransformUpdate {
                key: self.green_key,
                world_matrix: green_matrix,
                collision_source: None,
                collision_enabled: false,
            },
        ]
    }
}

/// Extracts paired `ButtonRed` / `ButtonGreen` bulb slots from synthesized `GenericButton`
/// placements in `scene`, matching by `(level, owner_path)` first and falling back to shared world
/// origin within `16.0 uu` (**UNVERIFIED** host helper).
pub fn extract_generic_button_slots(scene: &Scene) -> Vec<GenericButtonSlot> {
    const ORIGIN_MATCH_RADIUS_UU: f64 = 16.0; // UNVERIFIED host calibration

    struct BulbCandidate {
        key: ExportKey,
        owner: Option<(u32, String)>,
        affine: Affine,
    }

    let mut reds: Vec<BulbCandidate> = Vec::new();
    let mut greens: Vec<BulbCandidate> = Vec::new();
    let mut green_by_owner: DetMap<(u32, String), usize> = DetMap::new();

    for (&key, placement) in scene.placements.iter() {
        if placement.is_hidden() {
            continue;
        }
        let leaf = placement
            .mesh
            .rsplit('.')
            .next()
            .unwrap_or(&placement.mesh);
        let is_red = leaf.eq_ignore_ascii_case("ButtonRed");
        let is_green = !is_red && leaf.eq_ignore_ascii_case("ButtonGreen");
        if !is_red && !is_green {
            continue;
        }
        let Some(affine) = world_affine(&placement.pose) else {
            continue;
        };
        if !affine.is_finite() {
            continue;
        }
        let owner = placement
            .path
            .rsplit_once('.')
            .map(|(prefix, _)| (key.level, prefix.to_ascii_lowercase()));
        if is_red {
            reds.push(BulbCandidate { key, owner, affine });
        } else {
            let idx = greens.len();
            if let Some(ref own) = owner {
                green_by_owner.entry(own.clone()).or_insert(idx);
            }
            greens.push(BulbCandidate { key, owner, affine });
        }
    }

    if reds.is_empty() || greens.is_empty() {
        return Vec::new();
    }

    let mut green_used = vec![false; greens.len()];
    let mut red_paired: Vec<Option<usize>> = vec![None; reds.len()];

    // Pass 1: exact owner-instance pairing (same level + WIO actor path).
    for (r_idx, red) in reds.iter().enumerate() {
        if let Some(ref own) = red.owner
            && let Some(&g_idx) = green_by_owner.get(own)
            && !green_used[g_idx]
        {
            green_used[g_idx] = true;
            red_paired[r_idx] = Some(g_idx);
        }
    }

    // Pass 2: fallback pairing by shared world origin for any remaining unpaired bulbs.
    let max_d2 = ORIGIN_MATCH_RADIUS_UU * ORIGIN_MATCH_RADIUS_UU;
    for (r_idx, red) in reds.iter().enumerate() {
        if red_paired[r_idx].is_some() {
            continue;
        }
        let mut best: Option<(f64, usize)> = None;
        for (g_idx, green) in greens.iter().enumerate() {
            if green_used[g_idx] {
                continue;
            }
            let dx = red.affine.translation[0] - green.affine.translation[0];
            let dy = red.affine.translation[1] - green.affine.translation[1];
            let dz = red.affine.translation[2] - green.affine.translation[2];
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2.is_finite() && d2 <= max_d2 && best.is_none_or(|(bd2, _)| d2 < bd2) {
                best = Some((d2, g_idx));
            }
        }
        if let Some((_, g_idx)) = best {
            green_used[g_idx] = true;
            red_paired[r_idx] = Some(g_idx);
        }
    }

    let mut slots = Vec::new();
    for (r_idx, g_opt) in red_paired.into_iter().enumerate() {
        if let Some(g_idx) = g_opt {
            let red = &reds[r_idx];
            let green = &greens[g_idx];
            slots.push(GenericButtonSlot {
                red_key: red.key,
                green_key: green.key,
                red_rest_affine: red.affine,
                green_rest_affine: green.affine,
            });
        }
    }
    slots
}

/// Kind of Southern Shelf interactive lever or wall switch extracted by
/// [`extract_southern_shelf_lever_slots`] (**UNVERIFIED** host helper).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SouthernShelfLeverKind {
    /// `GD_GenericSwitches.InteractiveObjects.GenericSwitch` (`SwitchHandle` + optional `SwitchBase`).
    GenericSwitch,
    /// `GD_GenericSwitches.InteractiveObjects.GenericFloorLever` (`LeverHandle` + optional `LeverBox`,
    /// used by Liar's Berg and `BrewstersElevator`).
    GenericFloorLever,
}

/// Dynamic handle (and optional paired base housing) placement of a `GenericSwitch` or
/// `GenericFloorLever` extracted from a loaded [`Scene`], capturing rest transforms and throw angle
/// so Southern Shelf levers integrate cleanly alongside [`GenericButtonSlot`] via
/// [`DoorTransformUpdate`] (lane W2-AI-DOORS; **UNVERIFIED** host helper).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SouthernShelfLeverSlot {
    pub kind: SouthernShelfLeverKind,
    pub handle_key: ExportKey,
    pub base_key: Option<ExportKey>,
    pub handle_rest_affine: Affine,
    pub base_rest_affine: Option<Affine>,
    /// Local-X throw angle in radians applied when flipped from rest to activated (**UNVERIFIED**).
    pub throw_angle_rad: f32,
}

impl SouthernShelfLeverSlot {
    /// Evaluates the lever handle's column-major 4x4 engine world matrix at normalized eased throw
    /// progress `eased` in `0.0..=1.0` (`0.0` = rest, `1.0` = activated; **UNVERIFIED**).
    pub fn handle_world_matrix_at(&self, eased: f32) -> [[f32; 4]; 4] {
        let t = f64::from(if eased.is_finite() {
            eased.clamp(0.0, 1.0)
        } else {
            0.0
        });
        let angle = f64::from(if self.throw_angle_rad.is_finite() {
            self.throw_angle_rad
        } else {
            0.0
        }) * t;
        let local_rot = rotation_around_pivot([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], angle);
        local_rot.then(&self.handle_rest_affine).to_engine().cols
    }

    /// Emits a [`DoorTransformUpdate`] moving the lever handle to `activated` (`false` = rest,
    /// `true` = thrown) over the shared dynamic-transform channel used by [`GenericButtonSlot`]
    /// (**UNVERIFIED**).
    pub fn handle_transform_update(&self, activated: bool) -> DoorTransformUpdate {
        DoorTransformUpdate {
            key: self.handle_key,
            world_matrix: self.handle_world_matrix_at(if activated { 1.0 } else { 0.0 }),
            collision_source: None,
            collision_enabled: true,
        }
    }
}

/// Extracts `GenericSwitch` (`SwitchHandle` + optional `SwitchBase`) and `GenericFloorLever`
/// (`LeverHandle` + optional `LeverBox`, used by `BrewstersElevator` and Liar's Berg) lever slots
/// from `scene`, matching each handle to its base housing by `(level, owner_path)` first and
/// falling back to world origin proximity within `64.0 uu` (lane W2-AI-DOORS; **UNVERIFIED** host helper).
pub fn extract_southern_shelf_lever_slots(scene: &Scene) -> Vec<SouthernShelfLeverSlot> {
    const LEVER_BASE_MATCH_RADIUS_UU: f64 = 64.0; // UNVERIFIED host calibration
    const GENERIC_SWITCH_THROW_RAD: f32 = std::f32::consts::FRAC_PI_2; // UNVERIFIED host calibration
    const GENERIC_FLOOR_LEVER_THROW_RAD: f32 = -std::f32::consts::FRAC_PI_3; // UNVERIFIED host calibration

    struct LeverPart {
        kind: SouthernShelfLeverKind,
        key: ExportKey,
        owner: Option<(u32, String)>,
        affine: Affine,
    }

    let mut handles: Vec<LeverPart> = Vec::new();
    let mut bases: Vec<LeverPart> = Vec::new();
    let mut base_by_owner: DetMap<(u32, String, SouthernShelfLeverKind), usize> = DetMap::new();

    for (&key, placement) in scene.placements.iter() {
        if placement.is_hidden() {
            continue;
        }
        let leaf = placement
            .mesh
            .rsplit('.')
            .next()
            .unwrap_or(&placement.mesh);
        let (is_handle, kind) = if leaf.eq_ignore_ascii_case("SwitchHandle") {
            (true, SouthernShelfLeverKind::GenericSwitch)
        } else if leaf.eq_ignore_ascii_case("LeverHandle") {
            (true, SouthernShelfLeverKind::GenericFloorLever)
        } else if leaf.eq_ignore_ascii_case("SwitchBase") {
            (false, SouthernShelfLeverKind::GenericSwitch)
        } else if leaf.eq_ignore_ascii_case("LeverBox") {
            (false, SouthernShelfLeverKind::GenericFloorLever)
        } else {
            continue;
        };
        let Some(affine) = world_affine(&placement.pose) else {
            continue;
        };
        if !affine.is_finite() {
            continue;
        }
        let owner = placement
            .path
            .rsplit_once('.')
            .map(|(prefix, _)| (key.level, prefix.to_ascii_lowercase()));
        if is_handle {
            handles.push(LeverPart {
                kind,
                key,
                owner,
                affine,
            });
        } else {
            let idx = bases.len();
            if let Some(ref own) = owner {
                base_by_owner
                    .entry((own.0, own.1.clone(), kind))
                    .or_insert(idx);
            }
            bases.push(LeverPart {
                kind,
                key,
                owner,
                affine,
            });
        }
    }

    if handles.is_empty() {
        return Vec::new();
    }

    let mut base_used = vec![false; bases.len()];
    let mut handle_paired: Vec<Option<usize>> = vec![None; handles.len()];

    // Pass 1: exact owner-instance pairing (same level + actor path + lever kind).
    for (h_idx, handle) in handles.iter().enumerate() {
        if let Some(ref own) = handle.owner
            && let Some(&b_idx) = base_by_owner.get(&(own.0, own.1.clone(), handle.kind))
            && !base_used[b_idx]
        {
            base_used[b_idx] = true;
            handle_paired[h_idx] = Some(b_idx);
        }
    }

    // Pass 2: proximity fallback within `LEVER_BASE_MATCH_RADIUS_UU` for matching lever kind.
    let max_d2 = LEVER_BASE_MATCH_RADIUS_UU * LEVER_BASE_MATCH_RADIUS_UU;
    for (h_idx, handle) in handles.iter().enumerate() {
        if handle_paired[h_idx].is_some() {
            continue;
        }
        let mut best: Option<(f64, usize)> = None;
        for (b_idx, base) in bases.iter().enumerate() {
            if base_used[b_idx] || base.kind != handle.kind {
                continue;
            }
            let dx = handle.affine.translation[0] - base.affine.translation[0];
            let dy = handle.affine.translation[1] - base.affine.translation[1];
            let dz = handle.affine.translation[2] - base.affine.translation[2];
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2.is_finite() && d2 <= max_d2 && best.is_none_or(|(bd2, _)| d2 < bd2) {
                best = Some((d2, b_idx));
            }
        }
        if let Some((_, b_idx)) = best {
            base_used[b_idx] = true;
            handle_paired[h_idx] = Some(b_idx);
        }
    }

    let mut slots = Vec::with_capacity(handles.len());
    for (h_idx, b_opt) in handle_paired.into_iter().enumerate() {
        let handle = &handles[h_idx];
        let base = b_opt.map(|b_idx| &bases[b_idx]);
        let throw_angle_rad = match handle.kind {
            SouthernShelfLeverKind::GenericSwitch => GENERIC_SWITCH_THROW_RAD,
            SouthernShelfLeverKind::GenericFloorLever => GENERIC_FLOOR_LEVER_THROW_RAD,
        };
        slots.push(SouthernShelfLeverSlot {
            kind: handle.kind,
            handle_key: handle.key,
            base_key: base.map(|b| b.key),
            handle_rest_affine: handle.affine,
            base_rest_affine: base.map(|b| b.affine),
            throw_angle_rad,
        });
    }
    slots
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 23 #3: Companion/player anti-crush hold-open guard & 3-phase door audio cue descriptor (UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Default doorway footprint expansion (uu) for [`DoorPassageHoldGuard`] (**UNVERIFIED** host tuning).
pub const DEFAULT_DOOR_HOLD_OPEN_PAD_UU: f64 = 36.0;

/// Default hold-open release grace delay (seconds) after the last occupant leaves a doorway
/// footprint (**UNVERIFIED** host tuning).
pub const DEFAULT_DOOR_HOLD_RELEASE_DELAY_SEC: f32 = 0.65;

/// Clean-room Claptrap companion cylinder radius (uu) for anti-crush hold checks (**UNVERIFIED**).
pub const DEFAULT_CLAPTRAP_RADIUS_UU: f64 = 38.0;

/// Clean-room Claptrap companion cylinder half-height (uu) for anti-crush hold checks (**UNVERIFIED**).
pub const DEFAULT_CLAPTRAP_HALF_HEIGHT_UU: f64 = 48.0;

/// Normalized travel fraction below which a door is in its unlock-click phase (**UNVERIFIED**).
pub const DOOR_AUDIO_UNLOCK_FRAC: f32 = 0.08;

/// Normalized travel fraction at or above which a door enters its latch-thud phase (**UNVERIFIED**).
pub const DOOR_AUDIO_LATCH_FRAC: f32 = 0.92;

/// 3-phase door mechanical audio cue descriptor (**UNVERIFIED** host stand-in awaiting live
/// Wwise event binding): `UnlockClick` -> `HydraulicSlide` -> `LatchThud`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DoorAudioPhase {
    /// Initial lock/bolt disengagement click as the door breaks free from rest.
    UnlockClick,
    /// Continuous hydraulic/mechanical slide loop while traveling between endpoints.
    HydraulicSlide,
    /// Terminal metallic latch/seat thud as the door reaches open or closed stop.
    LatchThud,
}

impl DoorAudioPhase {
    /// Human-readable phase label for diagnostics and audio cue routing (**UNVERIFIED**).
    pub const fn label(self) -> &'static str {
        match self {
            Self::UnlockClick => "unlock_click",
            Self::HydraulicSlide => "hydraulic_slide",
            Self::LatchThud => "latch_thud",
        }
    }

    /// True when this phase represents continuous mid-travel motion rather than a one-shot edge.
    pub const fn is_continuous(self) -> bool {
        matches!(self, Self::HydraulicSlide)
    }

    /// Evaluates the single most relevant [`DoorAudioPhase`] for a transition from `prev_progress`
    /// to `next_progress` (each in `0.0..=1.0`). Non-finite or stagnant transitions return `None`.
    pub fn cue_for_transition(prev_progress: f32, next_progress: f32) -> Option<Self> {
        if !prev_progress.is_finite() || !next_progress.is_finite() {
            return None;
        }
        let prev = prev_progress.clamp(0.0, 1.0);
        let next = next_progress.clamp(0.0, 1.0);
        let delta = next - prev;
        if delta.abs() <= 1e-6 {
            return None;
        }
        let opening = delta > 0.0;
        if opening {
            if prev <= 0.0 && next > 0.0 && next < DOOR_AUDIO_LATCH_FRAC {
                Some(Self::UnlockClick)
            } else if prev < DOOR_AUDIO_LATCH_FRAC && next >= DOOR_AUDIO_LATCH_FRAC {
                Some(Self::LatchThud)
            } else if next > DOOR_AUDIO_UNLOCK_FRAC && next < DOOR_AUDIO_LATCH_FRAC {
                Some(Self::HydraulicSlide)
            } else {
                None
            }
        } else if prev >= 1.0 && next < 1.0 && next > DOOR_AUDIO_UNLOCK_FRAC {
            Some(Self::UnlockClick)
        } else if prev > DOOR_AUDIO_UNLOCK_FRAC && next <= DOOR_AUDIO_UNLOCK_FRAC {
            Some(Self::LatchThud)
        } else if next > DOOR_AUDIO_UNLOCK_FRAC && next < DOOR_AUDIO_LATCH_FRAC {
            Some(Self::HydraulicSlide)
        } else {
            None
        }
    }
}

/// Stateful edge tracker guaranteeing ordered, duplicate-free emission of
/// [`DoorAudioPhase::UnlockClick`] -> [`DoorAudioPhase::HydraulicSlide`] -> [`DoorAudioPhase::LatchThud`]
/// across each open or close sweep (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DoorAudioPhaseTracker {
    active_opening: Option<bool>,
    emitted_unlock: bool,
    emitted_slide: bool,
    emitted_latch: bool,
}

impl DoorAudioPhaseTracker {
    /// Creates an idle audio phase tracker.
    pub const fn new() -> Self {
        Self {
            active_opening: None,
            emitted_unlock: false,
            emitted_slide: false,
            emitted_latch: false,
        }
    }

    /// Resets all phase emission flags.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Returns the direction of the most recent sweep (`Some(true)` opening, `Some(false)` closing).
    pub const fn active_opening(&self) -> Option<bool> {
        self.active_opening
    }

    /// Advances the tracker for a movement step from `prev_progress` to `next_progress` and
    /// returns any newly triggered [`DoorAudioPhase`] cues in strict chronological order.
    /// Non-finite or zero-delta steps return an empty `Vec` safely.
    pub fn update(&mut self, prev_progress: f32, next_progress: f32) -> Vec<DoorAudioPhase> {
        if !prev_progress.is_finite() || !next_progress.is_finite() {
            return Vec::new();
        }
        let prev = prev_progress.clamp(0.0, 1.0);
        let next = next_progress.clamp(0.0, 1.0);
        let delta = next - prev;
        if delta.abs() <= 1e-6 {
            return Vec::new();
        }
        let opening = delta > 0.0;
        if self.active_opening != Some(opening) {
            self.active_opening = Some(opening);
            self.emitted_unlock = false;
            self.emitted_slide = false;
            self.emitted_latch = false;
        }

        let mut emitted = Vec::with_capacity(3);
        let travel = if opening { next } else { 1.0 - next };
        if !self.emitted_unlock && travel > 0.0 {
            self.emitted_unlock = true;
            emitted.push(DoorAudioPhase::UnlockClick);
        }
        if !self.emitted_slide && travel >= DOOR_AUDIO_UNLOCK_FRAC {
            self.emitted_slide = true;
            emitted.push(DoorAudioPhase::HydraulicSlide);
        }
        if !self.emitted_latch && travel >= DOOR_AUDIO_LATCH_FRAC {
            self.emitted_latch = true;
            emitted.push(DoorAudioPhase::LatchThud);
        }
        emitted
    }
}

/// First-hour key doorway category for [`DoorPassageHoldGuard`] anti-crush tuning (**UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DoorPassageKind {
    /// Liar's Berg town gate (`SouthernShelf_P`).
    LiarsBergGate,
    /// Claptrap's shack/igloo door (`Glacial_P`).
    ClaptrapShackDoor,
    /// Captain Flynt's ship gates (`SouthernShelf_P`).
    FlyntShipGate,
    /// Sanctuary main entrance gate (`Sanctuary_P` / `Ice_P`).
    SanctuaryMainGate,
    /// Any other interactive door or gate.
    Generic,
}

impl DoorPassageKind {
    /// Recommended anti-crush horizontal/vertical footprint padding (uu; **UNVERIFIED**).
    pub const fn recommended_pad_uu(self) -> f64 {
        match self {
            Self::LiarsBergGate => 48.0,
            Self::ClaptrapShackDoor => 44.0,
            Self::FlyntShipGate => 56.0,
            Self::SanctuaryMainGate => 64.0,
            Self::Generic => DEFAULT_DOOR_HOLD_OPEN_PAD_UU,
        }
    }

    /// Recommended post-exit hold-open release delay (seconds; **UNVERIFIED**).
    pub const fn recommended_release_delay_sec(self) -> f32 {
        match self {
            Self::LiarsBergGate => 0.75,
            Self::ClaptrapShackDoor => 0.85,
            Self::FlyntShipGate => 0.80,
            Self::SanctuaryMainGate => 1.00,
            Self::Generic => DEFAULT_DOOR_HOLD_RELEASE_DELAY_SEC,
        }
    }
}

/// Classifies a [`Door`] into a first-hour [`DoorPassageKind`] from its path, mesh, display name,
/// and optional story tag (**UNVERIFIED** host heuristic).
pub fn classify_door_passage_kind(door: &Door) -> DoorPassageKind {
    let path_low = door.path.to_ascii_lowercase();
    let mesh_low = door.mesh.to_ascii_lowercase();
    let name_low = door.display_name.to_ascii_lowercase();
    let tag_low = door
        .story_tag
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();

    let any_has = |needle: &str| {
        path_low.contains(needle)
            || mesh_low.contains(needle)
            || name_low.contains(needle)
            || tag_low.contains(needle)
    };

    if any_has("sanctuarygate") || any_has("sanctuary_gate") || any_has("sanctuary_main")
        || (any_has("sanctuary") && any_has("gate"))
    {
        return DoorPassageKind::SanctuaryMainGate;
    }
    if any_has("flynt") && (any_has("gate") || any_has("ship") || any_has("door")) {
        return DoorPassageKind::FlyntShipGate;
    }
    if any_has("liarsberg") || any_has("liars_berg") || any_has("liar's berg") {
        return DoorPassageKind::LiarsBergGate;
    }
    if any_has("claptrap") || any_has("igloo") || any_has("shack") || any_has("doggydoor") {
        return DoorPassageKind::ClaptrapShackDoor;
    }
    DoorPassageKind::Generic
}

/// One player or companion cylinder tested against a doorway footprint by [`DoorPassageHoldGuard`]
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorPassageOccupant {
    pub id: u64,
    pub is_companion: bool,
    pub position: V3,
    pub radius_uu: f64,
    pub half_height_uu: f64,
}

impl DoorPassageOccupant {
    /// Builds a player occupant descriptor.
    pub const fn player(id: u64, position: V3, radius_uu: f64, half_height_uu: f64) -> Self {
        Self {
            id,
            is_companion: false,
            position,
            radius_uu,
            half_height_uu,
        }
    }

    /// Builds a Claptrap companion occupant descriptor using clean-room default cylinder bounds
    /// (**UNVERIFIED** host sizing).
    pub const fn claptrap(id: u64, position: V3) -> Self {
        Self {
            id,
            is_companion: true,
            position,
            radius_uu: DEFAULT_CLAPTRAP_RADIUS_UU,
            half_height_uu: DEFAULT_CLAPTRAP_HALF_HEIGHT_UU,
        }
    }

    /// True when position, radius, and half-height are all finite and non-negative.
    pub fn is_valid(&self) -> bool {
        self.position.iter().all(|c| c.is_finite())
            && self.radius_uu.is_finite()
            && self.radius_uu >= 0.0
            && self.half_height_uu.is_finite()
            && self.half_height_uu >= 0.0
    }
}

/// Evaluation result returned by [`DoorPassageHoldGuard::evaluate`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorPassageHoldDecision {
    pub hold_open: bool,
    pub player_inside: bool,
    pub companion_inside: bool,
    pub release_timer_sec: f32,
    pub passage_kind: DoorPassageKind,
}

/// Companion/player anti-crush hold-open sensor guarding Liar's Berg gate, Claptrap's shack door,
/// Captain Flynt's ship gates, Sanctuary's main gate, and any generic doorway against closing on
/// occupants standing inside the doorway footprint (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorPassageHoldGuard {
    door_key: ExportKey,
    passage_kind: DoorPassageKind,
    footprint_min: V3,
    footprint_max: V3,
    pad_uu: f64,
    release_delay_sec: f32,
    release_remaining_sec: f32,
    last_decision: DoorPassageHoldDecision,
}

impl DoorPassageHoldGuard {
    /// Creates a guard over world-space rest doorway bounds `[rest_world_min, rest_world_max]`.
    pub fn new(
        door_key: ExportKey,
        passage_kind: DoorPassageKind,
        rest_world_min: [f32; 3],
        rest_world_max: [f32; 3],
    ) -> Self {
        let mut fmin = [0.0_f64; 3];
        let mut fmax = [0.0_f64; 3];
        for i in 0..3 {
            let a = if rest_world_min[i].is_finite() {
                f64::from(rest_world_min[i])
            } else {
                0.0
            };
            let b = if rest_world_max[i].is_finite() {
                f64::from(rest_world_max[i])
            } else {
                0.0
            };
            fmin[i] = a.min(b);
            fmax[i] = a.max(b);
        }
        let release_delay_sec = passage_kind.recommended_release_delay_sec();
        Self {
            door_key,
            passage_kind,
            footprint_min: fmin,
            footprint_max: fmax,
            pad_uu: passage_kind.recommended_pad_uu(),
            release_delay_sec,
            release_remaining_sec: 0.0,
            last_decision: DoorPassageHoldDecision {
                hold_open: false,
                player_inside: false,
                companion_inside: false,
                release_timer_sec: 0.0,
                passage_kind,
            },
        }
    }

    /// Creates a guard directly from a [`Door`], auto-classifying its [`DoorPassageKind`].
    pub fn for_door(door: &Door) -> Self {
        let kind = classify_door_passage_kind(door);
        Self::new(door.key, kind, door.rest_world_min, door.rest_world_max)
    }

    /// Overrides the doorway footprint padding (uu), ignoring non-finite or negative values.
    pub fn with_pad_uu(mut self, pad_uu: f64) -> Self {
        if pad_uu.is_finite() && pad_uu >= 0.0 {
            self.pad_uu = pad_uu.min(512.0);
        }
        self
    }

    /// Overrides the post-exit release grace delay (seconds), ignoring non-finite or negative values.
    pub fn with_release_delay_sec(mut self, delay_sec: f32) -> Self {
        if delay_sec.is_finite() && delay_sec >= 0.0 {
            self.release_delay_sec = delay_sec.min(30.0);
        }
        self
    }

    pub const fn door_key(&self) -> ExportKey {
        self.door_key
    }

    pub const fn passage_kind(&self) -> DoorPassageKind {
        self.passage_kind
    }

    pub const fn release_remaining_sec(&self) -> f32 {
        self.release_remaining_sec
    }

    pub const fn is_holding_open(&self) -> bool {
        self.last_decision.hold_open
    }

    pub const fn can_close(&self) -> bool {
        !self.last_decision.hold_open
    }

    /// Returns `true` when the door is currently closing and should immediately reverse back open
    /// to avoid crushing an occupant inside the doorway footprint.
    pub fn should_reverse_closing(&self, phase: DoorPhase) -> bool {
        self.last_decision.hold_open && matches!(phase, DoorPhase::Closing(_))
    }

    /// Tests whether any valid player or companion occupant overlaps the padded doorway footprint
    /// and advances the release grace timer safely (non-finite / `<= 0.0` `dt_sec` does not decay).
    pub fn evaluate(
        &mut self,
        dt_sec: f32,
        occupants: &[DoorPassageOccupant],
    ) -> DoorPassageHoldDecision {
        let mut player_inside = false;
        let mut companion_inside = false;

        for occ in occupants {
            if !occ.is_valid() {
                continue;
            }
            if cylinder_overlaps_padded_aabb(
                occ.position,
                occ.radius_uu,
                occ.half_height_uu,
                self.footprint_min,
                self.footprint_max,
                self.pad_uu,
            ) {
                if occ.is_companion {
                    companion_inside = true;
                } else {
                    player_inside = true;
                }
            }
        }

        if player_inside || companion_inside {
            self.release_remaining_sec = self.release_delay_sec;
        } else if self.release_remaining_sec > 0.0 && dt_sec.is_finite() && dt_sec > 0.0 {
            let eff_dt = dt_sec.min(MAX_DOOR_STEP_DT_SEC);
            let next = self.release_remaining_sec - eff_dt;
            self.release_remaining_sec = if next.is_finite() && next > 0.0 {
                next
            } else {
                0.0
            };
        }

        let hold_open = player_inside || companion_inside || self.release_remaining_sec > 0.0;
        let decision = DoorPassageHoldDecision {
            hold_open,
            player_inside,
            companion_inside,
            release_timer_sec: self.release_remaining_sec,
            passage_kind: self.passage_kind,
        };
        self.last_decision = decision;
        decision
    }
}

fn cylinder_overlaps_padded_aabb(
    pos: V3,
    radius: f64,
    half_height: f64,
    bmin: V3,
    bmax: V3,
    pad: f64,
) -> bool {
    let min_x = bmin[0] - pad;
    let max_x = bmax[0] + pad;
    let min_y = bmin[1] - pad;
    let max_y = bmax[1] + pad;
    let min_z = bmin[2] - pad * 0.25;
    let max_z = bmax[2] + pad * 0.25;

    let z_ok = (pos[2] + half_height) >= min_z && (pos[2] - half_height) <= max_z;
    if !z_ok {
        return false;
    }
    let cx = pos[0].clamp(min_x, max_x);
    let cy = pos[1].clamp(min_y, max_y);
    let dx = pos[0] - cx;
    let dy = pos[1] - cy;
    let dist_sq = dx * dx + dy * dy;
    dist_sq.is_finite() && dist_sq <= radius * radius
}

// `DoorTransformUpdate`, `DoorAudioCue`, and story interactable types cross the `Send` snapshot boundary (decision D18).
const _: fn() = || {
    fn is_send<T: Send>() {}
    fn is_sync<T: Sync>() {}
    is_send::<DoorMotion>();
    is_send::<DoorPhase>();
    is_send::<DoorAudioCue>();
    is_send::<DoorAudioPhase>();
    is_sync::<DoorAudioPhase>();
    is_send::<DoorAudioPhaseTracker>();
    is_sync::<DoorAudioPhaseTracker>();
    is_send::<DoorPassageKind>();
    is_sync::<DoorPassageKind>();
    is_send::<DoorPassageOccupant>();
    is_sync::<DoorPassageOccupant>();
    is_send::<DoorPassageHoldDecision>();
    is_sync::<DoorPassageHoldDecision>();
    is_send::<DoorPassageHoldGuard>();
    is_sync::<DoorPassageHoldGuard>();
    is_send::<DoorLockState>();
    is_send::<DoorInteractivityClass>();
    is_send::<DoorToggleOutcome>();
    is_send::<DoorTransformUpdate>();
    is_send::<DoorAttachment>();
    is_send::<GenericButtonSlot>();
    is_send::<GenericButtonVisualState>();
    is_send::<SouthernShelfLeverKind>();
    is_send::<SouthernShelfLeverSlot>();
    is_send::<Door>();
    is_send::<DoorsState>();
    is_send::<StoryInteractableKind>();
    is_send::<StoryInteractableState>();
    is_send::<TurretState>();
    is_send::<StoryInteractable>();
    is_send::<StoryInteractEvent>();
    is_send::<StoryInteractablesState>();
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod story_tests {
    use ow_assets::movement::collide::Shape;
    use ow_assets::scene::ExportKey;
    use ow_core::units::Rotator;

    use super::*;

    pub(super) fn synthetic_story_door(
        export: i32,
        display_name: &str,
        x_pos: f64,
        tag: &str,
        lock_state: DoorLockState,
    ) -> Door {
        let rest_affine = Affine {
            rows: Affine::IDENTITY.rows,
            translation: [x_pos, -50.0, 0.0],
        };
        let local_min = [0.0, 0.0, 0.0];
        let local_max = [16.0, 100.0, 200.0];
        let (wmin, wmax) = transform_aabb(local_min, local_max, &rest_affine);
        Door {
            key: ExportKey { level: 0, export },
            path: format!("TheWorld.PersistentLevel.StoryGate_{export}.StaticMeshComponent_0"),
            mesh: "Prop_Doors.Meshes.StoryGate_01".to_string(),
            display_name: display_name.to_string(),
            rest_affine,
            local_min,
            local_max,
            motion: DoorMotion::Slide {
                delta_local: [0.0, 0.0, 176.0],
            },
            travel_seconds: DEFAULT_DOOR_TRAVEL_SECONDS,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source: Some(export as u32),
            collision_enabled: true,
            world_min: wmin,
            world_max: wmax,
            rest_world_min: wmin,
            rest_world_max: wmax,
            lock_state,
            story_tag: Some(tag.to_string()),
            attachments: Vec::new(),
        }
    }

    #[test]
    fn locked_door_refuses_open_then_unlock_and_set_open_by_tag_animates_smoothly() {
        let gate = synthetic_story_door(
            101,
            "Gate",
            200.0,
            "windshear_exit_gate",
            DoorLockState::LockedByStory {
                reason: "Power Required".to_string(),
            },
        );
        let key = gate.key;
        let mut doors = DoorsState::from_doors(vec![gate]);
        let empty_world = CollisionWorld::new(Vec::new());

        // Aiming at a locked door surfaces the authentic [LOCKED] prompt.
        let prompt = doors.update_aim(&empty_world, [50.0, 0.0, 100.0], Rotator::default());
        assert_eq!(prompt.as_deref(), Some("[LOCKED] Power Required"));
        assert!(doors.doors()[0].is_locked());

        // Player toggle and remote open both refuse while locked.
        assert_eq!(doors.try_toggle_aimed(), Some(DoorToggleOutcome::Locked));
        assert_eq!(doors.toggle_index(0), None);
        assert!(doors.set_open_by_tag("windshear_exit_gate", true).is_empty());
        assert_eq!(doors.doors()[0].phase, DoorPhase::Closed);
        assert!(doors.doors()[0].collision_enabled);

        // Unlocking by tag (case-insensitive) clears the lock and refreshes the aimed prompt.
        assert_eq!(doors.unlock_by_tag("WINDSHEAR_EXIT_GATE"), 1);
        assert_eq!(doors.unlock_by_tag("windshear_exit_gate"), 0);
        assert!(!doors.doors()[0].is_locked());
        assert_eq!(doors.active_prompt(), Some("[E] Open Gate"));

        // Remote script open starts smooth animation and disables collision once past threshold.
        let open_cues = doors.set_open_by_tag("windshear_exit_gate", true);
        assert_eq!(open_cues, vec![DoorAudioCue::Open]);
        // Calling set_open_by_tag(true) again while already opening is idempotent.
        assert!(doors.set_open_by_tag("windshear_exit_gate", true).is_empty());

        let player_shape = Shape::Cylinder {
            radius: 42.0,
            half_height: 80.0,
        };
        let rest_mat = doors.doors()[0].world_matrix_at(0.0);
        let mut mid_update = None;
        for _ in 0..30 {
            let updates = doors.step(1.0 / 60.0, [50.0, 0.0, 80.0], &player_shape);
            if let Some(u) = updates.into_iter().find(|u| u.key == key) {
                mid_update = Some(u);
            }
        }
        let mid = mid_update.expect("remote open must emit transform updates");
        assert!(!mid.collision_enabled, "collision disables past threshold");
        assert_ne!(mid.world_matrix, rest_mat);

        for _ in 0..40 {
            doors.step(1.0 / 60.0, [50.0, 0.0, 80.0], &player_shape);
        }
        assert_eq!(doors.doors()[0].phase, DoorPhase::Open);

        // Remote close re-enables collision once closed and clear of the player.
        assert_eq!(
            doors.set_open_by_tag("windshear_exit_gate", false),
            vec![DoorAudioCue::Close]
        );
        for _ in 0..60 {
            doors.step(1.0 / 60.0, [50.0, 0.0, 80.0], &player_shape);
        }
        assert_eq!(doors.doors()[0].phase, DoorPhase::Closed);
        assert!(doors.doors()[0].collision_enabled);
    }

    #[test]
    fn power_switch_use_unlocks_and_opens_linked_story_gate() {
        let gate = synthetic_story_door(
            102,
            "Liar's Berg Gate",
            400.0,
            "liars_berg_gate",
            DoorLockState::LockedByStory {
                reason: "Power Required".to_string(),
            },
        );
        let mut doors = DoorsState::from_doors(vec![gate]);

        let breaker = StoryInteractable::power_switch(
            "town_power_switch",
            "Breaker",
            [180.0, 0.0, 100.0],
            Some("liars_berg_gate".to_string()),
        )
        .with_prompt("[E] Flip Breaker")
        .with_auto_open_door(true);
        let mut story = StoryInteractablesState::from_items(vec![breaker]);

        // Out of range returns None.
        assert_eq!(
            story.update_aim([-300.0, 0.0, 100.0], Rotator::default(), DOOR_INTERACT_DISTANCE),
            None
        );

        // Aiming within range returns authentic [E] Flip Breaker prompt.
        let prompt = story.update_aim([50.0, 0.0, 100.0], Rotator::default(), DOOR_INTERACT_DISTANCE);
        assert_eq!(prompt.as_deref(), Some("[E] Flip Breaker"));

        // Pressing [E] activates the switch and unlocks/opens the linked gate.
        let ev = story.interact_aimed().expect("switch must emit Activated");
        assert!(matches!(
            &ev,
            StoryInteractEvent::Activated {
                id,
                kind: StoryInteractableKind::PowerSwitch,
                target_door_tag: Some(tag),
                auto_open_door: true,
            } if id == "town_power_switch" && tag == "liars_berg_gate"
        ));
        assert_eq!(story.items()[0].state, StoryInteractableState::Activated);
        // Non-repeatable switch cannot be activated a second time.
        assert_eq!(story.interact_aimed(), None);
        assert_eq!(story.interact_by_id("town_power_switch"), None);

        let cues = StoryInteractablesState::apply_events_to_doors(&[ev], &mut doors);
        assert_eq!(cues, vec![DoorAudioCue::Open]);
        assert!(!doors.doors()[0].is_locked());
        assert!(doors.doors()[0].phase.is_open_or_opening());
    }

    #[test]
    fn destructible_fuse_box_damage_guards_and_powered_barrier_disable() {
        let barrier_gate = synthetic_story_door(
            103,
            "Electric Barrier Gate",
            600.0,
            "liars_berg_barrier",
            DoorLockState::PoweredBarrier {
                fuse_box_id: "liars_berg_fuse_box".to_string(),
                active: true,
            },
        );
        let mut doors = DoorsState::from_doors(vec![barrier_gate]);
        assert!(doors.doors()[0].is_locked());
        assert_eq!(doors.doors()[0].prompt_text(), "[LOCKED] Power Required");
        assert_eq!(doors.try_toggle_index(0), Some(DoorToggleOutcome::Locked));

        let fuse_box = StoryInteractable::destructible_fuse_box(
            "liars_berg_fuse_box",
            "Fuse Box",
            [250.0, 0.0, 140.0],
            100.0,
            None,
        );
        let mut story = StoryInteractablesState::from_items(vec![fuse_box]);

        // Fuse box is shootable, not [E]-usable.
        assert_eq!(
            story.update_aim([100.0, 0.0, 140.0], Rotator::default(), DOOR_INTERACT_DISTANCE),
            None
        );

        // NaN, Inf, zero, and negative damage are cleanly rejected without corrupting HP.
        assert_eq!(story.apply_damage("liars_berg_fuse_box", f32::NAN), None);
        assert_eq!(story.apply_damage("liars_berg_fuse_box", f32::INFINITY), None);
        assert_eq!(story.apply_damage("liars_berg_fuse_box", f32::NEG_INFINITY), None);
        assert_eq!(story.apply_damage("liars_berg_fuse_box", 0.0), None);
        assert_eq!(story.apply_damage("liars_berg_fuse_box", -25.0), None);
        assert!(story.apply_projectile_hit([f32::NAN, 0.0, 0.0], 20.0, 50.0).is_empty());
        assert!(story.apply_projectile_hit([250.0, 0.0, 140.0], -5.0, 50.0).is_empty());
        assert!(story.apply_projectile_hit([250.0, 0.0, 140.0], 10.0, -50.0).is_empty());
        assert_eq!(story.items()[0].health, 100.0);
        assert_eq!(story.items()[0].state, StoryInteractableState::Intact);

        // Partial direct hit reduces health while staying Intact.
        assert_eq!(story.apply_damage("liars_berg_fuse_box", 40.0), None);
        assert_eq!(story.items()[0].health, 60.0);
        assert_eq!(story.items()[0].state, StoryInteractableState::Intact);

        // Far miss does not damage the fuse box.
        assert!(story.apply_projectile_hit([900.0, 0.0, 140.0], 10.0, 100.0).is_empty());
        assert_eq!(story.items()[0].health, 60.0);

        // Lethal projectile hit transitions Intact -> Destroyed and disables the linked PoweredBarrier gate.
        let events = story.apply_projectile_hit([260.0, 5.0, 140.0], 15.0, 75.0);
        assert_eq!(events.len(), 1);
        assert!(matches!(
            &events[0],
            StoryInteractEvent::Destroyed {
                id,
                kind: StoryInteractableKind::DestructibleFuseBox,
                ..
            } if id == "liars_berg_fuse_box"
        ));
        assert_eq!(story.items()[0].health, 0.0);
        assert_eq!(story.items()[0].state, StoryInteractableState::Destroyed);

        // Already-destroyed fuse box emits no duplicate events on further hits.
        assert_eq!(story.apply_damage("liars_berg_fuse_box", 50.0), None);
        assert!(story.apply_projectile_hit([250.0, 0.0, 140.0], 20.0, 50.0).is_empty());

        let cues = apply_events_to_doors(&events, &mut doors);
        assert!(cues.is_empty(), "barrier disable unlocks door for player without forced auto-open");
        assert!(!doors.doors()[0].is_locked());
        assert_eq!(doors.doors()[0].prompt_text(), "[E] Open Electric Barrier Gate");
        assert_eq!(doors.toggle_index(0), Some(DoorAudioCue::Open));
    }

    #[test]
    fn story_pickup_object_collection_is_idempotent_and_clears_aim() {
        let eye_pickup = StoryInteractable::story_pickup(
            "claptrap_eye",
            "Claptrap's Eye",
            [180.0, 0.0, 100.0],
            Some("claptrap_eye".to_string()),
        )
        .with_prompt("[E] Pick Up Claptrap's Eye")
        .with_target_door_tag("windshear_exit_gate");
        let mut story = StoryInteractablesState::from_items(vec![eye_pickup]);

        let prompt = story.update_aim([50.0, 0.0, 100.0], Rotator::default(), DOOR_INTERACT_DISTANCE);
        assert_eq!(prompt.as_deref(), Some("[E] Pick Up Claptrap's Eye"));

        let first = story.interact_aimed().expect("first collect succeeds");
        assert!(matches!(
            &first,
            StoryInteractEvent::Collected {
                id,
                item_tag: Some(item),
                target_door_tag: Some(door_tag),
            } if id == "claptrap_eye" && item == "claptrap_eye" && door_tag == "windshear_exit_gate"
        ));
        assert_eq!(story.items()[0].state, StoryInteractableState::Collected);
        assert_eq!(story.aimed_index(), None);
        assert_eq!(story.active_prompt(), None);

        // Cannot collect twice through any entry point.
        assert_eq!(story.interact_aimed(), None);
        assert_eq!(story.interact_by_id("claptrap_eye"), None);
        assert_eq!(
            story.update_aim([50.0, 0.0, 100.0], Rotator::default(), DOOR_INTERACT_DISTANCE),
            None
        );
    }

    #[test]
    fn cannon_turret_fire_arc_cooldown_and_destruction_lifecycle() {
        let turret = StoryInteractable::cannon_turret(
            "big_bertha_turret",
            "Big Bertha",
            [500.0, 0.0, 120.0],
            300.0,
            TurretState::new(180.0, 90.0, 800.0, 2.0, false),
        )
        .with_target_door_tag("boom_bewm_gate")
        .with_auto_open_door(true);
        let mut story = StoryInteractablesState::from_items(vec![turret]);

        // Target behind the turret (+X, yaw 0 vs facing 180) is outside its 90-degree fire arc.
        assert!(story.step_turrets(0.1, Some([700.0, 0.0, 120.0])).is_empty());

        // Target in front (-X, 300 uu away) triggers a fire event and starts the 2.0 s cooldown,
        // and applying hostile fire events to doors must keep the linked boss gate locked.
        let mut doors = DoorsState::from_doors(vec![synthetic_story_door(
            103,
            "Boom Bewm Gate",
            600.0,
            "boom_bewm_gate",
            DoorLockState::LockedByStory {
                reason: "Defeat Big Bertha".to_string(),
            },
        )]);
        let fired = story.step_turrets(0.1, Some([200.0, 0.0, 120.0]));
        assert_eq!(fired.len(), 1);
        assert!(matches!(
            &fired[0],
            StoryInteractEvent::TurretFired { id, target_door_tag: None, .. } if id == "big_bertha_turret"
        ));
        assert!(apply_events_to_doors(&fired, &mut doors).is_empty());
        assert!(doors.door_by_tag("boom_bewm_gate").unwrap().is_locked());

        // Non-finite or non-positive TurretState fields never allow firing.
        let mut bad_turret = story.items()[0].clone();
        bad_turret.turret.as_mut().unwrap().cooldown_remaining_s = 0.0;
        bad_turret.turret.as_mut().unwrap().fire_range_uu = f32::NAN;
        assert!(!bad_turret.turret_can_fire_at([200.0, 0.0, 120.0]));
        bad_turret.turret.as_mut().unwrap().fire_range_uu = -500.0;
        assert!(!bad_turret.turret_can_fire_at([200.0, 0.0, 120.0]));
        bad_turret.turret.as_mut().unwrap().fire_range_uu = 800.0;
        bad_turret.turret.as_mut().unwrap().fire_arc_deg = 0.0;
        assert!(!bad_turret.turret_can_fire_at([500.0, 0.0, 220.0]));
        assert!(!seed_early_game_story_interactables("Glacial_P.Upk").is_empty());

        // While on cooldown, the turret does not fire again.
        assert!(story.step_turrets(1.0, Some([200.0, 0.0, 120.0])).is_empty());
        // Once cooldown elapses, it fires again.
        assert_eq!(story.step_turrets(1.1, Some([200.0, 0.0, 120.0])).len(), 1);

        // Weapon damage destroys the turret cleanly and stops all future fire.
        assert_eq!(story.apply_damage("big_bertha_turret", 150.0), None);
        assert_eq!(story.items()[0].health, 150.0);
        let destroyed = story
            .apply_projectile_hit([510.0, 0.0, 120.0], 20.0, 200.0);
        assert_eq!(destroyed.len(), 1);
        assert!(matches!(
            &destroyed[0],
            StoryInteractEvent::Destroyed {
                id,
                kind: StoryInteractableKind::CannonTurret,
                target_door_tag: Some(tag),
                auto_open_door: true,
            } if id == "big_bertha_turret" && tag == "boom_bewm_gate"
        ));
        assert_eq!(story.items()[0].state, StoryInteractableState::Destroyed);
        assert!(story.step_turrets(5.0, Some([200.0, 0.0, 120.0])).is_empty());
        assert_eq!(story.apply_damage("big_bertha_turret", 100.0), None);
    }

    #[test]
    fn player_operable_cannon_turret_breaches_linked_gate_and_respects_cooldown() {
        let gate = synthetic_story_door(
            104,
            "Shipyard Gate",
            800.0,
            "flynt_ship_gate",
            DoorLockState::LockedByStory {
                reason: "Breach Required".to_string(),
            },
        );
        let mut doors = DoorsState::from_doors(vec![gate]);
        let cannon = StoryInteractable::cannon_turret(
            "shipyard_cannon",
            "Shipyard Cannon",
            [180.0, 0.0, 100.0],
            500.0,
            TurretState::new(0.0, 90.0, 1600.0, 3.0, true),
        )
        .with_prompt("[E] Fire Cannon")
        .with_target_door_tag("flynt_ship_gate")
        .with_auto_open_door(true);
        let mut story = StoryInteractablesState::from_items(vec![cannon]);

        let prompt = story.update_aim([50.0, 0.0, 100.0], Rotator::default(), DOOR_INTERACT_DISTANCE);
        assert_eq!(prompt.as_deref(), Some("[E] Fire Cannon"));

        let (ev, cues) = story
            .interact_aimed_with_doors(&mut doors)
            .expect("firing cannon emits TurretFired and opens linked gate");
        assert!(matches!(
            ev,
            StoryInteractEvent::TurretFired { ref id, .. } if id == "shipyard_cannon"
        ));
        assert_eq!(cues, vec![DoorAudioCue::Open]);
        assert!(!doors.doors()[0].is_locked());
        assert!(doors.doors()[0].phase.is_open_or_opening());

        // Cannot re-fire while reloading; becomes usable again after cooldown completes.
        assert_eq!(
            story.update_aim([50.0, 0.0, 100.0], Rotator::default(), DOOR_INTERACT_DISTANCE),
            None
        );
        assert!(story.step_turrets(3.1, None).is_empty());
        assert_eq!(
            story
                .update_aim([50.0, 0.0, 100.0], Rotator::default(), DOOR_INTERACT_DISTANCE)
                .as_deref(),
            Some("[E] Fire Cannon")
        );
    }

    #[test]
    fn seed_early_game_story_interactables_covers_opening_maps_and_aliases() {
        let glacial_intro = seed_early_game_story_interactables("GlacialIntro_P");
        let glacial = seed_early_game_story_interactables("Glacial_P.upk");
        assert_eq!(glacial_intro.len(), glacial.len());
        assert!(glacial.get_by_id("pistol_cabinet").is_some());
        assert!(glacial.get_by_id("claptrap_cabinet").is_none());
        assert!(glacial.get_by_id("claptrap_eye").is_some());
        assert!(glacial.get_by_id("claptrap_place_switch").is_some());

        let shelf = seed_early_game_story_interactables("SouthernShelf_P");
        assert!(shelf.get_by_id("liars_berg_fuse_box").is_some());
        assert!(shelf.get_by_id("town_power_switch").is_some());
        assert!(shelf.get_by_id("big_bertha_turret").is_some());
        assert!(shelf.get_by_id("shipyard_cannon").is_some());
        assert!(shelf.get_by_id("flynt_ship_lift_switch").is_some());

        let ice = seed_early_game_story_interactables("Ice_P");
        assert!(ice.get_by_id("three_horns_power_core").is_some());
        assert!(ice.get_by_id("three_horns_fuse_box").is_some());

        let sanctuary = seed_early_game_story_interactables("Sanctuary_P");
        assert!(sanctuary.get_by_id("sanctuary_gate_switch").is_some());
        assert!(sanctuary.get_by_id("sanctuary_power_core_socket").is_some());

        assert!(seed_early_game_story_interactables("UnknownMap_P").is_empty());
    }

    #[test]
    fn bind_nearest_story_door_tags_nearest_untagged_and_is_idempotent() {
        let mut d_far = synthetic_story_door(1, "Far Gate", 2500.0, "", DoorLockState::Unlocked);
        d_far.story_tag = None;
        let mut d_near = synthetic_story_door(2, "Near Gate", 420.0, "", DoorLockState::Unlocked);
        d_near.story_tag = None;
        let mut state = DoorsState::from_doors(vec![d_far, d_near]);

        assert!(state.bind_nearest_story_door(
            [400.0, 0.0, 50.0],
            600.0,
            "glacial_gate",
            DoorLockState::LockedByStory {
                reason: "Flip Power Breaker Switch".to_string(),
            },
        ));
        assert_eq!(state.doors()[0].story_tag, None);
        assert_eq!(state.doors()[1].story_tag.as_deref(), Some("glacial_gate"));
        assert!(state.doors()[1].is_locked());

        // Idempotent when already bound: second call returns true without retagging d_far.
        assert!(state.bind_nearest_story_door(
            [2500.0, 0.0, 50.0],
            600.0,
            "glacial_gate",
            DoorLockState::Unlocked,
        ));
        assert_eq!(state.doors()[0].story_tag, None);
        assert!(state.doors()[1].is_locked());

        // Non-finite anchor or out-of-range anchor cleanly fails without mutating doors.
        assert!(!state.bind_nearest_story_door(
            [f32::NAN, 0.0, 0.0],
            1000.0,
            "boom_bewm_gate",
            DoorLockState::Unlocked,
        ));
        assert!(!state.bind_nearest_story_door(
            [10000.0, 0.0, 0.0],
            300.0,
            "boom_bewm_gate",
            DoorLockState::Unlocked,
        ));

        // An already-open door closer to anchor must NOT steal a locked story tag from a closed gate.
        let mut d_open_near = synthetic_story_door(3, "Open Door", 100.0, "", DoorLockState::Unlocked);
        d_open_near.story_tag = None;
        d_open_near.phase = DoorPhase::Open;
        let mut d_closed_gate =
            synthetic_story_door(4, "Closed Gate", 220.0, "", DoorLockState::Unlocked);
        d_closed_gate.story_tag = None;
        let mut state2 = DoorsState::from_doors(vec![d_open_near, d_closed_gate]);
        assert!(state2.bind_nearest_story_door(
            [110.0, 0.0, 50.0],
            500.0,
            "boom_bewm_gate",
            DoorLockState::LockedByStory {
                reason: "Defeat Boom & Bewm".to_string(),
            },
        ));
        assert_eq!(state2.doors()[0].story_tag, None);
        assert_eq!(state2.doors()[1].story_tag.as_deref(), Some("boom_bewm_gate"));
        assert!(state2.doors()[1].is_locked());
    }
}

#[cfg(test)]
mod p3_door_parity_tests {
    use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
    use ow_assets::movement::collide::{Brush, CollisionWorld, Shape};
    use ow_assets::movement::level::LevelCollision;
    use ow_assets::scene::{
        ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, Scene,
        SceneAssets, SceneMesh,
    };
    use ow_core::DetMap;
    use ow_core::units::Rotator;

    use super::*;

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

    #[test]
    fn infer_door_motion_covers_glacial_and_barge_door_types() {
        let id = Affine::IDENTITY;
        let lmin = [-10.0, -90.0, 0.0];
        let lmax = [10.0, 90.0, 230.0];

        // 1. BugBuildingsDoor slides downward along -up_axis by span * 0.96.
        let bug = infer_door_motion("Prop_Bug.Meshes.BugBuildingsDoor", lmin, lmax, &id);
        match bug {
            DoorMotion::Slide { delta_local } => {
                assert!(delta_local[0].abs() < 1e-4 && delta_local[1].abs() < 1e-4);
                assert!(
                    (delta_local[2] - (-230.0 * 0.96)).abs() < 1e-3,
                    "BugBuildingsDoor delta_local={delta_local:?}"
                );
            }
            other => panic!("expected downward Slide for BugBuildingsDoor, got {other:?}"),
        }

        // 2. FlyntMainGate and non-cellbar Gate lift upward along +up_axis by span * 0.88.
        for mesh in ["Prop_Flynt.Meshes.FlyntMainGate", "Prop_Town.Meshes.OuterGate_01"] {
            let gate = infer_door_motion(mesh, lmin, lmax, &id);
            match gate {
                DoorMotion::Slide { delta_local } => {
                    assert!(delta_local[0].abs() < 1e-4 && delta_local[1].abs() < 1e-4);
                    assert!(
                        (delta_local[2] - (230.0 * 0.88)).abs() < 1e-3,
                        "{mesh} delta_local={delta_local:?}"
                    );
                }
                other => panic!("expected upward Slide for {mesh}, got {other:?}"),
            }
        }
        // CellBars gate must NOT be treated as a vertical-lifting gate.
        let cell = infer_door_motion("Prop_Jail.Meshes.CellBarsGate_01", lmin, lmax, &id);
        assert!(matches!(cell, DoorMotion::Hinged { .. }));

        // 3. NewHavenDoor slides laterally along width_axis (Y, span=180).
        let nh = infer_door_motion("Prop_Town.Meshes.NewHavenDoor", lmin, lmax, &id);
        match nh {
            DoorMotion::Slide { delta_local } => {
                assert!(delta_local[0].abs() < 1e-4 && delta_local[2].abs() < 1e-4);
                assert!(
                    (delta_local[1].abs() - (180.0 * 0.88)).abs() < 1e-3,
                    "NewHavenDoor delta_local={delta_local:?}"
                );
            }
            other => panic!("expected lateral Slide for NewHavenDoor, got {other:?}"),
        }

        // 4. DropshipDoorFront slides laterally along width_axis by span * 0.90.
        let barge = infer_door_motion("Prop_Ship.Meshes.DropshipDoorFront", lmin, lmax, &id);
        match barge {
            DoorMotion::Slide { delta_local } => {
                assert!(delta_local[0].abs() < 1e-4 && delta_local[2].abs() < 1e-4);
                assert!(
                    (delta_local[1].abs() - (180.0 * 0.90)).abs() < 1e-3,
                    "DropshipDoorFront delta_local={delta_local:?}"
                );
            }
            other => panic!("expected lateral Slide for DropshipDoorFront, got {other:?}"),
        }

        // 5. BanditDoorVar2Door remains hinged with DEFAULT_HINGE_OPEN_RAD.
        let bandit = infer_door_motion("Prop_Bandit.Meshes.BanditDoorVar2Door", lmin, lmax, &id);
        match bandit {
            DoorMotion::Hinged { open_angle_rad, .. } => {
                assert!((open_angle_rad - DEFAULT_HINGE_OPEN_RAD).abs() < 1e-6);
            }
            other => panic!("expected Hinged for BanditDoorVar2Door, got {other:?}"),
        }
    }

    #[test]
    fn dropship_door_front_included_and_attaches_nearby_hidden_collision_cube() {
        let mut scene = Scene::empty("SynthBarge_P", SceneAssets::new("."));
        scene.meshes.insert(
            "Prop_Ship.Meshes.DropshipDoorFront".into(),
            synthetic_box_mesh([-10.0, -100.0, 0.0], [10.0, 100.0, 220.0]),
        );
        scene.meshes.insert(
            "Prop_Ship.Meshes.DropshipHull".into(),
            synthetic_box_mesh([-100.0, -100.0, 0.0], [100.0, 100.0, 200.0]),
        );
        scene.meshes.insert(
            "Common_Meshes.CollisionCube".into(),
            synthetic_box_mesh([-40.0, -40.0, -40.0], [40.0, 40.0, 40.0]),
        );

        let door_key = ExportKey { level: 0, export: 1 };
        let hull_key = ExportKey { level: 0, export: 2 };
        let near_cube_key = ExportKey { level: 0, export: 3 };
        let far_cube_key = ExportKey { level: 0, export: 4 };

        let door_placement = Placement {
            path: "TheWorld.PersistentLevel.InterpActor_BargeDoor.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop_Ship.Meshes.DropshipDoorFront".into(),
            pose: attached_pose([1000.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        };
        let hull_placement = Placement {
            path: "TheWorld.PersistentLevel.InterpActor_Hull.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop_Ship.Meshes.DropshipHull".into(),
            pose: attached_pose([1000.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        };
        assert!(is_door_candidate(&door_placement));
        assert!(!is_door_candidate(&hull_placement));

        scene.placements.insert(door_key, door_placement);
        scene.placements.insert(hull_key, hull_placement);
        // Hidden colliding blocker cube 300 uu away from the barge door (<= 520 uu): must attach.
        scene.placements.insert(
            near_cube_key,
            Placement {
                path: "TheWorld.PersistentLevel.InterpActor_BlockerNear.StaticMeshComponent_0".into(),
                owner_class: "Engine.InterpActor".into(),
                mesh: "Common_Meshes.CollisionCube".into(),
                pose: attached_pose([1300.0, 0.0, 110.0]),
                hidden: HiddenFlags {
                    hidden_game: false,
                    owner_hidden: true,
                },
                materials: Vec::new(),
            },
        );
        // Hidden colliding blocker cube 800 uu away (> 520 uu): must NOT attach.
        scene.placements.insert(
            far_cube_key,
            Placement {
                path: "TheWorld.PersistentLevel.InterpActor_BlockerFar.StaticMeshComponent_0".into(),
                owner_class: "Engine.InterpActor".into(),
                mesh: "Common_Meshes.CollisionCube".into(),
                pose: attached_pose([1800.0, 0.0, 110.0]),
                hidden: HiddenFlags {
                    hidden_game: false,
                    owner_hidden: true,
                },
                materials: Vec::new(),
            },
        );

        let dummy_brush = |src: u32| {
            Brush::from_hull(
                &[
                    [0.0, 0.0, 0.0],
                    [10.0, 0.0, 0.0],
                    [0.0, 10.0, 0.0],
                    [0.0, 0.0, 10.0],
                ],
                &[],
                src,
            )
            .unwrap()
        };
        let mut sources = DetMap::new();
        sources.insert(door_key, 10);
        sources.insert(near_cube_key, 30);
        sources.insert(far_cube_key, 40);
        let collision = LevelCollision::from_world(
            CollisionWorld::new(vec![dummy_brush(10), dummy_brush(30), dummy_brush(40)]),
            sources,
        );

        let mut state = DoorsState::from_scene(&scene, &collision);
        assert_eq!(state.len(), 1);
        assert_eq!(state.doors()[0].key, door_key);
        assert_eq!(state.doors()[0].attachments.len(), 1);
        assert_eq!(state.doors()[0].attachments[0].key, near_cube_key);
        assert_eq!(state.doors()[0].attachments[0].collision_source, Some(30));

        // Barge `DropshipDoorFront` is a scripted/power gate, NOT player `[E]`-openable;
        // story-controlled opening automatically disables the attached CollisionCube blocker.
        assert_eq!(
            state.door_interactivity_class(0),
            Some(DoorInteractivityClass::SwitchOrPowerGate)
        );
        assert!(!state.is_player_interactive(0));
        assert_eq!(state.try_toggle_index(0), None);
        assert_eq!(state.set_open_index(0, true), Some(DoorAudioCue::Open));
        let player_shape = Shape::Cylinder {
            radius: 42.0,
            half_height: 80.0,
        };
        let mut blocker_disabled = false;
        for _ in 0..40 {
            let updates = state.step(1.0 / 60.0, [0.0, 0.0, 80.0], &player_shape);
            if updates.iter().any(|u| {
                u.key == near_cube_key && u.collision_source == Some(30) && !u.collision_enabled
            }) {
                blocker_disabled = true;
            }
        }
        assert!(blocker_disabled, "opening DropshipDoorFront must disable attached CollisionCube");
    }

    #[test]
    fn non_colliding_hyperion_container_door_debris_is_excluded_while_colliding_door_stays() {
        let mut scene = Scene::empty("SynthDebris_P", SceneAssets::new("."));
        scene.meshes.insert(
            "Prop_Hyperion.Meshes.HyperionContainerDoor".into(),
            synthetic_box_mesh([-8.0, -60.0, 0.0], [8.0, 60.0, 180.0]),
        );

        let solid_door = ExportKey { level: 0, export: 10 };
        let debris_door = ExportKey { level: 0, export: 11 };

        for (key, name, x) in [
            (solid_door, "InterpActor_SolidDoor", 200.0),
            (debris_door, "InterpActor_TrashBit", 600.0),
        ] {
            scene.placements.insert(
                key,
                Placement {
                    path: format!("TheWorld.PersistentLevel.{name}.StaticMeshComponent_0"),
                    owner_class: "Engine.InterpActor".into(),
                    mesh: "Prop_Hyperion.Meshes.HyperionContainerDoor".into(),
                    pose: attached_pose([x, 0.0, 0.0]),
                    hidden: HiddenFlags::default(),
                    materials: Vec::new(),
                },
            );
        }

        let mut sources = DetMap::new();
        sources.insert(solid_door, 7);
        // `debris_door` intentionally has NO entry in `placement_sources` (non-colliding debris).
        let collision = LevelCollision::from_world(CollisionWorld::new(Vec::new()), sources);

        let mut state = DoorsState::from_scene(&scene, &collision);
        assert_eq!(state.len(), 1);
        assert_eq!(state.doors()[0].key, solid_door);
        assert_eq!(state.doors()[0].collision_source, Some(7));
        assert!(
            !state.is_player_interactive(0) && !state.shows_locked_prompt(0),
            "colliding HyperionContainerDoor must default to non-interactive scripted door"
        );
        assert_eq!(state.try_toggle_index(0), None);
        assert_eq!(
            state.update_aim(&collision.world, [50.0, 0.0, 90.0], Rotator::default()),
            None
        );
    }

    #[test]
    fn widened_interp_center_pad_attaches_door_face_sign_inset_but_rejects_static_offset_sign() {
        let mut scene = Scene::empty("SynthSign_P", SceneAssets::new("."));
        scene.meshes.insert(
            "Prop_Town.Meshes.NewHavenDoor".into(),
            synthetic_box_mesh([-10.0, -8.0, 0.0], [170.0, 8.0, 210.0]),
        );
        scene.meshes.insert(
            "Prop_Signs.Meshes.GenericSign_02".into(),
            synthetic_box_mesh([-20.0, -2.0, -15.0], [20.0, 2.0, 15.0]),
        );

        let door_key = ExportKey { level: 0, export: 1 };
        let interp_sign_key = ExportKey { level: 0, export: 2 };
        let static_sign_key = ExportKey { level: 0, export: 3 };

        scene.placements.insert(
            door_key,
            Placement {
                path: "TheWorld.PersistentLevel.InterpActor_Door.StaticMeshComponent_0".into(),
                owner_class: "Engine.InterpActor".into(),
                mesh: "Prop_Town.Meshes.NewHavenDoor".into(),
                pose: attached_pose([0.0, 0.0, 0.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        // Mounted on the door face at Y = 25.0 (17.0 uu outside door face Y = 8.0; within 24.0 uu pad).
        scene.placements.insert(
            interp_sign_key,
            Placement {
                path: "TheWorld.PersistentLevel.InterpActor_Sign.StaticMeshComponent_0".into(),
                owner_class: "Engine.InterpActor".into(),
                mesh: "Prop_Signs.Meshes.GenericSign_02".into(),
                pose: attached_pose([80.0, 25.0, 120.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        // Same offset as a StaticMeshActor must NOT attach because static CENTER_PAD_UU stays 4.0.
        scene.placements.insert(
            static_sign_key,
            Placement {
                path: "TheWorld.PersistentLevel.StaticMeshActor_Sign.StaticMeshComponent_0".into(),
                owner_class: "Engine.StaticMeshActor".into(),
                mesh: "Prop_Signs.Meshes.GenericSign_02".into(),
                pose: attached_pose([80.0, -25.0, 120.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );

        let collision = LevelCollision::from_world(CollisionWorld::new(Vec::new()), DetMap::new());
        let state = DoorsState::from_scene(&scene, &collision);
        assert_eq!(state.len(), 1);
        assert_eq!(state.doors()[0].attachments.len(), 1);
        assert_eq!(state.doors()[0].attachments[0].key, interp_sign_key);
    }

    #[test]
    fn extract_generic_button_slots_pairs_red_and_green_bulbs_by_owner_and_origin() {
        let mut scene = Scene::empty("SynthButtons_P", SceneAssets::new("."));
        let r1 = ExportKey { level: 0, export: -1 };
        let g1 = ExportKey { level: 0, export: -2 };
        let r2 = ExportKey { level: 0, export: -3 };
        let g2 = ExportKey { level: 0, export: -4 };
        let unpaired_r = ExportKey { level: 0, export: -5 };
        let hidden_g = ExportKey { level: 0, export: -6 };

        // Pair 1: shared WIO owner path.
        scene.placements.insert(
            r1,
            Placement {
                path: "TheWorld.PersistentLevel.WillowInteractiveObject_0.Comp_Red".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Switches.Meshes.ButtonRed".into(),
                pose: attached_pose([100.0, 200.0, 50.0]),
                hidden: HiddenFlags::default(),
                materials: vec![Some("Prop_Switches.Mati_Button_RedGlow".into())],
            },
        );
        scene.placements.insert(
            g1,
            Placement {
                path: "TheWorld.PersistentLevel.WillowInteractiveObject_0.Comp_Green".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Switches.Meshes.ButtonGreen".into(),
                pose: attached_pose([100.0, 200.0, 50.0]),
                hidden: HiddenFlags::default(),
                materials: vec![Some("Prop_Switches.Mati_Button_GreenGlow".into())],
            },
        );
        // Pair 2: distinct actor names sharing the same origin (within 16 uu).
        scene.placements.insert(
            r2,
            Placement {
                path: "TheWorld.PersistentLevel.SwitchA_Red.Comp_0".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Switches.Meshes.ButtonRed".into(),
                pose: attached_pose([500.0, 100.0, 80.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        scene.placements.insert(
            g2,
            Placement {
                path: "TheWorld.PersistentLevel.SwitchA_Green.Comp_0".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Switches.Meshes.ButtonGreen".into(),
                pose: attached_pose([502.0, 100.0, 80.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        // Unpaired red bulb + hidden green bulb at same origin must NOT pair.
        scene.placements.insert(
            unpaired_r,
            Placement {
                path: "TheWorld.PersistentLevel.WillowInteractiveObject_2.Comp_Red".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Switches.Meshes.ButtonRed".into(),
                pose: attached_pose([900.0, 0.0, 0.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        scene.placements.insert(
            hidden_g,
            Placement {
                path: "TheWorld.PersistentLevel.WillowInteractiveObject_2.Comp_Green".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Switches.Meshes.ButtonGreen".into(),
                pose: attached_pose([900.0, 0.0, 0.0]),
                hidden: HiddenFlags {
                    hidden_game: true,
                    owner_hidden: false,
                },
                materials: Vec::new(),
            },
        );

        let slots = extract_generic_button_slots(&scene);
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].red_key, r1);
        assert_eq!(slots[0].green_key, g1);
        assert_eq!(slots[0].red_rest_affine.translation, [100.0, 200.0, 50.0]);
        assert_eq!(slots[0].green_rest_affine.translation, [100.0, 200.0, 50.0]);
        assert_eq!(slots[1].red_key, r2);
        assert_eq!(slots[1].green_key, g2);
        assert_eq!(slots[1].red_rest_affine.translation, [500.0, 100.0, 80.0]);
        assert_eq!(slots[1].green_rest_affine.translation, [502.0, 100.0, 80.0]);
    }

    #[test]
    fn southern_shelf_and_sanctuary_doors_build_while_flash_menu_background_and_giant_walls_exclude() {
        let mut scene = Scene::empty("SynthShelfSancDoors_P", SceneAssets::new("."));

        // Synthetic local bounds matching the real door/gate classes (zero real map coordinates).
        let door_cases: &[(&str, &str, [f32; 3], [f32; 3], [f32; 3], &str)] = &[
            (
                "InterpActor_CorrugatedHoles",
                "prop_gates.Meshes.CorrugatedGateHoles",
                [-720.0, -30.0, -235.0],
                [710.0, 50.0, 310.0],
                [1000.0, 0.0, 0.0],
                "Gate",
            ),
            (
                "InterpActor_CorrugatedMed",
                "prop_gates.Meshes.CorrugatedGateMed",
                [-455.0, -30.0, -235.0],
                [455.0, 35.0, 310.0],
                [2500.0, 0.0, 0.0],
                "Gate",
            ),
            (
                "InterpActor_FlyntGateDestroyed",
                "prop_gates.Meshes.FlyntMainGateDestroyed",
                [-20.0, -295.0, 0.0],
                [765.0, 205.0, 760.0],
                [4000.0, 0.0, 0.0],
                "Gate",
            ),
            (
                "InterpActor_BugLongDoor",
                "prop_doors.BugBuildingsLongDoor",
                [-510.0, -125.0, 0.0],
                [510.0, -5.0, 325.0],
                [5500.0, 0.0, 0.0],
                "Door",
            ),
            (
                "InterpActor_13",
                "prop_doors.Meshes.BanditDoorVar2Door",
                [-2.0, -20.0, 0.0],
                [145.0, 8.0, 225.0],
                [7000.0, 0.0, 0.0],
                "Door",
            ),
            (
                "InterpActor_42",
                "Env_Interlude.Mesh.GarageDoor",
                [-320.0, 60.0, -50.0],
                [320.0, 72.0, 446.0],
                [8500.0, 0.0, 0.0],
                "Garage Door",
            ),
            (
                "InterpActor_5",
                "prop_doors.Meshes.GenericDoor",
                [-3.0, -20.0, 0.0],
                [150.0, 20.0, 223.0],
                [10000.0, 0.0, 0.0],
                "Door",
            ),
            (
                "InterpActor_6",
                "Prop_Jail.Meshes.CellBarsSliding",
                [-150.0, -12.0, 0.0],
                [6.0, 0.0, 300.0],
                [11500.0, 0.0, 0.0],
                "Cell Gate",
            ),
        ];

        for (i, (actor, mesh, lmin, lmax, loc, _expected_name)) in door_cases.iter().enumerate() {
            scene.meshes.insert((*mesh).into(), synthetic_box_mesh(*lmin, *lmax));
            let placement = Placement {
                path: format!("TheWorld.PersistentLevel.{actor}.StaticMeshComponent_0"),
                owner_class: "Engine.InterpActor".into(),
                mesh: (*mesh).into(),
                pose: attached_pose(*loc),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            };
            assert!(
                is_door_candidate(&placement),
                "{mesh} ({actor}) must pass is_door_candidate"
            );
            scene.placements.insert(
                ExportKey {
                    level: 0,
                    export: (i as i32) + 1,
                },
                placement,
            );
        }

        // Strictly excluded: `FX_Shared_Mesh.Meshes.FlashMenuBackground` (even with "Door" in path!).
        scene.meshes.insert(
            "FX_Shared_Mesh.Meshes.FlashMenuBackground".into(),
            synthetic_box_mesh([-95.0, -1.0, -60.0], [95.0, 1.0, 60.0]),
        );
        let flash_menu_placement = Placement {
            path: "TheWorld.PersistentLevel.InterpActor_DoorMenuBackdrop.StaticMeshComponent_0"
                .into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "FX_Shared_Mesh.Meshes.FlashMenuBackground".into(),
            pose: attached_pose([13000.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        };
        assert!(
            !is_door_candidate(&flash_menu_placement),
            "FX_Shared_Mesh.Meshes.FlashMenuBackground must be strictly excluded"
        );
        scene
            .placements
            .insert(ExportKey { level: 0, export: 90 }, flash_menu_placement);

        // Strictly excluded: giant > 1600 uu wall/gate mover stays out of door discovery.
        scene.meshes.insert(
            "Prop_Walls.Meshes.GiantFortressGateWall".into(),
            synthetic_box_mesh([-1100.0, -40.0, 0.0], [1100.0, 40.0, 900.0]),
        );
        scene.placements.insert(
            ExportKey { level: 0, export: 91 },
            Placement {
                path: "TheWorld.PersistentLevel.InterpActor_GiantWall.StaticMeshComponent_0".into(),
                owner_class: "Engine.InterpActor".into(),
                mesh: "Prop_Walls.Meshes.GiantFortressGateWall".into(),
                pose: attached_pose([15000.0, 0.0, 0.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );

        let collision = LevelCollision::from_world(CollisionWorld::new(Vec::new()), DetMap::new());
        let state = DoorsState::from_scene(&scene, &collision);
        assert_eq!(
            state.len(),
            door_cases.len(),
            "all 8 Southern Shelf & Sanctuary doors/gates must build while FlashMenuBackground & giant wall exclude"
        );
        assert!(
            state
                .doors()
                .iter()
                .all(|d| !d.mesh.to_ascii_lowercase().contains("flashmenubackground"))
        );

        for (i, (_actor, mesh, _lmin, _lmax, _loc, expected_name)) in door_cases.iter().enumerate() {
            let key = ExportKey {
                level: 0,
                export: (i as i32) + 1,
            };
            let door = state
                .doors()
                .iter()
                .find(|d| d.key == key)
                .unwrap_or_else(|| panic!("expected built door for {mesh}"));
            assert_eq!(door.display_name, *expected_name);
            assert!(
                door.world_matrix_at(1.0)
                    .iter()
                    .flatten()
                    .all(|v| v.is_finite()),
                "{mesh} open matrix must stay finite"
            );
            assert_ne!(
                door.world_matrix_at(1.0),
                door.world_matrix_at(0.0),
                "{mesh} must visibly animate when opened"
            );
        }

        // Verify BugBuildingsLongDoor retracts downward and CellBarsSliding slides laterally.
        let bug_long = state
            .doors()
            .iter()
            .find(|d| d.mesh.contains("BugBuildingsLongDoor"))
            .unwrap();
        assert!(
            matches!(bug_long.motion, DoorMotion::Slide { delta_local } if delta_local[2] < -100.0)
        );
        let cell_bars = state
            .doors()
            .iter()
            .find(|d| d.mesh.contains("CellBarsSliding"))
            .unwrap();
        assert!(
            matches!(cell_bars.motion, DoorMotion::Slide { delta_local } if delta_local[0].abs() > 100.0 && delta_local[2].abs() < 1e-4)
        );
    }

    #[test]
    fn extract_southern_shelf_lever_slots_pairs_generic_switch_and_floor_lever_handles() {
        let mut scene = Scene::empty("SynthLevers_P", SceneAssets::new("."));
        let sw_handle = ExportKey { level: 0, export: -10 };
        let sw_base = ExportKey { level: 0, export: -11 };
        let fl_handle = ExportKey { level: 0, export: -12 };
        let fl_base = ExportKey { level: 0, export: -13 };
        let solo_handle = ExportKey { level: 0, export: -14 };
        let hidden_handle = ExportKey { level: 0, export: -15 };

        // 1. GenericSwitch paired by shared WIO owner path.
        scene.placements.insert(
            sw_handle,
            Placement {
                path: "TheWorld.PersistentLevel.WillowInteractiveObject_7.Comp_Handle".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Switches.Meshes.SwitchHandle".into(),
                pose: attached_pose([200.0, 100.0, 80.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        scene.placements.insert(
            sw_base,
            Placement {
                path: "TheWorld.PersistentLevel.WillowInteractiveObject_7.Comp_Base".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Switches.Meshes.SwitchBase".into(),
                pose: attached_pose([200.0, 102.0, 85.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );

        // 2. GenericFloorLever (`BrewstersElevator` / Liar's Berg) paired by proximity fallback (~41 uu).
        scene.placements.insert(
            fl_handle,
            Placement {
                path: "TheWorld.PersistentLevel.BrewstersLeverHandle.Comp_0".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Levers.Meshes.LeverHandle".into(),
                pose: attached_pose([602.0, 230.0, 127.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        scene.placements.insert(
            fl_base,
            Placement {
                path: "TheWorld.PersistentLevel.BrewstersLeverBox.Comp_0".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Levers.Meshes.LeverBox".into(),
                pose: attached_pose([600.0, 200.0, 100.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );

        // 3. Standalone SwitchHandle InterpActor (no SwitchBase) still extracts cleanly.
        scene.placements.insert(
            solo_handle,
            Placement {
                path: "TheWorld.PersistentLevel.InterpActor_41.StaticMeshComponent_0".into(),
                owner_class: "Engine.InterpActor".into(),
                mesh: "Prop_Switches.Meshes.SwitchHandle".into(),
                pose: attached_pose([950.0, 0.0, 60.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );

        // 4. Hidden LeverHandle must be skipped.
        scene.placements.insert(
            hidden_handle,
            Placement {
                path: "TheWorld.PersistentLevel.HiddenLever.Comp_0".into(),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: "Prop_Levers.Meshes.LeverHandle".into(),
                pose: attached_pose([1200.0, 0.0, 60.0]),
                hidden: HiddenFlags {
                    hidden_game: true,
                    owner_hidden: false,
                },
                materials: Vec::new(),
            },
        );

        let slots = extract_southern_shelf_lever_slots(&scene);
        assert_eq!(slots.len(), 3);

        let sw = slots.iter().find(|s| s.handle_key == sw_handle).unwrap();
        assert_eq!(sw.kind, SouthernShelfLeverKind::GenericSwitch);
        assert_eq!(sw.base_key, Some(sw_base));

        let fl = slots.iter().find(|s| s.handle_key == fl_handle).unwrap();
        assert_eq!(fl.kind, SouthernShelfLeverKind::GenericFloorLever);
        assert_eq!(fl.base_key, Some(fl_base));

        let solo = slots.iter().find(|s| s.handle_key == solo_handle).unwrap();
        assert_eq!(solo.kind, SouthernShelfLeverKind::GenericSwitch);
        assert_eq!(solo.base_key, None);

        // Emitted DoorTransformUpdate animates handle rotation cleanly and stays finite.
        let rest_u = fl.handle_transform_update(false);
        let thrown_u = fl.handle_transform_update(true);
        assert_eq!(rest_u.key, fl_handle);
        assert_eq!(thrown_u.key, fl_handle);
        assert_ne!(rest_u.world_matrix, thrown_u.world_matrix);
        assert!(thrown_u.world_matrix.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn power_breaker_button_emissive_and_visual_state_toggle_ready_green_vs_flipped_red() {
        // Standalone helper returns bloom-ready emerald green (ready) vs crimson red (flipped).
        let ready_rgb = button_emissive_rgb(false);
        let flipped_rgb = button_emissive_rgb(true);
        assert_eq!(ready_rgb, [0.18, 2.2, 0.35]);
        assert_eq!(flipped_rgb, [2.0, 0.14, 0.10]);
        assert!(ready_rgb[1] > 1.0 && ready_rgb[1] > ready_rgb[0] && ready_rgb[1] > ready_rgb[2]);
        assert!(
            flipped_rgb[0] > 1.0
                && flipped_rgb[0] > flipped_rgb[1]
                && flipped_rgb[0] > flipped_rgb[2]
        );

        let slot = GenericButtonSlot {
            red_key: ExportKey { level: 0, export: -101 },
            green_key: ExportKey { level: 0, export: -102 },
            red_rest_affine: Affine {
                rows: Affine::IDENTITY.rows,
                translation: [100.0, 200.0, 50.0],
            },
            green_rest_affine: Affine {
                rows: Affine::IDENTITY.rows,
                translation: [100.0, 200.0, 50.0],
            },
        };

        let ready_vis = slot.visual_state(false);
        assert!(ready_vis.is_ready());
        assert!(!ready_vis.is_flipped());
        assert_eq!(ready_vis.active_key, slot.green_key);
        assert_eq!(ready_vis.hidden_key, slot.red_key);
        assert_eq!(ready_vis.emissive_rgb, GENERIC_BUTTON_READY_EMISSIVE_RGB);

        let flipped_vis = slot.visual_state(true);
        assert!(flipped_vis.is_flipped());
        assert!(!flipped_vis.is_ready());
        assert_eq!(flipped_vis.active_key, slot.red_key);
        assert_eq!(flipped_vis.hidden_key, slot.green_key);
        assert_eq!(flipped_vis.emissive_rgb, GENERIC_BUTTON_FLIPPED_EMISSIVE_RGB);

        // Bulb transform updates swap green-visible -> red-visible with finite matrices.
        let ready_upds = slot.bulb_transform_updates(false);
        assert_eq!(ready_upds[0].key, slot.red_key);
        assert_eq!(ready_upds[1].key, slot.green_key);
        assert_eq!(ready_upds[0].world_matrix[0][0], 0.0);
        assert_ne!(ready_upds[1].world_matrix[0][0], 0.0);

        let flipped_upds = slot.bulb_transform_updates(true);
        assert_ne!(flipped_upds[0].world_matrix[0][0], 0.0);
        assert_eq!(flipped_upds[1].world_matrix[0][0], 0.0);
        assert!(
            flipped_upds
                .iter()
                .all(|u| u.world_matrix.iter().flatten().all(|v| v.is_finite()))
        );

        // StoryInteractable::power_switch_emissive_rgb tracks Ready -> Activated and returns None
        // for non-switch interactables.
        let mut breaker = StoryInteractable::power_switch(
            "synth_breaker",
            "Breaker",
            [100.0, 200.0, 50.0],
            Some("synth_gate".to_string()),
        );
        assert_eq!(breaker.power_switch_emissive_rgb(), Some([0.18, 2.2, 0.35]));
        breaker.state = StoryInteractableState::Activated;
        assert_eq!(breaker.power_switch_emissive_rgb(), Some([2.0, 0.14, 0.10]));

        let pickup = StoryInteractable::story_pickup(
            "synth_pickup",
            "Core",
            [120.0, 200.0, 50.0],
            None,
        );
        assert_eq!(pickup.power_switch_emissive_rgb(), None);
    }

    #[test]
    fn non_interactive_story_doors_suppress_player_toggle_keep_locked_prompt_and_reject_prop_meshes() {
        let empty_world = CollisionWorld::new(Vec::new());
        let eye = [50.0, 0.0, 100.0];

        let locked_story = super::story_tests::synthetic_story_door(
            201,
            "Front Door",
            200.0,
            "glacial_front_door",
            DoorLockState::LockedByStory {
                reason: "Wait for Claptrap".to_string(),
            },
        );
        let mut unbound_house = super::story_tests::synthetic_story_door(
            202,
            "Door",
            200.0,
            "",
            DoorLockState::Unlocked,
        );
        unbound_house.story_tag = None;
        unbound_house.rest_affine.translation = [200.0, 600.0, 0.0];
        let (u_min, u_max) = transform_aabb(
            unbound_house.local_min,
            unbound_house.local_max,
            &unbound_house.rest_affine,
        );
        unbound_house.world_min = u_min;
        unbound_house.world_max = u_max;
        unbound_house.rest_world_min = u_min;
        unbound_house.rest_world_max = u_max;

        let boulder = super::story_tests::synthetic_story_door(
            203,
            "Boulder",
            200.0,
            "crevasse_boulder",
            DoorLockState::LockedByStory {
                reason: "Blocked".to_string(),
            },
        );

        let mut doors = DoorsState::from_doors(vec![locked_story, unbound_house, boulder]);
        assert!(doors.is_player_interactive(0));
        assert!(doors.is_player_interactive(1));

        // Applying story-map non-interactive policy disables `[E]` on all doors, keeps `[LOCKED]`
        // ONLY on story-tagged non-Boulder doors while locked, and hides unbound/Boulder prompts.
        doors.set_story_doors_non_interactive();
        assert!(!doors.is_player_interactive(0) && doors.shows_locked_prompt(0));
        assert!(!doors.is_player_interactive(1) && !doors.shows_locked_prompt(1));
        assert!(!doors.is_player_interactive(2) && !doors.shows_locked_prompt(2));

        // Aiming at locked story door shows `[LOCKED]`, but pressing `[E]` returns `None`.
        let locked_prompt = doors.update_aim(&empty_world, eye, Rotator::default());
        assert_eq!(locked_prompt.as_deref(), Some("[LOCKED] Wait for Claptrap"));
        assert_eq!(doors.try_toggle_aimed(), None);
        assert_eq!(doors.try_toggle_index(0), None);
        assert_eq!(doors.doors()[0].phase, DoorPhase::Closed);

        // Aiming at unbound unlocked house door produces NO `[E] Open` prompt and cannot toggle.
        assert_eq!(
            doors.update_aim(&empty_world, [50.0, 650.0, 100.0], Rotator::default()),
            None
        );
        assert_eq!(doors.try_toggle_index(1), None);

        // Story unlock + `set_open_by_tag` still drives the non-interactive door cleanly, and once
        // unlocked the player sees NO `[E] Close` prompt and cannot re-close Claptrap's door.
        assert_eq!(doors.unlock_by_tag("glacial_front_door"), 1);
        assert_eq!(doors.update_aim(&empty_world, eye, Rotator::default()), None);
        assert_eq!(
            doors.set_open_by_tag("glacial_front_door", true),
            vec![DoorAudioCue::Open]
        );
        assert!(doors.doors()[0].phase.is_open_or_opening());
        assert_eq!(doors.try_toggle_index(0), None);

        // `set_player_interactive_by_tag` and `set_all_player_interactive` toggle policy cleanly.
        doors.set_player_interactive_by_tag("glacial_front_door", true, true);
        assert!(doors.is_player_interactive(0));
        assert_eq!(
            doors.update_aim(&empty_world, eye, Rotator::default()).as_deref(),
            Some("[E] Close Front Door")
        );
        doors.set_all_player_interactive(false);
        assert!(!doors.is_player_interactive(0));
        assert_eq!(doors.active_prompt(), None);

        // Candidate discovery rejects `DropshipDoorBottom` and `CorrugatePanel_03` (false `"gate"`
        // substring) while keeping `DropshipDoorFront`.
        let make_placement = |mesh: &str| Placement {
            path: "TheWorld.PersistentLevel.InterpActor_Test.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: mesh.into(),
            pose: attached_pose([0.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        };
        assert!(is_door_candidate(&make_placement("Prop_Ship.Meshes.DropshipDoorFront")));
        assert!(!is_door_candidate(&make_placement("Prop_Ship.Meshes.DropshipDoorBottom")));
        assert!(!is_door_candidate(&make_placement("Prop_Metal.Meshes.CorrugatePanel_03")));

        // Claptrap's scripted `DoggyDoor` defaults to `KismetScripted` (non-player-interactive
        // even without cooked Kismet packages) and opens solely via scripted tag commands.
        let mut doggy = super::story_tests::synthetic_story_door(
            204,
            "Door",
            200.0,
            "glacial_doggy_door",
            DoorLockState::LockedByStory {
                reason: "Follow Claptrap".to_string(),
            },
        );
        doggy.mesh = "Prop_Doors.Meshes.DoggyDoor".to_string();
        assert_eq!(
            classify_door_interactivity(&doggy),
            DoorInteractivityClass::KismetScripted
        );
        let mut doggy_state = DoorsState::from_doors(vec![doggy]);
        assert!(!doggy_state.is_player_interactive(0));
        assert_eq!(doggy_state.try_toggle_index(0), None);
        assert_eq!(doggy_state.unlock_by_tag("glacial_doggy_door"), 1);
        assert_eq!(doggy_state.try_toggle_index(0), None);
        assert_eq!(
            doggy_state.set_open_by_tag("glacial_doggy_door", true),
            vec![DoorAudioCue::Open]
        );
        assert!(doggy_state.doors()[0].phase.is_open_or_opening());
    }

    #[test]
    fn liars_berg_fuse_box_auto_opens_powered_barrier_and_elevator_doors_discover_vertically() {
        // 1. Seeded `liars_berg_fuse_box` defaults `auto_open_door = true` and opens its
        //    non-interactive `PoweredBarrier` door automatically upon destruction (no softlock!).
        let shelf = seed_early_game_story_interactables("SouthernShelf_P");
        let seeded_fuse = shelf
            .get_by_id("liars_berg_fuse_box")
            .expect("liars_berg_fuse_box seeded");
        assert!(seeded_fuse.auto_open_door);
        assert_eq!(
            seeded_fuse.target_door_tag.as_deref(),
            Some("liars_berg_barrier")
        );

        let barrier = super::story_tests::synthetic_story_door(
            301,
            "Electric Barrier Gate",
            500.0,
            "liars_berg_barrier",
            DoorLockState::PoweredBarrier {
                fuse_box_id: "liars_berg_fuse_box".to_string(),
                active: true,
            },
        );
        let mut doors = DoorsState::from_doors(vec![barrier]);
        doors.set_story_doors_non_interactive();
        assert!(doors.doors()[0].is_locked());
        assert_eq!(doors.doors()[0].phase, DoorPhase::Closed);

        let fuse_box = StoryInteractable::destructible_fuse_box(
            "liars_berg_fuse_box",
            "Electric Fence Fuse Box",
            [200.0, 0.0, 120.0],
            100.0,
            Some("liars_berg_barrier".to_string()),
        );
        assert!(fuse_box.auto_open_door);
        let mut story = StoryInteractablesState::from_items(vec![fuse_box]);
        let ev = story
            .apply_damage("liars_berg_fuse_box", 120.0)
            .expect("lethal damage destroys fuse box");
        let cues = apply_events_to_doors(&[ev], &mut doors);
        assert_eq!(cues, vec![DoorAudioCue::Open]);
        assert!(!doors.doors()[0].is_locked());
        assert!(
            doors.doors()[0].phase.is_open_or_opening(),
            "non-interactive powered barrier must auto-open when fuse box is destroyed"
        );

        // 2. Elevator/lift `InterpActor`s discover as vertical-sliding `"Elevator"` doors while
        //    excluding frames and forklifts.
        let make_placement = |mesh: &str| Placement {
            path: "TheWorld.PersistentLevel.InterpActor_Elev.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: mesh.into(),
            pose: attached_pose([0.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        };
        assert!(is_door_candidate(&make_placement(
            "Prop_Ship.Meshes.FlyntShipElevator"
        )));
        assert!(is_door_candidate(&make_placement(
            "Prop_Lift.Meshes.BrewstersElevator"
        )));
        assert!(!is_door_candidate(&make_placement(
            "Prop_Lift.Meshes.ElevatorFrame"
        )));
        assert!(!is_door_candidate(&make_placement(
            "Prop_Industrial.Meshes.Forklift"
        )));
        assert_eq!(
            derive_door_display_name("Prop_Ship.Meshes.FlyntShipElevator"),
            "Elevator"
        );
        let motion = infer_door_motion(
            "Prop_Ship.Meshes.FlyntShipElevator",
            [-120.0, -120.0, 0.0],
            [120.0, 120.0, 200.0],
            &Affine::IDENTITY,
        );
        assert!(
            matches!(motion, DoorMotion::Slide { delta_local } if delta_local[2] > 100.0),
            "elevator door motion must slide vertically along +Z, got {motion:?}"
        );
    }

    #[test]
    fn p5_12_door_interactivity_classification_kismet_ownership_and_initially_open() {
        use ow_assets::scene::SceneLevel;
        use ow_package::testkit::{Export, PackageBuilder};

        // 1. Verify mesh-level classification across all DoorInteractivityClass variants.
        let make_door_with_mesh = |export: i32, mesh: &str, name: &str, x: f64| -> Door {
            let mut d = super::story_tests::synthetic_story_door(
                export,
                name,
                x,
                "",
                DoorLockState::Unlocked,
            );
            d.story_tag = None;
            d.mesh = mesh.to_string();
            d
        };
        assert_eq!(
            classify_door_interactivity(&make_door_with_mesh(
                1,
                "Prop_Doors.Meshes.MetalDoor_01",
                "Door",
                100.0,
            )),
            DoorInteractivityClass::PlayerUsable
        );
        assert_eq!(
            classify_door_interactivity(&make_door_with_mesh(
                2,
                "Prop_Doors.Meshes.CellBarsSliding",
                "Door",
                200.0,
            )),
            DoorInteractivityClass::PlayerUsable
        );
        assert_eq!(
            classify_door_interactivity(&make_door_with_mesh(
                3,
                "Prop_Ship.Meshes.FlyntShipElevator",
                "Elevator",
                300.0,
            )),
            DoorInteractivityClass::Elevator
        );
        assert_eq!(
            classify_door_interactivity(&make_door_with_mesh(
                4,
                "Prop_Platforms.Meshes.PanelHousePlatform",
                "Elevator",
                400.0,
            )),
            DoorInteractivityClass::Elevator
        );
        for gate_mesh in [
            "Prop_Gates.Meshes.CorrugatedGateHoles",
            "Prop_Gates.Meshes.FlyntMainGate",
            "Prop_Doors.Meshes.BugBuildingsDoor",
            "Prop_Dropship.Meshes.DropshipDoorFront",
            "Prop_Containers.Meshes.HyperionContainerDoor",
        ] {
            assert_eq!(
                classify_door_interactivity(&make_door_with_mesh(5, gate_mesh, "Gate", 500.0)),
                DoorInteractivityClass::SwitchOrPowerGate,
                "{gate_mesh:?} must classify as SwitchOrPowerGate"
            );
        }
        assert_eq!(
            classify_door_interactivity(&make_door_with_mesh(
                6,
                "Prop_Rocks.Meshes.SlateBoulder_02",
                "Boulder",
                600.0,
            )),
            DoorInteractivityClass::NonInteractive
        );
        assert_eq!(
            classify_door_interactivity(&make_door_with_mesh(
                7,
                "Prop_Bank.Meshes.Vault",
                "Vault",
                700.0,
            )),
            DoorInteractivityClass::NonInteractive
        );

        // 2. Build a synthetic level package with 5 `Engine.InterpActor` door actors:
        //    - InterpActor_0: owned by `Engine.SeqVar_Object.ObjValue` -> KismetScripted
        //    - InterpActor_1: owned by `Engine.SeqVar_ObjectList.ObjList` -> KismetScripted
        //    - InterpActor_2: `bCanBeUsedByPlayer = false` -> NonInteractive
        //    - InterpActor_3: unreferenced, `bCanBeUsedByPlayer = true`, `bIsInitiallyOpen = true`
        //                     -> PlayerUsable + starts DoorPhase::Open (progress == 1.0)
        //    - InterpActor_4: unreferenced colliding MetalDoor_01 -> PlayerUsable + starts Closed
        let mut b = PackageBuilder::new_empty();
        let eng_pkg = b.add_import("Core", "Package", 0, "Engine");
        let cls_interp = b.add_import("Core", "Class", eng_pkg, "InterpActor");
        let cls_smc = b.add_import("Core", "Class", eng_pkg, "StaticMeshComponent");
        let cls_svo = b.add_import("Core", "Class", eng_pkg, "SeqVar_Object");
        let cls_svol = b.add_import("Core", "Class", eng_pkg, "SeqVar_ObjectList");

        let mut actor_body_plain = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        actor_body_plain.extend(b.none());

        let make_smc = |b: &mut PackageBuilder, name: &str, owner: i32| -> i32 {
            let mut ex = Export::new(cls_smc, name, b.none());
            ex.outer = owner;
            b.add_export_with(ex)
        };

        let ia0 = b.add_export_with(Export::new(cls_interp, "InterpActor_0", actor_body_plain.clone()));
        let smc0 = make_smc(&mut b, "StaticMeshComponent_0", ia0);

        let ia1 = b.add_export_with(Export::new(cls_interp, "InterpActor_1", actor_body_plain.clone()));
        let smc1 = make_smc(&mut b, "StaticMeshComponent_1", ia1);

        let mut ia2_body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        ia2_body.extend(b.bool_tag("bCanBeUsedByPlayer", false));
        ia2_body.extend(b.none());
        let ia2 = b.add_export_with(Export::new(cls_interp, "InterpActor_2", ia2_body));
        let smc2 = make_smc(&mut b, "StaticMeshComponent_2", ia2);

        let mut ia3_body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        ia3_body.extend(b.bool_tag("bCanBeUsedByPlayer", true));
        ia3_body.extend(b.bool_tag("bIsInitiallyOpen", true));
        ia3_body.extend(b.none());
        let ia3 = b.add_export_with(Export::new(cls_interp, "InterpActor_3", ia3_body));
        let smc3 = make_smc(&mut b, "StaticMeshComponent_3", ia3);

        let ia4 = b.add_export_with(Export::new(cls_interp, "InterpActor_4", actor_body_plain));
        let smc4 = make_smc(&mut b, "StaticMeshComponent_4", ia4);

        // Kismet `SeqVar_Object` referencing `ia0`.
        let mut svo_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        svo_body.extend(b.object_tag("ObjValue", ia0));
        svo_body.extend(b.none());
        let _ = b.add_export_with(Export::new(cls_svo, "SeqVar_Object_0", svo_body));

        // Kismet `SeqVar_ObjectList` referencing `ia1`.
        let mut svol_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        svol_body.extend(b.array_tag("ObjList", 1, &ia1.to_le_bytes()));
        svol_body.extend(b.none());
        let _ = b.add_export_with(Export::new(cls_svol, "SeqVar_ObjectList_0", svol_body));

        let pkg_bytes = b.build();
        let tmp_dir = std::env::temp_dir().join(format!(
            "ow_host_p5_12_doors_test_{:?}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).expect("create temp dir");
        let upk_path = tmp_dir.join("SynthDoorsKismet_Dynamic.upk");
        std::fs::write(&upk_path, &pkg_bytes).expect("write synthetic upk");

        let mut scene = Scene::empty("SynthDoorsKismet", SceneAssets::new(tmp_dir.clone()));
        scene.levels.push(SceneLevel {
            name: "SynthDoorsKismet_Dynamic".to_string(),
            package: 0,
        });
        let door_mesh = "SynthProps.Meshes.MetalDoor_01";
        scene.meshes.insert(
            door_mesh.to_string(),
            synthetic_box_mesh([-8.0, -50.0, 0.0], [8.0, 50.0, 200.0]),
        );

        let mut brushes = Vec::new();
        let mut sources = DetMap::new();
        for (slot, &smc) in [smc0, smc1, smc2, smc3, smc4].iter().enumerate() {
            let x = 200.0 + (slot as f32) * 400.0;
            let key = ExportKey { level: 0, export: smc };
            scene.placements.insert(
                key,
                Placement {
                    path: format!("TheWorld.PersistentLevel.InterpActor_{slot}.StaticMeshComponent_{slot}"),
                    owner_class: "Engine.InterpActor".to_string(),
                    mesh: door_mesh.to_string(),
                    pose: attached_pose([x, 0.0, 0.0]),
                    hidden: HiddenFlags::default(),
                    materials: Vec::new(),
                },
            );
            let src_id = 100 + slot as u32;
            let x64 = f64::from(x);
            brushes.push(
                Brush::from_hull(
                    &[
                        [x64 - 8.0, -50.0, 0.0],
                        [x64 + 8.0, -50.0, 0.0],
                        [x64 - 8.0, 50.0, 0.0],
                        [x64 - 8.0, -50.0, 200.0],
                    ],
                    &[],
                    src_id,
                )
                .unwrap(),
            );
            sources.insert(key, src_id);
        }
        let collision = LevelCollision::from_world(CollisionWorld::new(brushes), sources);

        let mut state = DoorsState::from_scene(&scene, &collision);
        let _ = std::fs::remove_dir_all(&tmp_dir);

        assert_eq!(state.len(), 5);
        let idx_for = |exp: i32| -> usize {
            state
                .doors()
                .iter()
                .position(|d| d.key.export == exp)
                .expect("door export present")
        };
        let i0 = idx_for(smc0);
        let i1 = idx_for(smc1);
        let i2 = idx_for(smc2);
        let i3 = idx_for(smc3);
        let i4 = idx_for(smc4);

        assert_eq!(state.door_interactivity_class(i0), Some(DoorInteractivityClass::KismetScripted));
        assert!(!state.is_player_interactive(i0));
        assert_eq!(state.try_toggle_index(i0), None, "Kismet SeqVar_Object door must refuse [E]");
        assert_eq!(state.set_open_index(i0, true), Some(DoorAudioCue::Open), "Kismet remote open still works");

        assert_eq!(state.door_interactivity_class(i1), Some(DoorInteractivityClass::KismetScripted));
        assert!(!state.is_player_interactive(i1));
        assert_eq!(state.try_toggle_index(i1), None, "Kismet SeqVar_ObjectList door must refuse [E]");

        assert_eq!(state.door_interactivity_class(i2), Some(DoorInteractivityClass::NonInteractive));
        assert!(!state.is_player_interactive(i2));
        assert_eq!(state.try_toggle_index(i2), None, "bCanBeUsedByPlayer=false door must refuse [E]");

        assert_eq!(state.door_interactivity_class(i3), Some(DoorInteractivityClass::PlayerUsable));
        assert!(state.is_player_interactive(i3));
        assert_eq!(state.doors()[i3].phase, DoorPhase::Open, "bIsInitiallyOpen=true door starts open");
        assert_eq!(state.doors()[i3].progress, 1.0);
        assert_eq!(state.try_toggle_index(i3), Some(DoorToggleOutcome::Closed));

        assert_eq!(state.door_interactivity_class(i4), Some(DoorInteractivityClass::PlayerUsable));
        assert!(state.is_player_interactive(i4));
        assert_eq!(state.doors()[i4].phase, DoorPhase::Closed);
        assert_eq!(state.try_toggle_index(i4), Some(DoorToggleOutcome::Opened));

        // Explicit `set_can_be_used_by_player(i4, false)` immediately revokes player `[E]` use.
        state.set_can_be_used_by_player(i4, false);
        assert_eq!(state.door_interactivity_class(i4), Some(DoorInteractivityClass::NonInteractive));
        assert!(!state.is_player_interactive(i4));
        assert_eq!(state.try_toggle_index(i4), None);

        // Aiming at Kismet-scripted `i1` suppresses any `[E] Open` prompt.
        let i1_x = 200.0 + 400.0;
        let prompt_i1 = state.update_aim(
            &collision.world,
            [i1_x - 100.0, 0.0, 90.0],
            Rotator::new(0, 0, 0),
        );
        assert_eq!(prompt_i1, None, "Kismet-owned door must never show [E] Open prompt");
    }

    #[test]
    fn w6_13_cross_sublevel_kismet_attached_toggle_and_closed_collision_audit() {
        use ow_assets::scene::SceneLevel;
        use ow_package::testkit::{Export, PackageBuilder};

        // Synthetic 3-sublevel map verifying:
        // 1. `SynthMulti_P`: declares `LevelStreamingKismet` -> `SynthMulti_SubDoors` &
        //    `SynthMulti_SubKismet`, and owns an UNREFERENCED `InterpActor_0` (`MetalDoor_01`).
        //    Even though `SynthMulti_SubDoors` ALSO has an `InterpActor_0` that IS Kismet-owned,
        //    `SynthMulti_P:InterpActor_0` must stay `PlayerUsable` (zero false cross-sublevel
        //    name collisions!).
        // 2. `SynthMulti_SubDoors`:
        //    - `InterpActor_0` (`MetalDoor_01`): declared via `SeqVar_Object(VarName="CrossGate")`
        //      and consumed by `SeqVar_Named(FindVarName="CrossGate")` inside `SynthMulti_SubKismet`
        //      (a sublevel with ZERO doors!) -> `KismetScripted`, closed, solid collision, no `[E]`.
        //    - `InterpActor_1` (`MetalDoor_01`): `Base = InterpActor_9` (parent mover targeted by
        //      `SeqAct_Interp`) -> inherits `KismetScripted`, closed, solid collision, no `[E]`.
        //    - `InterpActor_2` (`MetalDoor_01`): targeted directly by `SeqAct_Toggle.Targets` ->
        //      `KismetScripted`, closed, solid collision, no `[E]`.
        //    - `InterpActor_3` (`MetalDoor_01`): unreferenced + `bIsInitiallyOpen = true` ->
        //      `PlayerUsable`, starts `DoorPhase::Open`, `progress = 1.0`, `collision_enabled = false`,
        //      and refreshed open world bounds (`world_min != rest_world_min`).
        //    - `InterpActor_4` (`HyperionContainerDoor`): colliding -> `SwitchOrPowerGate`,
        //      vertical `DoorMotion::Slide`, `player_interactive = false`, strictly closed
        //      (`progress = 0.0`, `collision_enabled = true`).
        // 3. `SynthMulti_SubKismet`: ZERO doors, holds `SeqAct_Interp` -> `SeqVar_Named("CrossGate")`.
        let tmp_dir = std::env::temp_dir().join(format!(
            "ow_host_w6_13_multi_sublevel_doors_{:?}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).expect("create temp dir");

        let make_smc = |b: &mut PackageBuilder, cls_smc: i32, name: &str, owner: i32| -> i32 {
            let mut ex = Export::new(cls_smc, name, b.none());
            ex.outer = owner;
            b.add_export_with(ex)
        };

        // --- Package 1: SynthMulti_P.upk ---
        let p_smc0 = {
            let mut b = PackageBuilder::new_empty();
            let eng = b.add_import("Core", "Package", 0, "Engine");
            let cls_ia = b.add_import("Core", "Class", eng, "InterpActor");
            let cls_smc = b.add_import("Core", "Class", eng, "StaticMeshComponent");
            let cls_ls = b.add_import("Core", "Class", eng, "LevelStreamingKismet");

            let mut plain = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            plain.extend(b.none());
            let ia0 = b.add_export_with(Export::new(cls_ia, "InterpActor_0", plain));
            let smc0 = make_smc(&mut b, cls_smc, "StaticMeshComponent_0", ia0);

            for (i, sub) in ["SynthMulti_SubDoors", "SynthMulti_SubKismet"]
                .iter()
                .enumerate()
            {
                let mut ls_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
                ls_body.extend(b.name_tag("PackageName", sub));
                ls_body.extend(b.none());
                b.add_export_with(Export::new(
                    cls_ls,
                    &format!("LevelStreamingKismet_{i}"),
                    ls_body,
                ));
            }
            std::fs::write(tmp_dir.join("SynthMulti_P.upk"), b.build()).expect("write P");
            smc0
        };

        // --- Package 2: SynthMulti_SubDoors.upk ---
        let (d_smc0, d_smc1, d_smc2, d_smc3, d_smc4) = {
            let mut b = PackageBuilder::new_empty();
            let eng = b.add_import("Core", "Package", 0, "Engine");
            let cls_ia = b.add_import("Core", "Class", eng, "InterpActor");
            let cls_smc = b.add_import("Core", "Class", eng, "StaticMeshComponent");
            let cls_svo = b.add_import("Core", "Class", eng, "SeqVar_Object");
            let cls_interp = b.add_import("Core", "Class", eng, "SeqAct_Interp");
            let cls_toggle = b.add_import("Core", "Class", eng, "SeqAct_Toggle");

            let mut plain = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            plain.extend(b.none());

            // InterpActor_0: named cross-sublevel gate.
            let ia0 = b.add_export_with(Export::new(cls_ia, "InterpActor_0", plain.clone()));
            let smc0 = make_smc(&mut b, cls_smc, "StaticMeshComponent_0", ia0);

            // Parent mover InterpActor_9 + child gate InterpActor_1 (`Base = ia9`).
            let ia9 = b.add_export_with(Export::new(cls_ia, "InterpActor_9", plain.clone()));
            let mut ia1_body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            ia1_body.extend(b.object_tag("Base", ia9));
            ia1_body.extend(b.none());
            let ia1 = b.add_export_with(Export::new(cls_ia, "InterpActor_1", ia1_body));
            let smc1 = make_smc(&mut b, cls_smc, "StaticMeshComponent_1", ia1);

            // InterpActor_2: targeted directly by `SeqAct_Toggle.Targets`.
            let ia2 = b.add_export_with(Export::new(cls_ia, "InterpActor_2", plain.clone()));
            let smc2 = make_smc(&mut b, cls_smc, "StaticMeshComponent_2", ia2);

            // InterpActor_3: unreferenced + `bIsInitiallyOpen = true`.
            let mut ia3_body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            ia3_body.extend(b.bool_tag("bIsInitiallyOpen", true));
            ia3_body.extend(b.none());
            let ia3 = b.add_export_with(Export::new(cls_ia, "InterpActor_3", ia3_body));
            let smc3 = make_smc(&mut b, cls_smc, "StaticMeshComponent_3", ia3);

            // InterpActor_4: HyperionContainerDoor.
            let ia4 = b.add_export_with(Export::new(cls_ia, "InterpActor_4", plain));
            let smc4 = make_smc(&mut b, cls_smc, "StaticMeshComponent_4", ia4);

            // `SeqVar_Object` naming `ia0` as `"CrossGate"` (consumed in `SynthMulti_SubKismet`).
            let mut svo0 = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            svo0.extend(b.name_tag("VarName", "CrossGate"));
            svo0.extend(b.object_tag("ObjValue", ia0));
            svo0.extend(b.none());
            let _ = b.add_export_with(Export::new(cls_svo, "SeqVar_Object_Cross", svo0));

            // `SeqAct_Interp` targeting parent mover `ia9` directly via `VariableLinks`.
            let mut vlink = Vec::new();
            vlink.extend(b.str_tag("LinkDesc", "ParentMover"));
            vlink.extend(b.array_tag("LinkedVariables", 1, &ia9.to_le_bytes()));
            vlink.extend(b.none());
            let mut interp_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            interp_body.extend(b.array_tag("VariableLinks", 1, &vlink));
            interp_body.extend(b.none());
            let _ = b.add_export_with(Export::new(cls_interp, "SeqAct_Interp_Parent", interp_body));

            // `SeqAct_Toggle` targeting `ia2` via `Targets`.
            let mut tog_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            tog_body.extend(b.array_tag("Targets", 1, &ia2.to_le_bytes()));
            tog_body.extend(b.none());
            let _ = b.add_export_with(Export::new(cls_toggle, "SeqAct_Toggle_0", tog_body));

            std::fs::write(tmp_dir.join("SynthMulti_SubDoors.upk"), b.build())
                .expect("write SubDoors");
            (smc0, smc1, smc2, smc3, smc4)
        };

        // --- Package 3: SynthMulti_SubKismet.upk (ZERO doors, holds cross-level SeqVar_Named) ---
        {
            let mut b = PackageBuilder::new_empty();
            let eng = b.add_import("Core", "Package", 0, "Engine");
            let cls_svn = b.add_import("Core", "Class", eng, "SeqVar_Named");
            let cls_interp = b.add_import("Core", "Class", eng, "SeqAct_Interp");

            let mut svn_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            svn_body.extend(b.name_tag("FindVarName", "CrossGate"));
            svn_body.extend(b.none());
            let svn = b.add_export_with(Export::new(cls_svn, "SeqVar_Named_0", svn_body));

            let mut vlink = Vec::new();
            vlink.extend(b.str_tag("LinkDesc", "CrossDoor"));
            vlink.extend(b.array_tag("LinkedVariables", 1, &svn.to_le_bytes()));
            vlink.extend(b.none());
            let mut interp_body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            interp_body.extend(b.array_tag("VariableLinks", 1, &vlink));
            interp_body.extend(b.none());
            let _ = b.add_export_with(Export::new(cls_interp, "SeqAct_Interp_Cross", interp_body));

            std::fs::write(tmp_dir.join("SynthMulti_SubKismet.upk"), b.build())
                .expect("write SubKismet");
        }

        let mut scene = Scene::empty("SynthMulti_P", SceneAssets::new(tmp_dir.clone()));
        scene.levels.push(SceneLevel {
            name: "SynthMulti_P".to_string(),
            package: 0,
        });
        scene.levels.push(SceneLevel {
            name: "SynthMulti_SubDoors".to_string(),
            package: 1,
        });

        let metal_mesh = "SynthProps.Meshes.MetalDoor_01";
        let container_mesh = "Prop_Containers.Meshes.HyperionContainerDoor";
        scene.meshes.insert(
            metal_mesh.to_string(),
            synthetic_box_mesh([-8.0, -50.0, 0.0], [8.0, 50.0, 200.0]),
        );
        scene.meshes.insert(
            container_mesh.to_string(),
            synthetic_box_mesh([-12.0, -120.0, 0.0], [12.0, 120.0, 380.0]),
        );

        let entries: [(u32, i32, &str, &str, f32); 6] = [
            (0, p_smc0, "TheWorld.PersistentLevel.InterpActor_0.StaticMeshComponent_0", metal_mesh, 200.0),
            (1, d_smc0, "TheWorld.PersistentLevel.InterpActor_0.StaticMeshComponent_0", metal_mesh, 700.0),
            (1, d_smc1, "TheWorld.PersistentLevel.InterpActor_1.StaticMeshComponent_1", metal_mesh, 1200.0),
            (1, d_smc2, "TheWorld.PersistentLevel.InterpActor_2.StaticMeshComponent_2", metal_mesh, 1700.0),
            (1, d_smc3, "TheWorld.PersistentLevel.InterpActor_3.StaticMeshComponent_3", metal_mesh, 2200.0),
            (1, d_smc4, "TheWorld.PersistentLevel.InterpActor_4.StaticMeshComponent_4", container_mesh, 2700.0),
        ];

        let mut brushes = Vec::new();
        let mut sources = DetMap::new();
        for (slot, &(lvl, exp, path, mesh, x)) in entries.iter().enumerate() {
            let key = ExportKey { level: lvl, export: exp };
            scene.placements.insert(
                key,
                Placement {
                    path: path.to_string(),
                    owner_class: "Engine.InterpActor".to_string(),
                    mesh: mesh.to_string(),
                    pose: attached_pose([x, 0.0, 0.0]),
                    hidden: HiddenFlags::default(),
                    materials: Vec::new(),
                },
            );
            let src_id = 500 + slot as u32;
            let x64 = f64::from(x);
            brushes.push(
                Brush::from_hull(
                    &[
                        [x64 - 8.0, -50.0, 0.0],
                        [x64 + 8.0, -50.0, 0.0],
                        [x64 - 8.0, 50.0, 0.0],
                        [x64 - 8.0, -50.0, 200.0],
                    ],
                    &[],
                    src_id,
                )
                .unwrap(),
            );
            sources.insert(key, src_id);
        }
        let collision = LevelCollision::from_world(CollisionWorld::new(brushes), sources);

        let mut state = DoorsState::from_scene(&scene, &collision);
        let _ = std::fs::remove_dir_all(&tmp_dir);

        assert_eq!(state.len(), 6);
        let idx_for = |lvl: u32, exp: i32| -> usize {
            state
                .doors()
                .iter()
                .position(|d| d.key == ExportKey { level: lvl, export: exp })
                .expect("expected door")
        };
        let i_p0 = idx_for(0, p_smc0);
        let i_d0 = idx_for(1, d_smc0);
        let i_d1 = idx_for(1, d_smc1);
        let i_d2 = idx_for(1, d_smc2);
        let i_d3 = idx_for(1, d_smc3);
        let i_d4 = idx_for(1, d_smc4);

        // 1. Unreferenced `SynthMulti_P:InterpActor_0` must NOT collide with `SubDoors:InterpActor_0`.
        assert_eq!(state.door_interactivity_class(i_p0), Some(DoorInteractivityClass::PlayerUsable));
        assert!(state.is_player_interactive(i_p0));
        assert_eq!(state.doors()[i_p0].phase, DoorPhase::Closed);
        assert_eq!(state.doors()[i_p0].progress, 0.0);
        assert!(state.doors()[i_p0].collision_enabled);

        // 2. Cross-sublevel `SeqVar_Named` door -> KismetScripted, strictly closed & solid.
        assert_eq!(state.door_interactivity_class(i_d0), Some(DoorInteractivityClass::KismetScripted));
        assert!(!state.is_player_interactive(i_d0));
        assert_eq!(state.doors()[i_d0].phase, DoorPhase::Closed);
        assert_eq!(state.doors()[i_d0].progress, 0.0);
        assert!(state.doors()[i_d0].collision_enabled);
        assert_eq!(state.try_toggle_index(i_d0), None);

        // 3. `Base`-attached child of Kismet parent mover -> KismetScripted, strictly closed & solid.
        assert_eq!(state.door_interactivity_class(i_d1), Some(DoorInteractivityClass::KismetScripted));
        assert!(!state.is_player_interactive(i_d1));
        assert_eq!(state.doors()[i_d1].phase, DoorPhase::Closed);
        assert!(state.doors()[i_d1].collision_enabled);
        assert_eq!(state.try_toggle_index(i_d1), None);

        // 4. `SeqAct_Toggle.Targets` door -> KismetScripted, strictly closed & solid.
        assert_eq!(state.door_interactivity_class(i_d2), Some(DoorInteractivityClass::KismetScripted));
        assert!(!state.is_player_interactive(i_d2));
        assert_eq!(state.doors()[i_d2].phase, DoorPhase::Closed);
        assert!(state.doors()[i_d2].collision_enabled);
        assert_eq!(state.try_toggle_index(i_d2), None);

        // 5. Cooked `bIsInitiallyOpen = true` -> Open, progress 1.0, collision disabled, bounds refreshed.
        assert_eq!(state.door_interactivity_class(i_d3), Some(DoorInteractivityClass::PlayerUsable));
        assert_eq!(state.doors()[i_d3].phase, DoorPhase::Open);
        assert_eq!(state.doors()[i_d3].progress, 1.0);
        assert!(!state.doors()[i_d3].collision_enabled);
        assert_ne!(state.doors()[i_d3].world_min, state.doors()[i_d3].rest_world_min);

        // 6. `HyperionContainerDoor` -> SwitchOrPowerGate, vertical Slide, no `[E]`, strictly closed & solid.
        assert_eq!(
            state.door_interactivity_class(i_d4),
            Some(DoorInteractivityClass::SwitchOrPowerGate)
        );
        assert!(!state.is_player_interactive(i_d4));
        assert_eq!(state.doors()[i_d4].phase, DoorPhase::Closed);
        assert_eq!(state.doors()[i_d4].progress, 0.0);
        assert!(state.doors()[i_d4].collision_enabled);
        assert!(
            matches!(state.doors()[i_d4].motion, DoorMotion::Slide { delta_local } if delta_local[2] > 200.0),
            "HyperionContainerDoor must slide cleanly vertically instead of hinging sideways: {:?}",
            state.doors()[i_d4].motion
        );
        assert_eq!(
            state.update_aim(&collision.world, [2600.0, 0.0, 100.0], Rotator::default()),
            None,
            "HyperionContainerDoor must never surface [E] Open"
        );
        assert_eq!(state.try_toggle_index(i_d4), None);
        assert_eq!(
            state.set_open_index(i_d4, true),
            Some(DoorAudioCue::Open),
            "Kismet/story remote command must still open HyperionContainerDoor"
        );
    }

    #[test]
    #[ignore = "needs installed Borderlands 2 CookedPCConsole"]
    fn w6_13_four_map_cooked_door_ownership_and_kismet_audit() {
        use std::collections::{BTreeMap, BTreeSet};
        use std::path::PathBuf;

        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("BL2_DIR"))
            .or_else(|| std::env::var_os("OW_GAME_DIR"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let Ok(install) = crate::find_install(&root) else {
            eprintln!("Skipping 4-map audit: BL2 install not found at {}", root.display());
            return;
        };

        struct AuditArrayTyper;
        impl props::ArrayTyper for AuditArrayTyper {
            fn element(
                &self,
                scope: &props::ArrayScope<'_>,
                property: &str,
            ) -> Option<props::ElementType> {
                match property {
                    "ObjList"
                    | "Targets"
                    | "Attached"
                    | "GeneratedEvents"
                    | "InterpGroups"
                    | "InterpTracks" => Some(props::ElementType::Object),
                    "VariableLinks" => Some(props::ElementType::Struct("SeqVarLink".to_string())),
                    "LinkedVariables" if scope.owner == "SeqVarLink" => {
                        Some(props::ElementType::Object)
                    }
                    "Points" if scope.owner == "InterpCurveVector" => {
                        Some(props::ElementType::Struct("InterpCurvePointVector".to_string()))
                    }
                    _ => None,
                }
            }
        }

        let read_entries = |pkg: &Package, idx: i32, actor_first: bool| -> Vec<props::PropEntry> {
            let prefixes = if actor_first {
                [
                    PropertyPrefix::PlacedActor.bytes(),
                    PropertyPrefix::Ordinary.bytes(),
                    PropertyPrefix::Component.bytes(),
                ]
            } else {
                [
                    PropertyPrefix::Ordinary.bytes(),
                    PropertyPrefix::PlacedActor.bytes(),
                    PropertyPrefix::Component.bytes(),
                ]
            };
            for pref in prefixes {
                if let Ok(s) = props::read_tagged(pkg, idx, pref, &AuditArrayTyper) {
                    return s.entries;
                }
                if let Ok(s) = props::read_tagged(pkg, idx, pref, &NoArrayTypes) {
                    return s.entries;
                }
            }
            Vec::new()
        };

        let prop_str = |entries: &[props::PropEntry], name: &str| -> Option<String> {
            entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(name))
                .and_then(|e| match &e.value {
                    PropValue::Str(s) if !s.is_empty() => Some(s.clone()),
                    PropValue::Name(s) if !s.is_empty() && !s.eq_ignore_ascii_case("None") => {
                        Some(s.clone())
                    }
                    PropValue::Enum(s) if !s.is_empty() => Some(s.clone()),
                    _ => None,
                })
        };
        let prop_bool = |entries: &[props::PropEntry], name: &str| -> Option<bool> {
            entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(name))
                .and_then(|e| match &e.value {
                    PropValue::Bool(b) => Some(*b),
                    _ => None,
                })
        };
        let prop_obj = |entries: &[props::PropEntry], name: &str| -> Option<i32> {
            entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(name))
                .and_then(|e| match &e.value {
                    PropValue::Object(r) if *r != 0 => Some(*r),
                    _ => None,
                })
        };
        let prop_float = |entries: &[props::PropEntry], name: &str| -> Option<f32> {
            entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(name))
                .and_then(|e| match &e.value {
                    PropValue::Float(f) if f.is_finite() => Some(*f),
                    _ => None,
                })
        };

        for map_stem in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
            let (resolved_name, map_file) =
                ow_assets::movement::sanctuary::resolve_map(&install.cooked, map_stem)
                    .expect("resolve map");
            let loaded = ow_assets::movement::sanctuary::load_for_play_at(
                &install.cooked,
                &resolved_name,
                map_file.as_deref(),
            )
            .expect("load_for_play_at");

            let level_names: Vec<String> =
                loaded.scene.levels.iter().map(|l| l.name.clone()).collect();
            println!(
                "\n================================================================================"
            );
            println!(
                "MAP AUDIT: {map_stem} (levels={}: {level_names:?})",
                level_names.len()
            );
            println!(
                "================================================================================"
            );

            // Load EVERY sublevel package in scene.levels + transitive LevelStreaming* packages.
            let mut pkg_queue: Vec<String> = level_names.clone();
            let mut seen_stems: BTreeSet<String> = BTreeSet::new();
            let mut pkgs: Vec<(String, std::sync::Arc<Package>)> = Vec::new();
            let mut cursor = 0usize;
            while cursor < pkg_queue.len() {
                let raw = pkg_queue[cursor].clone();
                cursor += 1;
                let base = raw.trim().strip_suffix(".upk").unwrap_or(raw.trim());
                let stem_low = base.to_ascii_lowercase();
                if !seen_stems.insert(stem_low) {
                    continue;
                }
                let upk_name = format!("{base}.upk");
                let resolved = ow_core::install::resolve(&install.cooked, &upk_name)
                    .ok()
                    .flatten()
                    .or_else(|| {
                        let p = install.cooked.join(&upk_name);
                        p.is_file().then_some(p)
                    });
                let Some(path) = resolved else {
                    continue;
                };
                let Ok(pkg) = Package::load(&path) else {
                    continue;
                };
                for idx in 1..=(pkg.exports.len() as i32) {
                    let Ok(obj) = pkg.object(idx) else { continue };
                    let Ok(cls) = pkg.path_of(obj.class) else { continue };
                    if cls.rsplit('.').next().is_some_and(|l| l.starts_with("LevelStreaming")) {
                        let ents = read_entries(&pkg, idx, false);
                        if let Some(sub) = prop_str(&ents, "PackageName") {
                            pkg_queue.push(sub);
                        }
                    }
                }
                pkgs.push((base.to_string(), pkg));
            }

            // Aggregate Kismet refs keyed by (pkg_name_low, actor_path_low) AND by actor_path_low.
            let mut kismet_refs_by_actor: BTreeMap<(String, String), BTreeSet<String>> =
                BTreeMap::new();
            let mut used_events_by_actor: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
            let mut interp_actors_meta: BTreeMap<(String, String), String> = BTreeMap::new();
            let mut wio_doorlike: Vec<String> = Vec::new();

            for (pkg_name, pkg) in &pkgs {
                let pkg_low = pkg_name.to_ascii_lowercase();
                // Pre-index SeqVar_Object / SeqVar_ObjectList targets inside this package.
                let mut var_targets: BTreeMap<i32, Vec<String>> = BTreeMap::new();
                let mut var_by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();

                for idx in 1..=(pkg.exports.len() as i32) {
                    let Ok(obj) = pkg.object(idx) else { continue };
                    let Ok(cls) = pkg.path_of(obj.class) else { continue };
                    let leaf = cls.rsplit('.').next().unwrap_or(&cls);
                    if leaf == "SeqVar_Object" {
                        let ents = read_entries(pkg, idx, false);
                        let vname = prop_str(&ents, "VarName");
                        if let Some(t) = prop_obj(&ents, "ObjValue")
                            && let Ok(tpath) = pkg.path_of(t)
                        {
                            let tl = tpath.to_ascii_lowercase();
                            var_targets.entry(idx).or_default().push(tl.clone());
                            if let Some(vn) = vname {
                                var_by_name
                                    .entry(vn.to_ascii_lowercase())
                                    .or_default()
                                    .push(tl.clone());
                            }
                            let label = format!("{pkg_name}:SeqVar_Object({})", obj.name);
                            kismet_refs_by_actor
                                .entry((pkg_low.clone(), tl.clone()))
                                .or_default()
                                .insert(label.clone());
                            if t < 0 {
                                kismet_refs_by_actor
                                    .entry(("*".to_string(), tl))
                                    .or_default()
                                    .insert(label);
                            }
                        }
                    } else if leaf == "SeqVar_ObjectList" {
                        let ents = read_entries(pkg, idx, false);
                        let vname = prop_str(&ents, "VarName");
                        for e in &ents {
                            if e.name.eq_ignore_ascii_case("ObjList")
                                && let PropValue::Array(items) = &e.value
                            {
                                for item in items {
                                    if let PropValue::Object(t) = *item
                                        && t != 0
                                        && let Ok(tpath) = pkg.path_of(t)
                                    {
                                        let tl = tpath.to_ascii_lowercase();
                                        var_targets.entry(idx).or_default().push(tl.clone());
                                        if let Some(ref vn) = vname {
                                            var_by_name
                                                .entry(vn.to_ascii_lowercase())
                                                .or_default()
                                                .push(tl.clone());
                                        }
                                        let label =
                                            format!("{pkg_name}:SeqVar_ObjectList({})", obj.name);
                                        kismet_refs_by_actor
                                            .entry((pkg_low.clone(), tl.clone()))
                                            .or_default()
                                            .insert(label.clone());
                                        if t < 0 {
                                            kismet_refs_by_actor
                                                .entry(("*".to_string(), tl))
                                                .or_default()
                                                .insert(label);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Second pass: SeqAct_*, SeqEvent_*, InterpActor, WillowInteractiveObject.
                for idx in 1..=(pkg.exports.len() as i32) {
                    let Ok(obj) = pkg.object(idx) else { continue };
                    let Ok(cls) = pkg.path_of(obj.class) else { continue };
                    let leaf = cls.rsplit('.').next().unwrap_or(&cls);
                    let obj_path = pkg.path_of(idx).unwrap_or_else(|_| obj.name.clone());

                    if leaf == "SeqEvent_Used" || leaf.ends_with("SeqEvent_Used") {
                        let ents = read_entries(pkg, idx, false);
                        let enabled = prop_bool(&ents, "bEnabled").unwrap_or(true);
                        let aim = prop_bool(&ents, "bAimToInteract");
                        let text = prop_str(&ents, "InteractText").unwrap_or_default();
                        if let Some(orig) = prop_obj(&ents, "Originator")
                            && let Ok(opath) = pkg.path_of(orig)
                        {
                            let ol = opath.to_ascii_lowercase();
                            let desc = format!(
                                "{pkg_name}:{leaf}({})[en={enabled},aim={aim:?},txt={text:?}]",
                                obj.name
                            );
                            used_events_by_actor
                                .entry((pkg_low.clone(), ol.clone()))
                                .or_default()
                                .push(desc.clone());
                            if orig < 0 {
                                used_events_by_actor
                                    .entry(("*".to_string(), ol))
                                    .or_default()
                                    .push(desc);
                            }
                        }
                    } else if leaf.starts_with("SeqAct_")
                        || leaf.starts_with("WillowSeqAct_")
                        || leaf.starts_with("GearboxSeqAct_")
                    {
                        let ents = read_entries(pkg, idx, false);
                        let mut linked_actors: BTreeSet<String> = BTreeSet::new();
                        let mut interp_len_str = String::new();
                        for e in &ents {
                            if e.name.eq_ignore_ascii_case("Targets")
                                && let PropValue::Array(items) = &e.value
                            {
                                for item in items {
                                    if let PropValue::Object(t) = *item
                                        && t != 0
                                        && let Ok(tp) = pkg.path_of(t)
                                    {
                                        linked_actors.insert(tp.to_ascii_lowercase());
                                    }
                                }
                            } else if e.name.eq_ignore_ascii_case("VariableLinks")
                                && let PropValue::Array(vlinks) = &e.value
                            {
                                for vl in vlinks {
                                    let PropValue::Struct { fields, .. } = vl else { continue };
                                    let desc = prop_str(fields, "LinkDesc").unwrap_or_default();
                                    for fe in fields {
                                        if fe.name.eq_ignore_ascii_case("LinkedVariables")
                                            && let PropValue::Array(lvs) = &fe.value
                                        {
                                            for lv in lvs {
                                                let PropValue::Object(vr) = *lv else { continue };
                                                if vr <= 0 {
                                                    continue;
                                                }
                                                if desc.eq_ignore_ascii_case("Data") {
                                                    let dents = read_entries(pkg, vr, false);
                                                    if let Some(len) =
                                                        prop_float(&dents, "InterpLength")
                                                    {
                                                        let fpos =
                                                            prop_float(&ents, "ForceStartPosition");
                                                        let bforce =
                                                            prop_bool(&ents, "bForceStartPos");
                                                        interp_len_str = format!(
                                                            "[len={len:?},fpos={fpos:?},bf={bforce:?}]"
                                                        );
                                                    }
                                                }
                                                if let Some(ts) = var_targets.get(&vr) {
                                                    for t in ts {
                                                        linked_actors.insert(t.clone());
                                                    }
                                                } else if let Ok(vobj) = pkg.object(vr)
                                                    && let Ok(vcls) = pkg.path_of(vobj.class)
                                                    && vcls.ends_with("SeqVar_Named")
                                                {
                                                    let vents = read_entries(pkg, vr, false);
                                                    if let Some(fnm) =
                                                        prop_str(&vents, "FindVarName")
                                                        && let Some(ts) = var_by_name
                                                            .get(&fnm.to_ascii_lowercase())
                                                    {
                                                        for t in ts {
                                                            linked_actors.insert(t.clone());
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if !linked_actors.is_empty() {
                            let tag_lbl = format!("{pkg_name}:{leaf}({}){interp_len_str}", obj.name);
                            for tl in linked_actors {
                                kismet_refs_by_actor
                                    .entry((pkg_low.clone(), tl))
                                    .or_default()
                                    .insert(tag_lbl.clone());
                            }
                        }
                    } else if cls == "Engine.InterpActor"
                        && obj_path.starts_with("TheWorld.PersistentLevel.")
                    {
                        let ents = read_entries(pkg, idx, true);
                        let tag = prop_str(&ents, "Tag");
                        let hidden = prop_bool(&ents, "bHidden");
                        let blk = prop_bool(&ents, "bBlockActors");
                        let col = prop_bool(&ents, "bCollideActors");
                        let can_use = prop_bool(&ents, "bCanBeUsedByPlayer")
                            .or_else(|| prop_bool(&ents, "bCanBeUsed"));
                        let init_open = prop_bool(&ents, "bIsInitiallyOpen");
                        let ctype = prop_str(&ents, "CollisionType");
                        let base_ref = prop_obj(&ents, "Base")
                            .and_then(|r| pkg.path_of(r).ok());
                        if let Some(ref bp) = base_ref {
                            kismet_refs_by_actor
                                .entry((pkg_low.clone(), obj_path.to_ascii_lowercase()))
                                .or_default()
                                .insert(format!("{pkg_name}:Base({bp})"));
                        }
                        for e in &ents {
                            if e.name.eq_ignore_ascii_case("Attached")
                                && let PropValue::Array(items) = &e.value
                            {
                                for item in items {
                                    if let PropValue::Object(ch) = *item
                                        && ch > 0
                                        && let Ok(chp) = pkg.path_of(ch)
                                    {
                                        kismet_refs_by_actor
                                            .entry((pkg_low.clone(), chp.to_ascii_lowercase()))
                                            .or_default()
                                            .insert(format!("{pkg_name}:AttachedTo({})", obj.name));
                                    }
                                }
                            }
                        }
                        let gen_ev_count = ents
                            .iter()
                            .find(|e| e.name.eq_ignore_ascii_case("GeneratedEvents"))
                            .and_then(|e| match &e.value {
                                PropValue::Array(a) => Some(a.len()),
                                _ => None,
                            })
                            .unwrap_or(0);
                        interp_actors_meta.insert(
                            (pkg_low.clone(), obj_path.to_ascii_lowercase()),
                            format!(
                                "tag={tag:?} hid={hidden:?} blk={blk:?} col={col:?} ctype={ctype:?} canUse={can_use:?} initOpen={init_open:?} genEv={gen_ev_count}"
                            ),
                        );
                    } else if cls == "WillowGame.WillowInteractiveObject"
                        && obj_path.starts_with("TheWorld.PersistentLevel.")
                    {
                        let ents = read_entries(pkg, idx, true);
                        let def_path = prop_obj(&ents, "InteractiveObjectDefinition")
                            .and_then(|r| pkg.path_of(r).ok())
                            .unwrap_or_default();
                        let dl = def_path.to_ascii_lowercase();
                        let door_kw = [
                            "door", "gate", "shutter", "hatch", "vault", "garage", "elevator",
                            "lift", "barrier", "switch", "lever", "button", "fuse", "blocker",
                            "cell",
                        ];
                        if door_kw.iter().any(|kw| dl.contains(kw)) {
                            let hid = prop_bool(&ents, "bHidden");
                            let can_use = prop_bool(&ents, "bCanBeUsedByPlayer")
                                .or_else(|| prop_bool(&ents, "bCanBeUsed"));
                            let init_open = prop_bool(&ents, "bIsInitiallyOpen");
                            let tag = prop_str(&ents, "Tag");
                            wio_doorlike.push(format!(
                                "  WIO[{pkg_name}] {obj_path} def={def_path} hid={hid:?} canUse={can_use:?} initOpen={init_open:?} tag={tag:?}"
                            ));
                        }
                    }
                }
            }

            let doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
            println!(
                "--- DISCOVERED DOORS ({}) via DoorsState::from_scene ---",
                doors.len()
            );
            let mut discovered_actor_paths: BTreeSet<(String, String)> = BTreeSet::new();
            let mut class_counts: BTreeMap<String, usize> = BTreeMap::new();
            for (i, d) in doors.doors().iter().enumerate() {
                let lvl_name = loaded
                    .scene
                    .levels
                    .get(d.key.level as usize)
                    .map(|l| l.name.as_str())
                    .unwrap_or("?");
                let lvl_low = lvl_name.to_ascii_lowercase();
                let actor_path = d
                    .path
                    .rsplit_once('.')
                    .map(|(a, _)| a)
                    .unwrap_or(d.path.as_str());
                let actor_low = actor_path.to_ascii_lowercase();
                discovered_actor_paths.insert((lvl_low.clone(), actor_low.clone()));
                let cls = doors.door_interactivity_class(i).unwrap();
                *class_counts.entry(format!("{cls:?}")).or_default() += 1;
                let krefs: Vec<String> = kismet_refs_by_actor
                    .get(&(lvl_low.clone(), actor_low.clone()))
                    .into_iter()
                    .flatten()
                    .chain(
                        kismet_refs_by_actor
                            .get(&("*".to_string(), actor_low.clone()))
                            .into_iter()
                            .flatten(),
                    )
                    .cloned()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let used: Vec<String> = used_events_by_actor
                    .get(&(lvl_low.clone(), actor_low.clone()))
                    .into_iter()
                    .flatten()
                    .chain(
                        used_events_by_actor
                            .get(&("*".to_string(), actor_low.clone()))
                            .into_iter()
                            .flatten(),
                    )
                    .cloned()
                    .collect();
                let meta = interp_actors_meta
                    .get(&(lvl_low, actor_low))
                    .map(String::as_str)
                    .unwrap_or("<no-meta>");
                let ext = [
                    (d.rest_world_max[0] - d.rest_world_min[0]).abs(),
                    (d.rest_world_max[1] - d.rest_world_min[1]).abs(),
                    (d.rest_world_max[2] - d.rest_world_min[2]).abs(),
                ];
                let motion_tag = match d.motion {
                    DoorMotion::Hinged { .. } => "Hinged",
                    DoorMotion::Slide { .. } => "Slide",
                };
                println!(
                    "  [{i:02}] lvl={lvl_name} actor={actor_path} mesh={} col={:?} colEn={} motion={motion_tag} class={cls:?} playerE={} showLocked={} phase={:?} prog={:?} ext={ext:?} | {meta} | kismet={krefs:?} | used={used:?}",
                    d.mesh,
                    d.collision_source,
                    d.collision_enabled,
                    doors.is_player_interactive(i),
                    doors.shows_locked_prompt(i),
                    d.phase,
                    d.progress,
                );
                // Every non-initially-open door must start strictly closed with solid collision.
                assert_eq!(d.phase, DoorPhase::Closed, "{map_stem} door {actor_path} must start Closed");
                assert_eq!(d.progress, 0.0, "{map_stem} door {actor_path} must start at progress 0.0");
                assert!(d.collision_enabled, "{map_stem} door {actor_path} must start with solid collision");
            }
            println!("  CLASS SUMMARY: {class_counts:?}");

            // Per-map strict door ownership invariants.
            let player_usable_count = class_counts.get("PlayerUsable").copied().unwrap_or(0);
            match map_stem {
                "Glacial_P" => {
                    assert_eq!(player_usable_count, 0, "Glacial_P must have 0 PlayerUsable doors");
                    let container_idx = doors
                        .doors()
                        .iter()
                        .position(|d| d.mesh.to_ascii_lowercase().contains("hyperioncontainerdoor"))
                        .expect("Glacial_P colliding HyperionContainerDoor must be discovered");
                    assert_eq!(
                        doors.door_interactivity_class(container_idx),
                        Some(DoorInteractivityClass::SwitchOrPowerGate)
                    );
                    assert!(!doors.is_player_interactive(container_idx));
                    assert!(matches!(
                        doors.doors()[container_idx].motion,
                        DoorMotion::Slide { .. }
                    ));
                    assert!(doors.doors()[container_idx].collision_source.is_some());
                }
                "SouthernShelf_P" => {
                    assert_eq!(
                        player_usable_count, 0,
                        "SouthernShelf_P InterpActor doors must all be scripted/elevator/gates"
                    );
                    assert!(
                        class_counts.get("Elevator").copied().unwrap_or(0) >= 1,
                        "SouthernShelf_P must classify Flynt ship platform as Elevator"
                    );
                }
                "Ice_P" => {
                    assert_eq!(player_usable_count, 0, "Ice_P must have 0 PlayerUsable doors");
                }
                "Sanctuary_P" => {
                    assert_eq!(
                        player_usable_count, 1,
                        "Sanctuary_P must have exactly 1 PlayerUsable InterpActor door (CellBarsSliding)"
                    );
                    let pu_idx = (0..doors.len())
                        .find(|&i| doors.is_player_interactive(i))
                        .expect("CellBarsSliding door");
                    assert!(
                        doors.doors()[pu_idx]
                            .mesh
                            .to_ascii_lowercase()
                            .contains("cellbarssliding"),
                        "only CellBarsSliding may be PlayerUsable in Sanctuary_P, got {}",
                        doors.doors()[pu_idx].mesh
                    );
                }
                _ => {}
            }

            // Print ALL other door/gate-like InterpActor placements in scene NOT in DoorsState.
            println!("--- OTHER INTERPACTOR PLACEMENTS (NOT IN DoorsState) ---");
            for (key, pl) in loaded.scene.placements.iter() {
                if pl.owner_class != "Engine.InterpActor" {
                    continue;
                }
                let lvl_name = loaded
                    .scene
                    .levels
                    .get(key.level as usize)
                    .map(|l| l.name.as_str())
                    .unwrap_or("?");
                let lvl_low = lvl_name.to_ascii_lowercase();
                let actor_path = pl
                    .path
                    .rsplit_once('.')
                    .map(|(a, _)| a)
                    .unwrap_or(pl.path.as_str());
                let actor_low = actor_path.to_ascii_lowercase();
                if discovered_actor_paths.contains(&(lvl_low.clone(), actor_low.clone())) {
                    continue;
                }
                let ml = pl.mesh.to_ascii_lowercase();
                let is_interesting = [
                    "door", "gate", "hatch", "shutter", "vault", "garage", "rollup", "cell",
                    "elevator", "lift", "platform", "boulder", "barrier", "bridge", "container",
                    "dropship", "block", "wall", "fence",
                ]
                .iter()
                .any(|kw| ml.contains(kw));
                if !is_interesting {
                    continue;
                }
                let col_src = loaded.collision.placement_source(key);
                let krefs: Vec<String> = kismet_refs_by_actor
                    .get(&(lvl_low.clone(), actor_low.clone()))
                    .into_iter()
                    .flatten()
                    .chain(
                        kismet_refs_by_actor
                            .get(&("*".to_string(), actor_low.clone()))
                            .into_iter()
                            .flatten(),
                    )
                    .cloned()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let meta = interp_actors_meta
                    .get(&(lvl_low, actor_low))
                    .map(String::as_str)
                    .unwrap_or("<no-meta>");
                println!(
                    "  SKIPPED lvl={lvl_name} actor={actor_path} mesh={} hid={} col={col_src:?} | {meta} | kismet={krefs:?}",
                    pl.mesh,
                    pl.is_hidden()
                );
            }

            println!("--- DOOR/GATE/SWITCH WILLOWINTERACTIVEOBJECTS ({}) ---", wio_doorlike.len());
            for line in &wio_doorlike {
                println!("{line}");
            }
        }
    }
}
