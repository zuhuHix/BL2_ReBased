//! Owner: lane H-AI-HOST. A **HOST STAND-IN** implementation of the AI senses seam (`ow_ai::awareness::vm::Host`,
//! adapted to `ow_ai::awareness::Senses` through `ow_ai::awareness::vm::VmSenses`), a deterministic waypoint
//! path-follower over [`crate::nav::NavLocomotion`] and H4 [`crate::movement::CollisionWorld`], and the
//! [`HostAiRuntime`] facade ready for Wave-2 `PlayWorld` / `WorldLink` wiring.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-07-01-host-ai-senses-and-locomotion.md`.
//!
//! **Host stand-in scope (UNVERIFIED in game).** None of the host rules below were read from native visibility,
//! targetable-registry, or movement code in `Borderlands2.exe`, and none have been confirmed in the running game:
//! - **Exposure / line of sight** ([`HostAiSenses`]): probes H4 `CollisionWorld::trace` with a zero-size ray from the
//!   viewer's eye (`Location.Z + eye_height`) to two vertical points on the target (eye and center/torso, collapsing
//!   to one ray when the target eye offset is effectively zero), returning `0.0`, `0.5`, or `1.0` to match the three
//!   [`ow_ai::awareness::Exposure`] tiers (`None`, `Half`, `Full`). Because H4 collision omits terrain, BSP, and
//!   per-polygon meshes not yet in `CollisionWorld`, a clear ray here is a host stand-in, not game parity.
//! - **Targetable registry** ([`HostAiSenses`]): tracks player, AI, and other targetable actors in deterministic
//!   registration order. `can_be_targeted` checks host registration, heap liveness (`!destroyed`), and optional
//!   `bDeleteMe` / `bIsDead` flags; unread native `ITargetable.CanBeTargeted` overrides are not modelled.
//! - **Waypoint path-follower** ([`PathFollower`]): verifies every new [`crate::nav::NavPath`] generation with
//!   [`crate::nav::NavPath::check_collision`] before moving, sweeps the pawn cylinder along each step through H4
//!   `CollisionWorld::trace`, updates `Location` and `Rotation` deterministically, and detects arrival, stall, and
//!   blocked states. Native `FollowPath` / `FinishPath` latent actions and `SetPawnMovementSpeed` speed tables remain
//!   unread and keep their `NotYet` guards in `ow-ai` (rule R3).
//! - **`ParityMode::Reference` invariance:** every VM-facing entry point refuses `ParityMode::Reference` write-free
//!   with `NotYet { NotRead }` (matching [`crate::nav::NavLocomotion`]), because no C++ host AI exists in `src/`.

use std::cell::RefCell;
use std::fmt;
use std::path::Path;
use std::rc::Rc;

use ow_ai::awareness::actions::{BrainReport, tick_brain_with_delta};
use ow_ai::awareness::tick::TickReport;
use ow_ai::awareness::vm::{Host, VmSenses, tick_mind};
use ow_ai::awareness::{dot_unit, facing, length, length_2d, sub};
use ow_core::num::{atan2_f64, cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::frame::{direction_to_rotator, normalize_axis};
use crate::movement::CollisionWorld;
use crate::movement::collide::{SKIN, Shape};
use crate::movement::geom::V3;
use crate::nav::{NavError, NavLocomotion, NavMap, arrived};

#[cfg(test)]
mod tests;

/// The planning record naming lane H-AI-HOST.
pub const RECORD: &str = "docs/rust-port/SLICE_RUN_PLAN.md";

/// Host stand-in default eye height above `Location.Z` (uu) when an actor declares no `BaseEyeHeight` and has no
/// registered override. Matches Maya's live `BaseEyeHeight` (`MovementParams::maya()`); UNVERIFIED for other pawns.
pub const DEFAULT_EYE_HEIGHT: f64 = 70.0;

/// Host stand-in default AI walk speed (uu/s). UNVERIFIED in game.
pub const DEFAULT_WALK_SPEED: f64 = 300.0;

/// Host stand-in default minimum horizontal progress (uu) required within [`DEFAULT_STALL_TIMEOUT`] before declaring
/// a pawn stalled. UNVERIFIED in game.
pub const DEFAULT_STALL_MIN_PROGRESS: f64 = 2.0;

/// Host stand-in default duration (seconds) without [`DEFAULT_STALL_MIN_PROGRESS`] horizontal movement before
/// declaring a pawn stalled. UNVERIFIED in game.
pub const DEFAULT_STALL_TIMEOUT: f64 = 0.75;

const RAY_SHAPE: Shape = Shape::Cylinder {
    radius: 0.0,
    half_height: 0.0,
};

/// Errors returned by host-side AI configuration and geometry helpers (outside VM calls).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum AiHostError {
    /// Non-finite or out-of-range coordinate, dimension, speed, or timeout.
    InvalidInput(&'static str),
    /// The actor is not registered with the host AI layer.
    NotRegistered(ObjRef),
    /// A navigation query or collision check failed.
    Nav(NavError),
}

impl fmt::Display for AiHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiHostError::InvalidInput(why) => write!(f, "invalid host AI input: {why}"),
            AiHostError::NotRegistered(o) => write!(f, "actor {o:?} is not registered with the host AI layer"),
            AiHostError::Nav(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AiHostError {}

impl From<NavError> for AiHostError {
    fn from(e: NavError) -> Self {
        AiHostError::Nav(e)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Senses, line-of-sight, and targetable pawn registry (HOST STAND-IN, UNVERIFIED in game)
// ---------------------------------------------------------------------------------------------------------------

/// Role of an actor registered in [`HostAiSenses`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorRole {
    Player,
    Ai,
    Other,
}

/// One registered targetable actor entry in [`HostAiSenses`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetableEntry {
    pub actor: ObjRef,
    pub role: ActorRole,
    /// Optional host override for eye height above `Location.Z` (uu). When `None`, reads `BaseEyeHeight` from the
    /// VM actor if declared, else falls back to [`HostAiSenses::default_eye_height`].
    pub eye_height: Option<f64>,
    /// Whether the host currently allows targeting this actor.
    pub targetable: bool,
}

impl TargetableEntry {
    pub fn player(actor: ObjRef) -> Self {
        Self {
            actor,
            role: ActorRole::Player,
            eye_height: None,
            targetable: true,
        }
    }

    pub fn ai(actor: ObjRef) -> Self {
        Self {
            actor,
            role: ActorRole::Ai,
            eye_height: None,
            targetable: true,
        }
    }

    pub fn other(actor: ObjRef) -> Self {
        Self {
            actor,
            role: ActorRole::Other,
            eye_height: None,
            targetable: true,
        }
    }

    pub fn with_eye_height(mut self, eye_height: f64) -> Self {
        self.eye_height = Some(eye_height);
        self
    }

    pub fn with_targetable(mut self, targetable: bool) -> Self {
        self.targetable = targetable;
        self
    }
}

/// Result of a single H4 line-of-sight ray trace.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LosResult {
    /// True when the ray neither hit a brush nor started inside one.
    pub clear: bool,
    pub start_solid: bool,
    pub fraction: f64,
    pub hit_point: V3,
    pub hit_normal: V3,
    pub brush: Option<u32>,
}

/// Distance and facing geometry between a viewer actor and a target actor, matching
/// `ow_ai::awareness::iterators::calc_distances`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetGeometry {
    pub distance_3d: f32,
    pub distance_2d: f32,
    pub distance_vertical: f32,
    pub dot_to_target: f32,
    pub dot_from_target: f32,
    pub dot_target_facing: f32,
}

/// Host stand-in implementation of [`ow_ai::awareness::vm::Host`] backed by H4 [`CollisionWorld`] and a deterministic
/// targetable actor registry (UNVERIFIED in game; module documentation).
#[derive(Debug, Clone)]
pub struct HostAiSenses {
    collision: Rc<CollisionWorld>,
    default_eye_height: f64,
    order: Vec<ObjRef>,
    entries: DetMap<ObjRef, TargetableEntry>,
}

impl HostAiSenses {
    /// Creates a new senses host backed by `collision`, using [`DEFAULT_EYE_HEIGHT`] as the fallback eye height.
    pub fn new(collision: Rc<CollisionWorld>) -> Self {
        Self {
            collision,
            default_eye_height: DEFAULT_EYE_HEIGHT,
            order: Vec::new(),
            entries: DetMap::new(),
        }
    }

    /// Creates a new senses host with a custom fallback eye height (must be finite).
    pub fn with_default_eye_height(collision: Rc<CollisionWorld>, eye_height: f64) -> Result<Self, AiHostError> {
        if !eye_height.is_finite() {
            return Err(AiHostError::InvalidInput("default eye height must be finite"));
        }
        Ok(Self {
            collision,
            default_eye_height: eye_height,
            order: Vec::new(),
            entries: DetMap::new(),
        })
    }

    pub fn collision(&self) -> &Rc<CollisionWorld> {
        &self.collision
    }

    pub fn default_eye_height(&self) -> f64 {
        self.default_eye_height
    }

    /// Registers or updates a targetable actor. Preserves original insertion order when updating an existing actor.
    pub fn register_targetable(&mut self, entry: TargetableEntry) -> Result<(), AiHostError> {
        if let Some(h) = entry.eye_height
            && !h.is_finite()
        {
            return Err(AiHostError::InvalidInput("targetable eye height must be finite"));
        }
        if !self.entries.contains_key(&entry.actor) {
            self.order.push(entry.actor);
        }
        self.entries.insert(entry.actor, entry);
        Ok(())
    }

    /// Convenience helper to register a player pawn.
    pub fn register_player(&mut self, actor: ObjRef, eye_height: Option<f64>) -> Result<(), AiHostError> {
        let mut entry = TargetableEntry::player(actor);
        entry.eye_height = eye_height;
        self.register_targetable(entry)
    }

    /// Convenience helper to register an AI pawn.
    pub fn register_ai(&mut self, actor: ObjRef, eye_height: Option<f64>) -> Result<(), AiHostError> {
        let mut entry = TargetableEntry::ai(actor);
        entry.eye_height = eye_height;
        self.register_targetable(entry)
    }

    /// Removes `actor` from the targetable registry. Returns `true` if it was present.
    pub fn unregister_targetable(&mut self, actor: ObjRef) -> bool {
        if self.entries.remove(&actor).is_some() {
            self.order.retain(|&o| o != actor);
            true
        } else {
            false
        }
    }

    /// Toggles the host targetable flag on an already-registered actor. Returns `false` if not registered.
    pub fn set_targetable(&mut self, actor: ObjRef, targetable: bool) -> bool {
        if let Some(e) = self.entries.get_mut(&actor) {
            e.targetable = targetable;
            true
        } else {
            false
        }
    }

    pub fn entry(&self, actor: ObjRef) -> Option<&TargetableEntry> {
        self.entries.get(&actor)
    }

    /// Registered actors in deterministic insertion order.
    pub fn registered_actors(&self) -> &[ObjRef] {
        &self.order
    }

    /// Registered player actors in deterministic insertion order.
    pub fn players(&self) -> Vec<ObjRef> {
        self.order
            .iter()
            .copied()
            .filter(|o| self.entries.get(o).is_some_and(|e| e.role == ActorRole::Player))
            .collect()
    }

    /// Registered AI actors in deterministic insertion order.
    pub fn ai_actors(&self) -> Vec<ObjRef> {
        self.order
            .iter()
            .copied()
            .filter(|o| self.entries.get(o).is_some_and(|e| e.role == ActorRole::Ai))
            .collect()
    }

    /// Removes registered actors whose VM heap object is destroyed or has `bDeleteMe == true`.
    /// Read-only and load-free against `vm`; refuses `ParityMode::Reference`.
    pub fn prune_destroyed(&mut self, vm: &Vm) -> Result<usize, VmError> {
        host_only(vm)?;
        let mut dead = Vec::new();
        for &actor in &self.order {
            if is_actor_destroyed_or_deleting(vm, actor)? {
                dead.push(actor);
            }
        }
        let count = dead.len();
        for actor in dead {
            self.unregister_targetable(actor);
        }
        Ok(count)
    }

    /// Traces a single zero-size line-of-sight ray through H4 [`CollisionWorld::trace`].
    pub fn line_of_sight(&self, from: V3, to: V3) -> Result<LosResult, AiHostError> {
        if !from.iter().chain(to.iter()).all(|c| c.is_finite()) {
            return Err(AiHostError::InvalidInput("line-of-sight endpoints must be finite"));
        }
        let hit = self.collision.trace(&RAY_SHAPE, from, to);
        Ok(LosResult {
            clear: !hit.blocked() && !hit.start_solid,
            start_solid: hit.start_solid,
            fraction: hit.fraction,
            hit_point: hit.end,
            hit_normal: hit.normal,
            brush: hit.brush,
        })
    }

    /// Computes host stand-in exposure (`0.0`, `0.5`, or `1.0`; UNVERIFIED in game) from `viewer_eye` to a target
    /// centered at `target_center` with vertical eye offset `target_eye_offset` (uu).
    pub fn exposure_between_points(
        &self,
        viewer_eye: V3,
        target_center: V3,
        target_eye_offset: f64,
    ) -> Result<f32, AiHostError> {
        if !viewer_eye.iter().chain(target_center.iter()).all(|c| c.is_finite()) || !target_eye_offset.is_finite() {
            return Err(AiHostError::InvalidInput("exposure query coordinates and eye offset must be finite"));
        }
        let center_clear = self.line_of_sight(viewer_eye, target_center)?.clear;
        if target_eye_offset.abs() < 1e-3 {
            return Ok(if center_clear { 1.0 } else { 0.0 });
        }
        let target_eye = [target_center[0], target_center[1], target_center[2] + target_eye_offset];
        let eye_clear = self.line_of_sight(viewer_eye, target_eye)?.clear;
        Ok(match (eye_clear, center_clear) {
            (true, true) => 1.0,
            (true, false) | (false, true) => 0.5,
            (false, false) => 0.0,
        })
    }

    /// Resolves the host stand-in eye height for `actor` (read-only, load-free): registered override, else VM
    /// `BaseEyeHeight` if declared, else [`HostAiSenses::default_eye_height`].
    fn eye_height_for(&self, vm: &Vm, actor: ObjRef) -> Result<f64, VmError> {
        if let Some(h) = self.entries.get(&actor).and_then(|e| e.eye_height) {
            return Ok(h);
        }
        if let Some((_, h)) = read_opt_finite_float(vm, actor, "BaseEyeHeight", "HostAiSenses::eye_height")? {
            return Ok(f64::from(h));
        }
        Ok(self.default_eye_height)
    }

    /// Evaluates host stand-in exposure of `target` from `viewer` on `vm` (read-only, load-free, Off-only).
    pub fn exposure_of(&self, vm: &Vm, viewer: ObjRef, target: ObjRef) -> Result<f32, VmError> {
        host_only(vm)?;
        resident(vm, viewer)?;
        resident(vm, target)?;
        let (_, _, viewer_loc) = read_location(vm, viewer, "HostAiSenses::exposure")?;
        let (_, _, target_loc) = read_location(vm, target, "HostAiSenses::exposure")?;
        let viewer_eye_h = self.eye_height_for(vm, viewer)?;
        let target_eye_h = self.eye_height_for(vm, target)?;
        let viewer_eye = [
            f64::from(viewer_loc[0]),
            f64::from(viewer_loc[1]),
            f64::from(viewer_loc[2]) + viewer_eye_h,
        ];
        let target_center = [
            f64::from(target_loc[0]),
            f64::from(target_loc[1]),
            f64::from(target_loc[2]),
        ];
        self.exposure_between_points(viewer_eye, target_center, target_eye_h)
            .map_err(|e| bad("HostAiSenses::exposure", e.to_string()))
    }

    /// True when `viewer` has any unobstructed exposure sample (`> 0.0`) to `target` through H4 collision.
    pub fn has_line_of_sight(&self, vm: &Vm, viewer: ObjRef, target: ObjRef) -> Result<bool, VmError> {
        Ok(self.exposure_of(vm, viewer, target)? > 0.0)
    }

    /// Distance and facing dot products between `viewer` and `target` on `vm` (read-only, load-free, Off-only),
    /// using the exact math of `ow_ai::awareness::iterators::calc_distances`.
    pub fn target_geometry(&self, vm: &Vm, viewer: ObjRef, target: ObjRef) -> Result<TargetGeometry, VmError> {
        host_only(vm)?;
        resident(vm, viewer)?;
        resident(vm, target)?;
        let (_, _, v_loc) = read_location(vm, viewer, "HostAiSenses::target_geometry")?;
        let (_, _, v_rot) = read_rotation(vm, viewer, "HostAiSenses::target_geometry")?;
        let (_, _, t_loc) = read_location(vm, target, "HostAiSenses::target_geometry")?;
        let (_, _, t_rot) = read_rotation(vm, target, "HostAiSenses::target_geometry")?;
        let to = sub(v_loc, t_loc);
        let back = sub(t_loc, v_loc);
        let (mine, theirs) = (facing(v_rot), facing(t_rot));
        Ok(TargetGeometry {
            distance_3d: length(to),
            distance_2d: length_2d(to),
            distance_vertical: (t_loc[2] - v_loc[2]).abs(),
            dot_to_target: dot_unit(mine, to),
            dot_from_target: dot_unit(theirs, back),
            dot_target_facing: mine[0] * theirs[0] + mine[1] * theirs[1] + mine[2] * theirs[2],
        })
    }

    /// True when `target` lies strictly inside `viewer`'s forward cosine cone (`dot_to_target > min_dot`, matching
    /// `WillowTI_CalcThreat`'s strict cone test; read-only, load-free, Off-only).
    pub fn in_view_cone(&self, vm: &Vm, viewer: ObjRef, target: ObjRef, min_dot: f32) -> Result<bool, VmError> {
        host_only(vm)?;
        if !min_dot.is_finite() {
            return Err(bad("HostAiSenses::in_view_cone", format!("min_dot must be finite, got {min_dot}")));
        }
        Ok(self.target_geometry(vm, viewer, target)?.dot_to_target > min_dot)
    }

    /// Adapts this senses host and `vm` into an [`ow_ai::awareness::Senses`] implementation via [`VmSenses`].
    pub fn as_senses<'a>(&'a mut self, vm: &'a mut Vm) -> VmSenses<'a> {
        VmSenses { vm, host: self }
    }
}

impl Host for HostAiSenses {
    fn exposure(&mut self, vm: &mut Vm, viewer: ObjRef, target: ObjRef) -> Result<f32, VmError> {
        self.exposure_of(vm, viewer, target)
    }

    fn targetables(&mut self, vm: &mut Vm) -> Result<Vec<ObjRef>, VmError> {
        host_only(vm)?;
        Ok(self.order.clone())
    }

    fn is_registered(&mut self, vm: &mut Vm, actor: ObjRef) -> Result<bool, VmError> {
        host_only(vm)?;
        Ok(self.entries.contains_key(&actor))
    }

    fn can_be_targeted(&mut self, vm: &mut Vm, actor: ObjRef) -> Result<bool, VmError> {
        host_only(vm)?;
        resident(vm, actor)?;
        if is_actor_destroyed_or_deleting(vm, actor)? {
            return Ok(false);
        }
        if let Some((_, true)) = read_opt_bool(vm, actor, "bIsDead", "HostAiSenses::can_be_targeted")? {
            return Ok(false);
        }
        Ok(self.entries.get(&actor).is_some_and(|e| e.targetable))
    }
}

/// Shared [`Host`] adapter over `Rc<RefCell<HostAiSenses>>` that holds the `RefCell` borrow only for each leaf
/// read-only query, avoiding borrow conflicts if VM script callbacks re-enter awareness natives during a brain tick.
#[derive(Debug, Clone)]
pub struct SharedHostAiSenses(pub Rc<RefCell<HostAiSenses>>);

impl Host for SharedHostAiSenses {
    fn exposure(&mut self, vm: &mut Vm, viewer: ObjRef, target: ObjRef) -> Result<f32, VmError> {
        let mut inner = self
            .0
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_host::ai::HostAiSenses"))?;
        inner.exposure(vm, viewer, target)
    }

    fn targetables(&mut self, vm: &mut Vm) -> Result<Vec<ObjRef>, VmError> {
        let mut inner = self
            .0
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_host::ai::HostAiSenses"))?;
        inner.targetables(vm)
    }

    fn is_registered(&mut self, vm: &mut Vm, actor: ObjRef) -> Result<bool, VmError> {
        let mut inner = self
            .0
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_host::ai::HostAiSenses"))?;
        inner.is_registered(vm, actor)
    }

    fn can_be_targeted(&mut self, vm: &mut Vm, actor: ObjRef) -> Result<bool, VmError> {
        let mut inner = self
            .0
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_host::ai::HostAiSenses"))?;
        inner.can_be_targeted(vm, actor)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Deterministic waypoint path-follower over NavLocomotion (HOST STAND-IN, UNVERIFIED in game)
// ---------------------------------------------------------------------------------------------------------------

/// Per-pawn parameters for the host stand-in waypoint path-follower (UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PawnMoveParams {
    /// Collision cylinder radius (uu). Must be finite and positive.
    pub radius: f64,
    /// Collision cylinder half-height (uu). Must be finite and positive.
    pub half_height: f64,
    /// Walking speed along the polyline (uu/s). Must be finite and positive.
    /// Note: `SetPawnMovementSpeed` stance-to-speed tables are unread and UNVERIFIED in game.
    pub speed: f64,
    /// Optional maximum yaw turn rate (rotator units per second). `None` faces the step direction directly.
    pub max_turn_rate: Option<f64>,
    /// Horizontal arrival tolerance at the final waypoint (uu). Must be finite and non-negative.
    pub waypoint_tolerance: f64,
    /// Minimum horizontal displacement (uu) required within `stall_timeout` seconds before declaring a stall.
    pub stall_min_progress: f64,
    /// Duration (seconds) without `stall_min_progress` movement before declaring `FollowStatus::Stalled`.
    pub stall_timeout: f64,
}

impl PawnMoveParams {
    /// Builds validated motion parameters with default host stand-in waypoint tolerance and stall thresholds.
    pub fn new(radius: f64, half_height: f64, speed: f64) -> Result<Self, AiHostError> {
        let params = Self {
            radius,
            half_height,
            speed,
            max_turn_rate: None,
            waypoint_tolerance: radius.clamp(2.0, 16.0),
            stall_min_progress: DEFAULT_STALL_MIN_PROGRESS,
            stall_timeout: DEFAULT_STALL_TIMEOUT,
        };
        params.validate()?;
        Ok(params)
    }

    pub fn with_max_turn_rate(mut self, rate: Option<f64>) -> Result<Self, AiHostError> {
        self.max_turn_rate = rate;
        self.validate()?;
        Ok(self)
    }

    pub fn with_waypoint_tolerance(mut self, tolerance: f64) -> Result<Self, AiHostError> {
        self.waypoint_tolerance = tolerance;
        self.validate()?;
        Ok(self)
    }

    pub fn with_stall_detection(mut self, min_progress: f64, timeout: f64) -> Result<Self, AiHostError> {
        self.stall_min_progress = min_progress;
        self.stall_timeout = timeout;
        self.validate()?;
        Ok(self)
    }

    pub fn validate(&self) -> Result<(), AiHostError> {
        if !self.radius.is_finite() || self.radius <= 0.0 {
            return Err(AiHostError::InvalidInput("pawn radius must be finite and > 0"));
        }
        if !self.half_height.is_finite() || self.half_height <= 0.0 {
            return Err(AiHostError::InvalidInput("pawn half_height must be finite and > 0"));
        }
        if !self.speed.is_finite() || self.speed <= 0.0 {
            return Err(AiHostError::InvalidInput("pawn speed must be finite and > 0"));
        }
        if let Some(rate) = self.max_turn_rate
            && (!rate.is_finite() || rate <= 0.0)
        {
            return Err(AiHostError::InvalidInput("max_turn_rate must be finite and > 0"));
        }
        if !self.waypoint_tolerance.is_finite() || self.waypoint_tolerance < 0.0 {
            return Err(AiHostError::InvalidInput("waypoint_tolerance must be finite and >= 0"));
        }
        if !self.stall_min_progress.is_finite() || self.stall_min_progress < 0.0 {
            return Err(AiHostError::InvalidInput("stall_min_progress must be finite and >= 0"));
        }
        if !self.stall_timeout.is_finite() || self.stall_timeout <= 0.0 {
            return Err(AiHostError::InvalidInput("stall_timeout must be finite and > 0"));
        }
        Ok(())
    }

    /// Standing cylinder lift above floor Z (`half_height + 2 * SKIN`, matching `NavPath::check_collision`).
    pub fn standing_lift(&self) -> f64 {
        self.half_height + 2.0 * SKIN
    }
}

/// Outcome of one waypoint path-follower step for an AI pawn.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FollowStatus {
    /// No active path in `NavLocomotion`, or the pawn is destroyed / `bDeleteMe`.
    Idle,
    /// Advanced along the collision-checked path; destination not yet reached.
    Following,
    /// Reached the destination of the active path.
    Arrived,
    /// Horizontal movement stayed below `stall_min_progress` for at least `stall_timeout` seconds.
    Stalled,
    /// Refused to walk because `NavPath::check_collision` or a per-step H4 cylinder sweep failed.
    Blocked { reason: String },
}

/// Per-pawn report returned by [`PathFollower::step_pawn`] and [`PathFollower::step_all`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct FollowStep {
    pub pawn: ObjRef,
    pub status: FollowStatus,
    pub location: [f32; 3],
    pub rotation: Rotator,
    /// Total 3D distance moved during this step (uu).
    pub moved: f64,
    /// Waypoint cursor index after the step (0 when idle).
    pub waypoint_index: usize,
}

#[derive(Debug, Clone)]
struct PawnTrack {
    generation: u64,
    waypoint_index: usize,
    status: FollowStatus,
    stall_anchor: [f64; 2],
    stall_elapsed: f64,
}

/// Deterministic waypoint path-follower over [`NavLocomotion`] and H4 [`CollisionWorld`] (HOST STAND-IN, UNVERIFIED in
/// game).
#[derive(Debug, Clone)]
pub struct PathFollower {
    collision: Rc<CollisionWorld>,
    order: Vec<ObjRef>,
    params: DetMap<ObjRef, PawnMoveParams>,
    tracks: DetMap<ObjRef, PawnTrack>,
}

impl PathFollower {
    pub fn new(collision: Rc<CollisionWorld>) -> Self {
        Self {
            collision,
            order: Vec::new(),
            params: DetMap::new(),
            tracks: DetMap::new(),
        }
    }

    /// Registers or updates motion parameters for `pawn`. Preserves deterministic step order when updating.
    pub fn register_pawn(&mut self, pawn: ObjRef, params: PawnMoveParams) -> Result<(), AiHostError> {
        params.validate()?;
        if !self.params.contains_key(&pawn) {
            self.order.push(pawn);
        }
        self.params.insert(pawn, params);
        self.tracks.remove(&pawn);
        Ok(())
    }

    /// Removes `pawn` from the follower. Returns `true` if it was registered.
    pub fn unregister_pawn(&mut self, pawn: ObjRef) -> bool {
        if self.params.remove(&pawn).is_some() {
            self.order.retain(|&o| o != pawn);
            self.tracks.remove(&pawn);
            true
        } else {
            false
        }
    }

    pub fn params_of(&self, pawn: ObjRef) -> Option<&PawnMoveParams> {
        self.params.get(&pawn)
    }

    pub fn status_of(&self, pawn: ObjRef) -> Option<&FollowStatus> {
        self.tracks.get(&pawn).map(|t| &t.status)
    }

    pub fn registered_pawns(&self) -> &[ObjRef] {
        &self.order
    }

    /// Clears cached collision-check and progress tracking for `pawn` so the next step re-evaluates from scratch.
    pub fn reset_pawn(&mut self, pawn: ObjRef) {
        self.tracks.remove(&pawn);
    }

    /// Steps one registered AI `pawn` by `dt` seconds along its active path in `locomotion`.
    ///
    /// Write-free and load-free on preflight: refuses `ParityMode::Reference`, invalid `dt`, unregistered pawns,
    /// unloaded/malformed `Location` or `Rotation`, and collision-unsupported routes before mutating the VM heap.
    pub fn step_pawn(
        &mut self,
        vm: &mut Vm,
        locomotion: &NavLocomotion,
        pawn: ObjRef,
        dt: f64,
    ) -> Result<FollowStep, VmError> {
        const WHAT: &str = "PathFollower::step_pawn";
        host_only(vm)?;
        if !dt.is_finite() || dt < 0.0 {
            return Err(bad(WHAT, format!("dt must be finite and >= 0, got {dt}")));
        }
        let params = *self.params.get(&pawn).ok_or_else(|| -> VmError {
            NotYet::layer_absent(
                "pawn motion parameters for host waypoint path follower",
                "ow_host::ai::PathFollower::register_pawn",
                RECORD,
            )
            .into()
        })?;

        resident(vm, pawn)?;
        let (loc_prop, cur_loc_val, cur_loc) = read_location(vm, pawn, WHAT)?;
        let (rot_prop, cur_rot_val, cur_rot) = read_rotation(vm, pawn, WHAT)?;

        if is_actor_destroyed_or_deleting(vm, pawn)? {
            self.tracks.remove(&pawn);
            return Ok(FollowStep {
                pawn,
                status: FollowStatus::Idle,
                location: cur_loc,
                rotation: cur_rot,
                moved: 0.0,
                waypoint_index: 0,
            });
        }

        let Some(path) = locomotion.path_of(pawn) else {
            self.tracks.remove(&pawn);
            return Ok(FollowStep {
                pawn,
                status: FollowStatus::Idle,
                location: cur_loc,
                rotation: cur_rot,
                moved: 0.0,
                waypoint_index: 0,
            });
        };

        if path.waypoints.is_empty() {
            self.tracks.remove(&pawn);
            return Ok(FollowStep {
                pawn,
                status: FollowStatus::Idle,
                location: cur_loc,
                rotation: cur_rot,
                moved: 0.0,
                waypoint_index: 0,
            });
        }

        let generation = locomotion.path_generation(pawn);
        let lift = params.standing_lift();
        let cur_v3 = [f64::from(cur_loc[0]), f64::from(cur_loc[1]), f64::from(cur_loc[2])];

        // Initialise or reset track state whenever a new path generation arrives.
        let need_init = self
            .tracks
            .get(&pawn)
            .is_none_or(|t| t.generation != generation);
        if need_init {
            match path.check_collision(&self.collision, params.radius, params.half_height) {
                Ok(()) => {
                    let initial_wp = if path.waypoints.len() > 1 { 1 } else { 0 };
                    self.tracks.insert(
                        pawn,
                        PawnTrack {
                            generation,
                            waypoint_index: initial_wp,
                            status: FollowStatus::Following,
                            stall_anchor: [cur_v3[0], cur_v3[1]],
                            stall_elapsed: 0.0,
                        },
                    );
                }
                Err(NavError::CollisionUnsupported(reason)) => {
                    let status = FollowStatus::Blocked {
                        reason: reason.to_string(),
                    };
                    self.tracks.insert(
                        pawn,
                        PawnTrack {
                            generation,
                            waypoint_index: 0,
                            status: status.clone(),
                            stall_anchor: [cur_v3[0], cur_v3[1]],
                            stall_elapsed: 0.0,
                        },
                    );
                    return Ok(FollowStep {
                        pawn,
                        status,
                        location: cur_loc,
                        rotation: cur_rot,
                        moved: 0.0,
                        waypoint_index: 0,
                    });
                }
                Err(NavError::NotYet(n)) => return Err(n.into()),
                Err(e) => return Err(bad(WHAT, format!("invalid path for collision check: {e}"))),
            }
        }

        let track = self
            .tracks
            .get(&pawn)
            .cloned()
            .expect("track initialized above");

        // Terminal states for this path generation do not mutate Location/Rotation further.
        match &track.status {
            FollowStatus::Arrived | FollowStatus::Blocked { .. } | FollowStatus::Stalled => {
                return Ok(FollowStep {
                    pawn,
                    status: track.status.clone(),
                    location: cur_loc,
                    rotation: cur_rot,
                    moved: 0.0,
                    waypoint_index: track.waypoint_index,
                });
            }
            FollowStatus::Idle | FollowStatus::Following => {}
        }

        let last_idx = path.waypoints.len() - 1;
        let end_wp = path.waypoints[last_idx];
        let mut wp_idx = track.waypoint_index.min(last_idx);

        // Already at the destination before stepping?
        let floor_now = [cur_v3[0], cur_v3[1], cur_v3[2] - lift];
        if wp_idx == last_idx
            && (dist_2d(cur_v3, end_wp) <= params.waypoint_tolerance || arrived(path, floor_now))
            && (floor_now[2] - end_wp[2]).abs() <= 220.0
        {
            let mut next_track = track;
            next_track.status = FollowStatus::Arrived;
            next_track.waypoint_index = last_idx;
            self.tracks.insert(pawn, next_track);
            return Ok(FollowStep {
                pawn,
                status: FollowStatus::Arrived,
                location: cur_loc,
                rotation: cur_rot,
                moved: 0.0,
                waypoint_index: last_idx,
            });
        }

        // Compute deterministic movement along the waypoint polyline, checking H4 cylinder clearance on every segment.
        let pawn_shape = Shape::Cylinder {
            radius: params.radius,
            half_height: params.half_height,
        };
        let mut pos = cur_v3;
        // A pawn placed at exact floor + half_height sits on the floor plane (d1 == 0 -> start_solid in H4);
        // lift by at most 2 * SKIN onto the standing skin margin only when already within that thin band of the
        // current segment's floor height, never lifting out of walls or ceilings.
        let ref_floor_z = path.waypoints[wp_idx.saturating_sub(1)][2];
        let standing_z = ref_floor_z + lift;
        if pos[2] >= ref_floor_z + params.half_height - SKIN && pos[2] < standing_z {
            pos[2] = standing_z;
        }

        let mut remaining = params.speed * dt;
        let mut moved = 0.0f64;
        let mut last_dir: Option<[f64; 2]> = None;
        let mut blocked_reason: Option<String> = None;

        while remaining > 1e-9 && wp_idx < path.waypoints.len() {
            let wp = path.waypoints[wp_idx];
            let target = [wp[0], wp[1], wp[2] + lift];
            let seg = [target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]];
            let seg_len = sqrt_f64(seg[0] * seg[0] + seg[1] * seg[1] + seg[2] * seg[2]);
            if seg_len <= 1e-9 {
                wp_idx += 1;
                continue;
            }
            let step_len = remaining.min(seg_len);
            let frac = step_len / seg_len;
            let candidate = [
                pos[0] + seg[0] * frac,
                pos[1] + seg[1] * frac,
                pos[2] + seg[2] * frac,
            ];

            let hit = self.collision.trace(&pawn_shape, pos, candidate);
            if hit.start_solid {
                blocked_reason = Some("start-solid pawn sweep during follow".to_string());
                break;
            }
            if hit.blocked() {
                blocked_reason = Some("obstacle blocked pawn sweep during follow".to_string());
                break;
            }

            let horiz = sqrt_f64(seg[0] * seg[0] + seg[1] * seg[1]);
            if horiz > 1e-6 {
                last_dir = Some([seg[0], seg[1]]);
            }
            pos = candidate;
            moved += step_len;
            remaining -= step_len;
            if step_len >= seg_len - 1e-9 {
                wp_idx += 1;
            }
        }

        let mut next_track = track;
        next_track.waypoint_index = wp_idx.min(last_idx);

        let new_status = if let Some(reason) = blocked_reason {
            FollowStatus::Blocked { reason }
        } else if wp_idx >= path.waypoints.len()
            || (wp_idx == last_idx
                && dist_2d(pos, end_wp) <= params.waypoint_tolerance
                && ((pos[2] - lift) - end_wp[2]).abs() <= 220.0)
        {
            next_track.waypoint_index = last_idx;
            FollowStatus::Arrived
        } else {
            next_track.stall_elapsed += dt;
            let dx = pos[0] - next_track.stall_anchor[0];
            let dy = pos[1] - next_track.stall_anchor[1];
            let progress = sqrt_f64(dx * dx + dy * dy);
            if progress >= params.stall_min_progress {
                next_track.stall_anchor = [pos[0], pos[1]];
                next_track.stall_elapsed = 0.0;
                FollowStatus::Following
            } else if next_track.stall_elapsed >= params.stall_timeout {
                FollowStatus::Stalled
            } else {
                FollowStatus::Following
            }
        };

        // On an obstacle block before any motion, keep Location and Rotation untouched (write-free).
        if matches!(new_status, FollowStatus::Blocked { .. }) && moved == 0.0 {
            let wp_index = next_track.waypoint_index;
            next_track.status = new_status.clone();
            self.tracks.insert(pawn, next_track);
            return Ok(FollowStep {
                pawn,
                status: new_status,
                location: cur_loc,
                rotation: cur_rot,
                moved: 0.0,
                waypoint_index: wp_index,
            });
        }

        let new_loc = [pos[0] as f32, pos[1] as f32, pos[2] as f32];
        if !new_loc.iter().all(|c| c.is_finite()) {
            return Err(bad(WHAT, "computed pawn Location is not finite"));
        }

        let new_rot = match last_dir {
            Some([dx, dy]) => {
                let desired_yaw = normalize_axis(direction_to_rotator([dx as f32, dy as f32, 0.0]).yaw);
                let yaw = match params.max_turn_rate {
                    Some(rate) => {
                        let max_delta = (rate * dt).round().clamp(0.0, 32768.0) as i32;
                        let diff = normalize_axis(desired_yaw.wrapping_sub(cur_rot.yaw));
                        let clamped = diff.clamp(-max_delta, max_delta);
                        normalize_axis(cur_rot.yaw.wrapping_add(clamped))
                    }
                    None => desired_yaw,
                };
                Rotator::new(cur_rot.pitch, yaw, cur_rot.roll)
            }
            None => cur_rot,
        };

        // Preflight BOTH VM heap writes before committing either.
        let loc_val = update_vector(vm, &cur_loc_val, new_loc)?;
        let rot_val = update_rotator(vm, &cur_rot_val, new_rot)?;
        vm.space
            .heap
            .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(loc_prop), &[], &loc_val)?;
        vm.space
            .heap
            .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(rot_prop), &[], &rot_val)?;

        // Commit writes.
        vm.space.write(pawn, PropAddr::scalar(loc_prop), loc_val)?;
        vm.space.write(pawn, PropAddr::scalar(rot_prop), rot_val)?;

        next_track.status = new_status.clone();
        self.tracks.insert(pawn, next_track.clone());
        Ok(FollowStep {
            pawn,
            status: new_status,
            location: new_loc,
            rotation: new_rot,
            moved,
            waypoint_index: next_track.waypoint_index,
        })
    }

    /// Steps every registered AI pawn in deterministic registration order.
    /// If a later pawn fails with `NotYet` after earlier pawns wrote to the VM heap, the error is tagged with
    /// `"stopped after partial writes: "`.
    pub fn step_all(
        &mut self,
        vm: &mut Vm,
        locomotion: &NavLocomotion,
        dt: f64,
    ) -> Result<Vec<FollowStep>, VmError> {
        host_only(vm)?;
        if !dt.is_finite() || dt < 0.0 {
            return Err(bad("PathFollower::step_all", format!("dt must be finite and >= 0, got {dt}")));
        }
        let entry = marks(vm);
        let pawns = self.order.clone();
        let mut out = Vec::with_capacity(pawns.len());
        for pawn in pawns {
            let step = self
                .step_pawn(vm, locomotion, pawn, dt)
                .map_err(|e| map_partial_writes(vm, entry, e))?;
            out.push(step);
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// HostAiRuntime facade (ready for Wave-2 PlayWorld / WorldLink wiring)
// ---------------------------------------------------------------------------------------------------------------

/// Registration bundle for one AI pawn managed by [`HostAiRuntime`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AiPawnRegistration {
    pub pawn: ObjRef,
    /// Optional AI mind (`WillowMind`) ticked by [`HostAiRuntime::step`].
    pub mind: Option<ObjRef>,
    /// Optional navigation handle (`GearboxNavigationHandle` / `WillowNavigationHandle`) registered in [`NavLocomotion`].
    pub nav_handle: Option<ObjRef>,
    /// Optional host override for eye height above `Location.Z` (uu).
    pub eye_height: Option<f64>,
    pub move_params: PawnMoveParams,
    pub targetable: bool,
}

impl AiPawnRegistration {
    pub fn new(pawn: ObjRef, move_params: PawnMoveParams) -> Self {
        Self {
            pawn,
            mind: None,
            nav_handle: None,
            eye_height: None,
            move_params,
            targetable: true,
        }
    }

    pub fn with_mind(mut self, mind: ObjRef) -> Self {
        self.mind = Some(mind);
        self
    }

    pub fn with_nav_handle(mut self, handle: ObjRef) -> Self {
        self.nav_handle = Some(handle);
        self
    }

    pub fn with_eye_height(mut self, eye_height: f64) -> Self {
        self.eye_height = Some(eye_height);
        self
    }

    pub fn with_targetable(mut self, targetable: bool) -> Self {
        self.targetable = targetable;
        self
    }
}

/// Output of one combined [`HostAiRuntime::step`] (awareness/brain ticks followed by waypoint locomotion steps).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AiStepReport {
    pub brains: Vec<(ObjRef, BrainReport)>,
    pub locomotion: Vec<FollowStep>,
}

/// Unified host-side AI runtime facade combining [`HostAiSenses`], [`NavLocomotion`], and [`PathFollower`] for
/// Wave-2 `PlayWorld` / `WorldLink` wiring (HOST STAND-IN, UNVERIFIED in game).
pub struct HostAiRuntime {
    senses: Rc<RefCell<HostAiSenses>>,
    locomotion: Rc<RefCell<NavLocomotion>>,
    follower: PathFollower,
    minds: Vec<ObjRef>,
    pawn_minds: DetMap<ObjRef, ObjRef>,
}

impl HostAiRuntime {
    pub fn new(collision: Rc<CollisionWorld>, nav_map: Rc<NavMap>) -> Self {
        let senses = Rc::new(RefCell::new(HostAiSenses::new(Rc::clone(&collision))));
        let locomotion = Rc::new(RefCell::new(NavLocomotion::new(nav_map)));
        let follower = PathFollower::new(collision);
        Self {
            senses,
            locomotion,
            follower,
            minds: Vec::new(),
            pawn_minds: DetMap::new(),
        }
    }

    pub fn senses(&self) -> &Rc<RefCell<HostAiSenses>> {
        &self.senses
    }

    pub fn locomotion(&self) -> &Rc<RefCell<NavLocomotion>> {
        &self.locomotion
    }

    pub fn follower(&self) -> &PathFollower {
        &self.follower
    }

    pub fn follower_mut(&mut self) -> &mut PathFollower {
        &mut self.follower
    }

    pub fn minds(&self) -> &[ObjRef] {
        &self.minds
    }

    /// Installs this runtime's [`SharedHostAiSenses`] and [`NavLocomotion`] services into `vm` for `ow_ai` natives.
    /// Refuses `ParityMode::Reference` write-free.
    pub fn install_into_vm(&self, vm: &mut Vm, globals: ObjRef) -> Result<(), VmError> {
        host_only(vm)?;
        let shared_host: Rc<RefCell<dyn Host>> = Rc::new(RefCell::new(SharedHostAiSenses(Rc::clone(&self.senses))));
        ow_ai::awareness::vm::install(vm, shared_host, globals)?;
        let loco_concrete = Rc::clone(&self.locomotion);
        let loco: Rc<RefCell<dyn ow_ai::awareness::actions::Locomotion>> = loco_concrete;
        ow_ai::awareness::actions::install_locomotion(vm, loco)?;
        Ok(())
    }

    /// Registers a player pawn in the targetable registry.
    pub fn register_player(&mut self, pawn: ObjRef, eye_height: Option<f64>) -> Result<(), AiHostError> {
        self.senses.borrow_mut().register_player(pawn, eye_height)
    }

    /// Registers an AI pawn across targetable senses, waypoint path-following, navigation handle mapping, and brain
    /// ticking. Validates all parameters before mutating any internal table.
    pub fn register_ai_pawn(&mut self, reg: AiPawnRegistration) -> Result<(), AiHostError> {
        reg.move_params.validate()?;
        if let Some(h) = reg.eye_height
            && !h.is_finite()
        {
            return Err(AiHostError::InvalidInput("AI pawn eye height must be finite"));
        }
        let mut entry = TargetableEntry::ai(reg.pawn).with_targetable(reg.targetable);
        entry.eye_height = reg.eye_height;
        self.senses.borrow_mut().register_targetable(entry)?;
        self.follower.register_pawn(reg.pawn, reg.move_params)?;
        if let Some(handle) = reg.nav_handle {
            self.locomotion
                .borrow_mut()
                .register(handle, reg.pawn, reg.move_params.radius);
        }
        if let Some(old_mind) = self.pawn_minds.remove(&reg.pawn) {
            self.minds.retain(|&m| m != old_mind);
        }
        if let Some(mind) = reg.mind {
            self.pawn_minds.insert(reg.pawn, mind);
            if !self.minds.contains(&mind) {
                self.minds.push(mind);
            }
        }
        Ok(())
    }

    /// Unregisters an actor (player or AI pawn) from senses, locomotion, path-following, and mind ticking.
    pub fn unregister_actor(&mut self, actor: ObjRef) {
        self.senses.borrow_mut().unregister_targetable(actor);
        self.follower.unregister_pawn(actor);
        self.locomotion.borrow_mut().unregister_pawn(actor);
        if let Some(mind) = self.pawn_minds.remove(&actor) {
            self.minds.retain(|&m| m != mind);
        }
    }

    /// Host-side convenience path request: queries `NavMap::find_path` from `pawn`'s current `Location` to `dest`,
    /// verifies H4 collision clearance via `NavPath::check_collision`, and stores the route in `NavLocomotion` on
    /// success (or clears any previous route on `NoPath` / `OffMesh` / `CollisionUnsupported`).
    /// Read-only against `vm`; refuses `ParityMode::Reference`.
    pub fn request_path(&mut self, vm: &Vm, pawn: ObjRef, dest: V3) -> Result<bool, VmError> {
        const WHAT: &str = "HostAiRuntime::request_path";
        host_only(vm)?;
        if !dest.iter().all(|c| c.is_finite()) {
            return Err(bad(WHAT, "destination coordinates must be finite"));
        }
        let params = *self.follower.params_of(pawn).ok_or_else(|| -> VmError {
            NotYet::layer_absent(
                "pawn motion parameters for host path request",
                "ow_host::ai::HostAiRuntime::register_ai_pawn",
                RECORD,
            )
            .into()
        })?;
        resident(vm, pawn)?;
        let (_, _, cur_loc) = read_location(vm, pawn, WHAT)?;
        let from = [f64::from(cur_loc[0]), f64::from(cur_loc[1]), f64::from(cur_loc[2])];

        let mut loco = self
            .locomotion
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_host::nav::NavLocomotion"))?;
        match loco.nav_map().find_path(from, dest, params.radius) {
            Ok(path) => {
                let collision = {
                    let s = self
                        .senses
                        .try_borrow()
                        .map_err(|_| VmError::ServiceBorrowed("ow_host::ai::HostAiSenses"))?;
                    Rc::clone(s.collision())
                };
                match path.check_collision(&collision, params.radius, params.half_height) {
                    Ok(()) => {
                        loco.set_path(pawn, path);
                        self.follower.reset_pawn(pawn);
                        Ok(true)
                    }
                    Err(NavError::CollisionUnsupported(_)) => {
                        loco.clear_pawn_path(pawn);
                        self.follower.reset_pawn(pawn);
                        Ok(false)
                    }
                    Err(NavError::NotYet(n)) => Err(n.into()),
                    Err(e) => Err(bad(WHAT, e.to_string())),
                }
            }
            Err(NavError::NotYet(n)) => Err(n.into()),
            Err(NavError::InvalidInput) => Err(bad(WHAT, "invalid navigation input")),
            Err(_) => {
                loco.clear_pawn_path(pawn);
                self.follower.reset_pawn(pawn);
                Ok(false)
            }
        }
    }

    /// Ticks awareness for one `mind` via [`ow_ai::awareness::vm::tick_mind`] using this runtime's senses host.
    pub fn tick_mind(&self, vm: &mut Vm, mind: ObjRef, globals: ObjRef) -> Result<TickReport, VmError> {
        host_only(vm)?;
        let mut host = SharedHostAiSenses(Rc::clone(&self.senses));
        tick_mind(vm, &mut host, mind, globals)
    }

    /// Ticks awareness and the action tree for one `mind` via [`ow_ai::awareness::actions::tick_brain_with_delta`].
    pub fn tick_brain(&self, vm: &mut Vm, mind: ObjRef, globals: ObjRef, dt: f32) -> Result<BrainReport, VmError> {
        host_only(vm)?;
        if !dt.is_finite() || dt < 0.0 {
            return Err(bad("HostAiRuntime::tick_brain", format!("dt must be finite and >= 0, got {dt}")));
        }
        let mut host = SharedHostAiSenses(Rc::clone(&self.senses));
        tick_brain_with_delta(vm, &mut host, mind, globals, dt)
    }

    /// Steps waypoint locomotion for a single registered AI pawn.
    pub fn step_pawn_locomotion(&mut self, vm: &mut Vm, pawn: ObjRef, dt: f64) -> Result<FollowStep, VmError> {
        let loco = self
            .locomotion
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_host::nav::NavLocomotion"))?;
        self.follower.step_pawn(vm, &loco, pawn, dt)
    }

    /// Steps waypoint locomotion for all registered AI pawns in deterministic registration order.
    pub fn step_locomotion(&mut self, vm: &mut Vm, dt: f64) -> Result<Vec<FollowStep>, VmError> {
        let loco = self
            .locomotion
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_host::nav::NavLocomotion"))?;
        self.follower.step_all(vm, &loco, dt)
    }

    /// Runs one combined host AI step: ticks every registered mind's brain in registration order, then steps
    /// waypoint locomotion for every registered AI pawn.
    /// Refuses `ParityMode::Reference` and invalid `dt` write-free; tags any post-write `NotYet` with
    /// `"stopped after partial writes: "`.
    pub fn step(&mut self, vm: &mut Vm, globals: ObjRef, dt: f32) -> Result<AiStepReport, VmError> {
        host_only(vm)?;
        if !dt.is_finite() || dt < 0.0 {
            return Err(bad("HostAiRuntime::step", format!("dt must be finite and >= 0, got {dt}")));
        }
        let entry = marks(vm);
        let minds = self.minds.clone();
        let mut brains = Vec::with_capacity(minds.len());
        for mind in minds {
            let report = self
                .tick_brain(vm, mind, globals, dt)
                .map_err(|e| map_partial_writes(vm, entry, e))?;
            brains.push((mind, report));
        }
        let locomotion = self
            .step_locomotion(vm, f64::from(dt))
            .map_err(|e| map_partial_writes(vm, entry, e))?;
        Ok(AiStepReport { brains, locomotion })
    }

    /// Prunes actors whose VM heap object is destroyed or has `bDeleteMe == true` from every table in this runtime.
    pub fn sync_destroyed(&mut self, vm: &Vm) -> Result<usize, VmError> {
        host_only(vm)?;
        let candidates: Vec<ObjRef> = {
            let mut all = self.senses.borrow().registered_actors().to_vec();
            for &p in self.follower.registered_pawns() {
                if !all.contains(&p) {
                    all.push(p);
                }
            }
            all
        };
        let mut removed = 0usize;
        for actor in candidates {
            if is_actor_destroyed_or_deleting(vm, actor)? {
                self.unregister_actor(actor);
                removed += 1;
            }
        }
        Ok(removed)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Strict read-only, load-free VM property validation helpers
// ---------------------------------------------------------------------------------------------------------------

fn host_only(vm: &Vm) -> Result<(), VmError> {
    if vm.parity == ParityMode::Reference {
        return Err(NotYet::not_read("HOST STAND-IN AI cannot answer Reference mode", RECORD).into());
    }
    Ok(())
}

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn map_partial_writes(vm: &Vm, entry: (u64, u64, u64, u64), err: VmError) -> VmError {
    match err {
        VmError::NotYet(n) if marks(vm) != entry => VmError::NotYet(n.after_partial_writes()),
        other => other,
    }
}

fn path_of(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let layout = vm.space.classes.get_layout(x.class);
    if layout.is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(format!("{} is not defined", path_of(vm, o)), RECORD).into());
    }
    let short = layout.is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path_of(vm, o));
        return Err(NotYet::not_read(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn check_skipped_prop(vm: &Vm, o: ObjRef, p: PropId, name: &str) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(format!("skipped property {name} on {}", path_of(vm, o)), RECORD).into());
    }
    Ok(())
}

fn prop_decl(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropertyDecl), VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(format!("{} is not defined (reading {name})", path_of(vm, o)), RECORD).into());
    }
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", path_of(vm, o))))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .cloned()
        .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    Ok((p, decl))
}

fn has_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(format!("{} is not defined (checking {name})", path_of(vm, o)), RECORD).into());
    }
    Ok(vm.space.prop(class, name).is_some())
}

fn read_opt_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, bool)>, VmError> {
    if !has_prop(vm, o, name)? {
        return Ok(None);
    }
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    if !matches!(d.kind, PropKind::Bool) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar bool")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(Some((p, *b))),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_opt_finite_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, f32)>, VmError> {
    if !has_prop(vm, o, name)? {
        return Ok(None);
    }
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    if !matches!(d.kind, PropKind::Float) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar float")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) if f.is_finite() => Ok(Some((p, *f))),
        Value::Float(f) => Err(bad(what, format!("{name} holds non-finite float {f}"))),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn is_actor_destroyed_or_deleting(vm: &Vm, actor: ObjRef) -> Result<bool, VmError> {
    let entry = vm.space.heap.get(actor)?;
    if entry.destroyed {
        return Ok(true);
    }
    resident(vm, actor)?;
    Ok(read_opt_bool(vm, actor, "bDeleteMe", "HostAi")?.is_some_and(|(_, b)| b))
}

fn read_struct_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Value), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    let PropKind::Struct(sid) = d.kind else {
        return Err(bad(what, format!("{name} is not declared as a struct")));
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not a scalar struct (array_dim {})", d.array_dim)));
    }
    let val = vm.space.read(o, PropAddr::scalar(p))?.clone();
    let Some(s) = val.as_struct() else {
        return Err(bad(what, format!("{name} holds {}, not a struct", val.kind_name())));
    };
    if s.ty != sid {
        return Err(bad(what, format!("{name} struct type mismatch")));
    }
    Ok((p, val))
}

fn struct_finite_float(vm: &Vm, s_val: &Value, field_name: &str, what: &str) -> Result<f32, VmError> {
    let s = s_val
        .as_struct()
        .ok_or_else(|| bad(what, format!("expected struct when reading {field_name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("missing struct layout when reading {field_name}")))?;
    let nid = vm
        .space
        .names
        .find(field_name)
        .ok_or_else(|| bad(what, format!("struct declares no {field_name}")))?;
    let (idx, decl) = layout
        .field(nid)
        .ok_or_else(|| bad(what, format!("struct declares no {field_name}")))?;
    if !matches!(decl.kind, PropKind::Float) || decl.array_dim != 1 {
        return Err(bad(what, format!("{field_name} is not declared as a scalar float")));
    }
    match s.fields.get(idx as usize) {
        Some(Value::Float(f)) if f.is_finite() => Ok(*f),
        Some(Value::Float(f)) => Err(bad(what, format!("{field_name} holds non-finite float {f}"))),
        Some(other) => Err(bad(what, format!("{field_name} holds {}, not a float", other.kind_name()))),
        None => Err(bad(what, format!("{field_name} slot out of bounds"))),
    }
}

fn struct_int(vm: &Vm, s_val: &Value, field_name: &str, what: &str) -> Result<i32, VmError> {
    let s = s_val
        .as_struct()
        .ok_or_else(|| bad(what, format!("expected struct when reading {field_name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("missing struct layout when reading {field_name}")))?;
    let nid = vm
        .space
        .names
        .find(field_name)
        .ok_or_else(|| bad(what, format!("struct declares no {field_name}")))?;
    let (idx, decl) = layout
        .field(nid)
        .ok_or_else(|| bad(what, format!("struct declares no {field_name}")))?;
    if !matches!(decl.kind, PropKind::Int) || decl.array_dim != 1 {
        return Err(bad(what, format!("{field_name} is not declared as a scalar int")));
    }
    match s.fields.get(idx as usize) {
        Some(Value::Int(i)) => Ok(*i),
        Some(other) => Err(bad(what, format!("{field_name} holds {}, not an int", other.kind_name()))),
        None => Err(bad(what, format!("{field_name} slot out of bounds"))),
    }
}

fn read_location(vm: &Vm, o: ObjRef, what: &str) -> Result<(PropId, Value, [f32; 3]), VmError> {
    let (prop, val) = read_struct_prop(vm, o, "Location", what)?;
    let x = struct_finite_float(vm, &val, "X", what)?;
    let y = struct_finite_float(vm, &val, "Y", what)?;
    let z = struct_finite_float(vm, &val, "Z", what)?;
    Ok((prop, val, [x, y, z]))
}

fn read_rotation(vm: &Vm, o: ObjRef, what: &str) -> Result<(PropId, Value, Rotator), VmError> {
    let (prop, val) = read_struct_prop(vm, o, "Rotation", what)?;
    let pitch = struct_int(vm, &val, "Pitch", what)?;
    let yaw = struct_int(vm, &val, "Yaw", what)?;
    let roll = struct_int(vm, &val, "Roll", what)?;
    Ok((prop, val, Rotator::new(pitch, yaw, roll)))
}

fn update_vector(vm: &Vm, existing: &Value, coords: [f32; 3]) -> Result<Value, VmError> {
    let s = existing
        .as_struct()
        .ok_or_else(|| bad("PathFollower", "Location is not a struct"))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad("PathFollower", "missing Vector struct layout"))?;
    let mut fields = s.fields.clone();
    for (name, val) in ["X", "Y", "Z"].into_iter().zip(coords) {
        let nid = vm
            .space
            .names
            .find(name)
            .ok_or_else(|| bad("PathFollower", format!("Vector struct has no {name}")))?;
        let (idx, _) = layout
            .field(nid)
            .ok_or_else(|| bad("PathFollower", format!("Vector struct has no {name}")))?;
        fields[idx as usize] = Value::Float(val);
    }
    Ok(Value::structure(s.ty, fields))
}

fn update_rotator(vm: &Vm, existing: &Value, rot: Rotator) -> Result<Value, VmError> {
    let s = existing
        .as_struct()
        .ok_or_else(|| bad("PathFollower", "Rotation is not a struct"))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad("PathFollower", "missing Rotator struct layout"))?;
    let mut fields = s.fields.clone();
    for (name, val) in [("Pitch", rot.pitch), ("Yaw", rot.yaw), ("Roll", rot.roll)] {
        let nid = vm
            .space
            .names
            .find(name)
            .ok_or_else(|| bad("PathFollower", format!("Rotator struct has no {name}")))?;
        let (idx, _) = layout
            .field(nid)
            .ok_or_else(|| bad("PathFollower", format!("Rotator struct has no {name}")))?;
        fields[idx as usize] = Value::Int(val);
    }
    Ok(Value::structure(s.ty, fields))
}

fn dist_2d(a: V3, b: V3) -> f64 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    sqrt_f64(dx * dx + dy * dy)
}

// ---------------------------------------------------------------------------------------------------------------
// Phase B2: Data-Driven World Enemy Spawner, Combat AI, Elemental DoTs & Loot Explosions
// AI-assisted (Antigravity / Gemini 4 Neon). All combat tuning, multipliers, ranges, and fallback coordinates
// below are HOST STAND-IN values and remain UNVERIFIED in the running game.
// ---------------------------------------------------------------------------------------------------------------

/// Hard cap on extracted world enemy spawn points returned per call so outdoor zones stay bounded (UNVERIFIED).
pub const MAX_WORLD_ENEMY_SPAWN_POINTS: usize = 64;

/// Default player proximity range (uu) that activates a world enemy spawn den (HOST STAND-IN, UNVERIFIED in game).
pub const WORLD_ENCOUNTER_ACTIVATION_RANGE_UU: f64 = 2400.0;

/// Default aggro detection range (uu) for active world enemies (HOST STAND-IN, UNVERIFIED in game).
pub const WORLD_ENCOUNTER_AGGRO_RANGE_UU: f64 = 1800.0;

/// Default leash range (uu) beyond which an enemy breaks off pursuit and returns home (HOST STAND-IN, UNVERIFIED).
pub const WORLD_ENCOUNTER_LEASH_RANGE_UU: f64 = 3600.0;

/// Default spawn den radius (uu) when an export omits `OpportunityRadius` (HOST STAND-IN, UNVERIFIED in game).
pub const DEFAULT_DEN_RADIUS_UU: f32 = 450.0;

/// Default den respawn delay (seconds) after all enemies in a den die (HOST STAND-IN, UNVERIFIED in game).
pub const DEFAULT_DEN_RESPAWN_DELAY_SEC: f32 = 45.0;

/// Default boss den respawn delay (seconds) (HOST STAND-IN, UNVERIFIED in game).
pub const DEFAULT_BOSS_RESPAWN_DELAY_SEC: f32 = 120.0;

/// Hard cap on simultaneous active actors spawned from a single den (HOST STAND-IN, UNVERIFIED in game).
pub const MAX_ACTIVE_ENEMIES_PER_DEN: usize = 6;

/// Slag incoming damage multiplier applied to non-Slag hits and DoTs on slagged enemies (HOST STAND-IN, UNVERIFIED).
pub const SLAG_DAMAGE_MULTIPLIER: f32 = 2.0;

/// Seconds without damage before a shielded enemy begins recharging its shield (HOST STAND-IN, UNVERIFIED).
pub const ENEMY_SHIELD_RECHARGE_DELAY_SEC: f32 = 4.0;

/// Fraction of max shield recharged per second once recharge starts (HOST STAND-IN, UNVERIFIED).
pub const ENEMY_SHIELD_RECHARGE_RATE_FRAC: f32 = 0.20;

/// Elemental damage-over-time category for world combat encounters (HOST STAND-IN, UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementalDotKind {
    Fire,
    Shock,
    Corrosive,
    Slag,
}

impl ElementalDotKind {
    /// Incoming damage multiplier vs flesh targets (HOST STAND-IN, UNVERIFIED in game).
    pub fn vs_flesh_multiplier(self) -> f32 {
        match self {
            ElementalDotKind::Fire => 1.5,
            ElementalDotKind::Shock => 1.0,
            ElementalDotKind::Corrosive => 0.8,
            ElementalDotKind::Slag => 1.0,
        }
    }

    /// Incoming damage multiplier vs shielded targets (HOST STAND-IN, UNVERIFIED in game).
    pub fn vs_shield_multiplier(self) -> f32 {
        match self {
            ElementalDotKind::Shock => 2.0,
            ElementalDotKind::Fire => 0.75,
            ElementalDotKind::Corrosive => 0.75,
            ElementalDotKind::Slag => 1.0,
        }
    }

    /// Incoming damage multiplier vs armored targets (HOST STAND-IN, UNVERIFIED in game).
    pub fn vs_armor_multiplier(self) -> f32 {
        match self {
            ElementalDotKind::Corrosive => 1.5,
            ElementalDotKind::Fire => 0.75,
            ElementalDotKind::Shock => 1.0,
            ElementalDotKind::Slag => 1.0,
        }
    }
}

/// Active elemental status effect ticking on a world enemy (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveElementalDot {
    pub kind: ElementalDotKind,
    pub dps: f32,
    pub remaining_sec: f32,
}

/// Classified world enemy archetype driven by installed level population exports (HOST STAND-IN stats, UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorldEnemyKind {
    BullymongMonglet,
    BullymongAdult,
    PsychoMelee,
    MarauderRanged,
    BossKnuckleDragger,
    BossBoomBewm,
    BossCaptainFlynt,
    SkagPup,
    LoaderBot,
}

impl WorldEnemyKind {
    /// Base health pool at level 1 (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn base_hp(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 75.0,
            WorldEnemyKind::BullymongAdult => 180.0,
            WorldEnemyKind::PsychoMelee => 130.0,
            WorldEnemyKind::MarauderRanged => 120.0,
            WorldEnemyKind::BossKnuckleDragger => 650.0,
            WorldEnemyKind::BossBoomBewm => 720.0,
            WorldEnemyKind::BossCaptainFlynt => 950.0,
            WorldEnemyKind::SkagPup => 65.0,
            WorldEnemyKind::LoaderBot => 220.0,
        }
    }

    /// Base shield capacity at level 1 (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn shield_hp(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 0.0,
            WorldEnemyKind::BullymongAdult => 0.0,
            WorldEnemyKind::PsychoMelee => 0.0,
            WorldEnemyKind::MarauderRanged => 50.0,
            WorldEnemyKind::BossKnuckleDragger => 0.0,
            WorldEnemyKind::BossBoomBewm => 200.0,
            WorldEnemyKind::BossCaptainFlynt => 300.0,
            WorldEnemyKind::SkagPup => 0.0,
            WorldEnemyKind::LoaderBot => 80.0,
        }
    }

    /// Base movement speed in Unreal units per second (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn move_speed_uu(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 340.0,
            WorldEnemyKind::BullymongAdult => 310.0,
            WorldEnemyKind::PsychoMelee => 360.0,
            WorldEnemyKind::MarauderRanged => 260.0,
            WorldEnemyKind::BossKnuckleDragger => 330.0,
            WorldEnemyKind::BossBoomBewm => 250.0,
            WorldEnemyKind::BossCaptainFlynt => 275.0,
            WorldEnemyKind::SkagPup => 350.0,
            WorldEnemyKind::LoaderBot => 230.0,
        }
    }

    /// Effective attack engagement range in Unreal units (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn attack_range_uu(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 140.0,
            WorldEnemyKind::BullymongAdult => 170.0,
            WorldEnemyKind::PsychoMelee => 135.0,
            WorldEnemyKind::MarauderRanged => 1400.0,
            WorldEnemyKind::BossKnuckleDragger => 210.0,
            WorldEnemyKind::BossBoomBewm => 1600.0,
            WorldEnemyKind::BossCaptainFlynt => 1500.0,
            WorldEnemyKind::SkagPup => 125.0,
            WorldEnemyKind::LoaderBot => 1500.0,
        }
    }

    /// Base per-attack damage dealt to the player (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn damage(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 12.0,
            WorldEnemyKind::BullymongAdult => 24.0,
            WorldEnemyKind::PsychoMelee => 22.0,
            WorldEnemyKind::MarauderRanged => 14.0,
            WorldEnemyKind::BossKnuckleDragger => 38.0,
            WorldEnemyKind::BossBoomBewm => 32.0,
            WorldEnemyKind::BossCaptainFlynt => 40.0,
            WorldEnemyKind::SkagPup => 11.0,
            WorldEnemyKind::LoaderBot => 20.0,
        }
    }

    /// Base XP awarded upon kill (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn xp_reward(self) -> u32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 35,
            WorldEnemyKind::BullymongAdult => 80,
            WorldEnemyKind::PsychoMelee => 65,
            WorldEnemyKind::MarauderRanged => 70,
            WorldEnemyKind::BossKnuckleDragger => 420,
            WorldEnemyKind::BossBoomBewm => 520,
            WorldEnemyKind::BossCaptainFlynt => 680,
            WorldEnemyKind::SkagPup => 30,
            WorldEnemyKind::LoaderBot => 110,
        }
    }

    /// Number of loot drops burst on death (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn loot_drop_count(self) -> usize {
        match self {
            WorldEnemyKind::BullymongMonglet => 1,
            WorldEnemyKind::BullymongAdult => 2,
            WorldEnemyKind::PsychoMelee => 2,
            WorldEnemyKind::MarauderRanged => 2,
            WorldEnemyKind::BossKnuckleDragger => 6,
            WorldEnemyKind::BossBoomBewm => 7,
            WorldEnemyKind::BossCaptainFlynt => 8,
            WorldEnemyKind::SkagPup => 1,
            WorldEnemyKind::LoaderBot => 3,
        }
    }

    /// Human-readable display name for HUD health bars and diagnostics (HOST STAND-IN, UNVERIFIED).
    pub fn display_name(self) -> &'static str {
        match self {
            WorldEnemyKind::BullymongMonglet => "Bullymong Monglet",
            WorldEnemyKind::BullymongAdult => "Bullymong",
            WorldEnemyKind::PsychoMelee => "Psycho",
            WorldEnemyKind::MarauderRanged => "Marauder",
            WorldEnemyKind::BossKnuckleDragger => "Knuckle Dragger",
            WorldEnemyKind::BossBoomBewm => "Boom Bewm",
            WorldEnemyKind::BossCaptainFlynt => "Captain Flynt",
            WorldEnemyKind::SkagPup => "Skag Pup",
            WorldEnemyKind::LoaderBot => "Loader Bot",
        }
    }

    /// True for named boss archetypes.
    pub fn is_boss(self) -> bool {
        matches!(
            self,
            WorldEnemyKind::BossKnuckleDragger
                | WorldEnemyKind::BossBoomBewm
                | WorldEnemyKind::BossCaptainFlynt
        )
    }

    /// True for ranged cover/strafe archetypes that emit [`EnemyProjectileShot`]; false for melee rushers.
    pub fn is_ranged(self) -> bool {
        matches!(
            self,
            WorldEnemyKind::MarauderRanged
                | WorldEnemyKind::BossBoomBewm
                | WorldEnemyKind::BossCaptainFlynt
                | WorldEnemyKind::LoaderBot
        )
    }

    /// True for armored mechanical enemies weak to Corrosive (HOST STAND-IN, UNVERIFIED in game).
    pub fn is_armored(self) -> bool {
        matches!(self, WorldEnemyKind::LoaderBot)
    }

    /// Time between successive attacks in seconds (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn attack_cooldown_sec(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 1.1,
            WorldEnemyKind::BullymongAdult => 1.35,
            WorldEnemyKind::PsychoMelee => 0.95,
            WorldEnemyKind::MarauderRanged => 0.85,
            WorldEnemyKind::BossKnuckleDragger => 1.45,
            WorldEnemyKind::BossBoomBewm => 1.15,
            WorldEnemyKind::BossCaptainFlynt => 0.90,
            WorldEnemyKind::SkagPup => 1.0,
            WorldEnemyKind::LoaderBot => 1.05,
        }
    }

    /// Projectile travel speed in uu/s for ranged archetypes (HOST STAND-IN, UNVERIFIED in game).
    pub fn projectile_speed_uu(self) -> f32 {
        match self {
            WorldEnemyKind::MarauderRanged => 3200.0,
            WorldEnemyKind::BossBoomBewm => 2200.0,
            WorldEnemyKind::BossCaptainFlynt => 2800.0,
            WorldEnemyKind::LoaderBot => 3000.0,
            _ => 0.0,
        }
    }

    /// Optional elemental affinity carried by this enemy's attacks (HOST STAND-IN, UNVERIFIED in game).
    pub fn attack_element(self) -> Option<ElementalDotKind> {
        match self {
            WorldEnemyKind::BossCaptainFlynt => Some(ElementalDotKind::Fire),
            _ => None,
        }
    }
}

/// One extracted or fallback world enemy spawn point (den or population point).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldEnemySpawnPoint {
    pub id: String,
    pub level_name: String,
    pub location: [f64; 3],
    pub yaw_deg: f32,
    pub archetype: WorldEnemyKind,
    pub is_boss: bool,
    pub den_radius_uu: f32,
    pub max_active: usize,
    pub respawn_delay_sec: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopulationExportKind {
    Den,
    Point,
}

fn classify_population_export_class(class_path: &str) -> Option<PopulationExportKind> {
    let leaf = class_path.rsplit('.').next().unwrap_or(class_path);
    match leaf {
        "PopulationOpportunityDen" | "WillowPopulationOpportunityDen" => Some(PopulationExportKind::Den),
        "WillowPopulationPoint"
        | "PopulationPoint"
        | "WillowPopulationOpportunityPoint"
        | "PopulationOpportunityPoint" => Some(PopulationExportKind::Point),
        _ => None,
    }
}

fn read_population_export_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [PropertyPrefix::PlacedActor, PropertyPrefix::Ordinary] {
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix.bytes(), &NoArrayTypes) {
            return Some(stream.entries);
        }
    }
    None
}

fn pop_prop_vec3(entries: &[PropEntry], name: &str) -> Option<[f64; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(f64::from(*v)),
        _ => None,
    };
    let coords = [axis("X")?, axis("Y")?, axis("Z")?];
    if coords.iter().all(|c| c.is_finite()) {
        Some(coords)
    } else {
        None
    }
}

fn pop_prop_yaw_deg(entries: &[PropEntry], name: &str) -> Option<f32> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    match fields.iter().find(|f| f.name == "Yaw").map(|f| &f.value) {
        Some(PropValue::Int(yaw)) => {
            let norm = normalize_axis(*yaw);
            let deg = (f64::from(norm) * (360.0 / 65536.0)) as f32;
            if deg.is_finite() { Some(deg) } else { None }
        }
        _ => None,
    }
}

fn pop_prop_f32(entries: &[PropEntry], names: &[&str]) -> Option<f32> {
    for &name in names {
        let Some(entry) = entries.iter().find(|e| e.name == name) else {
            continue;
        };
        match &entry.value {
            PropValue::Float(v) if v.is_finite() => return Some(*v),
            PropValue::Int(v) => return Some(*v as f32),
            PropValue::Byte(v) => return Some(f32::from(*v)),
            PropValue::Struct { fields, .. } => {
                if let Some(base) = fields.iter().find(|f| f.name == "BaseValueConstant") {
                    match base.value {
                        PropValue::Float(v) if v.is_finite() => return Some(v),
                        PropValue::Int(v) => return Some(v as f32),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn pop_prop_usize(entries: &[PropEntry], names: &[&str]) -> Option<usize> {
    for &name in names {
        let Some(entry) = entries.iter().find(|e| e.name == name) else {
            continue;
        };
        match &entry.value {
            PropValue::Int(v) if *v > 0 => return Some(*v as usize),
            PropValue::Byte(v) if *v > 0 => return Some(usize::from(*v)),
            PropValue::Float(v) if v.is_finite() && *v >= 1.0 && *v <= 1024.0 => return Some(*v as usize),
            PropValue::Struct { fields, .. } => {
                if let Some(base) = fields.iter().find(|f| f.name == "BaseValueConstant") {
                    match base.value {
                        PropValue::Int(v) if v > 0 => return Some(v as usize),
                        PropValue::Float(v) if v.is_finite() && v >= 1.0 && v <= 1024.0 => return Some(v as usize),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn pop_prop_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Object(r)) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn pop_prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

/// Deterministically classifies combined object, class, archetype, and `PopulationDef` path hints into a
/// [`WorldEnemyKind`], excluding non-enemy props, loot containers, vending machines, vehicles, and friendly NPCs
/// (HOST STAND-IN heuristic, UNVERIFIED in game).
pub fn classify_world_enemy_hints(hints: &[String], level_name: &str, is_den: bool) -> Option<WorldEnemyKind> {
    let mut combined = String::new();
    for h in hints {
        if !combined.is_empty() {
            combined.push(' ');
        }
        combined.push_str(&h.to_ascii_lowercase());
    }

    const NON_ENEMY_EXCLUDE: &[&str] = &[
        "treasure",
        "chest",
        "locker",
        "cardboard",
        "trashpile",
        "vending",
        "shopping",
        "ammobox",
        "ammocrate",
        "moneybox",
        "strongbox",
        "firebarrel",
        "gastank",
        "explosivebarrel",
        "fasttravel",
        "travelstation",
        "catcharide",
        "vehicle",
        "friendly",
        "townsfolk",
        "citizen",
        "sanctuarycitizen",
        "claptrap",
        "hammerlock",
        "roland",
        "lilith",
        "mordecai",
        "brick",
        "tannis",
        "marcus",
        "scooter",
        "moxxi",
        "drzed",
        "earl",
        "tinytina",
        "tiny_tina",
        "interactiveobject",
        "vendingmachine",
        "mailbox",
        "echo_recorder",
        "slotmachine",
        "customization",
        // Southern Shelf / Episode 2 non-enemy prop population points (breakable arena plates, gates, fuse boxes, turrets).
        "flyntplate",
        "pop_gate",
        "electricalbox",
        "cannonturret",
    ];
    if NON_ENEMY_EXCLUDE.iter().any(|kw| combined.contains(kw)) {
        return None;
    }

    // Named boss hints first (highest priority).
    if combined.contains("knuckledragger")
        || combined.contains("knuckle_dragger")
        || combined.contains("primalbeast_boss")
    {
        return Some(WorldEnemyKind::BossKnuckleDragger);
    }
    if combined.contains("boombewm") || combined.contains("boom_bewm") || combined.contains("bewm") || combined.contains("boom") {
        return Some(WorldEnemyKind::BossBoomBewm);
    }
    if combined.contains("captainflynt")
        || combined.contains("captain_flynt")
        || combined.contains("boss_flynt")
        || combined.contains("flynt_boss")
        || combined.contains("popdef_flynt")
        || combined.contains("pawn_flynt")
        || (combined.contains("flynt")
            && !combined.contains("psycho")
            && !combined.contains("marauder")
            && !combined.contains("bandit")
            && !combined.contains("nomad")
            && !combined.contains("bruiser")
            && !combined.contains("midget")
            && !combined.contains("bullymong")
            && !combined.contains("primalbeast")
            && !combined.contains("monglet"))
    {
        return Some(WorldEnemyKind::BossCaptainFlynt);
    }

    // Regular enemy archetype hints.
    if combined.contains("monglet")
        || combined.contains("primalbeast_baby")
        || combined.contains("primalbeast_small")
        || combined.contains("bullymong_small")
    {
        return Some(WorldEnemyKind::BullymongMonglet);
    }
    if combined.contains("bullymong") || combined.contains("primalbeast") || combined.contains("primal_beast") {
        return Some(WorldEnemyKind::BullymongAdult);
    }
    if combined.contains("psycho") {
        return Some(WorldEnemyKind::PsychoMelee);
    }
    if combined.contains("marauder")
        || combined.contains("bandit")
        || combined.contains("nomad")
        || combined.contains("bruiser")
        || combined.contains("midget")
    {
        return Some(WorldEnemyKind::MarauderRanged);
    }
    if combined.contains("skag") {
        return Some(WorldEnemyKind::SkagPup);
    }
    if combined.contains("loader") || combined.contains("hyperion") {
        return Some(WorldEnemyKind::LoaderBot);
    }
    // HOST STAND-IN (UNVERIFIED): open-world Rakk (`PopDef_Rakk`) uses the ranged archetype stand-in
    // until a dedicated flyer archetype exists, keeping Rakk dens preserved across Southern Shelf.
    if combined.contains("rakk") {
        return Some(WorldEnemyKind::MarauderRanged);
    }

    // Dedicated PopulationOpportunityDen exports with generic encounter names fall back by zone family;
    // generic WillowPopulationPoint / OpportunityPoint exports require an explicit enemy keyword above.
    if is_den {
        let lvl = level_name.to_ascii_lowercase();
        if lvl.contains("glacial") {
            return Some(WorldEnemyKind::BullymongMonglet);
        }
        if lvl.contains("ice") || lvl.contains("threehorns") || lvl.contains("frost") {
            return Some(WorldEnemyKind::SkagPup);
        }
        if lvl.contains("southernshelf") || lvl.contains("southern_shelf") {
            return Some(WorldEnemyKind::MarauderRanged);
        }
        return Some(WorldEnemyKind::PsychoMelee);
    }

    None
}

fn collect_population_hints(pkg: &Package, export_idx: i32, entries: &[PropEntry], hints: &mut Vec<String>) {
    for field in [
        "PopulationDef",
        "ParentEncounter",
        "Encounter",
        "PawnBalanceDefinition",
        "BalanceDefinition",
        "SpawnedActorClass",
    ] {
        if let Some(obj_ref) = pop_prop_object(entries, field) {
            if let Ok(path) = pkg.path_of(obj_ref) {
                hints.push(path);
            }
            // Follow one local export hop (e.g., local PopulationDefinition / PopulationEncounter) for richer hints.
            if obj_ref > 0
                && obj_ref != export_idx
                && let Some(sub_entries) = read_population_export_props(pkg, obj_ref)
            {
                for sub_field in ["PopulationDef", "BalanceDefinition", "PawnBalanceDefinition", "SpawnFactory"] {
                    if let Some(sub_ref) = pop_prop_object(&sub_entries, sub_field)
                        && let Ok(sub_path) = pkg.path_of(sub_ref)
                    {
                        hints.push(sub_path);
                    }
                }
            }
        }
    }
    for text_field in ["Tag", "PopulationTag", "DenName"] {
        if let Some(entry) = entries.iter().find(|e| e.name == text_field) {
            match &entry.value {
                PropValue::Name(s) | PropValue::Str(s) if !s.is_empty() && !s.eq_ignore_ascii_case("None") => {
                    hints.push(s.clone());
                }
                _ => {}
            }
        }
    }
}

/// Scans a single loaded `.upk` [`Package`] for placed `PopulationOpportunityDen` and `WillowPopulationPoint`
/// enemy spawn points, skipping non-finite coordinates and hidden/non-enemy points (HOST STAND-IN, UNVERIFIED).
pub fn extract_population_dens_from_package(pkg: &Package) -> Vec<WorldEnemySpawnPoint> {
    let mut out = Vec::new();
    let mut seen_ids: DetSet<String> = DetSet::new();

    for idx in 1..=pkg.exports.len() as i32 {
        if out.len() >= MAX_WORLD_ENEMY_SPAWN_POINTS {
            break;
        }
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let Some(kind) = classify_population_export_class(&class_path) else {
            continue;
        };
        let Some(entries) = read_population_export_props(pkg, idx) else {
            continue;
        };
        if pop_prop_bool(&entries, "bHidden").unwrap_or(false)
            && pop_prop_bool(&entries, "bInitiallyDisabled").unwrap_or(false)
        {
            continue;
        }
        let Some(location) = pop_prop_vec3(&entries, "Location") else {
            continue;
        };
        if !location.iter().all(|c| c.is_finite()) {
            continue;
        }

        let Ok(obj_path) = pkg.path_of(idx) else {
            continue;
        };
        let mut hints = vec![obj_path.clone(), class_path];
        if exp.archetype != 0
            && let Ok(arch_path) = pkg.path_of(exp.archetype)
        {
            hints.push(arch_path);
        }
        collect_population_hints(pkg, idx, &entries, &mut hints);

        let is_den = kind == PopulationExportKind::Den;
        let Some(archetype) = classify_world_enemy_hints(&hints, &pkg.name, is_den) else {
            continue;
        };
        let is_boss = archetype.is_boss();

        let yaw_deg = pop_prop_yaw_deg(&entries, "Rotation").unwrap_or(0.0);
        let den_radius_uu = pop_prop_f32(&entries, &["OpportunityRadius", "SpawnRadius", "ActivationRadius"])
            .filter(|&r| r.is_finite() && r > 0.0)
            .map_or(DEFAULT_DEN_RADIUS_UU, |r| r.clamp(64.0, 4096.0));
        let default_max = if is_boss {
            1
        } else if is_den {
            3
        } else {
            2
        };
        let max_active = pop_prop_usize(&entries, &["MaxActiveActors", "MaxActiveActorsInDen", "MaxActors"])
            .map_or(default_max, |n| n.clamp(1, MAX_ACTIVE_ENEMIES_PER_DEN));
        let default_respawn = if is_boss {
            DEFAULT_BOSS_RESPAWN_DELAY_SEC
        } else {
            DEFAULT_DEN_RESPAWN_DELAY_SEC
        };
        let respawn_delay_sec = pop_prop_f32(&entries, &["RespawnDelay", "RespawnTime", "CooldownTime"])
            .filter(|&s| s.is_finite() && s >= 0.0)
            .unwrap_or(default_respawn);

        let pop_def_leaf = pop_prop_object(&entries, "PopulationDef")
            .and_then(|r| pkg.path_of(r).ok())
            .and_then(|p| p.rsplit('.').next().map(str::to_string))
            .filter(|leaf| {
                !leaf.is_empty()
                    && !obj_path
                        .to_ascii_lowercase()
                        .contains(&leaf.to_ascii_lowercase())
            });
        let id = match pop_def_leaf {
            Some(leaf) => format!("{}.{obj_path}.{leaf}", pkg.name),
            None => format!("{}.{obj_path}", pkg.name),
        };
        if !seen_ids.insert(id.clone()) {
            continue;
        }

        out.push(WorldEnemySpawnPoint {
            id,
            level_name: pkg.name.clone(),
            location,
            yaw_deg,
            archetype,
            is_boss,
            den_radius_uu,
            max_active,
            respawn_delay_sec,
        });
    }

    out
}

fn canonical_level_stem(raw: &str) -> String {
    let trimmed = raw.trim();
    let no_ext = trimmed
        .strip_suffix(".upk")
        .or_else(|| trimmed.strip_suffix(".UPK"))
        .unwrap_or(trimmed);
    match no_ext.to_ascii_lowercase().as_str() {
        "glacialintro_p" | "glacialintro" | "windshearwaste" => "Glacial_P".to_string(),
        "threehornsdivide_p" | "threehornsdivide" => "Ice_P".to_string(),
        "threehornsvalley_p" | "threehornsvalley" => "Frost_P".to_string(),
        _ => no_ext.to_string(),
    }
}

fn discover_streaming_sublevels(pkg: &Package) -> Vec<String> {
    let mut sublevels = Vec::new();
    for idx in 1..=pkg.exports.len() as i32 {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let leaf = class_path.rsplit('.').next().unwrap_or(&class_path);
        if !leaf.starts_with("LevelStreaming") {
            continue;
        }
        if let Ok(stream) = props::read_tagged(pkg, idx, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
            && let Some(PropValue::Name(name) | PropValue::Str(name)) = stream
                .entries
                .iter()
                .find(|e| e.name == "PackageName")
                .map(|e| &e.value)
            && !name.is_empty()
            && !name.eq_ignore_ascii_case("None")
        {
            sublevels.push(name.clone());
        }
    }
    sublevels
}

fn resolve_level_upk(cooked: &Path, stem: &str) -> Option<std::path::PathBuf> {
    let filename = if stem.ends_with(".upk") || stem.ends_with(".UPK") {
        stem.to_string()
    } else {
        format!("{stem}.upk")
    };
    let candidate = ow_core::install::resolve_or_join(cooked, &filename).ok()?;
    if candidate.is_file() {
        return Some(candidate);
    }
    let aliased = canonical_level_stem(stem);
    if !aliased.eq_ignore_ascii_case(stem) {
        let alias_file = format!("{aliased}.upk");
        let alias_path = ow_core::install::resolve_or_join(cooked, &alias_file).ok()?;
        if alias_path.is_file() {
            return Some(alias_path);
        }
    }
    None
}

/// Extracts world enemy spawn points from one or more installed level `.upk` packages (and any streaming sublevels
/// referenced by `LevelStreaming*` exports inside persistent `*_P.upk` packages), scanning `PopulationOpportunityDen`
/// and `WillowPopulationPoint` exports read-only via `ow_package::Package::load`.
///
/// Deterministically caps output at [`MAX_WORLD_ENEMY_SPAWN_POINTS`] (`64`) and skips missing files, unreadable
/// exports, non-enemy points, and non-finite coordinates (HOST STAND-IN extraction, UNVERIFIED in game).
pub fn extract_population_dens_from_packages(cooked: &Path, level_names: &[&str]) -> Vec<WorldEnemySpawnPoint> {
    let mut out = Vec::new();
    let mut seen_packages: DetSet<String> = DetSet::new();
    let mut seen_ids: DetSet<String> = DetSet::new();
    let mut queue: Vec<String> = level_names.iter().map(|s| (*s).to_string()).collect();
    let mut cursor = 0usize;

    while cursor < queue.len() && out.len() < MAX_WORLD_ENEMY_SPAWN_POINTS {
        let raw_name = queue[cursor].clone();
        cursor += 1;
        if raw_name.trim().is_empty() {
            continue;
        }
        let Some(pkg_path) = resolve_level_upk(cooked, &raw_name) else {
            continue;
        };
        let key = pkg_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !seen_packages.insert(key) {
            continue;
        }
        let Ok(pkg) = Package::load(&pkg_path) else {
            continue;
        };

        for sub in discover_streaming_sublevels(&pkg) {
            let sub_key = sub.to_ascii_lowercase();
            if !seen_packages.contains(&sub_key) {
                queue.push(sub);
            }
        }

        for sp in extract_population_dens_from_package(&pkg) {
            if out.len() >= MAX_WORLD_ENEMY_SPAWN_POINTS {
                break;
            }
            if seen_ids.insert(sp.id.clone()) {
                out.push(sp);
            }
        }
    }

    out
}

/// Returns `true` when `map_name` identifies Chapter 1's Windshear Waste (`Glacial_P` / `GlacialIntro_P`
/// or a streamed `Glacial_*` sublevel) whose opening Bullymong dens and Knuckle Dragger boss are
/// exclusively owned by [`crate::early_campaign::EarlyCampaignController`] (lane L5-G1; **UNVERIFIED**).
pub fn is_glacial_story_map(map_name: &str) -> bool {
    let trimmed = map_name.trim().to_ascii_lowercase();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(&trimmed);
    let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
    matches!(
        stem,
        "glacial_p" | "glacial" | "glacialintro_p" | "glacialintro" | "windshearwaste"
    ) || stem.starts_with("glacial_")
}

/// Returns `true` when `spawn` is a generic `WorldEncounterDirector` Knuckle Dragger or Bullymong den
/// overlapping Chapter 1's [`crate::early_campaign::EarlyCampaignController`] on `Glacial_P` so it must
/// be filtered out BEFORE activation (lane L5-G1; **UNVERIFIED** host ownership rule).
pub fn is_story_owned_glacial_spawn(map_name: &str, spawn: &WorldEnemySpawnPoint) -> bool {
    if !is_glacial_story_map(map_name) && !is_glacial_story_map(&spawn.level_name) {
        return false;
    }
    if matches!(
        spawn.archetype,
        WorldEnemyKind::BossKnuckleDragger
            | WorldEnemyKind::BullymongMonglet
            | WorldEnemyKind::BullymongAdult
    ) {
        return true;
    }
    let id_lower = spawn.id.to_ascii_lowercase();
    id_lower.contains("knuckledragger")
        || id_lower.contains("knuckle_dragger")
        || id_lower.contains("primalbeast")
        || id_lower.contains("bullymong")
        || id_lower.contains("monglet")
}

/// Filters out generic spawns owned by [`crate::early_campaign::EarlyCampaignController`] on Chapter 1's
/// `Glacial_P` (`BossKnuckleDragger` and overlapping Bullymong dens) BEFORE director activation
/// (lane L5-G1; **UNVERIFIED** host ownership rule).
pub fn filter_story_owned_glacial_spawns(
    map_name: &str,
    spawns: Vec<WorldEnemySpawnPoint>,
) -> Vec<WorldEnemySpawnPoint> {
    spawns
        .into_iter()
        .filter(|sp| !is_story_owned_glacial_spawn(map_name, sp))
        .collect()
}

/// Returns `true` when `map_name` identifies Chapter 2's Southern Shelf (`SouthernShelf_P` or a
/// streamed `SouthernShelf_*` sublevel) whose Boom & Bewm, Captain Flynt, and opening Liar's Berg
/// Bullymong wave are owned by [`crate::early_campaign::EarlyCampaignController`]
/// (lane W2-AI-DOORS; **UNVERIFIED** host ownership rule).
pub fn is_southern_shelf_story_map(map_name: &str) -> bool {
    let trimmed = map_name.trim().to_ascii_lowercase();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(&trimmed);
    let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
    matches!(
        stem,
        "southernshelf_p" | "southernshelf" | "southern_shelf_p" | "southern_shelf"
    ) || stem.starts_with("southernshelf_")
        || stem.starts_with("southern_shelf_")
}

fn is_story_owned_southern_shelf_entry(archetype: WorldEnemyKind, id: &str) -> bool {
    // Story bosses owned by EarlyCampaignController on Southern Shelf (`PopDef_Boom`,
    // `PopDef_BoomBoom`, `PopDef_Flynt`).
    if matches!(
        archetype,
        WorldEnemyKind::BossBoomBewm | WorldEnemyKind::BossCaptainFlynt
    ) {
        return true;
    }

    let id_lower = id.to_ascii_lowercase();
    if id_lower.contains("popdef_boomboom")
        || id_lower.contains("popdef_boom")
        || id_lower.contains("boombewm")
        || id_lower.contains("boom_bewm")
        || id_lower.contains("popdef_flynt")
        || id_lower.contains("captainflynt")
        || id_lower.contains("captain_flynt")
        || id_lower.contains("boss_flynt")
        || id_lower.contains("boss_boombewm")
    {
        return true;
    }

    // Preserve ALL open-world Bandit (`PopDef_BanditMix_Glacial`, Marauder, Psycho), Rakk
    // (`PopDef_Rakk`), and Tundra Bullymong (`PopDef_PrimalBeastMix_Ice`, `tundra`) dens.
    if id_lower.contains("popdef_banditmix")
        || id_lower.contains("bandit")
        || id_lower.contains("marauder")
        || id_lower.contains("psycho")
        || id_lower.contains("popdef_rakk")
        || id_lower.contains("rakk")
        || id_lower.contains("primalbeastmix_ice")
        || id_lower.contains("tundra")
    {
        return false;
    }

    // Strip opening Liar's Berg story Bullymong dens (`PopDef_PrimalBeastMix_GlacialIntro`,
    // `PopDef_PrimalBeast_Monglet`, fallback `monglet_den_0`, and explicitly Liar's Berg tagged
    // Bullymong dens) while keeping generic adult Tundra Bullymong dens (`PopDef_PrimalBeast`) alive.
    if archetype == WorldEnemyKind::BullymongMonglet {
        return true;
    }
    let is_bullymong = archetype == WorldEnemyKind::BullymongAdult
        || id_lower.contains("primalbeast")
        || id_lower.contains("bullymong")
        || id_lower.contains("monglet");
    if is_bullymong
        && (id_lower.contains("glacialintro")
            || id_lower.contains("primalbeast_monglet")
            || id_lower.contains("monglet")
            || id_lower.contains("liarsberg")
            || id_lower.contains("liars_berg")
            || id_lower.contains("opening_bullymong")
            || id_lower.contains("story_bullymong"))
    {
        return true;
    }

    false
}

/// Returns `true` when `spawn` is a story-owned Chapter 2 Southern Shelf boss (`PopDef_Boom`,
/// `PopDef_BoomBoom`, `PopDef_Flynt`) or opening Liar's Berg story Bullymong den overlapping
/// [`crate::early_campaign::EarlyCampaignController`], while preserving open-world Bandit
/// (`PopDef_BanditMix_Glacial`, Marauder, Psycho), Rakk (`PopDef_Rakk`), and Tundra Bullymong dens
/// (lane W2-AI-DOORS; **UNVERIFIED** host ownership rule).
pub fn is_story_owned_southern_shelf_spawn(map_name: &str, spawn: &WorldEnemySpawnPoint) -> bool {
    if !is_southern_shelf_story_map(map_name) && !is_southern_shelf_story_map(&spawn.level_name) {
        return false;
    }
    is_story_owned_southern_shelf_entry(spawn.archetype, &spawn.id)
}

/// Filters out story-owned Chapter 2 Southern Shelf bosses (`PopDef_Boom`, `PopDef_BoomBoom`,
/// `PopDef_Flynt`) and opening Liar's Berg story Bullymong dens BEFORE director activation while
/// preserving open-world Bandit, Rakk, and Tundra Bullymong dens
/// (lane W2-AI-DOORS; **UNVERIFIED** host ownership rule).
pub fn filter_story_owned_southern_shelf_spawns(
    map_name: &str,
    spawns: Vec<WorldEnemySpawnPoint>,
) -> Vec<WorldEnemySpawnPoint> {
    spawns
        .into_iter()
        .filter(|sp| !is_story_owned_southern_shelf_spawn(map_name, sp))
        .collect()
}

/// Convenience wrapper over [`extract_population_dens_from_packages`] that extracts world enemy spawn points for
/// every level currently loaded in `scene` (HOST STAND-IN, UNVERIFIED in game).
pub fn extract_world_enemy_spawns_from_scene(cooked: &Path, scene: &crate::scene::Scene) -> Vec<WorldEnemySpawnPoint> {
    let names: Vec<&str> = scene.levels.iter().map(|lvl| lvl.name.as_str()).collect();
    if names.is_empty() {
        extract_population_dens_from_packages(cooked, &[scene.map.as_str()])
    } else {
        extract_population_dens_from_packages(cooked, &names)
    }
}

/// Host stand-in fallback spawns when a synthetic or empty map contains no extracted population dens
/// (**UNVERIFIED** coordinates and tuning; never replaces real installed map extractions when dens are present).
pub fn fallback_opening_zone_spawns(map_name: &str) -> Vec<WorldEnemySpawnPoint> {
    let key = map_name.to_ascii_lowercase();
    let level_name = if map_name.trim().is_empty() {
        "SyntheticZone".to_string()
    } else {
        map_name.to_string()
    };

    let make = |suffix: &str, location: [f64; 3], yaw_deg: f32, archetype: WorldEnemyKind, max_active: usize| {
        let is_boss = archetype.is_boss();
        WorldEnemySpawnPoint {
            id: format!("fallback.{level_name}.{suffix}"),
            level_name: level_name.clone(),
            location,
            yaw_deg,
            archetype,
            is_boss,
            den_radius_uu: DEFAULT_DEN_RADIUS_UU,
            max_active,
            respawn_delay_sec: if is_boss {
                DEFAULT_BOSS_RESPAWN_DELAY_SEC
            } else {
                DEFAULT_DEN_RESPAWN_DELAY_SEC
            },
        }
    };

    if key.contains("glacial") || key.contains("windshear") {
        vec![
            make("monglet_den_0", [1200.0, 200.0, 0.0], 180.0, WorldEnemyKind::BullymongMonglet, 3),
            make("bullymong_den_1", [2600.0, -450.0, 0.0], 150.0, WorldEnemyKind::BullymongAdult, 2),
            make("boss_knuckledragger", [4200.0, 0.0, 0.0], 180.0, WorldEnemyKind::BossKnuckleDragger, 1),
        ]
    } else if key.contains("southernshelf") || key.contains("southern_shelf") {
        vec![
            make("monglet_den_0", [1100.0, 350.0, 0.0], 180.0, WorldEnemyKind::BullymongMonglet, 3),
            make("psycho_den_1", [2400.0, -300.0, 0.0], 135.0, WorldEnemyKind::PsychoMelee, 2),
            make("marauder_den_2", [3100.0, 500.0, 0.0], 210.0, WorldEnemyKind::MarauderRanged, 2),
            make("boss_boombewm", [4800.0, -200.0, 0.0], 180.0, WorldEnemyKind::BossBoomBewm, 1),
            make("boss_flynt", [6400.0, 150.0, 0.0], 180.0, WorldEnemyKind::BossCaptainFlynt, 1),
        ]
    } else if key.contains("threehorns") || key.contains("ice_p") || key.contains("frost") {
        vec![
            make("skag_den_0", [1000.0, 150.0, 0.0], 180.0, WorldEnemyKind::SkagPup, 3),
            make("bullymong_den_1", [2300.0, -400.0, 0.0], 160.0, WorldEnemyKind::BullymongAdult, 2),
            make("marauder_den_2", [3600.0, 250.0, 0.0], 195.0, WorldEnemyKind::MarauderRanged, 2),
        ]
    } else {
        vec![
            make("monglet_den_0", [900.0, 0.0, 0.0], 180.0, WorldEnemyKind::BullymongMonglet, 2),
            make("psycho_den_1", [1700.0, 300.0, 0.0], 200.0, WorldEnemyKind::PsychoMelee, 2),
            make("marauder_den_2", [2300.0, -250.0, 0.0], 160.0, WorldEnemyKind::MarauderRanged, 2),
        ]
    }
}

// ---------------------------------------------------------------------------------------------------------------
// WorldEncounterDirector: Combat AI, Elemental DoT Ticks, Shield Recharge, Loot Explosions & Respawn
// (HOST STAND-IN, UNVERIFIED in game)
// ---------------------------------------------------------------------------------------------------------------

/// Deterministic loot explosion and XP award emitted once upon an enemy's death (HOST STAND-IN, UNVERIFIED).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyLootExplosion {
    pub origin: [f32; 3],
    pub enemy_level: u32,
    pub is_boss: bool,
    pub seed: u64,
    pub drop_count: usize,
    pub cash_amount: u32,
    pub xp_awarded: u32,
}

/// Ranged projectile fired by an enemy toward the player (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyProjectileShot {
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    pub speed_uu: f32,
    pub damage: f32,
    pub element: Option<ElementalDotKind>,
}

/// Melee hit landed by a rushing enemy on the player during a director step (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyMeleeHit {
    pub attacker_id: u64,
    pub archetype: WorldEnemyKind,
    pub origin: [f32; 3],
    pub damage: f32,
    pub element: Option<ElementalDotKind>,
}

/// Outcome returned by [`WorldEncounterDirector::apply_damage`] (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldEnemyDamageOutcome {
    pub shield_damage: f32,
    pub health_damage: f32,
    pub total_damage: f32,
    pub killed: bool,
    pub loot: Option<EnemyLootExplosion>,
}

/// Combat AI state machine state for one live world enemy (HOST STAND-IN, UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldEnemyAiState {
    Idle,
    RushMelee,
    StrafeCover,
    LeashReturn,
    Dead,
}

/// Live enemy instance managed by [`WorldEncounterDirector`] (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldEnemyInstance {
    pub entity_id: u64,
    pub spawn_id: String,
    pub level_name: String,
    pub archetype: WorldEnemyKind,
    pub is_boss: bool,
    pub enemy_level: u32,
    pub home_location: [f64; 3],
    pub location: [f64; 3],
    pub yaw_deg: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub shield: f32,
    pub max_shield: f32,
    pub shield_recharge_delay_sec: f32,
    pub state: WorldEnemyAiState,
    pub attack_cooldown_sec: f32,
    pub strafe_dir: f32,
    pub strafe_timer_sec: f32,
    pub active_dots: Vec<ActiveElementalDot>,
    pub loot_emitted: bool,
}

impl WorldEnemyInstance {
    pub fn is_alive(&self) -> bool {
        self.state != WorldEnemyAiState::Dead && self.hp > 0.0
    }

    pub fn is_slagged(&self) -> bool {
        self.active_dots
            .iter()
            .any(|d| d.kind == ElementalDotKind::Slag && d.remaining_sec > 0.0)
    }

    pub fn health_fraction(&self) -> f32 {
        if self.max_hp <= 0.0 || !self.hp.is_finite() || !self.max_hp.is_finite() {
            0.0
        } else {
            (self.hp / self.max_hp).clamp(0.0, 1.0)
        }
    }

    pub fn shield_fraction(&self) -> f32 {
        if self.max_shield <= 0.0 || !self.shield.is_finite() || !self.max_shield.is_finite() {
            0.0
        } else {
            (self.shield / self.max_shield).clamp(0.0, 1.0)
        }
    }

    pub fn display_name(&self) -> &'static str {
        self.archetype.display_name()
    }
}

/// Aggregated combat outputs produced by one [`WorldEncounterDirector::step`] tick (HOST STAND-IN, UNVERIFIED).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldEncounterStepReport {
    pub spawned_ids: Vec<u64>,
    pub projectiles: Vec<EnemyProjectileShot>,
    pub melee_hits: Vec<EnemyMeleeHit>,
    pub player_melee_damage: f32,
    pub dot_damage_dealt: f32,
    pub loot_explosions: Vec<EnemyLootExplosion>,
    pub xp_awarded: u32,
}

#[derive(Debug, Clone, Default)]
struct DenRuntimeState {
    active_entity_ids: Vec<u64>,
    respawn_timer_sec: f32,
    activated_once: bool,
}

/// Deterministic encounter director that spawns world enemies from [`WorldEnemySpawnPoint`] dens as the player
/// approaches, steps melee/ranged combat AI, ticks elemental DoTs & Slag multipliers, recharges shields, emits
/// [`EnemyLootExplosion`] on death, and manages leash returns & timed den respawns (HOST STAND-IN, UNVERIFIED).
#[derive(Debug, Clone)]
pub struct WorldEncounterDirector {
    spawns: Vec<WorldEnemySpawnPoint>,
    den_states: DetMap<String, DenRuntimeState>,
    enemies: DetMap<u64, WorldEnemyInstance>,
    next_entity_id: u64,
    world_seed: u64,
    rng_state: u64,
    enemy_level: u32,
    activation_range_uu: f64,
    aggro_range_uu: f64,
    leash_range_uu: f64,
    total_kills: u64,
    total_xp_awarded: u64,
}

impl WorldEncounterDirector {
    /// Creates a deterministic encounter director from `spawns` and `world_seed`, dropping any spawn point with
    /// non-finite coordinates and clamping counts to [`MAX_WORLD_ENEMY_SPAWN_POINTS`].
    pub fn new(spawns: Vec<WorldEnemySpawnPoint>, world_seed: u64) -> Self {
        let mut clean_spawns = Vec::new();
        let mut den_states = DetMap::new();
        let mut used_ids: DetSet<String> = DetSet::new();

        for mut sp in spawns {
            if clean_spawns.len() >= MAX_WORLD_ENEMY_SPAWN_POINTS {
                break;
            }
            if !sp.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            if !sp.yaw_deg.is_finite() {
                sp.yaw_deg = 0.0;
            }
            if !sp.den_radius_uu.is_finite() || sp.den_radius_uu <= 0.0 {
                sp.den_radius_uu = DEFAULT_DEN_RADIUS_UU;
            } else {
                sp.den_radius_uu = sp.den_radius_uu.clamp(32.0, 4096.0);
            }
            sp.max_active = sp.max_active.clamp(1, MAX_ACTIVE_ENEMIES_PER_DEN);
            if !sp.respawn_delay_sec.is_finite() || sp.respawn_delay_sec < 0.0 {
                sp.respawn_delay_sec = if sp.is_boss {
                    DEFAULT_BOSS_RESPAWN_DELAY_SEC
                } else {
                    DEFAULT_DEN_RESPAWN_DELAY_SEC
                };
            }
            if sp.id.is_empty() || !used_ids.insert(sp.id.clone()) {
                let base = sp.id.clone();
                let mut suffix = clean_spawns.len();
                let disambiguated = loop {
                    let cand = format!("{base}#{suffix}");
                    if used_ids.insert(cand.clone()) {
                        break cand;
                    }
                    suffix = suffix.saturating_add(1);
                };
                sp.id = disambiguated;
            }
            den_states.insert(sp.id.clone(), DenRuntimeState::default());
            clean_spawns.push(sp);
        }

        let seed_init = splitmix64(world_seed ^ 0x9E37_79B9_7F4A_7C15);
        Self {
            spawns: clean_spawns,
            den_states,
            enemies: DetMap::new(),
            next_entity_id: 1,
            world_seed,
            rng_state: if seed_init == 0 { 1 } else { seed_init },
            enemy_level: 1,
            activation_range_uu: WORLD_ENCOUNTER_ACTIVATION_RANGE_UU,
            aggro_range_uu: WORLD_ENCOUNTER_AGGRO_RANGE_UU,
            leash_range_uu: WORLD_ENCOUNTER_LEASH_RANGE_UU,
            total_kills: 0,
            total_xp_awarded: 0,
        }
    }

    /// Sets the encounter enemy level (clamped to `>= 1`; HOST STAND-IN scaling, UNVERIFIED in game).
    pub fn with_enemy_level(mut self, level: u32) -> Self {
        self.enemy_level = level.max(1);
        self
    }

    /// Removes any story-owned spawns owned by [`crate::early_campaign::EarlyCampaignController`]
    /// and any already-active instances spawned from them:
    /// - Chapter 1 `Glacial_P`: `BossKnuckleDragger` and Bullymong dens (lane L5-G1);
    /// - Chapter 2 `SouthernShelf_P`: `PopDef_Boom`, `PopDef_BoomBoom`, `PopDef_Flynt`, and opening
    ///   Liar's Berg story Bullymong dens while preserving open-world Bandit, Rakk, and Tundra
    ///   Bullymong dens (lane W2-AI-DOORS).
    ///
    /// (**UNVERIFIED** host ownership rule).
    pub fn filter_story_owned_spawns(&mut self, map_name: &str) -> usize {
        let mut removed_spawn_ids: DetSet<String> = DetSet::new();
        let before_spawns = self.spawns.len();
        self.spawns.retain(|sp| {
            if is_story_owned_glacial_spawn(map_name, sp)
                || is_story_owned_southern_shelf_spawn(map_name, sp)
            {
                removed_spawn_ids.insert(sp.id.clone());
                false
            } else {
                true
            }
        });
        for id in &removed_spawn_ids {
            self.den_states.remove(id);
        }
        let before_enemies = self.enemies.len();
        self.enemies.retain(|_, enemy| {
            if removed_spawn_ids.contains(&enemy.spawn_id) {
                return false;
            }
            if (is_glacial_story_map(map_name) || is_glacial_story_map(&enemy.level_name))
                && matches!(
                    enemy.archetype,
                    WorldEnemyKind::BossKnuckleDragger
                        | WorldEnemyKind::BullymongMonglet
                        | WorldEnemyKind::BullymongAdult
                )
            {
                return false;
            }
            if (is_southern_shelf_story_map(map_name)
                || is_southern_shelf_story_map(&enemy.level_name))
                && is_story_owned_southern_shelf_entry(enemy.archetype, &enemy.spawn_id)
            {
                return false;
            }
            true
        });
        before_spawns.saturating_sub(self.spawns.len())
            + before_enemies.saturating_sub(self.enemies.len())
    }

    /// Builder convenience over [`Self::filter_story_owned_spawns`].
    pub fn without_story_owned_spawns(mut self, map_name: &str) -> Self {
        let _ = self.filter_story_owned_spawns(map_name);
        self
    }

    pub fn set_enemy_level(&mut self, level: u32) {
        self.enemy_level = level.max(1);
    }

    /// Overrides activation, aggro, and leash distances (uu) when finite and positive.
    pub fn with_ranges(mut self, activation_uu: f64, aggro_uu: f64, leash_uu: f64) -> Self {
        if activation_uu.is_finite() && activation_uu > 0.0 {
            self.activation_range_uu = activation_uu;
        }
        if aggro_uu.is_finite() && aggro_uu > 0.0 {
            self.aggro_range_uu = aggro_uu;
        }
        if leash_uu.is_finite() && leash_uu > 0.0 {
            self.leash_range_uu = leash_uu;
        }
        self
    }

    pub fn spawns(&self) -> &[WorldEnemySpawnPoint] {
        &self.spawns
    }

    pub fn enemies(&self) -> &DetMap<u64, WorldEnemyInstance> {
        &self.enemies
    }

    pub fn enemy(&self, entity_id: u64) -> Option<&WorldEnemyInstance> {
        self.enemies.get(&entity_id)
    }

    pub fn active_enemy_count(&self) -> usize {
        self.enemies.values().filter(|e| e.is_alive()).count()
    }

    pub fn total_kills(&self) -> u64 {
        self.total_kills
    }

    pub fn total_xp_awarded(&self) -> u64 {
        self.total_xp_awarded
    }

    fn next_u64(&mut self) -> u64 {
        self.rng_state = splitmix64(self.rng_state.wrapping_add(0x9E37_79B9_7F4A_7C15));
        self.rng_state
    }

    fn next_unit_f32(&mut self) -> f32 {
        let bits = (self.next_u64() >> 40) as u32;
        (bits as f32) / ((1u32 << 24) as f32)
    }

    fn spawn_from_den(&mut self, den_idx: usize) -> Vec<u64> {
        let sp = self.spawns[den_idx].clone();
        let count = sp.max_active.clamp(1, MAX_ACTIVE_ENEMIES_PER_DEN);
        let spread = f64::from(sp.den_radius_uu) * 0.35;
        let level = self.enemy_level.max(1);
        let level_scale = 1.0 + 0.12 * ((level - 1) as f32);
        let max_hp = sp.archetype.base_hp() * level_scale;
        let max_shield = sp.archetype.shield_hp() * level_scale;

        let mut spawned = Vec::with_capacity(count);
        for slot in 0..count {
            let entity_id = self.next_entity_id;
            self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);

            let loc = if count == 1 || sp.is_boss {
                sp.location
            } else {
                let angle = (slot as f64) * (std::f64::consts::TAU / (count as f64));
                [
                    sp.location[0] + cos_f64(angle) * spread,
                    sp.location[1] + sin_f64(angle) * spread,
                    sp.location[2],
                ]
            };

            let strafe_dir = if (self.next_u64() & 1) == 0 { 1.0 } else { -1.0 };
            let strafe_timer = 1.4 + self.next_unit_f32() * 1.1;

            let inst = WorldEnemyInstance {
                entity_id,
                spawn_id: sp.id.clone(),
                level_name: sp.level_name.clone(),
                archetype: sp.archetype,
                is_boss: sp.is_boss || sp.archetype.is_boss(),
                enemy_level: level,
                home_location: loc,
                location: loc,
                yaw_deg: sp.yaw_deg,
                hp: max_hp,
                max_hp,
                shield: max_shield,
                max_shield,
                shield_recharge_delay_sec: 0.0,
                state: WorldEnemyAiState::Idle,
                attack_cooldown_sec: 0.0,
                strafe_dir,
                strafe_timer_sec: strafe_timer,
                active_dots: Vec::new(),
                loot_emitted: false,
            };
            self.enemies.insert(entity_id, inst);
            spawned.push(entity_id);
        }

        if let Some(ds) = self.den_states.get_mut(&sp.id) {
            for old_id in ds.active_entity_ids.drain(..) {
                if self.enemies.get(&old_id).is_some_and(|e| !e.is_alive()) {
                    self.enemies.remove(&old_id);
                }
            }
            ds.active_entity_ids = spawned.clone();
            ds.respawn_timer_sec = 0.0;
            ds.activated_once = true;
        }
        spawned
    }

    /// Applies an elemental DoT (or Slag debuff when `dps >= 0.0`) onto an alive enemy.
    /// Rejects non-finite values, negative DPS, non-positive durations, or unknown/dead enemies.
    pub fn apply_elemental_dot(&mut self, entity_id: u64, dot: ActiveElementalDot) -> bool {
        if !dot.dps.is_finite() || dot.dps < 0.0 || !dot.remaining_sec.is_finite() || dot.remaining_sec <= 0.0 {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() {
            return false;
        }
        if let Some(existing) = enemy.active_dots.iter_mut().find(|d| d.kind == dot.kind) {
            existing.dps = existing.dps.max(dot.dps);
            existing.remaining_sec = existing.remaining_sec.max(dot.remaining_sec);
        } else {
            enemy.active_dots.push(dot);
        }
        true
    }

    /// Applies direct or elemental damage to an alive enemy, respecting Slag `2.0x`, Shock vs shield,
    /// Fire vs flesh, and Corrosive vs armor multipliers (HOST STAND-IN, UNVERIFIED). Emits a deterministic
    /// [`EnemyLootExplosion`] once when the hit kills the enemy.
    pub fn apply_damage(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
    ) -> Option<WorldEnemyDamageOutcome> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let is_slagged = self.enemies.get(&entity_id)?.is_slagged();
        self.apply_damage_with_slag(entity_id, raw_damage, element, is_slagged)
    }

    fn apply_damage_with_slag(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        is_slagged: bool,
    ) -> Option<WorldEnemyDamageOutcome> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let enemy = self.enemies.get_mut(&entity_id)?;
        if !enemy.is_alive() {
            return None;
        }

        let slag_mult = if is_slagged && element != Some(ElementalDotKind::Slag) {
            SLAG_DAMAGE_MULTIPLIER
        } else {
            1.0
        };

        enemy.shield_recharge_delay_sec = ENEMY_SHIELD_RECHARGE_DELAY_SEC;

        let mut remaining_raw = raw_damage;
        let mut shield_damage = 0.0f32;
        if enemy.shield > 0.0 {
            let shield_mult = element.map_or(1.0, ElementalDotKind::vs_shield_multiplier);
            let effective_mult = slag_mult * shield_mult;
            let potential_shield = remaining_raw * effective_mult;
            if potential_shield <= enemy.shield {
                shield_damage = potential_shield;
                enemy.shield = (enemy.shield - potential_shield).max(0.0);
                remaining_raw = 0.0;
            } else {
                shield_damage = enemy.shield;
                let consumed_raw = if effective_mult > 0.0 {
                    enemy.shield / effective_mult
                } else {
                    remaining_raw
                };
                enemy.shield = 0.0;
                remaining_raw = (remaining_raw - consumed_raw).max(0.0);
            }
        }

        let mut health_damage = 0.0f32;
        if remaining_raw > 0.0 {
            let surface_mult = if enemy.archetype.is_armored() {
                element.map_or(1.0, ElementalDotKind::vs_armor_multiplier)
            } else {
                element.map_or(1.0, ElementalDotKind::vs_flesh_multiplier)
            };
            let potential_hp = remaining_raw * slag_mult * surface_mult;
            let applied_hp = potential_hp.min(enemy.hp);
            health_damage = applied_hp;
            enemy.hp = (enemy.hp - potential_hp).max(0.0);
        }

        let total_damage = shield_damage + health_damage;
        let killed = enemy.hp <= 0.0;
        let mut loot = None;
        if killed {
            enemy.state = WorldEnemyAiState::Dead;
            enemy.active_dots.clear();
            if !enemy.loot_emitted {
                enemy.loot_emitted = true;
                let origin = [enemy.location[0] as f32, enemy.location[1] as f32, enemy.location[2] as f32];
                let enemy_level = enemy.enemy_level;
                let is_boss = enemy.is_boss;
                let archetype = enemy.archetype;
                let kill_index = self.total_kills.wrapping_add(1);
                let seed = splitmix64(
                    self.world_seed
                        ^ entity_id.wrapping_mul(0xBF58_476D_1CE4_E5B9)
                        ^ kill_index.wrapping_mul(0x94D0_49BB_1331_11EB),
                );
                let base_xp = archetype.xp_reward();
                let xp_awarded = base_xp.saturating_add(base_xp.saturating_mul(enemy_level.saturating_sub(1)) / 5);
                let drop_count = archetype.loot_drop_count();
                let cash_base = if is_boss { 250u32 } else { 25u32 };
                let cash_var = ((seed >> 16) as u32) % (if is_boss { 200 } else { 35 });
                let cash_amount = cash_base
                    .saturating_add(cash_var)
                    .saturating_mul(enemy_level.max(1));

                self.total_kills = kill_index;
                self.total_xp_awarded = self.total_xp_awarded.saturating_add(u64::from(xp_awarded));
                loot = Some(EnemyLootExplosion {
                    origin,
                    enemy_level,
                    is_boss,
                    seed,
                    drop_count,
                    cash_amount,
                    xp_awarded,
                });
            }
        }

        Some(WorldEnemyDamageOutcome {
            shield_damage,
            health_damage,
            total_damage,
            killed,
            loot,
        })
    }

    /// Advances den proximity activation/respawn, elemental DoT ticks, shield recharge, and enemy combat AI by
    /// `dt_sec` seconds for the player at `player_location`.
    ///
    /// Ignores non-finite coordinates or non-positive/non-finite `dt_sec` without mutating state, and clamps
    /// finite `dt_sec` to `5.0` seconds (`UNVERIFIED` host guardrail) to prevent teleportation or overflow on
    /// frame hitches.
    pub fn step(&mut self, player_location: [f64; 3], dt_sec: f32) -> WorldEncounterStepReport {
        const MAX_ENCOUNTER_STEP_DT_SEC: f32 = 5.0;
        let mut report = WorldEncounterStepReport::default();
        if !dt_sec.is_finite() || dt_sec <= 0.0 || !player_location.iter().all(|c| c.is_finite()) {
            return report;
        }
        let dt_sec = dt_sec.min(MAX_ENCOUNTER_STEP_DT_SEC);

        // 1. Proximity activation & timed den respawn.
        for den_idx in 0..self.spawns.len() {
            let (spawn_id, den_loc, respawn_delay) = {
                let sp = &self.spawns[den_idx];
                (sp.id.clone(), sp.location, sp.respawn_delay_sec)
            };
            let dist_to_den = dist_3d(player_location, den_loc);
            let alive_in_den = self
                .den_states
                .get(&spawn_id)
                .map(|ds| {
                    ds.active_entity_ids
                        .iter()
                        .filter(|id| self.enemies.get(id).is_some_and(WorldEnemyInstance::is_alive))
                        .count()
                })
                .unwrap_or(0);

            if alive_in_den > 0 {
                if let Some(ds) = self.den_states.get_mut(&spawn_id) {
                    ds.respawn_timer_sec = 0.0;
                }
                continue;
            }

            let (activated_once, ready_to_respawn) = {
                let Some(ds) = self.den_states.get_mut(&spawn_id) else {
                    continue;
                };
                if !ds.activated_once {
                    (false, false)
                } else if respawn_delay > 0.0 {
                    ds.respawn_timer_sec += dt_sec;
                    (true, ds.respawn_timer_sec >= respawn_delay)
                } else {
                    (true, false)
                }
            };

            let should_spawn = dist_to_den <= self.activation_range_uu && (!activated_once || ready_to_respawn);
            if should_spawn {
                let spawned = self.spawn_from_den(den_idx);
                report.spawned_ids.extend(spawned);
            }
        }

        // Collect alive entity IDs in deterministic BTree order before ticking.
        let ids: Vec<u64> = self
            .enemies
            .iter()
            .filter_map(|(&id, e)| e.is_alive().then_some(id))
            .collect();

        // 2. Elemental DoT ticking & shield recharge.
        for &id in &ids {
            let (was_slagged, dot_ticks) = {
                let Some(enemy) = self.enemies.get(&id) else {
                    continue;
                };
                if !enemy.is_alive() {
                    continue;
                }
                let slagged = enemy.is_slagged();
                let ticks: Vec<(ElementalDotKind, f32)> = enemy
                    .active_dots
                    .iter()
                    .filter(|d| d.remaining_sec > 0.0)
                    .map(|d| (d.kind, d.dps * dt_sec.min(d.remaining_sec)))
                    .collect();
                (slagged, ticks)
            };

            let mut took_dot_damage = false;
            for (kind, raw_tick) in dot_ticks {
                if raw_tick > 0.0
                    && let Some(outcome) = self.apply_damage_with_slag(id, raw_tick, Some(kind), was_slagged)
                {
                    took_dot_damage = true;
                    report.dot_damage_dealt += outcome.total_damage;
                    if let Some(loot) = outcome.loot {
                        report.xp_awarded = report.xp_awarded.saturating_add(loot.xp_awarded);
                        report.loot_explosions.push(loot);
                    }
                    if outcome.killed {
                        break;
                    }
                }
            }

            if let Some(enemy) = self.enemies.get_mut(&id)
                && enemy.is_alive()
            {
                for dot in &mut enemy.active_dots {
                    dot.remaining_sec -= dt_sec;
                }
                enemy.active_dots.retain(|d| d.remaining_sec > 0.0);

                if !took_dot_damage && enemy.max_shield > 0.0 && enemy.shield < enemy.max_shield {
                    let prev_delay = enemy.shield_recharge_delay_sec.max(0.0);
                    if prev_delay > 0.0 {
                        enemy.shield_recharge_delay_sec = (prev_delay - dt_sec).max(0.0);
                    }
                    let recharge_dt = (dt_sec - prev_delay).max(0.0);
                    if recharge_dt > 0.0 {
                        let gain = enemy.max_shield * ENEMY_SHIELD_RECHARGE_RATE_FRAC * recharge_dt;
                        enemy.shield = (enemy.shield + gain).min(enemy.max_shield);
                    }
                }
            }
        }

        // 3. AI state transitions, locomotion, melee attacks, ranged shots & leash return.
        let dt_f64 = f64::from(dt_sec);
        for &id in &ids {
            let Some(snapshot) = self.enemies.get(&id).cloned() else {
                continue;
            };
            if !snapshot.is_alive() {
                continue;
            }

            let dist_player = dist_3d(snapshot.location, player_location);
            let dist_home = dist_3d(snapshot.location, snapshot.home_location);
            let mut next = snapshot;
            next.attack_cooldown_sec = (next.attack_cooldown_sec - dt_sec).max(0.0);

            if dist_home > self.leash_range_uu || (next.state != WorldEnemyAiState::Idle && dist_player > self.leash_range_uu)
            {
                next.state = WorldEnemyAiState::LeashReturn;
            }

            match next.state {
                WorldEnemyAiState::Dead => {}
                WorldEnemyAiState::LeashReturn => {
                    let speed = f64::from(next.archetype.move_speed_uu()) * 1.15;
                    let step_dist = (speed * dt_f64).min(dist_home);
                    if dist_home <= 48.0 || step_dist >= dist_home - 1e-3 {
                        next.location = next.home_location;
                        next.state = WorldEnemyAiState::Idle;
                        next.hp = next.max_hp;
                        next.shield = next.max_shield;
                        next.shield_recharge_delay_sec = 0.0;
                        next.active_dots.clear();
                    } else if let Some(dir) = unit_dir_3d(next.location, next.home_location) {
                        next.location = [
                            next.location[0] + dir[0] * step_dist,
                            next.location[1] + dir[1] * step_dist,
                            next.location[2] + dir[2] * step_dist,
                        ];
                        next.yaw_deg = yaw_deg_from_xy(dir[0], dir[1]);
                    }
                }
                WorldEnemyAiState::Idle => {
                    if dist_player <= self.aggro_range_uu {
                        next.state = if next.archetype.is_ranged() {
                            WorldEnemyAiState::StrafeCover
                        } else {
                            WorldEnemyAiState::RushMelee
                        };
                    }
                }
                WorldEnemyAiState::RushMelee => {
                    let attack_range = f64::from(next.archetype.attack_range_uu());
                    let mut cur_dist = dist_player;
                    if let Some(dir) = unit_dir_3d(next.location, player_location) {
                        next.yaw_deg = yaw_deg_from_xy(dir[0], dir[1]);
                        if cur_dist > attack_range {
                            let is_leaper = matches!(
                                next.archetype,
                                WorldEnemyKind::BullymongMonglet
                                    | WorldEnemyKind::BullymongAdult
                                    | WorldEnemyKind::BossKnuckleDragger
                            );
                            let speed_mult = if is_leaper && cur_dist <= attack_range * 2.5 {
                                1.25
                            } else {
                                1.0
                            };
                            let desired_gap = attack_range * 0.85;
                            let max_move = (cur_dist - desired_gap).max(0.0);
                            let step_dist = (f64::from(next.archetype.move_speed_uu()) * speed_mult * dt_f64).min(max_move);
                            next.location = [
                                next.location[0] + dir[0] * step_dist,
                                next.location[1] + dir[1] * step_dist,
                                next.location[2] + dir[2] * step_dist,
                            ];
                            cur_dist = dist_3d(next.location, player_location);
                        }
                    }
                    if cur_dist <= attack_range && next.attack_cooldown_sec <= 0.0 {
                        let dmg = next.archetype.damage();
                        let elem = next.archetype.attack_element();
                        report.player_melee_damage += dmg;
                        report.melee_hits.push(EnemyMeleeHit {
                            attacker_id: next.entity_id,
                            archetype: next.archetype,
                            origin: [next.location[0] as f32, next.location[1] as f32, next.location[2] as f32],
                            damage: dmg,
                            element: elem,
                        });
                        next.attack_cooldown_sec = next.archetype.attack_cooldown_sec();
                    }
                }
                WorldEnemyAiState::StrafeCover => {
                    next.strafe_timer_sec -= dt_sec;
                    if next.strafe_timer_sec <= 0.0 {
                        next.strafe_dir = -next.strafe_dir;
                        next.strafe_timer_sec = 1.4 + self.next_unit_f32() * 1.1;
                    }
                    let attack_range = f64::from(next.archetype.attack_range_uu());
                    if let Some(dir) = unit_dir_3d(next.location, player_location) {
                        next.yaw_deg = yaw_deg_from_xy(dir[0], dir[1]);
                        let min_pref = attack_range * 0.35;
                        let max_pref = attack_range * 0.85;
                        let speed = f64::from(next.archetype.move_speed_uu());

                        if dist_player > max_pref {
                            let step_dist = (speed * dt_f64).min(dist_player - max_pref);
                            next.location = [
                                next.location[0] + dir[0] * step_dist,
                                next.location[1] + dir[1] * step_dist,
                                next.location[2] + dir[2] * step_dist,
                            ];
                        } else if dist_player < min_pref {
                            let step_dist = (speed * 0.75 * dt_f64).min(min_pref - dist_player);
                            next.location = [
                                next.location[0] - dir[0] * step_dist,
                                next.location[1] - dir[1] * step_dist,
                                next.location[2],
                            ];
                        } else {
                            // Lateral strafe perpendicular to player horizontal vector.
                            let horiz = sqrt_f64(dir[0] * dir[0] + dir[1] * dir[1]);
                            if horiz > 1e-6 {
                                let perp_x = -dir[1] / horiz;
                                let perp_y = dir[0] / horiz;
                                let step_dist = speed * 0.65 * dt_f64 * f64::from(next.strafe_dir);
                                next.location = [
                                    next.location[0] + perp_x * step_dist,
                                    next.location[1] + perp_y * step_dist,
                                    next.location[2],
                                ];
                            }
                        }
                    }

                    let post_dist = dist_3d(next.location, player_location);
                    if post_dist <= attack_range && next.attack_cooldown_sec <= 0.0 {
                        let muzzle = [next.location[0], next.location[1], next.location[2] + 64.0];
                        let aim_target = [player_location[0], player_location[1], player_location[2] + 48.0];
                        if let Some(shot_dir) = unit_dir_3d(muzzle, aim_target) {
                            report.projectiles.push(EnemyProjectileShot {
                                origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                direction: [shot_dir[0] as f32, shot_dir[1] as f32, shot_dir[2] as f32],
                                speed_uu: next.archetype.projectile_speed_uu(),
                                damage: next.archetype.damage(),
                                element: next.archetype.attack_element(),
                            });
                            next.attack_cooldown_sec = next.archetype.attack_cooldown_sec();
                        }
                    }
                }
            }

            if next.location.iter().all(|c| c.is_finite()) && next.yaw_deg.is_finite() {
                self.enemies.insert(id, next);
            }
        }

        report
    }
}

fn dist_3d(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    sqrt_f64(dx * dx + dy * dy + dz * dz)
}

fn unit_dir_3d(from: [f64; 3], to: [f64; 3]) -> Option<[f64; 3]> {
    let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
    let len = sqrt_f64(dx * dx + dy * dy + dz * dz);
    if !len.is_finite() || len <= 1e-6 {
        None
    } else {
        Some([dx / len, dy / len, dz / len])
    }
}

fn yaw_deg_from_xy(dx: f64, dy: f64) -> f32 {
    if !dx.is_finite() || !dy.is_finite() || (dx.abs() < 1e-9 && dy.abs() < 1e-9) {
        return 0.0;
    }
    let deg = atan2_f64(dy, dx) * (180.0 / std::f64::consts::PI);
    if deg.is_finite() { deg as f32 } else { 0.0 }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[cfg(test)]
mod world_enemy_tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use ow_package::testkit::{Export, PackageBuilder};

    use super::*;

    static NEXT_POP_DIR: AtomicU32 = AtomicU32::new(0);

    fn vec3_bytes(x: f32, y: f32, z: f32) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&x.to_le_bytes());
        out[4..8].copy_from_slice(&y.to_le_bytes());
        out[8..12].copy_from_slice(&z.to_le_bytes());
        out
    }

    fn rot_bytes(pitch: i32, yaw: i32, roll: i32) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&pitch.to_le_bytes());
        out[4..8].copy_from_slice(&yaw.to_le_bytes());
        out[8..12].copy_from_slice(&roll.to_le_bytes());
        out
    }

    fn placed_actor_payload(b: &mut PackageBuilder, loc: [f32; 3], yaw: i32, extra: &[Vec<u8>]) -> Vec<u8> {
        let mut payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        payload.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(loc[0], loc[1], loc[2])));
        payload.extend_from_slice(&b.struct_tag("Rotation", "Rotator", &rot_bytes(0, yaw, 0)));
        for tag in extra {
            payload.extend_from_slice(tag);
        }
        payload.extend_from_slice(&b.none());
        payload
    }

    fn build_synthetic_population_package() -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let pkg_pop = b.add_import("Core", "Package", 0, "SynthPopDefs");

        let cls_den = b.add_import("Core", "Class", pkg_willow, "PopulationOpportunityDen");
        let cls_pt = b.add_import("Core", "Class", pkg_willow, "WillowPopulationPoint");

        let def_monglet = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_BullymongMonglet");
        let def_psycho = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_Psycho");
        let def_marauder = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_Marauder");
        let def_knuckle = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_KnuckleDragger");
        let def_flynt = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_CaptainFlynt");
        let def_skag = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_Skag");
        let def_loader = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_Loader");
        let def_chest = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_TreasureChest");

        // 1. Bullymong Monglet den with explicit OpportunityRadius and MaxActiveActors.
        let t_def = b.object_tag("PopulationDef", def_monglet);
        let t_rad = b.float_tag("OpportunityRadius", 600.0);
        let t_max = b.int_tag("MaxActiveActors", 4);
        let p1 = placed_actor_payload(&mut b, [100.0, 200.0, 10.0], 16384, &[t_def, t_rad, t_max]);
        b.add_export(cls_den, "PopulationOpportunityDen_Monglet", p1);

        // 2. Psycho Melee point.
        let t_def = b.object_tag("PopulationDef", def_psycho);
        let p2 = placed_actor_payload(&mut b, [300.0, -50.0, 0.0], 0, &[t_def]);
        b.add_export(cls_pt, "WillowPopulationPoint_Psycho", p2);

        // 3. Marauder Ranged den.
        let t_def = b.object_tag("PopulationDef", def_marauder);
        let p3 = placed_actor_payload(&mut b, [500.0, 100.0, 20.0], -16384, &[t_def]);
        b.add_export(cls_den, "PopulationOpportunityDen_Marauder", p3);

        // 4. Boss Knuckle Dragger den.
        let t_def = b.object_tag("PopulationDef", def_knuckle);
        let p4 = placed_actor_payload(&mut b, [900.0, 0.0, 0.0], 32768, &[t_def]);
        b.add_export(cls_den, "PopulationOpportunityDen_BossKD", p4);

        // 5. Boss Captain Flynt point.
        let t_def = b.object_tag("PopulationDef", def_flynt);
        let p5 = placed_actor_payload(&mut b, [1200.0, 400.0, 50.0], 0, &[t_def]);
        b.add_export(cls_pt, "WillowPopulationPoint_BossFlynt", p5);

        // 6. Skag Pup & Loader Bot dens.
        let t_def = b.object_tag("PopulationDef", def_skag);
        let p6 = placed_actor_payload(&mut b, [1500.0, 0.0, 0.0], 0, &[t_def]);
        b.add_export(cls_den, "PopulationOpportunityDen_Skag", p6);

        let t_def = b.object_tag("PopulationDef", def_loader);
        let p7 = placed_actor_payload(&mut b, [1800.0, 0.0, 0.0], 0, &[t_def]);
        b.add_export(cls_den, "PopulationOpportunityDen_Loader", p7);

        // 8. Excluded: Treasure chest population point must not spawn enemies.
        let t_def = b.object_tag("PopulationDef", def_chest);
        let p8 = placed_actor_payload(&mut b, [2000.0, 0.0, 0.0], 0, &[t_def]);
        b.add_export(cls_pt, "WillowPopulationPoint_Chest", p8);

        // 9. Corrupt NaN location export must be rejected cleanly.
        let t_def = b.object_tag("PopulationDef", def_psycho);
        let p_nan = placed_actor_payload(&mut b, [f32::NAN, 0.0, 0.0], 0, &[t_def]);
        b.add_export_with(Export::new(cls_den, "PopulationOpportunityDen_BadNaN", p_nan));

        b.build()
    }

    #[test]
    fn population_den_extraction_classifies_archetypes_and_rejects_nan_and_non_enemies() {
        let dir = std::env::temp_dir().join(format!(
            "ow-host-ai-pop-test-{}-{}",
            std::process::id(),
            NEXT_POP_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = build_synthetic_population_package();
        std::fs::write(dir.join("SynthCombat_P.upk"), bytes).unwrap();

        let spawns = extract_population_dens_from_packages(&dir, &["SynthCombat_P"]);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(spawns.len(), 7, "expected 7 valid enemy dens/points, skipping chest and NaN");
        assert_eq!(spawns[0].archetype, WorldEnemyKind::BullymongMonglet);
        assert!(!spawns[0].is_boss);
        assert_eq!(spawns[0].den_radius_uu, 600.0);
        assert_eq!(spawns[0].max_active, 4);
        assert!((spawns[0].yaw_deg - 90.0).abs() < 0.1);

        assert_eq!(spawns[1].archetype, WorldEnemyKind::PsychoMelee);
        assert_eq!(spawns[2].archetype, WorldEnemyKind::MarauderRanged);
        assert_eq!(spawns[3].archetype, WorldEnemyKind::BossKnuckleDragger);
        assert!(spawns[3].is_boss);
        assert_eq!(spawns[4].archetype, WorldEnemyKind::BossCaptainFlynt);
        assert!(spawns[4].is_boss);
        assert_eq!(spawns[5].archetype, WorldEnemyKind::SkagPup);
        assert_eq!(spawns[6].archetype, WorldEnemyKind::LoaderBot);

        for sp in &spawns {
            assert!(sp.location.iter().all(|c| c.is_finite()));
            assert!(sp.yaw_deg.is_finite());
        }

        // Also confirm WorldEncounterDirector::new drops manually supplied NaN/Inf spawns.
        let mut mixed = spawns;
        mixed.push(WorldEnemySpawnPoint {
            id: "nan_spawn".to_string(),
            level_name: "Synth".to_string(),
            location: [f64::NAN, 10.0, 0.0],
            yaw_deg: 0.0,
            archetype: WorldEnemyKind::PsychoMelee,
            is_boss: false,
            den_radius_uu: 300.0,
            max_active: 1,
            respawn_delay_sec: 10.0,
        });
        mixed.push(WorldEnemySpawnPoint {
            id: "inf_spawn".to_string(),
            level_name: "Synth".to_string(),
            location: [0.0, f64::INFINITY, 0.0],
            yaw_deg: 0.0,
            archetype: WorldEnemyKind::MarauderRanged,
            is_boss: false,
            den_radius_uu: 300.0,
            max_active: 1,
            respawn_delay_sec: 10.0,
        });
        let director = WorldEncounterDirector::new(mixed, 42);
        assert_eq!(director.spawns().len(), 7);
    }

    #[test]
    fn encounter_director_proximity_activation_melee_rush_and_ranged_shots() {
        let melee_den = WorldEnemySpawnPoint {
            id: "den.melee".to_string(),
            level_name: "Synth_P".to_string(),
            location: [500.0, 0.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::PsychoMelee,
            is_boss: false,
            den_radius_uu: 200.0,
            max_active: 1,
            respawn_delay_sec: 10.0,
        };
        let ranged_den = WorldEnemySpawnPoint {
            id: "den.ranged".to_string(),
            level_name: "Synth_P".to_string(),
            location: [1100.0, 200.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::MarauderRanged,
            is_boss: false,
            den_radius_uu: 200.0,
            max_active: 1,
            respawn_delay_sec: 10.0,
        };
        let mut dir = WorldEncounterDirector::new(vec![melee_den, ranged_den], 1337);

        // Player far away (> 2400 uu): nothing spawns.
        let r0 = dir.step([-4000.0, 0.0, 0.0], 0.1);
        assert!(r0.spawned_ids.is_empty());
        assert_eq!(dir.active_enemy_count(), 0);

        // Non-finite input is safely ignored.
        let r_bad = dir.step([f64::NAN, 0.0, 0.0], 0.1);
        assert!(r_bad.spawned_ids.is_empty());
        assert_eq!(dir.active_enemy_count(), 0);

        // Player approaches within 2400 uu -> both dens activate.
        let r1 = dir.step([0.0, 0.0, 0.0], 0.1);
        assert_eq!(r1.spawned_ids.len(), 2);
        assert_eq!(dir.active_enemy_count(), 2);

        // Step combat forward: Psycho rushes in and lands melee damage; Marauder strafes and emits projectiles.
        let mut total_melee = 0.0f32;
        let mut total_shots = 0usize;
        for _ in 0..25 {
            let rep = dir.step([0.0, 0.0, 0.0], 0.1);
            total_melee += rep.player_melee_damage;
            total_shots += rep.projectiles.len();
            for shot in &rep.projectiles {
                let len = sqrt_f64(
                    f64::from(shot.direction[0]) * f64::from(shot.direction[0])
                        + f64::from(shot.direction[1]) * f64::from(shot.direction[1])
                        + f64::from(shot.direction[2]) * f64::from(shot.direction[2]),
                );
                assert!((len - 1.0).abs() < 1e-3);
                assert!(shot.speed_uu > 0.0 && shot.damage > 0.0);
            }
        }
        assert!(total_melee > 0.0, "PsychoMelee should rush into range and deal melee damage");
        assert!(total_shots > 0, "MarauderRanged should emit EnemyProjectileShot");
    }

    #[test]
    fn encounter_director_elemental_dots_slag_double_damage_and_shield_recharge() {
        // Flesh target (BullymongAdult) tests Fire bonus (1.5x) + Slag (2.0x) = 3.0x total.
        let flesh_den = WorldEnemySpawnPoint {
            id: "den.flesh".to_string(),
            level_name: "Synth_P".to_string(),
            location: [400.0, 0.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BullymongAdult,
            is_boss: false,
            den_radius_uu: 100.0,
            max_active: 1,
            respawn_delay_sec: 30.0,
        };
        // Shielded + armored target (LoaderBot) tests Shock vs shield (2.0x), Corrosive vs armor (1.5x), and shield recharge.
        let loader_den = WorldEnemySpawnPoint {
            id: "den.loader".to_string(),
            level_name: "Synth_P".to_string(),
            location: [900.0, 0.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::LoaderBot,
            is_boss: false,
            den_radius_uu: 100.0,
            max_active: 1,
            respawn_delay_sec: 30.0,
        };
        let mut dir = WorldEncounterDirector::new(vec![flesh_den, loader_den], 99);
        let r0 = dir.step([0.0, 0.0, 0.0], 0.1);
        let flesh_id = r0.spawned_ids[0];
        let loader_id = r0.spawned_ids[1];

        // Apply Slag + Fire DoT (10 dps for 2s) on flesh target: 1s tick -> 10 * 2.0 (Slag) * 1.5 (Fire vs flesh) = 30.0.
        assert!(dir.apply_elemental_dot(
            flesh_id,
            ActiveElementalDot {
                kind: ElementalDotKind::Slag,
                dps: 0.0,
                remaining_sec: 3.0,
            }
        ));
        assert!(dir.apply_elemental_dot(
            flesh_id,
            ActiveElementalDot {
                kind: ElementalDotKind::Fire,
                dps: 10.0,
                remaining_sec: 2.0,
            }
        ));
        let hp_before = dir.enemy(flesh_id).unwrap().hp;
        let rep = dir.step([0.0, 0.0, 0.0], 1.0);
        let hp_after = dir.enemy(flesh_id).unwrap().hp;
        assert!((hp_before - hp_after - 30.0).abs() < 1e-3, "expected 30.0 Fire+Slag DoT damage");
        assert!((rep.dot_damage_dealt - 30.0).abs() < 1e-3);

        // LoaderBot shield (80.0): Shock hit of 20.0 deals 20 * 2.0 = 40.0 shield damage.
        let shock_out = dir
            .apply_damage(loader_id, 20.0, Some(ElementalDotKind::Shock))
            .unwrap();
        assert!((shock_out.shield_damage - 40.0).abs() < 1e-3);
        assert_eq!(shock_out.health_damage, 0.0);
        let shield_mid = dir.enemy(loader_id).unwrap().shield;
        assert!((shield_mid - 40.0).abs() < 1e-3);

        // Advance past recharge delay (4.0s) and verify shield recharges.
        for _ in 0..10 {
            dir.step([0.0, 0.0, 0.0], 0.5);
        }
        assert!(
            dir.enemy(loader_id).unwrap().shield > shield_mid,
            "shield should recharge after ENEMY_SHIELD_RECHARGE_DELAY_SEC"
        );

        // Break shield completely with Shock, then verify Corrosive bonus (1.5x) on armored HP.
        let _ = dir.apply_damage(loader_id, 100.0, Some(ElementalDotKind::Shock));
        assert_eq!(dir.enemy(loader_id).unwrap().shield, 0.0);
        let armor_hp_before = dir.enemy(loader_id).unwrap().hp;
        let corr_out = dir
            .apply_damage(loader_id, 20.0, Some(ElementalDotKind::Corrosive))
            .unwrap();
        assert!((corr_out.health_damage - 30.0).abs() < 1e-3);
        assert!((armor_hp_before - dir.enemy(loader_id).unwrap().hp - 30.0).abs() < 1e-3);
    }

    #[test]
    fn encounter_director_boss_kill_emits_elevated_loot_explosion_and_den_leash_and_respawn() {
        let boss_den = WorldEnemySpawnPoint {
            id: "den.boss_flynt".to_string(),
            level_name: "SouthernShelf_P".to_string(),
            location: [600.0, 0.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BossCaptainFlynt,
            is_boss: true,
            den_radius_uu: 250.0,
            max_active: 1,
            respawn_delay_sec: 120.0,
        };
        let minion_den = WorldEnemySpawnPoint {
            id: "den.monglet".to_string(),
            level_name: "SouthernShelf_P".to_string(),
            location: [400.0, 0.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BullymongMonglet,
            is_boss: false,
            den_radius_uu: 150.0,
            max_active: 1,
            respawn_delay_sec: 2.0,
        };

        let mut dir = WorldEncounterDirector::new(vec![boss_den, minion_den], 2026)
            .with_enemy_level(5)
            .with_ranges(2400.0, 1800.0, 2000.0);
        let r0 = dir.step([0.0, 0.0, 0.0], 0.1);
        let boss_id = r0.spawned_ids[0];
        let minion_id = r0.spawned_ids[1];

        // Kill boss via massive Shock + kinetic damage -> emits deterministic Boss EnemyLootExplosion once.
        let boss_kill = dir.apply_damage(boss_id, 10_000.0, None).unwrap();
        assert!(boss_kill.killed);
        let boss_loot = boss_kill.loot.expect("boss kill must emit loot explosion");
        assert!(boss_loot.is_boss);
        assert_eq!(boss_loot.enemy_level, 5);
        assert!(boss_loot.drop_count >= 6, "boss drop_count should be elevated");
        assert!(
            boss_loot.xp_awarded > WorldEnemyKind::BullymongMonglet.xp_reward() * 5,
            "boss xp_awarded should be elevated"
        );
        // Second damage call on dead boss does not emit duplicate loot.
        assert!(dir.apply_damage(boss_id, 50.0, None).is_none());

        // Minion aggros toward player, then leashes home when player retreats beyond leash range (2000 uu).
        dir.step([0.0, 0.0, 0.0], 0.2);
        dir.step([0.0, 0.0, 0.0], 0.5);
        assert_eq!(dir.enemy(minion_id).unwrap().state, WorldEnemyAiState::RushMelee);
        assert!(dir.enemy(minion_id).unwrap().location[0] < 400.0);

        // Retreat far away -> triggers LeashReturn and returns minion to home.
        dir.step([-3000.0, 0.0, 0.0], 0.2);
        assert_eq!(dir.enemy(minion_id).unwrap().state, WorldEnemyAiState::LeashReturn);
        for _ in 0..20 {
            dir.step([-3000.0, 0.0, 0.0], 0.2);
        }
        let leashed = dir.enemy(minion_id).unwrap();
        assert_eq!(leashed.state, WorldEnemyAiState::Idle);
        assert!((leashed.location[0] - 400.0).abs() < 1e-3);

        // Return to player proximity, kill minion, then verify timed respawn after 2.0s.
        let minion_kill = dir.apply_damage(minion_id, 5000.0, None).unwrap();
        assert!(minion_kill.killed);
        assert!(minion_kill.loot.is_some());
        assert_eq!(dir.active_enemy_count(), 0);

        let before_respawn = dir.step([0.0, 0.0, 0.0], 1.0);
        assert!(before_respawn.spawned_ids.is_empty());

        let after_minion_respawn = dir.step([0.0, 0.0, 0.0], 1.5);
        assert_eq!(after_minion_respawn.spawned_ids.len(), 1);
        assert_eq!(dir.active_enemy_count(), 1);

        // Fallback spawns work for opening zones cleanly.
        assert!(!fallback_opening_zone_spawns("GlacialIntro_P").is_empty());
        assert!(!fallback_opening_zone_spawns("SouthernShelf_P").is_empty());
        assert!(!fallback_opening_zone_spawns("ThreeHornsDivide_P").is_empty());
        assert!(!fallback_opening_zone_spawns("CustomEmptyMap").is_empty());
    }

    #[test]
    fn world_encounter_overlap_attack_exact_shield_delay_and_dt_clamp() {
        // 1. Overlapping player position still allows melee hit (no freeze on zero distance).
        let melee_sp = WorldEnemySpawnPoint {
            id: "overlap_melee".to_string(),
            location: [0.0, 0.0, 0.0],
            yaw_deg: 0.0,
            archetype: WorldEnemyKind::PsychoMelee,
            den_radius_uu: 128.0,
            max_active: 1,
            respawn_delay_sec: 10.0,
            is_boss: false,
            level_name: String::new(),
        };
        let mut dir = WorldEncounterDirector::new(vec![melee_sp], 42);
        dir.step([0.0, 0.0, 0.0], 0.1); // spawn + Idle -> RushMelee
        let exact_pos = dir.enemies().values().next().unwrap().location;
        let rep = dir.step(exact_pos, 0.1);
        assert!(
            rep.player_melee_damage > 0.0 && !rep.melee_hits.is_empty(),
            "melee enemy overlapping exact player position must still attack"
        );

        // 2. Shield delay boundary consumes zero recharge on the exact tick delay hits 0.
        let shielded_sp = WorldEnemySpawnPoint {
            id: "shield_check".to_string(),
            location: [0.0, 0.0, 0.0],
            yaw_deg: 0.0,
            archetype: WorldEnemyKind::MarauderRanged,
            den_radius_uu: 128.0,
            max_active: 1,
            respawn_delay_sec: 10.0,
            is_boss: false,
            level_name: String::new(),
        };
        let mut sdir = WorldEncounterDirector::new(vec![shielded_sp], 7);
        sdir.step([200.0, 0.0, 0.0], 0.1);
        let eid = sdir.enemies().values().next().unwrap().entity_id;
        let _ = sdir.apply_damage(eid, 10.0, None);
        let damaged_shield = sdir.enemy(eid).unwrap().shield;
        let delay = sdir.enemy(eid).unwrap().shield_recharge_delay_sec;
        sdir.step([200.0, 0.0, 0.0], delay);
        assert!(
            (sdir.enemy(eid).unwrap().shield - damaged_shield).abs() < 1e-4,
            "shield must not recharge during the exact delay window"
        );

        // 3. Huge finite dt_sec is clamped safely without NaN/Inf teleportation.
        sdir.step([200.0, 0.0, 0.0], f32::MAX);
        let e = sdir.enemy(eid).unwrap();
        assert!(e.location.iter().all(|c| c.is_finite()));
        assert!(e.shield.is_finite());
    }

    #[test]
    fn glacial_story_owned_spawn_filter_strips_kd_and_bullymongs_before_activation() {
        assert!(is_glacial_story_map("Glacial_P"));
        assert!(is_glacial_story_map("Glacial_Dynamic.upk"));
        assert!(is_glacial_story_map("GlacialIntro_P"));
        assert!(is_glacial_story_map("WindshearWaste"));
        assert!(!is_glacial_story_map("SouthernShelf_P"));
        assert!(!is_glacial_story_map("Frost_P"));
        assert!(!is_glacial_story_map("Sanctuary_P"));

        let glacial_spawns = fallback_opening_zone_spawns("Glacial_P");
        assert!(
            glacial_spawns
                .iter()
                .any(|s| s.archetype == WorldEnemyKind::BossKnuckleDragger),
            "fallback_opening_zone_spawns(\"Glacial_P\") fixture must contain BossKnuckleDragger"
        );
        let filtered = filter_story_owned_glacial_spawns("Glacial_P", glacial_spawns.clone());
        assert!(
            filtered.is_empty(),
            "all Chapter 1 Glacial Bullymong & Knuckle Dragger generic dens must be filtered out"
        );

        // Non-story-owned enemy (e.g. synthetic LoaderBot) survives on Glacial, while story-owned dens are stripped.
        let mut mixed = glacial_spawns;
        mixed.push(WorldEnemySpawnPoint {
            id: "synth.glacial.non_story_loader".to_string(),
            level_name: "Glacial_P".to_string(),
            location: [500.0, 0.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::LoaderBot,
            is_boss: false,
            den_radius_uu: 120.0,
            max_active: 1,
            respawn_delay_sec: 300.0,
        });
        let mut dir = WorldEncounterDirector::new(mixed, 0x1234).without_story_owned_spawns("Glacial_P");
        assert_eq!(dir.spawns().len(), 1);
        assert_eq!(dir.spawns()[0].archetype, WorldEnemyKind::LoaderBot);
        let rep = dir.step([400.0, 0.0, 0.0], 0.1);
        assert_eq!(rep.spawned_ids.len(), 1);
        assert!(
            dir.enemies()
                .values()
                .all(|e| e.archetype == WorldEnemyKind::LoaderBot)
        );

        // Non-Glacial maps (e.g. SouthernShelf_P) keep all their spawns intact.
        let shelf = fallback_opening_zone_spawns("SouthernShelf_P");
        let shelf_len = shelf.len();
        let shelf_filtered = filter_story_owned_glacial_spawns("SouthernShelf_P", shelf);
        assert_eq!(shelf_filtered.len(), shelf_len);
    }

    #[test]
    fn southern_shelf_story_owned_spawn_filter_strips_bosses_and_opening_bullymongs_but_keeps_open_world() {
        assert!(is_southern_shelf_story_map("SouthernShelf_P"));
        assert!(is_southern_shelf_story_map("SouthernShelf_Dynamic.upk"));
        assert!(is_southern_shelf_story_map("SouthernShelf_Freighter"));
        assert!(is_southern_shelf_story_map("SouthernShelf_LiarsBerg"));
        assert!(is_southern_shelf_story_map("SouthernShelf"));
        assert!(!is_southern_shelf_story_map("Glacial_P"));
        assert!(!is_southern_shelf_story_map("Glacial_Dynamic.upk"));
        assert!(!is_southern_shelf_story_map("Sanctuary_P"));
        assert!(!is_southern_shelf_story_map("Ice_P"));

        // Non-enemy Southern Shelf props (e.g. Flynt arena plates) never classify as bosses,
        // while PopDef_Flynt (under GD_Population_Nomad) classifies as BossCaptainFlynt and
        // PopDef_Rakk classifies cleanly as an open-world enemy.
        assert_eq!(
            classify_world_enemy_hints(
                &[
                    "TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_0".into(),
                    "GD_Episode02Data.PopDef.Pop_FlyntPlate".into(),
                ],
                "SouthernShelf_Dynamic",
                false,
            ),
            None
        );
        assert_eq!(
            classify_world_enemy_hints(
                &[
                    "TheWorld.PersistentLevel.PopulationOpportunityDen_15".into(),
                    "GD_Population_Nomad.Population.Unique.PopDef_Flynt".into(),
                ],
                "SouthernShelf_Dynamic",
                true,
            ),
            Some(WorldEnemyKind::BossCaptainFlynt)
        );
        assert!(classify_world_enemy_hints(
            &[
                "TheWorld.PersistentLevel.PopulationOpportunityDen_11".into(),
                "GD_Population_Rakk.Population.PopDef_Rakk".into(),
            ],
            "SouthernShelf_P",
            true,
        )
        .is_some());

        let mk = |id: &str, level: &str, archetype: WorldEnemyKind, x: f64| WorldEnemySpawnPoint {
            id: id.to_string(),
            level_name: level.to_string(),
            location: [x, 0.0, 0.0],
            yaw_deg: 0.0,
            archetype,
            is_boss: archetype.is_boss(),
            den_radius_uu: 200.0,
            max_active: 1,
            respawn_delay_sec: 300.0,
        };

        let shelf_spawns = vec![
            // Story-owned bosses: MUST be stripped (0 duplicate bosses).
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_3.PopDef_Boom",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::BossBoomBewm,
                100.0,
            ),
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_34.PopDef_BoomBoom",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::BossBoomBewm,
                200.0,
            ),
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_15.PopDef_Flynt",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::BossCaptainFlynt,
                300.0,
            ),
            // Opening Liar's Berg story Bullymong dens: MUST be stripped.
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_43.PopDef_PrimalBeastMix_GlacialIntro",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::BullymongAdult,
                400.0,
            ),
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_39.PopDef_PrimalBeast_Monglet",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::BullymongMonglet,
                500.0,
            ),
            // Open-world Bandits, Rakk, and Tundra Bullymong dens: MUST be preserved!
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_1.PopDef_BanditMix_Glacial",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::MarauderRanged,
                600.0,
            ),
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_19.PopDef_MarauderMix_Regular",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::MarauderRanged,
                700.0,
            ),
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_8.PopDef_Psycho",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::PsychoMelee,
                800.0,
            ),
            mk(
                "SouthernShelf_P.TheWorld.PersistentLevel.PopulationOpportunityDen_11.PopDef_Rakk",
                "SouthernShelf_P",
                WorldEnemyKind::MarauderRanged,
                900.0,
            ),
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_0.PopDef_PrimalBeastMix_Ice",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::BullymongAdult,
                1000.0,
            ),
            mk(
                "SouthernShelf_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_16.PopDef_PrimalBeast",
                "SouthernShelf_Dynamic",
                WorldEnemyKind::BullymongAdult,
                1100.0,
            ),
        ];

        // 1. Standalone helper strips all 3 boss dens + 2 opening Liar's Berg Bullymong dens,
        //    preserving all 6 open-world Bandit, Rakk, and Tundra Bullymong dens.
        let filtered = filter_story_owned_southern_shelf_spawns("SouthernShelf_P", shelf_spawns.clone());
        assert_eq!(filtered.len(), 6);
        assert_eq!(
            filtered.iter().filter(|s| s.is_boss || s.archetype.is_boss()).count(),
            0,
            "zero duplicate bosses may remain on SouthernShelf_P"
        );
        assert!(filtered.iter().any(|s| s.id.contains("PopDef_BanditMix_Glacial")));
        assert!(filtered.iter().any(|s| s.id.contains("PopDef_MarauderMix_Regular")));
        assert!(filtered.iter().any(|s| s.id.contains("PopDef_Psycho")));
        assert!(filtered.iter().any(|s| s.id.contains("PopDef_Rakk")));
        assert!(filtered.iter().any(|s| s.id.contains("PopDef_PrimalBeastMix_Ice")));
        assert!(filtered.iter().any(|s| s.id.ends_with(".PopDef_PrimalBeast")));
        assert!(!filtered.iter().any(|s| s.id.contains("PopDef_Boom")));
        assert!(!filtered.iter().any(|s| s.id.contains("PopDef_Flynt")));
        assert!(!filtered.iter().any(|s| s.id.contains("GlacialIntro")));
        assert!(!filtered.iter().any(|s| s.id.contains("Monglet")));

        // 2. WorldEncounterDirector::without_story_owned_spawns / filter_story_owned_spawns strips
        //    both queued dens and already-activated story bosses.
        let dir = WorldEncounterDirector::new(shelf_spawns.clone(), 0x55AA)
            .without_story_owned_spawns("SouthernShelf_P");
        assert_eq!(dir.spawns().len(), 6);
        assert_eq!(dir.spawns().iter().filter(|s| s.is_boss).count(), 0);

        let mut live_dir = WorldEncounterDirector::new(shelf_spawns, 0x55BB);
        let _ = live_dir.step([200.0, 0.0, 0.0], 0.1);
        assert!(live_dir.enemies().values().any(|e| e.is_boss));
        let removed = live_dir.filter_story_owned_spawns("SouthernShelf_P");
        assert!(removed >= 5);
        assert!(live_dir.enemies().values().all(|e| !e.is_boss));
        assert!(live_dir.spawns().iter().any(|s| s.id.contains("PopDef_BanditMix_Glacial")));
        assert!(live_dir.spawns().iter().any(|s| s.id.contains("PopDef_Rakk")));

        // 3. Glacial_P and Sanctuary_P remain completely invariant under Southern Shelf filter.
        let glacial_spawns = fallback_opening_zone_spawns("Glacial_P");
        let glacial_len = glacial_spawns.len();
        assert_eq!(
            filter_story_owned_southern_shelf_spawns("Glacial_P", glacial_spawns).len(),
            glacial_len
        );
        let sanctuary_spawns = vec![
            mk("synth.sanc.marauder", "Sanctuary_P", WorldEnemyKind::MarauderRanged, 100.0),
            mk("synth.sanc.psycho", "Sanctuary_P", WorldEnemyKind::PsychoMelee, 200.0),
            mk("synth.sanc.boss_boom", "Sanctuary_P", WorldEnemyKind::BossBoomBewm, 300.0),
        ];
        assert_eq!(
            filter_story_owned_southern_shelf_spawns("Sanctuary_P", sanctuary_spawns.clone()).len(),
            3
        );
        let sanc_dir = WorldEncounterDirector::new(sanctuary_spawns, 0x77)
            .without_story_owned_spawns("Sanctuary_P");
        assert_eq!(sanc_dir.spawns().len(), 3);
    }

    #[test]
    #[ignore = "needs installed Borderlands 2 CookedPCConsole"]
    fn extract_population_dens_finds_spawns_in_southern_shelf() {
        let root = std::env::var_os("BL2_DIR")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let Ok(install) = crate::find_install(&root) else {
            eprintln!("skipping extract_population_dens_finds_spawns_in_southern_shelf: no BL2 install at {}", root.display());
            return;
        };

        let shelf = extract_population_dens_from_packages(&install.cooked, &["SouthernShelf_P"]);
        let glacial = extract_population_dens_from_packages(&install.cooked, &["GlacialIntro_P"]);

        let mut shelf_by_kind: DetMap<WorldEnemyKind, usize> = DetMap::new();
        for sp in &shelf {
            assert!(sp.location.iter().all(|c| c.is_finite()));
            assert!(sp.yaw_deg.is_finite());
            *shelf_by_kind.entry(sp.archetype).or_insert(0) += 1;
        }
        let mut glacial_by_kind: DetMap<WorldEnemyKind, usize> = DetMap::new();
        for sp in &glacial {
            assert!(sp.location.iter().all(|c| c.is_finite()));
            assert!(sp.yaw_deg.is_finite());
            *glacial_by_kind.entry(sp.archetype).or_insert(0) += 1;
        }

        println!(
            "SouthernShelf_P extracted spawns: {} (bosses={}, by_kind={:?})",
            shelf.len(),
            shelf.iter().filter(|s| s.is_boss).count(),
            shelf_by_kind,
        );
        println!(
            "GlacialIntro_P (Glacial_P) extracted spawns: {} (bosses={}, by_kind={:?})",
            glacial.len(),
            glacial.iter().filter(|s| s.is_boss).count(),
            glacial_by_kind,
        );

        assert!(
            !shelf.is_empty(),
            "SouthernShelf_P should yield extracted PopulationOpportunityDen / WillowPopulationPoint spawns"
        );
        assert!(
            !glacial.is_empty(),
            "GlacialIntro_P (Glacial_P) should yield extracted PopulationOpportunityDen / WillowPopulationPoint spawns"
        );
    }
}
