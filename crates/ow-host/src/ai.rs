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
use std::sync::Arc;

use ow_ai::awareness::actions::{BrainReport, tick_brain_with_delta};
use ow_ai::awareness::tick::TickReport;
use ow_ai::awareness::vm::{Host, VmSenses, tick_mind};
use ow_ai::awareness::{dot_unit, facing, length, length_2d, sub};
use ow_core::num::{atan2_f64, cos_f64, pow_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_package::tables;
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

/// Minimum floor normal Z treated as walkable by world encounter AI (`normal.z >= 0.50`, ~60 deg slopes
/// so steep Glacial snow ridges stay walkable without leaving pawns hovering; HOST STAND-IN, UNVERIFIED in game).
pub const AI_WALKABLE_FLOOR_Z: f64 = 0.50;

/// Maximum single-step stair/curb climb height (uu) for world encounter AI.
/// Calibrated to cooked `Default__WillowAIPawn.MaxStepHeight = 70.0` (`WillowGame.upk`; UNVERIFIED live).
pub const AI_MAX_STEP_HEIGHT_UU: f64 = BL2_AI_MAX_STEP_HEIGHT_UU;

/// Downward floor snap probe distance (uu) while grounded on slopes/stairs (matches `AI_MAX_STEP_HEIGHT_UU`
/// plus skin margin so descending steps and Glacial crests never leave pawns floating; HOST STAND-IN, UNVERIFIED).
pub const AI_FLOOR_SNAP_DOWN_UU: f64 = 72.0;

/// Downward floor search distance (uu) when grounding perched spawns or checking ledges (HOST STAND-IN, UNVERIFIED).
pub const AI_GROUND_RECOVERY_DOWN_UU: f64 = 1024.0;

/// Downward gravity magnitude (uu/s^2) for falling AI enemies after Phaselock/knockback/leaps
/// (matches real-gravity `BOULDER_GRAVITY_UU_S2 = 980.0`; HOST STAND-IN, UNVERIFIED).
pub const AI_GRAVITY_UU_S2: f64 = 980.0;

/// Maximum physical leap apex height (uu) above the launch floor so leaping Bullymongs/Skags never fly into
/// the sky on long or uphill arcs (HOST STAND-IN guardrail, UNVERIFIED in game).
pub const MAX_BULLYMONG_LEAP_APEX_UU: f64 = 220.0;

/// Maximum allowed airborne duration (seconds) for any Bullymong/ground-enemy leap arc before forcing a clean
/// swept floor landing (HOST STAND-IN guardrail, UNVERIFIED in game).
pub const MAX_BULLYMONG_LEAP_AIRBORNE_SEC: f32 = 1.35;

/// Total animation-driven rock throw clip duration (seconds) for Bullymong / Knuckle Dragger boulder throws
/// (`0..release_sec` wind-up, release at `BULLYMONG_THROW_RELEASE_FRAC`, `release_sec..total` follow-through;
/// HOST STAND-IN, UNVERIFIED live).
pub const BULLYMONG_THROW_DURATION_SEC: f32 = 1.36;

/// Normalized clip fraction (`0.50` = 50% wind-up, 50% follow-through) at which a Bullymong releases its
/// thrown boulder from its raised hand/forearm world position (HOST STAND-IN, UNVERIFIED live).
pub const BULLYMONG_THROW_RELEASE_FRAC: f32 = 0.50;

/// Maximum falling speed (uu/s) for AI vertical integration (HOST STAND-IN, UNVERIFIED in game).
pub const AI_TERMINAL_FALL_SPEED_UU_S: f64 = 2000.0;

/// Close-quarters hearing/proximity radius (uu) within which an idle enemy can aggro without direct eye LOS
/// (HOST STAND-IN, UNVERIFIED in game).
pub const AI_CLOSE_HEAR_RANGE_UU: f64 = 350.0;

/// Line-of-sight trace hit fraction threshold below which world geometry occludes a shot (HOST STAND-IN, UNVERIFIED).
pub const AI_LOS_OCCLUDED_FRACTION: f64 = 0.98;

/// Downward gravity magnitude (uu/s^2) for parabolic Bullymong / Knuckle Dragger boulder throws (HOST STAND-IN, UNVERIFIED).
pub const BOULDER_GRAVITY_UU_S2: f32 = 980.0;

/// Nominal launch speed (uu/s) used to compute boulder flight time `T = clamp(dist / speed, 0.35, 1.8)` (HOST STAND-IN, UNVERIFIED).
pub const BOULDER_NOMINAL_SPEED_UU_S: f32 = 900.0;

/// Minimum ballistic flight time (seconds) for thrown boulders (HOST STAND-IN, UNVERIFIED in game).
pub const BOULDER_MIN_FLIGHT_TIME_SEC: f32 = 0.35;

/// Maximum ballistic flight time (seconds) for thrown boulders (HOST STAND-IN, UNVERIFIED in game).
pub const BOULDER_MAX_FLIGHT_TIME_SEC: f32 = 1.8;

/// Minimum horizontal engagement distance (uu) for Bullymong / Knuckle Dragger boulder throws (HOST STAND-IN, UNVERIFIED).
pub const BOULDER_MIN_RANGE_UU: f64 = 320.0;

/// Maximum horizontal engagement distance (uu) for Bullymong / Knuckle Dragger boulder throws (HOST STAND-IN, UNVERIFIED).
pub const BOULDER_MAX_RANGE_UU: f64 = 1500.0;

/// Default vertical hover lift height (uu) when Phaselock lifts an enemy (HOST STAND-IN, UNVERIFIED in game).
pub const DEFAULT_PHASELOCK_HOVER_LIFT_UU: f64 = 140.0;

/// Duration (seconds) over which Phaselock smoothly lifts a locked enemy to hover height (HOST STAND-IN, UNVERIFIED).
pub const PHASELOCK_LIFT_RISE_DURATION_SEC: f32 = 0.40;

/// Minimum horizontal standoff (uu) from the Converge singularity center so pulled enemies cluster cleanly
/// without overlapping the exact center (HOST STAND-IN, UNVERIFIED in game).
pub const CONVERGE_MIN_STANDOFF_UU: f64 = 64.0;

/// Horizontal knockback exponential-style damping rate (1/s) applied in bounded sub-steps (HOST STAND-IN, UNVERIFIED).
pub const KNOCKBACK_HORIZONTAL_DECAY_RATE: f64 = 6.0;

/// Horizontal knockback speed threshold (uu/s) below which knockback velocity snaps to zero (HOST STAND-IN, UNVERIFIED).
pub const KNOCKBACK_STOP_SPEED_UU_S: f64 = 8.0;

/// Maximum horizontal knockback speed clamp (uu/s) (HOST STAND-IN guardrail, UNVERIFIED in game).
pub const MAX_KNOCKBACK_SPEED_UU_S: f64 = 2400.0;

/// Maximum upward knockback speed clamp (uu/s) (HOST STAND-IN guardrail, UNVERIFIED in game).
pub const MAX_KNOCKBACK_UP_SPEED_UU_S: f64 = 1200.0;

/// Small 1 uu capsule probe used for world AI line-of-sight traces so both convex hulls and zero-thickness
/// `Brush::from_triangle` walls/cliffs occlude sightlines cleanly (HOST STAND-IN, UNVERIFIED in game).
const AI_LOS_PROBE_SHAPE: Shape = Shape::Capsule {
    radius: 1.0,
    half_height: 1.0,
};

// ---------------------------------------------------------------------------------------------------------------
// Wave 5B Lane P5-15: Live-Confirmed & Cooked/Script BL2 Enemy AI Ground-Truth Constants
// AI-assisted (Antigravity / Gemini 4 Neon). Each constant cites whether it is live-confirmed (`bl-sdk`),
// cooked/script-read from installed `WillowGame.upk` / `Startup.upk` / `Glacial_Dynamic.upk` /
// `SouthernShelf_Dynamic.upk` (UNVERIFIED live unless stated), or an UNVERIFIED host tuning guardrail.
// ---------------------------------------------------------------------------------------------------------------

/// Close-quarters proximity threat radius (uu) within which a den member notices the player without LOS or sight
/// cone when `dist_3d - collision_radius < 768.0`.
/// Live-confirmed (`AI_AWARENESS_LIVE.md` sec 0 & 8) and cooked `GD_Globals.General.Globals.AICloseThreatRadius` (`Startup.upk`).
pub const BL2_AI_CLOSE_THREAT_RADIUS_UU: f64 = 768.0;

/// Cosine threshold of the AI forward sight view cone (`cos(90 deg) ~ -4.371e-8`, front half-plane).
/// Live-confirmed (`AI_AWARENESS_LIVE.md` sec 0 & 8: `WillowMind.SightViewCone`).
pub const BL2_AI_SIGHT_VIEW_CONE_COS: f64 = -4.371e-8;

/// Nearby-target priority falloff radius (uu) (`TargetIteratorPrioritizeNearbyTarget.MaxDistance = 4096`).
/// Live-confirmed (`AI_MELEE_TARGETING_LIVE.md` sec 2 & 3.2).
pub const BL2_AI_TARGET_SEARCH_RADIUS_UU: f64 = 4096.0;

/// AI component target/state update cadence (seconds).
/// Live-confirmed (`AI_MELEE_TARGETING_LIVE.md` sec 3.1: `AIComponent.UpdateRate = 0.2`).
pub const BL2_AI_UPDATE_RATE_SEC: f32 = 0.2;

/// Minimum aggro elapsed seconds before `WillowMind.IsAwareOfTarget` flips true after a level 2/3 stamp.
/// Live-confirmed (`AI_AWARENESS_LIVE.md` sec 2 & 8: `MinAggroTimeToConsiderAwareOfTarget = 0.1`).
pub const BL2_AI_MIN_AGGRO_AWARE_TIME_SEC: f32 = 0.1;

/// Bullymong den engagement forget duration (seconds) after sight/proximity threat stops refreshing.
/// Live-confirmed (`AI_AWARENESS_LIVE.md` sec 2 & 8) and cooked `GD_AI_DenDef.AIDenDef_PrimalBeast.MinEngagementTime`.
pub const BL2_DEN_MIN_ENGAGEMENT_TIME_BULLYMONG_SEC: f32 = 10.0;

/// Bullymong den provoked forget duration (seconds) after taking damage (`NotifyAttackedBy`).
/// Live-confirmed (`AI_AWARENESS_LIVE.md` sec 2, 3 & 8) and cooked `GD_AI_DenDef.AIDenDef_PrimalBeast.MinProvokedTime`.
pub const BL2_DEN_MIN_PROVOKED_TIME_BULLYMONG_SEC: f32 = 25.0;

/// Bandit den engagement forget duration (seconds; cooked `Default__WillowAIDenDefinition.MinEngagementTime`,
/// `WillowGame.upk`; inherited by `GD_AI_DenDef.AIDenDef_Bandits`; UNVERIFIED live).
pub const BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC: f32 = 5.0;

/// Bandit den provoked forget duration (seconds; cooked `Default__WillowAIDenDefinition.MinProvokedTime`,
/// `WillowGame.upk`; inherited by `GD_AI_DenDef.AIDenDef_Bandits`; UNVERIFIED live).
pub const BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC: f32 = 15.0;

/// Cooked AI pawn step-up ceiling (`Default__WillowAIPawn.MaxStepHeight = 70.0`, `WillowGame.upk`; UNVERIFIED live).
pub const BL2_AI_MAX_STEP_HEIGHT_UU: f64 = 70.0;

/// Adult Bullymong melee telegraph windup from `Attack` trigger to `MeleeAttack` hit frame (seconds).
/// Live-confirmed mean `0.4103 s` over 35 swings (`AI_MELEE_TARGETING_LIVE.md` sec 4).
pub const BL2_BULLYMONG_MELEE_WINDUP_SEC: f32 = 0.41;

/// Adult Bullymong median interval between successive close-melee swings (seconds).
/// Live-confirmed median `1.249 s` over 35 swings (`AI_MELEE_TARGETING_LIVE.md` sec 4).
pub const BL2_BULLYMONG_MELEE_INTERVAL_SEC: f32 = 1.25;

/// Bullymong leap take-off launch windup duration (`Attack_Leap_Start` / `Leap_Start` clip length, seconds).
/// Cooked (`NATIVE_AI_LEAP_THROW.md` sec 3.1; UNVERIFIED live).
pub const BL2_BULLYMONG_LEAP_LAUNCH_WINDUP_SEC: f32 = 0.833;

/// Bullymong adult leap landing recovery duration (`Attack_Leap_End` clip length, seconds).
/// Cooked (`NATIVE_AI_LEAP_THROW.md` sec 3.1; UNVERIFIED live).
pub const BL2_BULLYMONG_LEAP_LAND_RECOVERY_SEC: f32 = 1.233;

/// Bullymong adult/baby leap launch speed (uu/s; cooked `Action_LeapAtTarget.Options.Speed`, `NATIVE_AI_LEAP_THROW.md` sec 3.2; UNVERIFIED live).
pub const BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S: f64 = 2500.0;

/// Bullymong regular leap launch speed (uu/s; cooked `Action_LeapAtTarget.Options.Speed`, `NATIVE_AI_LEAP_THROW.md` sec 3.2; UNVERIFIED live).
pub const BL2_BULLYMONG_LEAP_SPEED_REGULAR_UU_S: f64 = 2000.0;

/// Bullymong adult/regular leap launch angle fraction (`0.4 * 90 = 36 deg` on flat ground; cooked `Action_LeapAtTarget`; UNVERIFIED live).
pub const BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT: f64 = 0.4;

/// Bullymong baby leap launch angle fraction (`0.45 * 90 = 40.5 deg` on flat ground; cooked `Action_LeapAtTarget`; UNVERIFIED live).
pub const BL2_BULLYMONG_LEAP_ANGLE_PCT_BABY: f64 = 0.45;

/// Bullymong leap landing AoE slam radius (uu; cooked `MeleeDef_PrimalBeast_RadiusLeap.DamageRadius = 320`, `Glacial_Dynamic.upk`; UNVERIFIED live).
pub const BL2_BULLYMONG_LEAP_LANDING_RADIUS_UU: f64 = 320.0;

/// Bullymong thrown ice-rock speed (uu/s; cooked `NATIVE_AI_LEAP_THROW.md` sec 4.2; UNVERIFIED live).
pub const BL2_BULLYMONG_ROCK_SPEED_UU_S: f64 = 2000.0;

/// Bullymong thrown ice-rock launch angle fraction (`0.3 * 90 = 27 deg` on flat ground; cooked `NATIVE_AI_LEAP_THROW.md` sec 4.2; UNVERIFIED live).
pub const BL2_BULLYMONG_ROCK_ANGLE_PCT: f64 = 0.3;

/// Bullymong injured-crawl health threshold (`BodyClass_PrimalBeast*.InjuredHealthPct = 0.20`, `Glacial_Dynamic.upk`; UNVERIFIED live).
pub const BL2_BULLYMONG_INJURED_HEALTH_PCT: f32 = 0.20;

/// Bullymong injured-crawl speed multiplier (`InjuredStance0.SpeedScale = 0.50`, `Glacial_Dynamic.upk`; UNVERIFIED live).
pub const BL2_BULLYMONG_INJURED_SPEED_SCALE: f32 = 0.50;

/// Minimum stagger recovery rest time (seconds; cooked `Default__StaggerDefinition.StaggeredRestTimeMin = 0.5`, `WillowGame.upk`; UNVERIFIED live).
pub const BL2_STAGGER_REST_TIME_MIN_SEC: f32 = 0.5;

/// Maximum stagger recovery rest time (seconds; cooked `Default__StaggerDefinition.StaggeredRestTimeMax = 3.0`, `WillowGame.upk`; UNVERIFIED live).
pub const BL2_STAGGER_REST_TIME_MAX_SEC: f32 = 3.0;

/// Stagger gravity magnitude (uu/s^2; cooked `StaggerDef_{PrimalBeastShared,MarauderShared,Psycho,NomadShared}.StaggeredGravity = -1000`; UNVERIFIED live).
pub const BL2_STAGGER_GRAVITY_UU_S2: f64 = 1000.0;

/// Default AI weapon burst shot count bounds (`Default__WeaponTypeDefinition.AIBurstCount = 3..=5`, `WillowGame.upk`; UNVERIFIED live).
pub const BL2_BANDIT_BURST_COUNT_MIN: u32 = 3;
pub const BL2_BANDIT_BURST_COUNT_MAX: u32 = 5;

/// Default AI inter-burst delay bounds (seconds; `Default__WeaponTypeDefinition.AIBurstDelay = 0.1..=1.0`, `WillowGame.upk`; UNVERIFIED live).
pub const BL2_BANDIT_BURST_DELAY_MIN_SEC: f32 = 0.1;
pub const BL2_BANDIT_BURST_DELAY_MAX_SEC: f32 = 1.0;

/// Bandit assault rifle intra-burst shot interval (seconds; cooked `WT_Bandit_AssaultRifle.FireRate = 0.15`, `Startup.upk`; UNVERIFIED live).
pub const BL2_BANDIT_AR_FIRE_INTERVAL_SEC: f32 = 0.15;

/// Bandit pistol intra-burst shot interval (seconds; cooked `WeaponType_Bandit_Pistol.FireRate = 0.23`, `Startup.upk`; UNVERIFIED live).
pub const BL2_BANDIT_PISTOL_FIRE_INTERVAL_SEC: f32 = 0.23;

/// Marauder cover-idle and cover-fire timing minimums (seconds; cooked `BodyClass_MarauderShared.CoverIdleTime = 6..12`,
/// `CoverFireTime = 4..6`, `SouthernShelf_Dynamic.upk`; UNVERIFIED live).
pub const BL2_BANDIT_COVER_IDLE_MIN_SEC: f32 = 6.0;
pub const BL2_BANDIT_COVER_FIRE_MIN_SEC: f32 = 4.0;

/// Default AI suppression fire duration (seconds; cooked `Default__WillowAIDefinition.SuppressionFireTime = 3.0`, `WillowGame.upk`; UNVERIFIED live).
pub const BL2_BANDIT_SUPPRESSION_TIME_SEC: f32 = 3.0;

/// Captain Flynt incendiary impact/DoT damage multiplier (95% fire resistance; cooked
/// `GD_Flynt.Character.CharClass_Flynt.BaseIncendiaryDamageModifiers.ResistanceToImpact = 0.05`,
/// `SouthernShelf_Dynamic.upk`; UNVERIFIED live).
pub const BL2_FLYNT_FIRE_RESISTANCE_MULT: f32 = 0.05;

/// Live-confirmed Phaselock bob vertical sine amplitude (uu; `REALGAME_GROUND_TRUTH.md`, `0.001 uu` RMS over 435 frames).
pub const BL2_PHASELOCK_BOB_AMPLITUDE_UU: f64 = 30.0;

/// Live-confirmed Phaselock bob angular frequency (`0.5 * PI` rad/s -> 4.0 s period; `REALGAME_GROUND_TRUTH.md`).
pub const BL2_PHASELOCK_BOB_FREQ_RAD_PER_SEC: f64 = std::f64::consts::FRAC_PI_2;

/// Live-confirmed Phaselock bob `VInterpTo` smoothing speed (`1.0`; `REALGAME_GROUND_TRUTH.md`).
pub const BL2_PHASELOCK_BOB_INTERP_SPEED: f64 = 1.0;

/// Cooked & host-calibrated combat archetype profile for [`WorldEnemyKind`] (Wave 5B lane P5-15).
/// Speeds, leap bands, burst counts, injured thresholds, fire resistance, and forget timers come from
/// installed `.upk` data / live observations where cited; per-host windup/lunge/stagger thresholds remain
/// `UNVERIFIED` host tuning unless explicitly noted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnemyCombatArchetypeProfile {
    /// Telegraphed melee windup duration before strike connects (seconds; Bullymong Adult `0.41 s` live-confirmed,
    /// others UNVERIFIED host tuning).
    pub melee_windup_sec: f32,
    /// Forward lunge speed multiplier during melee windup (UNVERIFIED host tuning; Flynt sprint `2.5x` cooked).
    pub melee_lunge_speed_mult: f32,
    /// Post-swing recovery cooldown (seconds; Bullymong Adult interval `1.25 s` live-confirmed).
    pub melee_recovery_sec: f32,
    /// True if this archetype performs ballistic gap-closing leaps (cooked `Action_LeapAtTarget`).
    pub can_leap: bool,
    /// Minimum horizontal distance (uu) to initiate a leap (cooked `Action_LeapAtTarget` range).
    pub leap_min_range_uu: f64,
    /// Maximum horizontal distance (uu) to initiate a leap (cooked `Action_LeapAtTarget` range).
    pub leap_max_range_uu: f64,
    /// Launch windup duration before leaving ground (seconds; cooked `Attack_Leap_Start = 0.833 s`).
    pub leap_launch_windup_sec: f32,
    /// Leap launch speed (uu/s; cooked `2500` adult/baby, `2000` regular/default).
    pub leap_speed_uu_s: f64,
    /// Leap launch angle fraction (`0.4` adult/Flynt, `0.45` baby; cooked `Action_LeapAtTarget`).
    pub leap_angle_pct: f64,
    /// Cooldown between leaps (seconds; UNVERIFIED host stand-in spacing for `AIResource_Leap`).
    pub leap_cooldown_sec: f32,
    /// Shots per ranged weapon burst (cooked `AIBurstCount = 3..5`, `Action_AttackLoop` on Boom/Flynt).
    pub ranged_burst_shots: u32,
    /// Time between shots inside a single burst (seconds; cooked `WT_Bandit_AssaultRifle.FireRate = 0.15`).
    pub ranged_burst_shot_interval_sec: f32,
    /// Recovery pause between consecutive bursts (seconds; within cooked `AIBurstDelay = 0.1..1.0`).
    pub ranged_burst_pause_sec: f32,
    /// Preferred minimum standoff fraction of `attack_range_uu` for ranged archetypes (UNVERIFIED).
    pub preferred_range_min_frac: f64,
    /// Preferred maximum standoff fraction of `attack_range_uu` for ranged archetypes (UNVERIFIED).
    pub preferred_range_max_frac: f64,
    /// Single-hit damage fraction of `max_hp` triggering stagger/flinch (UNVERIFIED host tuning).
    pub stagger_damage_threshold_frac: f32,
    /// Stagger interrupt duration (seconds; anchored to cooked `StaggeredRestTimeMin = 0.5 s`, UNVERIFIED split).
    pub stagger_duration_sec: f32,
    /// Post-stagger immunity window preventing infinite stun-lock (seconds; UNVERIFIED host tuning).
    pub stagger_immunity_sec: f32,
    /// Health fraction below which Bullymongs enter injured crawl (`0.20` cooked; `0.0` on Psycho/Flynt).
    pub injured_health_pct: f32,
    /// Movement speed scale while in injured crawl (`0.50` cooked on Bullymongs).
    pub injured_speed_scale: f32,
    /// Incoming Fire elemental multiplier (`0.05` cooked on `CharClass_Flynt`, `1.0` otherwise).
    pub fire_damage_resistance_mult: f32,
    /// Seconds without LOS before unprovoked combat breaks off to leash (live-confirmed `10 s` Bullymong, cooked `5 s` Bandit).
    pub den_engagement_forget_sec: f32,
    /// Seconds without LOS before provoked combat breaks off to leash (live-confirmed `25 s` Bullymong, cooked `15 s` Bandit).
    pub den_provoked_forget_sec: f32,
}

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

    /// Base movement speed in Unreal units per second.
    /// Bullymong, Psycho, Marauder, Knuckle Dragger, Boom Bewm, and Captain Flynt speeds are calibrated from
    /// cooked `AIClassDefinition.GroundSpeed` & `RunStance0.SpeedScale` in `Glacial_Dynamic.upk` and
    /// `SouthernShelf_Dynamic.upk` (UNVERIFIED live); SkagPup and LoaderBot remain UNVERIFIED host stand-ins.
    pub fn move_speed_uu(self) -> f32 {
        match self {
            // Cooked `CharClass_PrimalBeastBaby.GroundSpeed = 300`, `RunStance0 = 1.0`.
            WorldEnemyKind::BullymongMonglet => 300.0,
            // Cooked `CharClass_PrimalBeast.GroundSpeed = 500 * RunStance0.SpeedScale 0.75 = 375`.
            WorldEnemyKind::BullymongAdult => 375.0,
            // Cooked `CharClass_Psycho.GroundSpeed = 622`, `RunStance0 = 1.0`.
            WorldEnemyKind::PsychoMelee => 622.0,
            // Cooked `CharClass_Marauder{Grunt,Regular,Midget}.GroundSpeed = 400`.
            WorldEnemyKind::MarauderRanged => 400.0,
            // Cooked `CharClass_PrimalBeast_KnuckleDragger.GroundSpeed = 500`.
            WorldEnemyKind::BossKnuckleDragger => 500.0,
            // Composite midpoint of cooked `CharClass_Boom = 300` and `CharClass_BoomBoom = 400`.
            WorldEnemyKind::BossBoomBewm => 350.0,
            // Cooked `CharClass_Flynt.GroundSpeed = 350`.
            WorldEnemyKind::BossCaptainFlynt => 350.0,
            // HOST STAND-IN, UNVERIFIED in game.
            WorldEnemyKind::SkagPup => 350.0,
            // HOST STAND-IN, UNVERIFIED in game.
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

    /// Time between successive attacks in seconds.
    /// `BullymongAdult` (`1.25 s`) is live-confirmed (`AI_MELEE_TARGETING_LIVE.md` sec 4, median `1.249 s`);
    /// `MarauderRanged` (`0.85 s`) lies inside cooked `AIBurstDelay = 0.1..1.0` (`WillowGame.upk`);
    /// remaining values are UNVERIFIED host tuning.
    pub fn attack_cooldown_sec(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 1.05,
            WorldEnemyKind::BullymongAdult => BL2_BULLYMONG_MELEE_INTERVAL_SEC,
            WorldEnemyKind::PsychoMelee => 0.90,
            WorldEnemyKind::MarauderRanged => 0.85,
            WorldEnemyKind::BossKnuckleDragger => 1.35,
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

    /// Host stand-in collision cylinder `(radius_uu, half_height_uu)` for swept movement and grounding
    /// (UNVERIFIED in game).
    pub fn collision_cylinder_uu(self) -> (f64, f64) {
        match self {
            WorldEnemyKind::BullymongMonglet | WorldEnemyKind::SkagPup => (28.0, 48.0),
            WorldEnemyKind::BullymongAdult => (44.0, 76.0),
            WorldEnemyKind::PsychoMelee | WorldEnemyKind::MarauderRanged => (34.0, 80.0),
            WorldEnemyKind::LoaderBot => (40.0, 84.0),
            WorldEnemyKind::BossKnuckleDragger => (56.0, 100.0),
            WorldEnemyKind::BossBoomBewm | WorldEnemyKind::BossCaptainFlynt => (44.0, 88.0),
        }
    }

    /// Collision cylinder [`Shape`] used when sweeping this archetype against [`CollisionWorld`]
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn collision_shape(self) -> Shape {
        let (radius, half_height) = self.collision_cylinder_uu();
        Shape::Cylinder { radius, half_height }
    }

    /// Eye height offset above cylinder centre `location[2]` (uu) for LOS queries and projectile origins
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn eye_height_offset_uu(self) -> f64 {
        let (_, half_h) = self.collision_cylinder_uu();
        (half_h * 0.80).max(32.0)
    }

    /// True for Bullymong / Knuckle Dragger archetypes capable of mid-range parabolic boulder throws
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn can_throw_boulder(self) -> bool {
        matches!(
            self,
            WorldEnemyKind::BullymongMonglet
                | WorldEnemyKind::BullymongAdult
                | WorldEnemyKind::BossKnuckleDragger
        )
    }

    /// Cooldown (seconds) between mid-range parabolic boulder throws (HOST STAND-IN, UNVERIFIED in game).
    pub fn boulder_cooldown_sec(self) -> f32 {
        match self {
            WorldEnemyKind::BossKnuckleDragger => 4.0,
            WorldEnemyKind::BullymongAdult => 4.6,
            WorldEnemyKind::BullymongMonglet => 5.2,
            _ => 0.0,
        }
    }

    /// True for archetypes equipped with ballistic gap-closing leaps (cooked `Action_LeapAtTarget` on
    /// Bullymongs, Knuckle Dragger, and Captain Flynt; SkagPup UNVERIFIED host stand-in).
    pub fn can_leap(self) -> bool {
        matches!(
            self,
            WorldEnemyKind::BullymongMonglet
                | WorldEnemyKind::BullymongAdult
                | WorldEnemyKind::BossKnuckleDragger
                | WorldEnemyKind::BossCaptainFlynt
                | WorldEnemyKind::SkagPup
        )
    }

    /// Archetype-specific Fire elemental damage resistance multiplier.
    /// Captain Flynt has cooked `0.05` (`95%` fire resistance; `CharClass_Flynt.BaseIncendiaryDamageModifiers` in
    /// `SouthernShelf_Dynamic.upk`; UNVERIFIED live). All other archetypes default to `1.0`.
    pub fn fire_damage_multiplier(self) -> f32 {
        match self {
            WorldEnemyKind::BossCaptainFlynt => BL2_FLYNT_FIRE_RESISTANCE_MULT,
            _ => 1.0,
        }
    }

    /// Returns the cooked/live-calibrated combat archetype profile for this enemy kind (Wave 5B lane P5-15).
    pub fn combat_profile(self) -> EnemyCombatArchetypeProfile {
        match self {
            WorldEnemyKind::BullymongMonglet => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.34,
                melee_lunge_speed_mult: 1.25,
                melee_recovery_sec: 1.05,
                can_leap: true,
                // Cooked `AIDef_PrimalBeastBaby`: leap band 480..2048, speed 2500, angle 0.45.
                leap_min_range_uu: 480.0,
                leap_max_range_uu: 2048.0,
                leap_launch_windup_sec: BL2_BULLYMONG_LEAP_LAUNCH_WINDUP_SEC,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_BABY,
                leap_cooldown_sec: 5.0,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.18,
                stagger_duration_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
                stagger_immunity_sec: 2.0,
                injured_health_pct: BL2_BULLYMONG_INJURED_HEALTH_PCT,
                injured_speed_scale: BL2_BULLYMONG_INJURED_SPEED_SCALE,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BULLYMONG_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BULLYMONG_SEC,
            },
            WorldEnemyKind::BullymongAdult => EnemyCombatArchetypeProfile {
                // Live-confirmed `AI_MELEE_TARGETING_LIVE.md` sec 4: windup 0.41 s, interval 1.25 s.
                melee_windup_sec: BL2_BULLYMONG_MELEE_WINDUP_SEC,
                melee_lunge_speed_mult: 1.30,
                melee_recovery_sec: BL2_BULLYMONG_MELEE_INTERVAL_SEC,
                can_leap: true,
                // Cooked `AIDef_PrimalBeastAdult`: leap band 1024..2048, speed 2500, angle 0.40.
                leap_min_range_uu: 1024.0,
                leap_max_range_uu: 2048.0,
                leap_launch_windup_sec: BL2_BULLYMONG_LEAP_LAUNCH_WINDUP_SEC,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
                leap_cooldown_sec: 5.5,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.22,
                stagger_duration_sec: 0.65,
                stagger_immunity_sec: 2.5,
                injured_health_pct: BL2_BULLYMONG_INJURED_HEALTH_PCT,
                injured_speed_scale: BL2_BULLYMONG_INJURED_SPEED_SCALE,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BULLYMONG_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BULLYMONG_SEC,
            },
            WorldEnemyKind::PsychoMelee => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.32,
                melee_lunge_speed_mult: 1.15,
                melee_recovery_sec: 0.90,
                can_leap: false,
                leap_min_range_uu: 0.0,
                leap_max_range_uu: 0.0,
                leap_launch_windup_sec: 0.0,
                leap_speed_uu_s: 0.0,
                leap_angle_pct: 0.0,
                leap_cooldown_sec: 0.0,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.20,
                stagger_duration_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
                stagger_immunity_sec: 2.2,
                // Cooked `CharClass_Psycho.InjuredHealthPct = 0.0` (Psychos never crawl).
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
            WorldEnemyKind::MarauderRanged => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.35,
                melee_lunge_speed_mult: 1.0,
                melee_recovery_sec: 0.85,
                can_leap: false,
                leap_min_range_uu: 0.0,
                leap_max_range_uu: 0.0,
                leap_launch_windup_sec: 0.0,
                leap_speed_uu_s: 0.0,
                leap_angle_pct: 0.0,
                leap_cooldown_sec: 0.0,
                // Cooked `AIBurstCount = 3..=5`, `WT_Bandit_AssaultRifle.FireRate = 0.15`, `AIBurstDelay = 0.1..=1.0`.
                ranged_burst_shots: 4,
                ranged_burst_shot_interval_sec: BL2_BANDIT_AR_FIRE_INTERVAL_SEC,
                ranged_burst_pause_sec: 0.85,
                preferred_range_min_frac: 0.35,
                preferred_range_max_frac: 0.85,
                stagger_damage_threshold_frac: 0.20,
                stagger_duration_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
                stagger_immunity_sec: 2.2,
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
            WorldEnemyKind::BossKnuckleDragger => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.48,
                melee_lunge_speed_mult: 1.35,
                melee_recovery_sec: 1.35,
                can_leap: true,
                // Cooked `AIDef_PrimalBeast_KnuckleDragger`: leap range 1024..6144, speed 2500, angle 0.40.
                leap_min_range_uu: 1024.0,
                leap_max_range_uu: 6144.0,
                leap_launch_windup_sec: BL2_BULLYMONG_LEAP_LAUNCH_WINDUP_SEC,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
                leap_cooldown_sec: 6.0,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.30,
                stagger_duration_sec: 0.70,
                stagger_immunity_sec: 4.5,
                injured_health_pct: BL2_BULLYMONG_INJURED_HEALTH_PCT,
                injured_speed_scale: BL2_BULLYMONG_INJURED_SPEED_SCALE,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BULLYMONG_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BULLYMONG_SEC,
            },
            WorldEnemyKind::BossBoomBewm => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.42,
                melee_lunge_speed_mult: 1.0,
                melee_recovery_sec: 1.15,
                can_leap: false,
                leap_min_range_uu: 0.0,
                leap_max_range_uu: 0.0,
                leap_launch_windup_sec: 0.0,
                leap_speed_uu_s: 0.0,
                leap_angle_pct: 0.0,
                leap_cooldown_sec: 0.0,
                ranged_burst_shots: 3,
                ranged_burst_shot_interval_sec: BL2_BANDIT_PISTOL_FIRE_INTERVAL_SEC,
                ranged_burst_pause_sec: 1.15,
                preferred_range_min_frac: 0.40,
                preferred_range_max_frac: 0.88,
                stagger_damage_threshold_frac: 0.30,
                stagger_duration_sec: 0.60,
                stagger_immunity_sec: 4.5,
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
            WorldEnemyKind::BossCaptainFlynt => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.40,
                // Cooked `CharClass_Flynt.SprintStance0 = 2.5`; scaled conservatively for melee lunge.
                melee_lunge_speed_mult: 1.40,
                melee_recovery_sec: 0.90,
                can_leap: true,
                // Cooked `AIDef_Flynt.Action_LeapAtTarget`: band 1024..2048.
                leap_min_range_uu: 1024.0,
                leap_max_range_uu: 2048.0,
                leap_launch_windup_sec: BL2_BULLYMONG_LEAP_LAUNCH_WINDUP_SEC,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_REGULAR_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
                leap_cooldown_sec: 7.0,
                ranged_burst_shots: 4,
                ranged_burst_shot_interval_sec: 0.20,
                ranged_burst_pause_sec: 0.90,
                preferred_range_min_frac: 0.30,
                preferred_range_max_frac: 0.85,
                stagger_damage_threshold_frac: 0.35,
                stagger_duration_sec: 0.60,
                stagger_immunity_sec: 5.0,
                // Cooked `CharClass_Flynt.InjuredHealthPct = 0.0`.
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: BL2_FLYNT_FIRE_RESISTANCE_MULT,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
            WorldEnemyKind::SkagPup => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.30,
                melee_lunge_speed_mult: 1.25,
                melee_recovery_sec: 1.0,
                can_leap: true,
                leap_min_range_uu: 420.0,
                leap_max_range_uu: 1200.0,
                leap_launch_windup_sec: 0.65,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_REGULAR_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
                leap_cooldown_sec: 5.0,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.18,
                stagger_duration_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
                stagger_immunity_sec: 2.0,
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BULLYMONG_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BULLYMONG_SEC,
            },
            WorldEnemyKind::LoaderBot => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.45,
                melee_lunge_speed_mult: 1.0,
                melee_recovery_sec: 1.05,
                can_leap: false,
                leap_min_range_uu: 0.0,
                leap_max_range_uu: 0.0,
                leap_launch_windup_sec: 0.0,
                leap_speed_uu_s: 0.0,
                leap_angle_pct: 0.0,
                leap_cooldown_sec: 0.0,
                ranged_burst_shots: 3,
                ranged_burst_shot_interval_sec: 0.18,
                ranged_burst_pause_sec: 1.05,
                preferred_range_min_frac: 0.40,
                preferred_range_max_frac: 0.88,
                stagger_damage_threshold_frac: 0.25,
                stagger_duration_sec: 0.60,
                stagger_immunity_sec: 3.0,
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
        }
    }
}

/// Lightweight data-driven trigger category decoded from a cooked `BehaviorProviderDefinition` /
/// `AIBehaviorProviderDefinition` (`EventData2` + `BehaviorData2` + `VariableData`).
/// Host runtime dispatch of these hooks remains `UNVERIFIED` against the live game.
#[derive(Debug, Clone, PartialEq)]
pub enum EnemyBehaviorTriggerKind {
    OnSpawn,
    OnDamaged,
    OnHealthThreshold { fraction: f32 },
    OnDeath,
    Custom(String),
}

/// One decoded behavior hook attached to an enemy instance from cooked `BehaviorProviderDefinition` data.
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyBehaviorTrigger {
    pub sequence_name: String,
    pub event_name: String,
    pub kind: EnemyBehaviorTriggerKind,
    pub behavior_classes: Vec<String>,
    pub max_trigger_count: i32,
    pub re_trigger_delay_sec: f32,
    pub fired_count: u32,
    pub cooldown_remaining_sec: f32,
}

impl EnemyBehaviorTrigger {
    fn can_fire(&self) -> bool {
        if self.cooldown_remaining_sec > 0.0 {
            return false;
        }
        if self.max_trigger_count > 0 && self.fired_count >= self.max_trigger_count as u32 {
            return false;
        }
        true
    }

    fn record_fired(&mut self) -> String {
        self.fired_count = self.fired_count.saturating_add(1);
        if self.re_trigger_delay_sec.is_finite() && self.re_trigger_delay_sec > 0.0 {
            self.cooldown_remaining_sec = self.re_trigger_delay_sec;
        }
        format!("{}:{}", self.sequence_name, self.event_name)
    }
}

/// Collection of cooked data-driven behavior triggers attached to an [`EnemyBlueprint`] and cloned onto
/// each spawned [`WorldEnemyInstance`] (decoded via [`ow_behavior::provider::ProviderData`] or direct
/// package tag + [`ow_behavior::provider::VALUE_SIZES`] extraction; runtime hook dispatch `UNVERIFIED`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EnemyBehaviorHooks {
    pub provider_paths: Vec<String>,
    pub triggers: Vec<EnemyBehaviorTrigger>,
    pub values_decoded: bool,
}

impl EnemyBehaviorHooks {
    /// Builds [`EnemyBehaviorHooks`] directly from a decoded [`ow_behavior::provider::ProviderData`].
    pub fn from_provider_data(provider: &ow_behavior::provider::ProviderData) -> Self {
        let mut out = Self {
            provider_paths: if provider.path.is_empty() {
                Vec::new()
            } else {
                vec![provider.path.clone()]
            },
            triggers: Vec::new(),
            values_decoded: provider.values_decoded,
        };
        for seq in &provider.sequences {
            for ev in &seq.events {
                if !ev.enabled {
                    continue;
                }
                let end = ev.start.saturating_add(ev.length).min(seq.links.len());
                let mut behavior_classes: Vec<String> = Vec::new();
                let mut threshold_frac: Option<f32> = None;
                for link in seq.links.get(ev.start..end).unwrap_or(&[]) {
                    let Some(beh) = seq.behaviors.get(link.behavior) else {
                        continue;
                    };
                    if !beh.class.is_empty() && !behavior_classes.iter().any(|c| c == &beh.class) {
                        behavior_classes.push(beh.class.clone());
                    }
                    if provider.values_decoded
                        && threshold_frac.is_none()
                        && beh.class.to_ascii_lowercase().contains("comparefloat")
                    {
                        for vlink in &beh.variables {
                            for &vidx in &vlink.variables {
                                if let Some(var) = seq.variables.get(vidx)
                                    && var.var_type == "BVAR_Float"
                                {
                                    let f = f32::from_bits(var.word as u32);
                                    if f.is_finite() && f > 0.0 && f < 1.0 {
                                        threshold_frac = Some(f);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                let kind = classify_behavior_event_kind(&ev.name, threshold_frac);
                out.triggers.push(EnemyBehaviorTrigger {
                    sequence_name: seq.name.clone(),
                    event_name: ev.name.clone(),
                    kind,
                    behavior_classes,
                    max_trigger_count: ev.max_trigger_count,
                    re_trigger_delay_sec: if ev.re_trigger_delay.is_finite() && ev.re_trigger_delay > 0.0 {
                        ev.re_trigger_delay as f32
                    } else {
                        0.0
                    },
                    fired_count: 0,
                    cooldown_remaining_sec: 0.0,
                });
            }
        }
        out
    }

    /// Merges another decoded provider's hooks into `self` without duplicating identical provider paths.
    pub fn merge(&mut self, other: EnemyBehaviorHooks) {
        for path in other.provider_paths {
            if !self.provider_paths.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
                self.provider_paths.push(path);
            }
        }
        self.values_decoded |= other.values_decoded;
        self.triggers.extend(other.triggers);
    }

    pub fn is_empty(&self) -> bool {
        self.triggers.is_empty()
    }

    /// Ticks trigger re-trigger cooldowns by `dt_sec`.
    pub fn tick_cooldowns(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        for trig in &mut self.triggers {
            if trig.cooldown_remaining_sec > 0.0 {
                trig.cooldown_remaining_sec = (trig.cooldown_remaining_sec - dt_sec).max(0.0);
            }
        }
    }

    /// Fires all eligible `OnSpawn` triggers and returns fired `sequence:event` keys.
    pub fn fire_on_spawn(&mut self) -> Vec<String> {
        let mut fired = Vec::new();
        for trig in &mut self.triggers {
            if matches!(trig.kind, EnemyBehaviorTriggerKind::OnSpawn) && trig.can_fire() {
                fired.push(trig.record_fired());
            }
        }
        fired
    }

    /// Fires all eligible `OnDamaged` and `OnHealthThreshold` triggers at `health_frac`.
    pub fn fire_on_damaged(&mut self, health_frac: f32) -> Vec<String> {
        let mut fired = Vec::new();
        for trig in &mut self.triggers {
            if !trig.can_fire() {
                continue;
            }
            let matched = match trig.kind {
                EnemyBehaviorTriggerKind::OnDamaged => true,
                EnemyBehaviorTriggerKind::OnHealthThreshold { fraction } => {
                    health_frac.is_finite() && health_frac <= fraction && trig.fired_count == 0
                }
                _ => false,
            };
            if matched {
                fired.push(trig.record_fired());
            }
        }
        fired
    }

    /// Fires all eligible `OnDeath` triggers.
    pub fn fire_on_death(&mut self) -> Vec<String> {
        let mut fired = Vec::new();
        for trig in &mut self.triggers {
            if matches!(trig.kind, EnemyBehaviorTriggerKind::OnDeath) && trig.can_fire() {
                fired.push(trig.record_fired());
            }
        }
        fired
    }
}

fn classify_behavior_event_kind(event_name: &str, threshold_frac: Option<f32>) -> EnemyBehaviorTriggerKind {
    let lower = event_name.trim().to_ascii_lowercase();
    if lower == "onspawn" || lower == "onspawned" || lower == "onbehaviorsequenceenabled" {
        EnemyBehaviorTriggerKind::OnSpawn
    } else if lower == "ondeath" || lower == "ondied" || lower == "onkilled" {
        EnemyBehaviorTriggerKind::OnDeath
    } else if lower == "ontakedamage" || lower == "ondamaged" || lower == "onhealthchanged" {
        if let Some(frac) = threshold_frac {
            EnemyBehaviorTriggerKind::OnHealthThreshold { fraction: frac }
        } else {
            EnemyBehaviorTriggerKind::OnDamaged
        }
    } else {
        EnemyBehaviorTriggerKind::Custom(event_name.to_string())
    }
}

/// Cooked per-enemy stat & behavior blueprint extracted directly from `.upk`
/// `AIPawnBalanceDefinition` -> `WillowAIPawn` -> `AIClassDefinition` -> `AIDefinition` /
/// `WillowAIDenDefinition` -> `BehaviorProviderDefinition` chains.
///
/// Whenever attached onto [`WorldEnemySpawnPoint`] / [`WorldEnemyInstance`], cooked fields override
/// the legacy [`WorldEnemyKind`] fallback tables cleanly while leaving synthetic unit tests
/// (`blueprint: None`) unchanged. Host combat formulas consuming these values remain `UNVERIFIED`.
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyBlueprint {
    /// Canonical cache key (balance definition path, else class definition path).
    pub balance_path: String,
    /// Optional resolved `AIClassDefinition` path.
    pub ai_class_path: Option<String>,
    /// Optional resolved `AIDefinition` / `WillowAIDefinition` path.
    pub ai_def_path: Option<String>,
    /// Optional resolved `WillowAIDenDefinition` path (from `PopulationDef.AIDef`).
    pub den_def_path: Option<String>,
    /// Cooked `PlayThroughs[0].DisplayName` (or `AIClassDefinition.DefaultDisplayName`).
    pub display_name: Option<String>,
    /// Cooked `Attribute_HealthMultiplier` (or explicit `HealthMultiplier`).
    pub health_multiplier: Option<f32>,
    /// Optional explicit `BaseHealth` override when declared directly on a balance definition.
    pub base_health: Option<f32>,
    /// Optional cooked shield capacity / shield balance hint.
    pub shield_capacity: Option<f32>,
    /// Cooked `Attribute_EnemyNonWeaponDamageMultiplier` when declared.
    pub non_weapon_damage_multiplier: Option<f32>,
    /// Cooked `AIClassDefinition.GroundSpeed` (uu/s).
    pub move_speed_uu: Option<f32>,
    /// Cooked `CylinderComponent.(CollisionRadius, CollisionHeight)` (half-height in uu).
    pub collision_cylinder_uu: Option<(f64, f64)>,
    /// Cooked `AIDefinition.TargetSearchRadius` (uu).
    pub aggro_radius_uu: Option<f64>,
    /// Cooked `WillowAIDenDefinition.MinEngagementTime` (seconds).
    pub min_engagement_time_sec: Option<f32>,
    /// Cooked `WillowAIDenDefinition.MinProvokedTime` (seconds).
    pub min_provoked_time_sec: Option<f32>,
    /// Cooked `ExperienceAwarded` or resolved `Attribute_ExperienceMultiplier` level-1 XP.
    pub xp_reward: Option<u32>,
    /// Cooked `AIPawnBalanceDefinition.Champion` flag.
    pub is_champion: bool,
    /// Decoded `BehaviorProviderDefinition` / `AIBehaviorProviderDefinition` triggers.
    pub behavior_hooks: EnemyBehaviorHooks,
}

impl EnemyBlueprint {
    /// Computes level-scaled max HP from cooked `base_health` / `health_multiplier` using BL2's
    /// Playthrough 1 enemy health curve (`50.5 * (1 + 0.02 * L) * 1.13^L * mult`, `UNVERIFIED` live),
    /// returning `None` when neither cooked field was present so callers fall back to [`WorldEnemyKind`].
    pub fn compute_max_hp(&self, level: u32) -> Option<f32> {
        let lvl = f64::from(level.max(1));
        if let Some(base) = self.base_health.filter(|v| v.is_finite() && *v > 0.0) {
            let mult = self
                .health_multiplier
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(1.0);
            let scale = 1.0 + 0.12 * (lvl - 1.0);
            let hp = f64::from(base) * f64::from(mult) * scale;
            return (hp.is_finite() && hp >= 1.0).then_some(hp as f32);
        }
        if let Some(mult) = self.health_multiplier.filter(|v| v.is_finite() && *v > 0.0) {
            let base = (50.5 * (1.0 + 0.02 * lvl) * pow_f64(1.13, lvl)).max(1.0);
            let hp = base * f64::from(mult);
            return (hp.is_finite() && hp >= 1.0).then_some(hp as f32);
        }
        None
    }

    /// Computes level-scaled applied melee damage from cooked `non_weapon_damage_multiplier` using
    /// BL2's Playthrough 1 melee curve (`8.0 * 1.13^L * mult * 0.65 * (1 + 0.02 * L)`), returning
    /// `None` when absent.
    pub fn compute_applied_melee_damage(&self, level: u32) -> Option<f32> {
        let mult = self
            .non_weapon_damage_multiplier
            .filter(|v| v.is_finite() && *v > 0.0)?;
        let lvl = f64::from(level.max(1));
        let arrival = (8.0 * pow_f64(1.13, lvl) * f64::from(mult)).max(1.0);
        let applied = arrival * 0.65 * (1.0 + 0.02 * lvl);
        (applied.is_finite() && applied > 0.0).then_some(applied as f32)
    }
}

/// Deterministic cache of decoded cooked [`EnemyBlueprint`]s keyed by lowercase balance/class path.
#[derive(Debug, Clone, Default)]
pub struct EnemyBlueprintCache {
    entries: DetMap<String, Arc<EnemyBlueprint>>,
}

impl EnemyBlueprintCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<Arc<EnemyBlueprint>> {
        self.entries.get(&key.to_ascii_lowercase()).cloned()
    }

    pub fn insert(&mut self, key: String, bp: Arc<EnemyBlueprint>) {
        self.entries.insert(key.to_ascii_lowercase(), bp);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn values(&self) -> impl Iterator<Item = &Arc<EnemyBlueprint>> {
        self.entries.values()
    }
}

/// Array typer for cooked population, pawn balance, AI class, and behavior provider struct arrays.
struct EnemyBlueprintArrayTyper;

impl props::ArrayTyper for EnemyBlueprintArrayTyper {
    fn element(&self, _scope: &props::ArrayScope<'_>, property: &str) -> Option<props::ElementType> {
        if property.eq_ignore_ascii_case("ActorArchetypeList") {
            Some(props::ElementType::Struct("PopulationActorArchetype".to_string()))
        } else if property.eq_ignore_ascii_case("PlayThroughs") {
            Some(props::ElementType::Struct("PlayThroughData".to_string()))
        } else if property.eq_ignore_ascii_case("Grades")
            || property.eq_ignore_ascii_case("GradeModifiers")
        {
            Some(props::ElementType::Struct("BalanceGradeData".to_string()))
        } else if property.eq_ignore_ascii_case("AttributeStartingValues") {
            Some(props::ElementType::Struct("AttributeStartingValueData".to_string()))
        } else if property.eq_ignore_ascii_case("BehaviorSequences") {
            Some(props::ElementType::Struct("BehaviorSequenceData".to_string()))
        } else if property.eq_ignore_ascii_case("EventData2") {
            Some(props::ElementType::Struct("BehaviorEventData2".to_string()))
        } else if property.eq_ignore_ascii_case("BehaviorData2") {
            Some(props::ElementType::Struct("BehaviorData2".to_string()))
        } else if property.eq_ignore_ascii_case("ConsolidatedOutputLinkData") {
            Some(props::ElementType::Struct("BehaviorOutputLinkData".to_string()))
        } else if property.eq_ignore_ascii_case("VariableData") {
            Some(props::ElementType::Struct("BehaviorVariableData".to_string()))
        } else if property.eq_ignore_ascii_case("ConsolidatedVariableLinkData") {
            Some(props::ElementType::Struct("BehaviorVariableLinkData".to_string()))
        } else if property.eq_ignore_ascii_case("ConsolidatedLinkedVariables") {
            Some(props::ElementType::Int)
        } else {
            None
        }
    }
}

fn read_blueprint_export_props(pkg: &Package, export_idx: i32) -> Option<(Vec<PropEntry>, usize)> {
    for prefix in [
        PropertyPrefix::Ordinary,
        PropertyPrefix::Component,
        PropertyPrefix::PlacedActor,
    ] {
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix.bytes(), &EnemyBlueprintArrayTyper) {
            return Some((stream.entries, stream.end));
        }
    }
    None
}

fn prop_str_clean(entries: &[PropEntry], names: &[&str]) -> Option<String> {
    for &name in names {
        if let Some(entry) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)) {
            let raw = match &entry.value {
                PropValue::Str(s) | PropValue::Name(s) => s.as_str(),
                _ => continue,
            };
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None") {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn prop_int_ci(entries: &[PropEntry], names: &[&str]) -> Option<i32> {
    for &name in names {
        if let Some(entry) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)) {
            match entry.value {
                PropValue::Int(v) => return Some(v),
                PropValue::Byte(v) => return Some(i32::from(v)),
                PropValue::Float(v) if v.is_finite() => return Some(v as i32),
                _ => {}
            }
        }
    }
    None
}

fn prop_bool_ci(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
    {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn prop_f32_ci(entries: &[PropEntry], names: &[&str]) -> Option<f32> {
    for &name in names {
        let Some(entry) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)) else {
            continue;
        };
        match &entry.value {
            PropValue::Float(v) if v.is_finite() => return Some(*v),
            PropValue::Int(v) => return Some(*v as f32),
            PropValue::Byte(v) => return Some(f32::from(*v)),
            PropValue::Struct { fields, .. } => {
                if let Some(base) = fields
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case("BaseValueConstant"))
                {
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

fn prop_object_ci(entries: &[PropEntry], names: &[&str]) -> Option<i32> {
    for &name in names {
        if let Some(PropValue::Object(r)) = entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| &e.value)
            && *r != 0
        {
            return Some(*r);
        }
    }
    None
}

fn unpack_behavior_subarray(entries: &[PropEntry], field_name: &str) -> (usize, usize) {
    let Some(PropValue::Struct { fields, .. }) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(field_name))
        .map(|e| &e.value)
    else {
        return (0, 0);
    };
    let raw = prop_int_ci(fields, &["ArrayIndexAndLength"]).unwrap_or(0) as u32;
    ((raw >> 16) as usize, (raw & 0xFFFF) as usize)
}

/// Upper safety clamp (uu/s) on cooked `AIClassDefinition.GroundSpeed` (HOST STAND-IN, UNVERIFIED).
pub const MAX_BLUEPRINT_MOVE_SPEED_UU: f32 = 2_500.0;
/// Upper safety clamp (uu) on cooked `AIDefinition.TargetSearchRadius` (HOST STAND-IN, UNVERIFIED).
pub const MAX_BLUEPRINT_AGGRO_RADIUS_UU: f64 = 25_000.0;
/// Maximum streaming sublevel `.upk` packages loaded per map by [`extract_population_dens_from_packages`]
/// (bounds memory & parse cost on pathological package graphs; HOST STAND-IN).
pub const MAX_POPULATION_SUBLEVEL_PACKAGES: usize = 32;
/// Hard cap on simultaneously live enemies inside a single [`WorldEncounterDirector`]
/// (applies to both open-world dens and [`WorldEncounterDirector::spawn_scripted_enemy`]; HOST STAND-IN).
pub const MAX_LIVE_WORLD_ENEMIES: usize = 128;

/// Offset of the value count inside a UE3 `Core.Enum` export payload
/// (`[NetIndex:4][None:8][Next:4][count:i32][FName * count]`, matching `ow_behavior::provider`).
const ENUM_EXPORT_COUNT_OFFSET: usize = 16;

/// Reads `BehaviorProviderDefinition.EBehaviorVariableType` dynamically from an `Enum` export in `pkg`
/// (mirroring `ow_behavior::provider::read_enum` so no enum position is ever assumed; `AGENTS.md` Rule 4).
pub fn read_behavior_variable_type_enum_from_package(pkg: &Package) -> Option<Vec<String>> {
    let idx = pkg
        .find_export(ow_behavior::provider::VARIABLE_TYPE_ENUM)
        .ok()
        .flatten()
        .filter(|&i| i > 0)?;
    let entry = pkg.object(idx).ok()?;
    let start = usize::try_from(entry.offset).ok()?;
    let size = usize::try_from(entry.size).ok()?;
    let end = start.checked_add(size)?;
    let at = start.checked_add(ENUM_EXPORT_COUNT_OFFSET)?;
    if at > end {
        return None;
    }
    let mut r = pkg.reader().with_limit(end);
    r.set_pos(at);
    let count = r.i32().ok()?;
    if !(0..=ow_behavior::provider::MAX_ENUM_VALUES).contains(&count) {
        return None;
    }
    let mut names = Vec::with_capacity(count as usize);
    for _ in 0..count {
        names.push(tables::read_name(&mut r, &pkg.names).ok()?);
    }
    Some(names)
}

/// Decodes a cooked `BehaviorProviderDefinition` / `AIBehaviorProviderDefinition` export directly
/// from `pkg` into [`EnemyBehaviorHooks`], applying the exact trailing value-block consumption oracle
/// from [`ow_behavior::provider::VALUE_SIZES`].
///
/// If `pkg` itself contains the `BehaviorProviderDefinition.EBehaviorVariableType` enum export, it is
/// read dynamically; otherwise no enum ordering is assumed (`values_decoded` stays `false`; `AGENTS.md` Rule 4).
pub fn decode_behavior_hooks_from_package(pkg: &Package, export_idx: i32) -> Option<EnemyBehaviorHooks> {
    let local_enum = read_behavior_variable_type_enum_from_package(pkg);
    decode_behavior_hooks_from_package_with_enum(pkg, export_idx, local_enum.as_deref())
}

/// Decodes a cooked `BehaviorProviderDefinition` / `AIBehaviorProviderDefinition` export using a
/// dynamically loaded `GearboxFramework.BehaviorProviderDefinition.EBehaviorVariableType` enum table.
///
/// When `var_type_enum` is `None`, refuses to assume enum positions (`values_decoded` remains `false`;
/// `AGENTS.md` Rule 4) while still extracting sequence/event trigger metadata safely.
pub fn decode_behavior_hooks_from_package_with_enum(
    pkg: &Package,
    export_idx: i32,
    var_type_enum: Option<&[String]>,
) -> Option<EnemyBehaviorHooks> {
    let exp = pkg.object(export_idx).ok()?;
    let class_path = pkg.path_of(exp.class).ok()?;
    let class_leaf = class_path.rsplit('.').next().unwrap_or(&class_path);
    if !class_leaf.eq_ignore_ascii_case("BehaviorProviderDefinition")
        && !class_leaf.eq_ignore_ascii_case("AIBehaviorProviderDefinition")
    {
        return None;
    }
    let path = pkg.path_of(export_idx).ok().unwrap_or_default();
    let (entries, consumed) = read_blueprint_export_props(pkg, export_idx)?;
    let mut out = EnemyBehaviorHooks {
        provider_paths: if path.is_empty() { Vec::new() } else { vec![path] },
        triggers: Vec::new(),
        values_decoded: false,
    };

    let Some(PropValue::Array(seqs)) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("BehaviorSequences"))
        .map(|e| &e.value)
    else {
        return Some(out);
    };

    // Pass 1: parse each sequence's variables using the dynamically read `EBehaviorVariableType` enum
    // (`GearboxFramework.upk`, NEVER a hardcoded byte table; `AGENTS.md` Rule 4) and validate the
    // trailing untagged value block with `ow_behavior::provider::VALUE_SIZES` (including `BVAR_Flag` = 8 B).
    struct SeqVar<'e> {
        type_name: &'e str,
        word: i32,
    }
    let mut all_seq_vars: Vec<Vec<SeqVar<'_>>> = Vec::with_capacity(seqs.len());
    let mut expected_tail_bytes = 0usize;
    let mut all_var_sizes_known = var_type_enum.is_some();
    for seq_val in seqs {
        let mut vars = Vec::new();
        if let Some(enum_names) = var_type_enum
            && let PropValue::Struct { fields, .. } = seq_val
            && let Some(PropValue::Array(var_arr)) = fields
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("VariableData"))
                .map(|f| &f.value)
        {
            for v in var_arr {
                if let PropValue::Struct { fields: vf, .. } = v {
                    let t_byte = prop_int_ci(vf, &["Type"]).unwrap_or(-1);
                    let Some(type_name) = usize::try_from(t_byte)
                        .ok()
                        .and_then(|i| enum_names.get(i))
                        .map(String::as_str)
                    else {
                        all_var_sizes_known = false;
                        vars.push(SeqVar { type_name: "", word: 0 });
                        continue;
                    };
                    if let Some(sz) = ow_behavior::provider::value_size(type_name) {
                        expected_tail_bytes = expected_tail_bytes.saturating_add(sz);
                    } else if type_name != "BVAR_None" {
                        all_var_sizes_known = false;
                    }
                    vars.push(SeqVar { type_name, word: 0 });
                }
            }
        }
        all_seq_vars.push(vars);
    }

    // Apply the exact consumption oracle on the trailing value block (`stream.end..exp.size`).
    let exp_start = usize::try_from(exp.offset).ok()?;
    let exp_size = usize::try_from(exp.size).ok()?;
    let tail_len = exp_size.saturating_sub(consumed);
    if all_var_sizes_known && tail_len == expected_tail_bytes && expected_tail_bytes > 0 {
        let mut r = pkg.reader().with_limit(exp_start.saturating_add(exp_size));
        r.set_pos(exp_start.saturating_add(consumed));
        let mut ok = true;
        for seq_vars in &mut all_seq_vars {
            for var in seq_vars {
                let Some(sz) = ow_behavior::provider::value_size(var.type_name) else {
                    continue;
                };
                if sz >= 4 {
                    match r.i32() {
                        Ok(w) => var.word = w,
                        Err(_) => {
                            ok = false;
                            break;
                        }
                    }
                    if sz > 4 {
                        r.set_pos(r.pos().saturating_add(sz - 4));
                    }
                }
            }
            if !ok {
                break;
            }
        }
        if ok && r.pos() == exp_start.saturating_add(exp_size) {
            out.values_decoded = true;
        }
    }

    // Pass 2: collect events, output links, variable links, and float thresholds per sequence.
    for (seq_idx, seq_val) in seqs.iter().enumerate() {
        let PropValue::Struct { fields, .. } = seq_val else {
            continue;
        };
        let seq_name = prop_str_clean(fields, &["BehaviorSequenceName"])
            .unwrap_or_else(|| format!("Seq{seq_idx}"));
        let seq_vars = &all_seq_vars[seq_idx];

        let mut links: Vec<usize> = Vec::new();
        if let Some(PropValue::Array(link_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("ConsolidatedOutputLinkData"))
            .map(|f| &f.value)
        {
            for l in link_arr {
                if let PropValue::Struct { fields: lf, .. } = l {
                    let raw = prop_int_ci(lf, &["LinkIdAndLinkedBehavior"]).unwrap_or(0) as u32;
                    links.push((raw & 0x00FF_FFFF) as usize);
                }
            }
        }

        let mut linked_vars: Vec<usize> = Vec::new();
        if let Some(PropValue::Array(lv_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("ConsolidatedLinkedVariables"))
            .map(|f| &f.value)
        {
            for v in lv_arr {
                if let PropValue::Int(i) = v
                    && *i >= 0
                {
                    linked_vars.push(*i as usize);
                }
            }
        }

        let mut var_link_ranges: Vec<(usize, usize)> = Vec::new();
        if let Some(PropValue::Array(vl_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("ConsolidatedVariableLinkData"))
            .map(|f| &f.value)
        {
            for vl in vl_arr {
                if let PropValue::Struct { fields: vlf, .. } = vl {
                    var_link_ranges.push(unpack_behavior_subarray(vlf, "LinkedVariables"));
                }
            }
        }

        let mut behaviors: Vec<(String, (usize, usize))> = Vec::new();
        if let Some(PropValue::Array(beh_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("BehaviorData2"))
            .map(|f| &f.value)
        {
            for b in beh_arr {
                if let PropValue::Struct { fields: bf, .. } = b {
                    let class_name = prop_object_ci(bf, &["Behavior"])
                        .and_then(|r| {
                            if r > 0 {
                                pkg.object(r).ok().and_then(|e| pkg.path_of(e.class).ok())
                            } else {
                                pkg.path_of(r).ok()
                            }
                        })
                        .unwrap_or_default();
                    let vlinks = unpack_behavior_subarray(bf, "LinkedVariables");
                    behaviors.push((class_name, vlinks));
                }
            }
        }

        if let Some(PropValue::Array(ev_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("EventData2"))
            .map(|f| &f.value)
        {
            for ev in ev_arr {
                let PropValue::Struct { fields: ef, .. } = ev else {
                    continue;
                };
                let Some(PropValue::Struct { fields: uf, .. }) = ef
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case("UserData"))
                    .map(|f| &f.value)
                else {
                    continue;
                };
                let enabled = prop_bool_ci(uf, "bEnabled").unwrap_or(true);
                if !enabled {
                    continue;
                }
                let Some(ev_name) = prop_str_clean(uf, &["EventName"]) else {
                    continue;
                };
                let max_trigger_count = prop_int_ci(uf, &["MaxTriggerCount"]).unwrap_or(0);
                let re_trigger_delay_sec = prop_f32_ci(uf, &["ReTriggerDelay"]).unwrap_or(0.0);
                let (start, len) = unpack_behavior_subarray(ef, "OutputLinks");
                let end = start.saturating_add(len).min(links.len());
                let mut behavior_classes = Vec::new();
                let mut threshold_frac: Option<f32> = None;
                for &beh_idx in links.get(start..end).unwrap_or(&[]) {
                    let Some((b_class, (vl_start, vl_len))) = behaviors.get(beh_idx) else {
                        continue;
                    };
                    if !b_class.is_empty() && !behavior_classes.iter().any(|c| c == b_class) {
                        behavior_classes.push(b_class.clone());
                    }
                    if out.values_decoded
                        && threshold_frac.is_none()
                        && b_class.to_ascii_lowercase().contains("comparefloat")
                    {
                        let vl_end = vl_start.saturating_add(*vl_len).min(var_link_ranges.len());
                        for &(lv_start, lv_len) in var_link_ranges.get(*vl_start..vl_end).unwrap_or(&[]) {
                            let lv_end = lv_start.saturating_add(lv_len).min(linked_vars.len());
                            for &vidx in linked_vars.get(lv_start..lv_end).unwrap_or(&[]) {
                                if let Some(var) = seq_vars.get(vidx)
                                    && var.type_name == "BVAR_Float"
                                {
                                    let f = f32::from_bits(var.word as u32);
                                    if f.is_finite() && f > 0.0 && f < 1.0 {
                                        threshold_frac = Some(f);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                let kind = classify_behavior_event_kind(&ev_name, threshold_frac);
                out.triggers.push(EnemyBehaviorTrigger {
                    sequence_name: seq_name.clone(),
                    event_name: ev_name,
                    kind,
                    behavior_classes,
                    max_trigger_count,
                    re_trigger_delay_sec: if re_trigger_delay_sec.is_finite() && re_trigger_delay_sec > 0.0 {
                        re_trigger_delay_sec
                    } else {
                        0.0
                    },
                    fired_count: 0,
                    cooldown_remaining_sec: 0.0,
                });
            }
        }
    }

    Some(out)
}

fn resolve_xp_from_init_def_path(init_path: &str, scale: f32) -> Option<u32> {
    let leaf = init_path.rsplit('.').next().unwrap_or(init_path).to_ascii_lowercase();
    let mult = if leaf.contains("01_chump") {
        0.5_f32
    } else if leaf.contains("02_normal") {
        1.0_f32
    } else if leaf.contains("03_medium") || leaf.contains("03_") {
        1.5_f32
    } else if leaf.contains("04_strong") || leaf.contains("04_") {
        2.5_f32
    } else if leaf.contains("05_super") || leaf.contains("05_") {
        4.0_f32
    } else if leaf.contains("06_badass") || leaf.contains("badass") {
        5.5_f32
    } else if leaf.contains("07_boss") || leaf.contains("boss") {
        8.0_f32
    } else {
        return None;
    };
    let eff_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    // Clean-room host XP base (60 XP * cooked tier mult * BaseValueScaleConstant; UNVERIFIED live).
    Some((60.0 * mult * eff_scale).round().max(10.0) as u32)
}

fn apply_attribute_starting_values(pkg: &Package, entries: &[PropEntry], bp: &mut EnemyBlueprint) {
    let Some(PropValue::Array(attrs)) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("AttributeStartingValues"))
        .map(|e| &e.value)
    else {
        return;
    };
    for elem in attrs {
        let PropValue::Struct { fields, .. } = elem else {
            continue;
        };
        let Some(attr_ref) = prop_object_ci(fields, &["Attribute"]) else {
            continue;
        };
        let Ok(attr_path) = pkg.path_of(attr_ref) else {
            continue;
        };
        let attr_lower = attr_path.to_ascii_lowercase();
        let Some(PropValue::Struct { fields: bv, .. }) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("BaseValue"))
            .map(|f| &f.value)
        else {
            continue;
        };
        let base_const = prop_f32_ci(bv, &["BaseValueConstant"]).unwrap_or(0.0);
        let scale_const = prop_f32_ci(bv, &["BaseValueScaleConstant"]).unwrap_or(1.0);
        let init_path = prop_object_ci(bv, &["InitializationDefinition"])
            .and_then(|r| pkg.path_of(r).ok());

        if attr_lower.contains("healthmultiplier") {
            let v = base_const * if scale_const.is_finite() && scale_const > 0.0 { scale_const } else { 1.0 };
            if v.is_finite() && v > 0.0 {
                bp.health_multiplier = Some(v);
            }
        } else if attr_lower.contains("enemynonweapondamagemultiplier") {
            let v = base_const * if scale_const.is_finite() && scale_const > 0.0 { scale_const } else { 1.0 };
            if v.is_finite() && v > 0.0 {
                bp.non_weapon_damage_multiplier = Some(v);
            }
        } else if attr_lower.contains("experiencemultiplier") {
            if let Some(ip) = init_path.as_deref()
                && let Some(xp) = resolve_xp_from_init_def_path(ip, scale_const)
            {
                bp.xp_reward = Some(xp);
            } else if base_const.is_finite() && base_const > 0.0 {
                let eff_scale = if scale_const.is_finite() && scale_const > 0.0 { scale_const } else { 1.0 };
                bp.xp_reward = Some((60.0 * base_const * eff_scale).round().max(10.0) as u32);
            }
        } else if attr_lower.contains("shield") && base_const.is_finite() && base_const > 0.0 {
            bp.shield_capacity = Some(base_const);
        }
    }
}

struct MultiPackageExportResolver<'a> {
    packages: &'a [&'a Package],
    by_path: DetMap<String, (usize, i32)>,
    var_type_enum: Option<Vec<String>>,
}

impl<'a> MultiPackageExportResolver<'a> {
    fn new(packages: &'a [&'a Package], external_var_type_enum: Option<Vec<String>>) -> Self {
        let mut by_path = DetMap::new();
        let mut var_type_enum = external_var_type_enum;
        for (pkg_idx, pkg) in packages.iter().enumerate() {
            if var_type_enum.is_none() {
                var_type_enum = read_behavior_variable_type_enum_from_package(pkg);
            }
            for exp_idx in 1..=pkg.exports.len() as i32 {
                if let Ok(path) = pkg.path_of(exp_idx) {
                    by_path.entry(path.to_ascii_lowercase()).or_insert((pkg_idx, exp_idx));
                }
            }
        }
        Self {
            packages,
            by_path,
            var_type_enum,
        }
    }

    fn resolve_ref(&self, pkg_idx: usize, obj_ref: i32) -> Option<(usize, i32)> {
        if obj_ref > 0 {
            Some((pkg_idx, obj_ref))
        } else if obj_ref < 0 {
            let path = self.packages.get(pkg_idx)?.path_of(obj_ref).ok()?;
            self.by_path.get(&path.to_ascii_lowercase()).copied()
        } else {
            None
        }
    }

    fn class_leaf(&self, pkg_idx: usize, exp_idx: i32) -> Option<String> {
        let pkg = self.packages.get(pkg_idx)?;
        let exp = pkg.object(exp_idx).ok()?;
        let class_path = pkg.path_of(exp.class).ok()?;
        Some(class_path.rsplit('.').next().unwrap_or(&class_path).to_string())
    }
}

/// Extracts and caches a cooked [`EnemyBlueprint`] starting from any export in the BL2 population/AI
/// chain (`PopulationOpportunityDen` / `WillowPopulationPoint` -> `PopulationDefinition` ->
/// `ActorArchetypeList[*].SpawnFactory` -> `AIPawnBalanceDefinition` -> `WillowAIPawn` ->
/// `AIClassDefinition` -> `AIDefinition` / `WillowAIDenDefinition` -> `BehaviorProviderDefinition`).
pub fn extract_enemy_blueprint_from_package(
    pkg: &Package,
    root_export_idx: i32,
    cache: &mut EnemyBlueprintCache,
) -> Option<Arc<EnemyBlueprint>> {
    let pkgs = [pkg];
    let resolver = MultiPackageExportResolver::new(&pkgs, None);
    extract_enemy_blueprint_with_resolver(&resolver, 0, root_export_idx, cache)
}

fn extract_enemy_blueprint_with_resolver(
    resolver: &MultiPackageExportResolver<'_>,
    start_pkg_idx: usize,
    start_exp_idx: i32,
    cache: &mut EnemyBlueprintCache,
) -> Option<Arc<EnemyBlueprint>> {
    let mut den_def_loc: Option<(usize, i32)> = None;
    let mut balance_loc: Option<(usize, i32)> = None;
    let mut pawn_loc: Option<(usize, i32)> = None;
    let mut class_loc: Option<(usize, i32)> = None;
    let mut ai_def_loc: Option<(usize, i32)> = None;

    let mut cur = (start_pkg_idx, start_exp_idx);
    // Walk down the population chain up to 6 hops (Den -> PopDef -> Factory -> Balance -> Pawn -> Class).
    for _ in 0..6 {
        let Some(leaf) = resolver.class_leaf(cur.0, cur.1) else {
            break;
        };
        let pkg = resolver.packages[cur.0];
        let Some((entries, _)) = read_blueprint_export_props(pkg, cur.1) else {
            break;
        };

        if leaf.eq_ignore_ascii_case("PopulationOpportunityDen")
            || leaf.eq_ignore_ascii_case("WillowPopulationOpportunityDen")
            || leaf.eq_ignore_ascii_case("WillowPopulationPoint")
            || leaf.eq_ignore_ascii_case("PopulationPoint")
            || leaf.eq_ignore_ascii_case("WillowPopulationOpportunityPoint")
            || leaf.eq_ignore_ascii_case("PopulationOpportunityPoint")
        {
            if let Some(pop_ref) = prop_object_ci(&entries, &["PopulationDef", "ParentEncounter", "Encounter"])
                && let Some(next) = resolver.resolve_ref(cur.0, pop_ref)
            {
                cur = next;
                continue;
            }
            if let Some(bal_ref) = prop_object_ci(&entries, &["PawnBalanceDefinition", "BalanceDefinition"])
                && let Some(next) = resolver.resolve_ref(cur.0, bal_ref)
            {
                balance_loc = Some(next);
                cur = next;
                continue;
            }
            break;
        } else if leaf.eq_ignore_ascii_case("WillowPopulationDefinition")
            || leaf.eq_ignore_ascii_case("PopulationDefinition")
        {
            if let Some(d_ref) = prop_object_ci(&entries, &["AIDef"])
                && let Some(d_loc) = resolver.resolve_ref(cur.0, d_ref)
            {
                den_def_loc = Some(d_loc);
            }
            // Pick the highest-probability (or first valid) SpawnFactory from ActorArchetypeList.
            let mut chosen_factory: Option<(usize, i32)> = None;
            if let Some(PropValue::Array(list)) = entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("ActorArchetypeList"))
                .map(|e| &e.value)
            {
                let mut best_prob = -1.0f32;
                for elem in list {
                    let PropValue::Struct { fields, .. } = elem else {
                        continue;
                    };
                    let Some(sf_ref) = prop_object_ci(fields, &["SpawnFactory"]) else {
                        continue;
                    };
                    let Some(sf_loc) = resolver.resolve_ref(cur.0, sf_ref) else {
                        continue;
                    };
                    let prob = prop_f32_ci(fields, &["Probability"]).unwrap_or(1.0);
                    if chosen_factory.is_none() || prob > best_prob {
                        best_prob = prob;
                        chosen_factory = Some(sf_loc);
                    }
                }
            }
            if let Some(sf_loc) = chosen_factory {
                cur = sf_loc;
                continue;
            }
            break;
        } else if leaf.to_ascii_lowercase().contains("populationfactory") {
            if let Some(bal_ref) = prop_object_ci(&entries, &["PawnBalanceDefinition", "BalanceDefinition"])
                && let Some(next) = resolver.resolve_ref(cur.0, bal_ref)
            {
                balance_loc = Some(next);
                cur = next;
                continue;
            }
            break;
        } else if leaf.eq_ignore_ascii_case("AIPawnBalanceDefinition") {
            balance_loc = Some(cur);
            if let Some(pawn_ref) = prop_object_ci(&entries, &["AIPawnArchetype", "PawnArchetype"])
                && let Some(p_loc) = resolver.resolve_ref(cur.0, pawn_ref)
            {
                pawn_loc = Some(p_loc);
                cur = p_loc;
                continue;
            }
            if let Some(cls_ref) = prop_object_ci(&entries, &["AIClass", "AIClassDefinition"])
                && let Some(c_loc) = resolver.resolve_ref(cur.0, cls_ref)
            {
                class_loc = Some(c_loc);
            }
            break;
        } else if leaf.eq_ignore_ascii_case("WillowAIPawn") || leaf.eq_ignore_ascii_case("AIPawn") {
            pawn_loc = Some(cur);
            if let Some(cls_ref) = prop_object_ci(&entries, &["AIClass", "AIClassDefinition"])
                && let Some(c_loc) = resolver.resolve_ref(cur.0, cls_ref)
            {
                class_loc = Some(c_loc);
            }
            break;
        } else if leaf.eq_ignore_ascii_case("AIClassDefinition") {
            class_loc = Some(cur);
            break;
        } else {
            break;
        }
    }

    let key_loc = balance_loc.or(class_loc)?;
    let key_path = resolver.packages[key_loc.0].path_of(key_loc.1).ok()?;
    let cache_key = match den_def_loc {
        Some((dp, de)) => {
            let dpath = resolver.packages[dp].path_of(de).unwrap_or_default();
            format!("{key_path}@{dpath}")
        }
        None => key_path.clone(),
    };
    if let Some(hit) = cache.get(&cache_key) {
        return Some(hit);
    }

    let mut bp = EnemyBlueprint {
        balance_path: key_path,
        ai_class_path: None,
        ai_def_path: None,
        den_def_path: None,
        display_name: None,
        health_multiplier: None,
        base_health: None,
        shield_capacity: None,
        non_weapon_damage_multiplier: None,
        move_speed_uu: None,
        collision_cylinder_uu: None,
        aggro_radius_uu: None,
        min_engagement_time_sec: None,
        min_provoked_time_sec: None,
        xp_reward: None,
        is_champion: false,
        behavior_hooks: EnemyBehaviorHooks::default(),
    };

    // 1. Decode `AIClassDefinition` first so `AIPawnBalanceDefinition` overrides win if both specify values.
    if let Some((cp, ce)) = class_loc {
        let pkg = resolver.packages[cp];
        bp.ai_class_path = pkg.path_of(ce).ok();
        if let Some((entries, _)) = read_blueprint_export_props(pkg, ce) {
            if let Some(name) = prop_str_clean(&entries, &["DefaultDisplayName", "DisplayName", "Title"]) {
                bp.display_name = Some(name);
            }
            if let Some(gs) = prop_f32_ci(&entries, &["GroundSpeed"])
                && gs.is_finite()
                && gs > 10.0
            {
                bp.move_speed_uu = Some(gs.clamp(10.0, MAX_BLUEPRINT_MOVE_SPEED_UU));
            }
            let r_opt = prop_f32_ci(&entries, &["CollisionRadius"]).filter(|v| v.is_finite() && *v > 0.0);
            let h_opt = prop_f32_ci(&entries, &["CollisionHeight"]).filter(|v| v.is_finite() && *v > 0.0);
            if let (Some(r), Some(h)) = (r_opt, h_opt) {
                bp.collision_cylinder_uu = Some((f64::from(r).clamp(16.0, 160.0), f64::from(h).clamp(24.0, 160.0)));
            }
            apply_attribute_starting_values(pkg, &entries, &mut bp);
            if let Some(aid_ref) = prop_object_ci(&entries, &["AIDef"])
                && let Some(loc) = resolver.resolve_ref(cp, aid_ref)
            {
                ai_def_loc = Some(loc);
            }
            if let Some(bpd_ref) = prop_object_ci(&entries, &["BehaviorProviderDefinition"])
                && let Some((bp_p, bp_e)) = resolver.resolve_ref(cp, bpd_ref)
                && let Some(hooks) = decode_behavior_hooks_from_package_with_enum(
                    resolver.packages[bp_p],
                    bp_e,
                    resolver.var_type_enum.as_deref(),
                )
            {
                bp.behavior_hooks.merge(hooks);
            }
        }
    }

    // 2. Decode `WillowAIPawn` (`CylinderComponent` radius/height).
    if let Some((pp, pe)) = pawn_loc {
        let pkg = resolver.packages[pp];
        if let Some((entries, _)) = read_blueprint_export_props(pkg, pe) {
            if let Some(cyl_ref) = prop_object_ci(&entries, &["CylinderComponent", "CollisionComponent"])
                && let Some((cy_p, cy_e)) = resolver.resolve_ref(pp, cyl_ref)
                && let Some((cy_entries, _)) = read_blueprint_export_props(resolver.packages[cy_p], cy_e)
            {
                let r = prop_f32_ci(&cy_entries, &["CollisionRadius"]).filter(|v| v.is_finite() && *v > 0.0);
                let h = prop_f32_ci(&cy_entries, &["CollisionHeight"]).filter(|v| v.is_finite() && *v > 0.0);
                if let (Some(rv), Some(hv)) = (r, h) {
                    bp.collision_cylinder_uu =
                        Some((f64::from(rv).clamp(16.0, 160.0), f64::from(hv).clamp(24.0, 160.0)));
                }
            }
        }
    }

    // 3. Decode `AIPawnBalanceDefinition` (`PlayThroughs[0]`, `HealthMultiplier`, `BaseHealth`,
    //    `ShieldBalance`, `ExperienceAwarded`, `GradeModifiers`, `Champion`).
    if let Some((bp_pkg_idx, bp_exp_idx)) = balance_loc {
        let pkg = resolver.packages[bp_pkg_idx];
        if let Some((entries, _)) = read_blueprint_export_props(pkg, bp_exp_idx) {
            bp.is_champion = prop_bool_ci(&entries, "Champion").unwrap_or(false);
            if let Some(hm) = prop_f32_ci(&entries, &["HealthMultiplier"])
                && hm.is_finite()
                && hm > 0.0
            {
                bp.health_multiplier = Some(hm);
            }
            if let Some(bh) = prop_f32_ci(&entries, &["BaseHealth"])
                && bh.is_finite()
                && bh > 0.0
            {
                bp.base_health = Some(bh);
            }
            if let Some(xp) = prop_int_ci(&entries, &["ExperienceAwarded"])
                && xp > 0
            {
                bp.xp_reward = Some(xp as u32);
            }
            if let Some(sh) = prop_f32_ci(&entries, &["ShieldCapacity", "BaseShield"])
                && sh.is_finite()
                && sh >= 0.0
            {
                bp.shield_capacity = Some(sh);
            }
            if prop_object_ci(&entries, &["ShieldBalance"]).is_some() && bp.shield_capacity.is_none() {
                // Balance def references an equipped shield balance definition; seed a clean host shield pool.
                bp.shield_capacity = Some(60.0);
            }
            apply_attribute_starting_values(pkg, &entries, &mut bp);

            if let Some(PropValue::Array(pts)) = entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("PlayThroughs"))
                .map(|e| &e.value)
                && let Some(PropValue::Struct { fields: pt0, .. }) = pts.first()
            {
                if let Some(dn) = prop_str_clean(pt0, &["DisplayName", "Title"]) {
                    bp.display_name = Some(dn);
                }
                if let Some(hm) = prop_f32_ci(pt0, &["HealthMultiplier"])
                    && hm.is_finite()
                    && hm > 0.0
                {
                    bp.health_multiplier = Some(hm);
                }
                if let Some(bh) = prop_f32_ci(pt0, &["BaseHealth"])
                    && bh.is_finite()
                    && bh > 0.0
                {
                    bp.base_health = Some(bh);
                }
                if let Some(xp) = prop_int_ci(pt0, &["ExperienceAwarded"])
                    && xp > 0
                {
                    bp.xp_reward = Some(xp as u32);
                }
                if prop_object_ci(pt0, &["ShieldBalance"]).is_some() && bp.shield_capacity.is_none() {
                    bp.shield_capacity = Some(60.0);
                }
                apply_attribute_starting_values(pkg, pt0, &mut bp);
            }

            if let Some(PropValue::Array(grades)) = entries
                .iter()
                .find(|e| {
                    e.name.eq_ignore_ascii_case("Grades")
                        || e.name.eq_ignore_ascii_case("GradeModifiers")
                })
                .map(|e| &e.value)
                && let Some(PropValue::Struct { fields: g0, .. }) = grades.first()
            {
                if let Some(dn) = prop_str_clean(g0, &["DisplayName", "Title"])
                    && bp.display_name.is_none()
                {
                    bp.display_name = Some(dn);
                }
                if let Some(hm) = prop_f32_ci(g0, &["HealthMultiplier"])
                    && hm.is_finite()
                    && hm > 0.0
                    && bp.health_multiplier.is_none()
                {
                    bp.health_multiplier = Some(hm);
                }
                if let Some(xp) = prop_int_ci(g0, &["ExperienceAwarded"])
                    && xp > 0
                    && bp.xp_reward.is_none()
                {
                    bp.xp_reward = Some(xp as u32);
                }
            }
        }
    }

    // 4. Decode `AIDefinition` (`TargetSearchRadius`, `MinEngagementTime`, `MinProvokedTime`, `BehaviorProviderDefinition`).
    if let Some((ap, ae)) = ai_def_loc {
        let pkg = resolver.packages[ap];
        bp.ai_def_path = pkg.path_of(ae).ok();
        if let Some((entries, _)) = read_blueprint_export_props(pkg, ae) {
            if let Some(r) = prop_f32_ci(&entries, &["TargetSearchRadius"])
                && r.is_finite()
                && r > 0.0
            {
                bp.aggro_radius_uu = Some(f64::from(r).clamp(64.0, MAX_BLUEPRINT_AGGRO_RADIUS_UU));
            }
            if let Some(t) = prop_f32_ci(&entries, &["MinEngagementTime"])
                && t.is_finite()
                && t > 0.0
            {
                bp.min_engagement_time_sec = Some(t);
            }
            if let Some(t) = prop_f32_ci(&entries, &["MinProvokedTime"])
                && t.is_finite()
                && t > 0.0
            {
                bp.min_provoked_time_sec = Some(t);
            }
            if let Some(bpd_ref) = prop_object_ci(&entries, &["BehaviorProviderDefinition"])
                && let Some((bp_p, bp_e)) = resolver.resolve_ref(ap, bpd_ref)
                && let Some(hooks) = decode_behavior_hooks_from_package_with_enum(
                    resolver.packages[bp_p],
                    bp_e,
                    resolver.var_type_enum.as_deref(),
                )
            {
                bp.behavior_hooks.merge(hooks);
            }
        }
    }

    // 5. Decode `WillowAIDenDefinition` (from `PopulationDef.AIDef`) for den forget timers.
    if let Some((dp, de)) = den_def_loc {
        let pkg = resolver.packages[dp];
        bp.den_def_path = pkg.path_of(de).ok();
        if let Some((entries, _)) = read_blueprint_export_props(pkg, de) {
            if let Some(r) = prop_f32_ci(&entries, &["TargetSearchRadius"])
                && r.is_finite()
                && r > 0.0
                && bp.aggro_radius_uu.is_none()
            {
                bp.aggro_radius_uu = Some(f64::from(r).clamp(64.0, MAX_BLUEPRINT_AGGRO_RADIUS_UU));
            }
            if let Some(t) = prop_f32_ci(&entries, &["MinEngagementTime"])
                && t.is_finite()
                && t > 0.0
            {
                bp.min_engagement_time_sec = Some(t);
            }
            if let Some(t) = prop_f32_ci(&entries, &["MinProvokedTime"])
                && t.is_finite()
                && t > 0.0
            {
                bp.min_provoked_time_sec = Some(t);
            }
        }
    }

    let arc = Arc::new(bp);
    cache.insert(cache_key, Arc::clone(&arc));
    Some(arc)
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
    /// Optional cooked [`EnemyBlueprint`] decoded directly from the map's `.upk` packages.
    /// When `Some`, overrides legacy [`WorldEnemyKind`] stat tables; `None` keeps synthetic tests working.
    pub blueprint: Option<Arc<EnemyBlueprint>>,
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
/// enemy spawn points, resolving cooked [`EnemyBlueprint`]s when present and skipping non-finite coordinates
/// and hidden/non-enemy points (HOST STAND-IN, UNVERIFIED).
pub fn extract_population_dens_from_package(pkg: &Package) -> Vec<WorldEnemySpawnPoint> {
    let pkgs = [pkg];
    let resolver = MultiPackageExportResolver::new(&pkgs, None);
    let mut cache = EnemyBlueprintCache::new();
    extract_population_dens_from_pkg_with_resolver(
        &resolver,
        0,
        &mut cache,
        MAX_WORLD_ENEMY_SPAWN_POINTS,
    )
}

fn extract_population_dens_from_pkg_with_resolver(
    resolver: &MultiPackageExportResolver<'_>,
    pkg_idx: usize,
    cache: &mut EnemyBlueprintCache,
    max_spawns: usize,
) -> Vec<WorldEnemySpawnPoint> {
    let pkg = resolver.packages[pkg_idx];
    let mut out = Vec::new();
    let mut seen_ids: DetSet<String> = DetSet::new();
    let cap = max_spawns.min(MAX_WORLD_ENEMY_SPAWN_POINTS);

    for idx in 1..=pkg.exports.len() as i32 {
        if out.len() >= cap {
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

        // Pre-classify from lightweight population hints FIRST so non-enemy props/plates never
        // wastefully walk full `EnemyBlueprint` chains; then decode & refine archetype with the
        // cooked `balance_path` / `display_name` (e.g. `PawnBalance_PrimalBeast_Monglet`).
        let is_den = kind == PopulationExportKind::Den;
        let Some(mut archetype) = classify_world_enemy_hints(&hints, &pkg.name, is_den) else {
            continue;
        };
        let blueprint = extract_enemy_blueprint_with_resolver(resolver, pkg_idx, idx, cache);
        if let Some(bp) = blueprint.as_ref() {
            hints.push(bp.balance_path.clone());
            if let Some(ref dn) = bp.display_name {
                hints.push(dn.clone());
            }
            if let Some(ref ac) = bp.ai_class_path {
                hints.push(ac.clone());
            }
            if let Some(refined) = classify_world_enemy_hints(&hints, &pkg.name, is_den) {
                archetype = refined;
            }
        }
        let is_boss = archetype.is_boss() || blueprint.as_ref().is_some_and(|b| b.is_champion);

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
        let max_active = pop_prop_usize(
            &entries,
            &["MaxActiveActors", "MaxActiveActorsIsNormal", "MaxActiveActorsInDen", "MaxActors"],
        )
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
            blueprint,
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
    let mut loaded: Vec<Arc<Package>> = Vec::new();
    let mut seen_packages: DetSet<String> = DetSet::new();
    let mut queued_keys: DetSet<String> = DetSet::new();
    let mut queue: Vec<String> = Vec::new();
    for &name in level_names {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = canonical_level_stem(trimmed).to_ascii_lowercase();
        if queued_keys.insert(key) {
            queue.push(trimmed.to_string());
        }
    }
    let mut cursor = 0usize;

    while cursor < queue.len() && loaded.len() < MAX_POPULATION_SUBLEVEL_PACKAGES {
        let raw_name = queue[cursor].clone();
        cursor += 1;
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
            let sub_key = canonical_level_stem(&sub).to_ascii_lowercase();
            if !seen_packages.contains(&sub_key) && queued_keys.insert(sub_key) {
                queue.push(sub);
            }
        }
        loaded.push(pkg);
    }

    // Dynamically read `GearboxFramework.BehaviorProviderDefinition.EBehaviorVariableType` once
    // (never assuming enum positions; `AGENTS.md` Rule 4).
    let var_type_enum = resolve_level_upk(cooked, ow_behavior::provider::ENUM_PACKAGE)
        .and_then(|p| Package::load(&p).ok())
        .and_then(|gfw| read_behavior_variable_type_enum_from_package(&gfw));

    let pkg_refs: Vec<&Package> = loaded.iter().map(Arc::as_ref).collect();
    let resolver = MultiPackageExportResolver::new(&pkg_refs, var_type_enum);
    let mut cache = EnemyBlueprintCache::new();
    let mut out = Vec::new();
    let mut seen_ids: DetSet<String> = DetSet::new();

    for pkg_idx in 0..pkg_refs.len() {
        let remaining = MAX_WORLD_ENEMY_SPAWN_POINTS.saturating_sub(out.len());
        if remaining == 0 {
            break;
        }
        for sp in extract_population_dens_from_pkg_with_resolver(
            &resolver,
            pkg_idx,
            &mut cache,
            remaining,
        ) {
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
/// or a streamed `Glacial_*` sublevel).
pub fn is_glacial_story_map(map_name: &str) -> bool {
    let trimmed = map_name.trim().to_ascii_lowercase();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(&trimmed);
    let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
    matches!(
        stem,
        "glacial_p" | "glacial" | "glacialintro_p" | "glacialintro" | "windshearwaste"
    ) || stem.starts_with("glacial_")
}

/// Returns `true` when `map_name` identifies Chapter 2's Southern Shelf (`SouthernShelf_P` or a
/// streamed `SouthernShelf_*` sublevel).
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
            blueprint: None,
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

/// Category of ranged/ballistic attack emitted in [`EnemyProjectileShot`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyProjectileKind {
    #[default]
    StandardBullet,
    ThrownBoulder,
    /// Boom's arcing explosive Big Bertha artillery shell (`SouthernShelf_P`; `UNVERIFIED`).
    BigBerthaCannonShell,
    /// Bewm's bouncing/timed Bonus Package MIRV grenade (`SouthernShelf_P`; `UNVERIFIED`).
    BonusPackageGrenade,
    /// Captain Flynt's incendiary fire shot (`SouthernShelf_P`; `UNVERIFIED`).
    IncendiaryShot,
    /// Three Horns Divide (`Ice_P`) Bandit Technical explosive rocket volley (`UNVERIFIED`).
    TechnicalRocket,
    /// Three Horns Divide (`Ice_P`) Bandit Technical mounted machine-gun burst round (`UNVERIFIED`).
    TechnicalMgBurst,
}

/// First-hour enemy & boss behavioral specialization layering cleanly over [`WorldEnemyKind`] without
/// breaking exhaustive matches in other modules (`UNVERIFIED` host combat taxonomy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FirstHourEnemySubtype {
    #[default]
    Standard,
    /// Bandit Psycho: sprint-rush + buzz-axe melee lunge + reliable stagger on crit (`UNVERIFIED`).
    BanditPsycho,
    /// Bandit Marauder: mid-range strafe + 3..5 round burst rifle + crouch/cover cadence (`UNVERIFIED`).
    BanditMarauder,
    /// Bandit Bruiser: slow heavy shotgun push + high stagger resistance (`UNVERIFIED`).
    BanditBruiser,
    /// Bandit Midget: fast low-profile sprint + compact collision profile (`UNVERIFIED`).
    BanditMidget,
    /// Boom mounted inside Big Bertha turret firing arcing explosive shells (`UNVERIFIED`).
    BoomTurret,
    /// Boom dismounted from Big Bertha fighting aggressively on foot (`UNVERIFIED`).
    BoomOnFoot,
    /// Bewm flanking and lobbing bouncing/timed Bonus Package MIRV grenades (`UNVERIFIED`).
    BewmGrenadier,
    /// Captain Flynt with perch jump-down + Incendiary Flame Cloak / cooldown vulnerability phases (`UNVERIFIED`).
    CaptainFlynt,
    BullymongMonglet,
    BullymongBrute,
    KnuckleDragger,
    /// Three Horns Divide (`Ice_P`) Bandit Technical vehicle-raider (`PopPoint_130` style orbiting/strafing
    /// MG bursts + telegraphed rocket volley with vulnerable cooldown window; `UNVERIFIED`).
    BanditTechnical,
}

/// Three Horns Divide (`Ice_P`) Bandit Technical vehicle-raider combat phase (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TechnicalRaiderPhase {
    #[default]
    OrbitStrafe,
    VolleyTelegraph,
    VolleyFiring,
    /// Post-volley overheat / reload vulnerability window: reduced speed + 1.25x damage taken (`UNVERIFIED`).
    VulnerableCooldown,
}

/// Per-instance Bandit Technical vehicle-raider combat state (`Ice_P`; `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BanditTechnicalState {
    pub phase: TechnicalRaiderPhase,
    pub orbit_dir: f32,
    pub orbit_switch_timer_sec: f32,
    pub mg_burst_cooldown_sec: f32,
    pub volley_cooldown_sec: f32,
    pub vulnerable_remaining_sec: f32,
    pub rockets_remaining: u8,
    pub rocket_interval_sec: f32,
}

impl Default for BanditTechnicalState {
    fn default() -> Self {
        Self {
            phase: TechnicalRaiderPhase::OrbitStrafe,
            orbit_dir: 1.0,
            orbit_switch_timer_sec: 4.5,
            mg_burst_cooldown_sec: 0.4,
            volley_cooldown_sec: 2.2,
            vulnerable_remaining_sec: 0.0,
            rockets_remaining: 0,
            rocket_interval_sec: 0.0,
        }
    }
}

/// Reason Boom dismounted Big Bertha to fight on foot (`UNVERIFIED` host boss phase).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoomDismountReason {
    TurretHealthThreshold,
    BewmDefeated,
    CloseRangePressure,
}

/// Captain Flynt multi-phase boss combat state (`SouthernShelf_P`; `UNVERIFIED` host boss phases).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FlyntPhase {
    PerchIntro,
    #[default]
    NormalCombat,
    /// Ignited Incendiary Flame Cloak active: 100% fire damage immunity + blazing melee charge/shockwave
    /// + incendiary DoT aura (`UNVERIFIED`).
    FlameCloakActive,
    /// Clear post-cloak cooldown vulnerability window (`8.5 s` default; `UNVERIFIED`).
    FlameCloakCooldownVulnerable,
}

/// Per-instance Captain Flynt boss phase timers & aura tracker (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlyntBossState {
    pub phase: FlyntPhase,
    pub has_jumped_from_perch: bool,
    pub cloak_remaining_sec: f32,
    pub cloak_cooldown_sec: f32,
    pub aura_tick_accum_sec: f32,
    pub engaged_sec: f32,
    pub charge_shockwave_cooldown_sec: f32,
}

impl Default for FlyntBossState {
    fn default() -> Self {
        Self {
            phase: FlyntPhase::NormalCombat,
            has_jumped_from_perch: false,
            cloak_remaining_sec: 0.0,
            cloak_cooldown_sec: 0.0,
            aura_tick_accum_sec: 0.0,
            engaged_sec: 0.0,
            charge_shockwave_cooldown_sec: 0.0,
        }
    }
}

/// Telegraphed boss or elite enemy warning emitted during [`WorldEncounterDirector::step_with_collision`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BossTelegraphKind {
    BigBerthaCannon,
    BewmGrenade,
    FlyntFlameCloak,
    FlyntPerchJump,
    BullymongLeap,
    BullymongBoulder,
    /// Three Horns Divide (`Ice_P`) Bandit Technical rocket volley telegraph (`UNVERIFIED`).
    TechnicalRocketVolley,
}

/// World-space boss/archetype telegraph warning emitted on windup or phase activation (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BossTelegraphEvent {
    pub attacker_id: u64,
    pub kind: BossTelegraphKind,
    pub origin: [f32; 3],
    pub target: [f32; 3],
    pub radius_uu: f32,
    pub windup_sec: f32,
}

/// Host stand-in Boom Big Bertha cannon telegraph windup duration, seconds (`UNVERIFIED`).
pub const BOOM_CANNON_TELEGRAPH_SEC: f32 = 0.95;
/// Host stand-in Boom Big Bertha cannon cooldown between shots, seconds (`UNVERIFIED`).
pub const BOOM_CANNON_COOLDOWN_SEC: f32 = 3.2;
/// Host stand-in Boom Big Bertha shell AoE blast radius, uu (`UNVERIFIED`).
pub const BOOM_CANNON_BLAST_RADIUS_UU: f32 = 360.0;
/// Host stand-in Boom Big Bertha shell nominal speed, uu/s (`UNVERIFIED`).
pub const BOOM_CANNON_SPEED_UU_S: f32 = 1_500.0;
/// Host stand-in Boom Big Bertha shell gravity, uu/s^2 (`UNVERIFIED`).
pub const BOOM_CANNON_GRAVITY_UU_S2: f32 = 900.0;
/// Host stand-in Boom Big Bertha shell knockback impulse speed, uu/s (`UNVERIFIED`).
pub const BOOM_CANNON_KNOCKBACK_SPEED_UU_S: f32 = 540.0;
/// Host stand-in Boom turret dismount health fraction threshold (`<= 60%` HP; `UNVERIFIED`).
pub const BOOM_DISMOUNT_HEALTH_FRAC: f32 = 0.60;

/// Host stand-in Bewm Bonus Package MIRV grenade throw telegraph windup, seconds (`UNVERIFIED`).
pub const BEWM_GRENADE_WINDUP_SEC: f32 = 0.65;
/// Host stand-in Bewm grenade cooldown between throws, seconds (`UNVERIFIED`).
pub const BEWM_GRENADE_COOLDOWN_SEC: f32 = 3.6;
/// Host stand-in Bewm Bonus Package MIRV grenade fuse duration, seconds (`UNVERIFIED`).
pub const BEWM_GRENADE_FUSE_SEC: f32 = 1.65;
/// Host stand-in Bewm Bonus Package MIRV grenade blast radius, uu (`UNVERIFIED`).
pub const BEWM_GRENADE_BLAST_RADIUS_UU: f32 = 340.0;
/// Host stand-in Bewm Bonus Package MIRV grenade child cluster count (`UNVERIFIED`).
pub const BEWM_GRENADE_MIRV_CHILDREN: u8 = 4;

/// Host stand-in Captain Flynt Flame Cloak active duration, seconds (`UNVERIFIED`).
pub const FLYNT_FLAME_CLOAK_DURATION_SEC: f32 = 6.0;
/// Host stand-in Captain Flynt post-cloak vulnerable cooldown window, seconds (`UNVERIFIED`).
pub const FLYNT_FLAME_CLOAK_COOLDOWN_SEC: f32 = 8.5;
/// Host stand-in Captain Flynt incendiary aura radius during Flame Cloak, uu (`UNVERIFIED`).
pub const FLYNT_FLAME_AURA_RADIUS_UU: f64 = 260.0;
/// Host stand-in Captain Flynt incendiary aura tick period, seconds (`UNVERIFIED`).
pub const FLYNT_FLAME_AURA_TICK_SEC: f32 = 0.50;
/// Host stand-in Captain Flynt melee shockwave radius during Flame Cloak charge, uu (`UNVERIFIED`).
pub const FLYNT_SHOCKWAVE_RADIUS_UU: f64 = 300.0;

/// Host stand-in Three Horns Divide (`Ice_P`) Bandit Technical minimum orbit radius, uu (`UNVERIFIED`).
pub const TECHNICAL_ORBIT_MIN_RANGE_UU: f64 = 750.0;
/// Host stand-in Three Horns Divide (`Ice_P`) Bandit Technical maximum orbit radius, uu (`UNVERIFIED`).
pub const TECHNICAL_ORBIT_MAX_RANGE_UU: f64 = 1_450.0;
/// Host stand-in Bandit Technical rocket volley telegraph duration, seconds (`UNVERIFIED`).
pub const TECHNICAL_VOLLEY_TELEGRAPH_SEC: f32 = 0.85;
/// Host stand-in Bandit Technical cooldown between rocket volleys, seconds (`UNVERIFIED`).
pub const TECHNICAL_VOLLEY_COOLDOWN_SEC: f32 = 6.5;
/// Host stand-in Bandit Technical vulnerable overheat/reload window after rocket volley, seconds (`UNVERIFIED`).
pub const TECHNICAL_VULNERABLE_WINDOW_SEC: f32 = 3.2;
/// Host stand-in Bandit Technical rockets fired per volley (`UNVERIFIED`).
pub const TECHNICAL_ROCKET_VOLLEY_COUNT: u8 = 3;
/// Host stand-in Bandit Technical rocket speed, uu/s (`UNVERIFIED`).
pub const TECHNICAL_ROCKET_SPEED_UU_S: f32 = 1_650.0;
/// Host stand-in Bandit Technical rocket AoE blast radius, uu (`UNVERIFIED`).
pub const TECHNICAL_ROCKET_BLAST_RADIUS_UU: f32 = 240.0;
/// Host stand-in Bandit Technical mounted MG burst round speed, uu/s (`UNVERIFIED`).
pub const TECHNICAL_MG_BURST_SPEED_UU_S: f32 = 2_800.0;
/// Host stand-in damage multiplier taken by Bandit Technical during its vulnerable cooldown window (`UNVERIFIED`).
pub const TECHNICAL_VULNERABLE_DAMAGE_MULT: f32 = 1.25;

/// Host stand-in minimum horizontal separation between Bullymong pack members so they never stack on one pixel, uu (`UNVERIFIED`).
pub const BULLYMONG_PACK_MIN_SEPARATION_UU: f64 = 110.0;
/// Host stand-in Bullymong pack separation steering speed, uu/s (`UNVERIFIED`).
pub const BULLYMONG_PACK_SEPARATION_SPEED_UU_S: f64 = 240.0;
/// Host stand-in post-leash re-aggro grace period after returning home before auto-re-engaging, seconds (`UNVERIFIED`).
pub const LEASH_REAGGRO_GRACE_SEC: f32 = 1.5;

/// One reinforcement wave stage in a [`MultiWaveEncounterSpec`] (`UNVERIFIED` host pacing helper).
#[derive(Debug, Clone, PartialEq)]
pub struct WaveReinforcementStage {
    pub wave_index: usize,
    /// Trigger this wave once active alive enemies in the encounter drop to `<= trigger_alive_threshold` (`UNVERIFIED`).
    pub trigger_alive_threshold: usize,
    /// Minimum pacing delay (seconds) since the previous wave spawned (`UNVERIFIED`).
    pub min_delay_after_prev_sec: f32,
    pub spawns: Vec<ScriptedEnemySpawn>,
}

/// Multi-wave encounter specification for first-hour arenas such as Liar's Berg & Flynt's Ship (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct MultiWaveEncounterSpec {
    pub encounter_tag: String,
    pub initial_wave: Vec<ScriptedEnemySpawn>,
    pub reinforcement_waves: Vec<WaveReinforcementStage>,
    /// Optional per-encounter leash range override applied to every enemy spawned by this encounter (`UNVERIFIED`).
    pub leash_range_uu: Option<f64>,
}

/// Event emitted when a multi-wave encounter spawns a reinforcement wave (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavePacingEvent {
    pub encounter_tag: String,
    pub wave_index: usize,
    pub spawned_entity_ids: Vec<u64>,
    pub alive_before_spawn: usize,
}

#[derive(Debug, Clone)]
struct MultiWaveRuntimeState {
    encounter_tag: String,
    leash_range_uu: Option<f64>,
    next_stage_cursor: usize,
    total_waves: usize,
    elapsed_since_last_wave_sec: f32,
    stages: Vec<WaveReinforcementStage>,
}

/// Builds a synthetic host stand-in multi-wave encounter spec for Liar's Berg (`SouthernShelf_P`; `UNVERIFIED`).
pub fn liars_berg_multi_wave_spec(anchor: [f64; 3], enemy_level: u32) -> MultiWaveEncounterSpec {
    let lvl = enemy_level.max(1);
    let mk = |id: &str, dx: f64, dy: f64, archetype: WorldEnemyKind, name: &str| ScriptedEnemySpawn {
        scripted_id: id.to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location: [anchor[0] + dx, anchor[1] + dy, anchor[2]],
        yaw_deg: 180.0,
        archetype,
        level: lvl,
        max_hp_override: None,
        max_shield_override: None,
        display_name_override: Some(name.to_string()),
        boss_id: None,
        encounter_tag: Some("liars_berg_wave".to_string()),
        blueprint: None,
    };
    MultiWaveEncounterSpec {
        encounter_tag: "liars_berg_wave".to_string(),
        initial_wave: vec![
            mk("lb_w1_psycho_0", 420.0, -140.0, WorldEnemyKind::PsychoMelee, "Bandit Psycho"),
            mk("lb_w1_marauder_0", 620.0, 140.0, WorldEnemyKind::MarauderRanged, "Bandit Marauder"),
            mk("lb_w1_midget_0", 480.0, 260.0, WorldEnemyKind::PsychoMelee, "Bandit Midget"),
        ],
        reinforcement_waves: vec![
            WaveReinforcementStage {
                wave_index: 2,
                trigger_alive_threshold: 1,
                min_delay_after_prev_sec: 0.25,
                spawns: vec![
                    mk("lb_w2_psycho_0", 720.0, -220.0, WorldEnemyKind::PsychoMelee, "Bandit Psycho"),
                    mk("lb_w2_marauder_0", 840.0, 180.0, WorldEnemyKind::MarauderRanged, "Bandit Marauder"),
                ],
            },
            WaveReinforcementStage {
                wave_index: 3,
                trigger_alive_threshold: 0,
                min_delay_after_prev_sec: 0.25,
                spawns: vec![
                    mk("lb_w3_bruiser_0", 780.0, 0.0, WorldEnemyKind::MarauderRanged, "Bandit Bruiser"),
                    mk("lb_w3_marauder_0", 900.0, -180.0, WorldEnemyKind::MarauderRanged, "Bandit Marauder"),
                ],
            },
        ],
        leash_range_uu: Some(2_400.0),
    }
}

/// Builds a synthetic host stand-in multi-wave encounter spec for Captain Flynt's Ship (`SouthernShelf_P`; `UNVERIFIED`).
pub fn flynt_ship_multi_wave_spec(anchor: [f64; 3], enemy_level: u32) -> MultiWaveEncounterSpec {
    let lvl = enemy_level.max(1);
    let mk = |id: &str, dx: f64, dy: f64, archetype: WorldEnemyKind, name: &str| ScriptedEnemySpawn {
        scripted_id: id.to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location: [anchor[0] + dx, anchor[1] + dy, anchor[2]],
        yaw_deg: 180.0,
        archetype,
        level: lvl,
        max_hp_override: None,
        max_shield_override: None,
        display_name_override: Some(name.to_string()),
        boss_id: None,
        encounter_tag: Some("flynt_ship_wave".to_string()),
        blueprint: None,
    };
    MultiWaveEncounterSpec {
        encounter_tag: "flynt_ship_wave".to_string(),
        initial_wave: vec![
            mk("fs_w1_marauder_0", 540.0, -180.0, WorldEnemyKind::MarauderRanged, "Bandit Marauder"),
            mk("fs_w1_psycho_0", 460.0, 180.0, WorldEnemyKind::PsychoMelee, "Bandit Psycho"),
        ],
        reinforcement_waves: vec![WaveReinforcementStage {
            wave_index: 2,
            trigger_alive_threshold: 1,
            min_delay_after_prev_sec: 0.25,
            spawns: vec![
                mk("fs_w2_bruiser_0", 680.0, -120.0, WorldEnemyKind::MarauderRanged, "Bandit Bruiser"),
                mk("fs_w2_midget_0", 560.0, 220.0, WorldEnemyKind::PsychoMelee, "Bandit Midget"),
            ],
        }],
        leash_range_uu: Some(2_600.0),
    }
}

/// Infers [`FirstHourEnemySubtype`] from `archetype`, `scripted_id`, `spawn_id`, and `display_name` (`UNVERIFIED`).
pub fn infer_first_hour_subtype(
    archetype: WorldEnemyKind,
    scripted_id: Option<&str>,
    spawn_id: &str,
    display_name: &str,
) -> FirstHourEnemySubtype {
    let has_token = |needle: &str| -> bool {
        for cand in [scripted_id.unwrap_or(""), spawn_id, display_name] {
            let lower = cand.to_ascii_lowercase();
            if lower.contains(needle) {
                return true;
            }
        }
        false
    };
    if archetype == WorldEnemyKind::BossBoomBewm {
        if has_token("boomboom") || has_token("cannonturret") || has_token("big_boom") {
            return FirstHourEnemySubtype::BoomTurret;
        }
        if has_token("little_boom") {
            return FirstHourEnemySubtype::BewmGrenadier;
        }
        return match infer_dual_boss_member_id("boom_bewm", scripted_id, spawn_id, display_name) {
            Some("bewm") => FirstHourEnemySubtype::BewmGrenadier,
            _ => FirstHourEnemySubtype::BoomTurret,
        };
    }
    if archetype == WorldEnemyKind::BossCaptainFlynt {
        return FirstHourEnemySubtype::CaptainFlynt;
    }
    if archetype == WorldEnemyKind::BossKnuckleDragger {
        return FirstHourEnemySubtype::KnuckleDragger;
    }
    if has_token("technical") || has_token("bandit_vehicle") || has_token("poppoint_130") {
        return FirstHourEnemySubtype::BanditTechnical;
    }
    if has_token("bruiser") || has_token("nomad") {
        return FirstHourEnemySubtype::BanditBruiser;
    }
    if has_token("midget") || has_token("tink") {
        return FirstHourEnemySubtype::BanditMidget;
    }
    match archetype {
        WorldEnemyKind::PsychoMelee => FirstHourEnemySubtype::BanditPsycho,
        WorldEnemyKind::MarauderRanged => FirstHourEnemySubtype::BanditMarauder,
        WorldEnemyKind::BullymongMonglet => FirstHourEnemySubtype::BullymongMonglet,
        WorldEnemyKind::BullymongAdult => FirstHourEnemySubtype::BullymongBrute,
        _ => FirstHourEnemySubtype::Standard,
    }
}

/// Ranged projectile or parabolic boulder fired by an enemy toward the player (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyProjectileShot {
    pub attacker_id: u64,
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    pub speed_uu: f32,
    /// Exact launch velocity vector `(vx, vy, vz)` in uu/s (`direction * speed_uu`; for parabolic boulders this
    /// includes the ballistic upward lift `vz = (dz + 0.5 * g * T * T) / T`, UNVERIFIED in game).
    pub initial_velocity: [f32; 3],
    /// Downward gravity magnitude in uu/s^2 (`0.0` for straight ranged projectiles, [`BOULDER_GRAVITY_UU_S2`]
    /// for parabolic Bullymong / Knuckle Dragger boulders; UNVERIFIED in game).
    pub gravity_uu_s2: f32,
    /// Estimated ballistic flight duration `T` in seconds (`clamp(dist / speed, 0.35, 1.8)` for boulders; UNVERIFIED).
    pub flight_time_sec: f32,
    /// True when this shot is a parabolic ballistic boulder throw subject to `gravity_uu_s2`.
    pub is_ballistic: bool,
    pub damage: f32,
    pub element: Option<ElementalDotKind>,
    /// Specific projectile class (bullet, boulder, Big Bertha cannon shell, Bewm MIRV grenade, fire shot; `UNVERIFIED`).
    pub projectile_kind: EnemyProjectileKind,
    /// AoE blast radius in uu (`> 0.0` for Big Bertha cannon shells and Bewm grenades; `UNVERIFIED`).
    pub blast_radius_uu: f32,
    /// Outward knockback impulse speed on detonation, uu/s (`UNVERIFIED`).
    pub knockback_speed_uu_s: f32,
    /// Timed fuse in seconds for bouncing/MIRV grenades (`0.0` for impact-detonated shots; `UNVERIFIED`).
    pub fuse_time_sec: f32,
    /// MIRV child count for Bonus Package grenades (`0` for non-MIRV projectiles; `UNVERIFIED`).
    pub mirv_child_count: u8,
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

/// Fine-grained combat action sub-state for an enemy managed by [`WorldEncounterDirector`]
/// (Wave 5B lane P5-15; live/cooked timings where cited, host state machine UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EnemyCombatAction {
    Idle,
    Approaching,
    /// Telegraphed melee windup before strike connects (Bullymong Adult `0.41 s` live-confirmed).
    MeleeWindup {
        remaining_sec: f32,
        total_sec: f32,
    },
    /// Post-melee or post-leap landing recovery window (`Attack_Leap_End = 1.233 s` cooked).
    MeleeRecovery {
        remaining_sec: f32,
    },
    /// Bullymong / Flynt leap launch windup (`Attack_Leap_Start = 0.833 s` cooked).
    LeapWindup {
        remaining_sec: f32,
        target: [f64; 3],
    },
    /// Active ballistic leap flight using BL2's fixed-speed custom-gravity solver with strict apex (`<= 220 uu`)
    /// and airborne duration (`<= 1.35 s`) physical safety caps.
    Leaping {
        remaining_flight_sec: f32,
        velocity_uu_s: [f64; 3],
        gravity_uu_s2: f64,
        start_z: f64,
        elapsed_flight_sec: f32,
    },
    /// Animation-driven Bullymong / Knuckle Dragger rock throw: plays wind-up (`0..release_sec`), releases
    /// a visible ballistic rock projectile at `release_sec` from the raised hand/forearm world position, and
    /// finishes follow-through (`release_sec..total_sec`) before returning to chase/idle (HOST STAND-IN, UNVERIFIED).
    ThrowRock {
        elapsed_sec: f32,
        release_sec: f32,
        total_sec: f32,
        released: bool,
        target: [f64; 3],
    },
    /// Active Bandit / Loader multi-shot weapon burst (`AIBurstCount = 3..=5`, `FireRate = 0.15 s` cooked).
    RangedBurst {
        shots_remaining: u32,
        shot_timer_sec: f32,
    },
    /// Bandit lateral strafe / cover peek cadence.
    CoverPeek {
        peeking: bool,
        timer_sec: f32,
    },
    /// Boom Big Bertha visible artillery telegraph windup before launching an arcing explosive shell (`UNVERIFIED`).
    CannonTelegraph {
        remaining_sec: f32,
        total_sec: f32,
        target: [f64; 3],
        blast_radius_uu: f32,
    },
    /// Bewm visible Bonus Package MIRV grenade throw windup & fuse warning (`UNVERIFIED`).
    GrenadeWindup {
        remaining_sec: f32,
        total_sec: f32,
        target: [f64; 3],
        fuse_time_sec: f32,
        blast_radius_uu: f32,
    },
    /// Captain Flynt blazing Flame Cloak melee charge toward the player (`UNVERIFIED`).
    FlameCloakCharge {
        remaining_sec: f32,
        target: [f64; 3],
    },
    /// Three Horns Divide (`Ice_P`) Bandit Technical rocket volley telegraph windup (`UNVERIFIED`).
    TechnicalVolleyTelegraph {
        remaining_sec: f32,
        total_sec: f32,
        target: [f64; 3],
        blast_radius_uu: f32,
    },
    /// Three Horns Divide (`Ice_P`) Bandit Technical post-volley vulnerable overheat/reload window (`UNVERIFIED`).
    TechnicalVulnerable {
        remaining_sec: f32,
    },
    /// Heavy-hit stagger / flinch interrupt (`StaggeredRestTimeMin = 0.5 s` cooked).
    Staggered {
        remaining_sec: f32,
    },
    /// Suspended & frozen by Siren Phaselock.
    Phaselocked,
    /// Disengaging back to den home location.
    Leashing,
    /// Dead enemy settling vertically onto floor under gravity with zero horizontal slide or attacks.
    CorpseSettling {
        remaining_sec: f32,
    },
    /// Dead enemy locked cleanly on floor (no slide, no yaw turn, no attacks).
    CorpseSettled,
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
    pub boulder_cooldown_sec: f32,
    pub strafe_dir: f32,
    pub strafe_timer_sec: f32,
    pub active_dots: Vec<ActiveElementalDot>,
    pub loot_emitted: bool,
    /// Remaining Phaselock duration (seconds); `> 0.0` freezes attacks & horizontal locomotion and lifts enemy (UNVERIFIED).
    pub phaselock_remaining_sec: f32,
    /// Elapsed seconds since Phaselock began, driving the smooth vertical lift curve (UNVERIFIED).
    pub phaselock_elapsed_sec: f32,
    /// Target vertical hover lift above [`Self::phaselock_base_z`] while Phaselock is active (uu, UNVERIFIED).
    pub phaselock_hover_lift_uu: f64,
    /// Enemy Z coordinate recorded when Phaselock began, used as lift origin and fallback landing height (UNVERIFIED).
    pub phaselock_base_z: f64,
    /// Active decaying knockback velocity `(vx, vy, vz)` in uu/s (UNVERIFIED).
    pub knockback_velocity_uu_s: [f64; 3],
    /// Active vertical velocity (uu/s) during post-Phaselock fall, knockback lift, or ledge drop (UNVERIFIED).
    pub vertical_velocity_uu_s: f64,
    /// Last known grounded centre Z coordinate (uu), used as fallback landing plane when no floor brush is present.
    pub grounded_z: f64,
    /// True while falling under gravity back to a walkable floor (UNVERIFIED).
    pub airborne: bool,
    /// Last unobstructed player position observed by this enemy, used to advance/flank when LOS is occluded (UNVERIFIED).
    pub last_known_player_pos: Option<[f64; 3]>,
    /// True when the latest step had unobstructed eye-to-eye line of sight to the player (UNVERIFIED).
    pub has_los_to_player: bool,
    /// True once damaged or displaced, allowing idle enemies to engage even if initially occluded (UNVERIFIED).
    pub provoked: bool,
    /// Fine-grained combat action sub-state (telegraphed windup, leap, burst, stagger, corpse settle).
    pub combat_action: EnemyCombatAction,
    /// Remaining cooldown (seconds) before this enemy may initiate another leap (UNVERIFIED).
    pub leap_cooldown_sec: f32,
    /// Remaining stagger / flinch interrupt duration (seconds; anchored to cooked `StaggeredRestTimeMin`).
    pub stagger_remaining_sec: f32,
    /// Remaining post-stagger immunity window preventing stun-lock (seconds; UNVERIFIED).
    pub stagger_immunity_sec: f32,
    /// Remaining cryo / chill movement-slow duration (seconds; UNVERIFIED host stand-in).
    pub cryo_slow_remaining_sec: f32,
    /// Speed-reduction fraction `[0.0, 0.75]` while cryo-slowed (UNVERIFIED host stand-in).
    pub cryo_slow_factor: f32,
    /// Continuous seconds since the enemy last had clear LOS to the player while engaged (drives den forget).
    pub time_since_los_sec: f32,
    /// Remaining shots queued in the current ranged weapon burst.
    pub burst_shots_remaining: u32,
    /// Countdown (seconds) until the next shot in an active ranged burst.
    pub burst_shot_timer_sec: f32,
    /// True during a ranged enemy's peek/fire window; false during a brief cover-reposition dip.
    pub cover_peeking: bool,
    /// Remaining seconds in the current peek or cover-dip window.
    pub cover_peek_timer_sec: f32,
    /// True when a non-boss Bullymong drops to `<= 20%` HP (`InjuredHealthPct = 0.20` cooked), slowing to `0.5x` and blocking leaps.
    pub injured_crawl: bool,
    /// True once Knuckle Dragger drops strictly below `50%` HP and enters enraged mode (speed boost,
    /// faster attack/leap/boulder cadence, and roar SFX; **UNVERIFIED** host boss phase).
    pub enraged: bool,
    /// Monotonic alive animation elapsed timer (seconds) driving `Idle`, `Run`, `HitStagger`, etc.
    /// so skeletal meshes never freeze at `0.0` (Wave G2-1; **UNVERIFIED**).
    pub anim_elapsed_sec: f32,
    /// Monotonic death-collapse elapsed timer (seconds) advancing while `!is_alive()` so dead
    /// enemies play their death collapse clip before settling (Wave G2-1; **UNVERIFIED**).
    pub death_elapsed_sec: f32,
    /// Optional cooked [`EnemyBlueprint`] overriding legacy [`WorldEnemyKind`] stats when decoded from `.upk` data.
    pub blueprint: Option<Arc<EnemyBlueprint>>,
    /// Cooked data-driven behavior triggers (`OnSpawn`, `OnDamaged`, `OnHealthThreshold`, `OnDeath`).
    pub behavior_hooks: EnemyBehaviorHooks,
    /// Ordered history of fired behavior hook keys (`sequence:event`, bounded for diagnostics/tests).
    pub fired_behavior_events: Vec<String>,
    /// Optional story/Kismet encounter tag (e.g. `"knuckle_dragger_wave"`, `"liars_berg_wave"`).
    pub encounter_tag: Option<String>,
    /// Optional canonical story boss identifier (e.g. `"knuckle_dragger"`, `"boom_bewm"`, `"captain_flynt"`).
    pub boss_id: Option<String>,
    /// Optional deterministic scripted actor identifier (e.g. `"knuckle_dragger"`, `"boom"`, `"bewm"`).
    pub scripted_id: Option<String>,
    /// First-hour combat specialization (Psycho, Marauder, Bruiser, Midget, Boom turret/foot, Bewm, Flynt, Bullymong; `UNVERIFIED`).
    pub subtype: FirstHourEnemySubtype,
    /// True while Boom is mounted inside Big Bertha firing explosive shells (`UNVERIFIED`).
    pub boom_turret_mounted: bool,
    /// Cooldown between Boom's Big Bertha cannon volleys, seconds (`UNVERIFIED`).
    pub boom_cannon_cooldown_sec: f32,
    /// Trigger reason recorded once Boom dismounts Big Bertha to fight on foot (`UNVERIFIED`).
    pub boom_dismount_reason: Option<BoomDismountReason>,
    /// Cooldown between Bewm's Bonus Package MIRV grenade throws, seconds (`UNVERIFIED`).
    pub grenade_cooldown_sec: f32,
    /// Multi-phase boss state for Captain Flynt (`Some` only for `BossCaptainFlynt`; `UNVERIFIED`).
    pub flynt_state: Option<FlyntBossState>,
    /// Vehicle-raider combat state for Three Horns Divide (`Ice_P`) Bandit Technical (`UNVERIFIED`).
    pub technical_state: Option<BanditTechnicalState>,
    /// Optional per-enemy aggro leash distance override, uu (`UNVERIFIED`).
    pub leash_range_override_uu: Option<f64>,
    /// Optional idle/return patrol waypoints walked smoothly when in `Idle` state (`UNVERIFIED`).
    pub patrol_waypoints: Vec<[f64; 3]>,
    /// Active patrol waypoint index into [`Self::patrol_waypoints`] (`UNVERIFIED`).
    pub patrol_waypoint_index: usize,
    /// Brief pause timer (seconds) at each patrol waypoint before advancing (`UNVERIFIED`).
    pub patrol_wait_sec: f32,
    /// Post-leash re-aggro grace timer (seconds) preventing immediate thrashing after returning home (`UNVERIFIED`).
    pub leash_reaggro_grace_sec: f32,
}

/// Specification for spawning a scripted story enemy or boss directly into [`WorldEncounterDirector`]
/// (e.g. from `EarlyCampaignController` or Kismet `WillowSeqAct_Population*`) so ALL combat runs in ONE
/// grounded collision-swept engine with cooked [`EnemyBlueprint`] overrides when available.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptedEnemySpawn {
    pub scripted_id: String,
    pub level_name: String,
    pub location: [f64; 3],
    pub yaw_deg: f32,
    pub archetype: WorldEnemyKind,
    pub level: u32,
    pub max_hp_override: Option<f32>,
    pub max_shield_override: Option<f32>,
    pub display_name_override: Option<String>,
    pub boss_id: Option<String>,
    pub encounter_tag: Option<String>,
    pub blueprint: Option<Arc<EnemyBlueprint>>,
}

impl WorldEnemyInstance {
    pub fn is_alive(&self) -> bool {
        self.state != WorldEnemyAiState::Dead && self.hp > 0.0
    }

    /// True while this enemy is alive and held frozen/lifted by Phaselock (UNVERIFIED in game).
    pub fn is_phaselocked(&self) -> bool {
        self.is_alive() && self.phaselock_remaining_sec > 0.0
    }

    /// True while this enemy is alive and interrupted by stagger / flinch.
    pub fn is_staggered(&self) -> bool {
        self.is_alive() && self.stagger_remaining_sec > 0.0
    }

    /// True while this enemy is alive and winding up or mid-flight in a ballistic leap.
    pub fn is_leaping(&self) -> bool {
        self.is_alive()
            && matches!(
                self.combat_action,
                EnemyCombatAction::LeapWindup { .. } | EnemyCombatAction::Leaping { .. }
            )
    }

    /// True while this enemy is alive and executing a telegraphed melee windup.
    pub fn is_winding_up_melee(&self) -> bool {
        self.is_alive() && matches!(self.combat_action, EnemyCombatAction::MeleeWindup { .. })
    }

    /// True while this enemy is alive and executing an animation-driven rock throw (wind-up or follow-through).
    pub fn is_throwing_rock(&self) -> bool {
        self.is_alive() && matches!(self.combat_action, EnemyCombatAction::ThrowRock { .. })
    }

    /// True while a ranged bandit (e.g. Marauder) is actively crouched / taking cover between peek bursts (`UNVERIFIED`).
    pub fn is_crouched_in_cover(&self) -> bool {
        self.is_alive()
            && self.state == WorldEnemyAiState::StrafeCover
            && !self.cover_peeking
            && matches!(self.subtype, FirstHourEnemySubtype::BanditMarauder | FirstHourEnemySubtype::Standard)
    }

    /// True while Captain Flynt's Incendiary Flame Cloak is active (temporary 100% fire damage immunity; `UNVERIFIED`).
    pub fn is_flynt_flame_cloak_active(&self) -> bool {
        self.is_alive()
            && self
                .flynt_state
                .is_some_and(|fs| fs.phase == FlyntPhase::FlameCloakActive && fs.cloak_remaining_sec > 0.0)
    }

    /// True while Captain Flynt is in his clear post-cloak cooldown vulnerability window (`UNVERIFIED`).
    pub fn is_flynt_vulnerable_window(&self) -> bool {
        self.is_alive()
            && self
                .flynt_state
                .is_some_and(|fs| fs.phase == FlyntPhase::FlameCloakCooldownVulnerable && fs.cloak_cooldown_sec > 0.0)
    }

    /// True while Boom is mounted inside Big Bertha (`UNVERIFIED`).
    pub fn is_boom_mounted(&self) -> bool {
        self.is_alive() && self.boom_turret_mounted && self.subtype == FirstHourEnemySubtype::BoomTurret
    }

    /// True if this enemy is a Three Horns Divide (`Ice_P`) Bandit Technical vehicle-raider (`UNVERIFIED`).
    pub fn is_bandit_technical(&self) -> bool {
        self.subtype == FirstHourEnemySubtype::BanditTechnical
    }

    /// True while a Bandit Technical is in its post-volley vulnerable overheat/reload window (`UNVERIFIED`).
    pub fn is_technical_vulnerable_window(&self) -> bool {
        self.is_alive()
            && self.is_bandit_technical()
            && self
                .technical_state
                .is_some_and(|ts| ts.phase == TechnicalRaiderPhase::VulnerableCooldown)
    }

    /// Subtype-aware `(stagger_damage_threshold_frac, stagger_duration_sec, stagger_immunity_sec)` (`UNVERIFIED`).
    pub fn effective_stagger_params(&self) -> (f32, f32, f32) {
        let profile = self.archetype.combat_profile();
        match self.subtype {
            FirstHourEnemySubtype::BanditBruiser => (0.45, 0.45, 5.0),
            FirstHourEnemySubtype::BanditMidget => (0.14, 0.50, 1.8),
            FirstHourEnemySubtype::BoomTurret => (0.40, 0.50, 5.0),
            FirstHourEnemySubtype::BanditTechnical => (0.65, 0.40, 6.0),
            _ => (
                profile.stagger_damage_threshold_frac,
                profile.stagger_duration_sec,
                profile.stagger_immunity_sec,
            ),
        }
    }

    /// True for non-flying ground enemy classes that must remain collision-swept onto walkable floors every tick.
    pub const fn is_ground_enemy(&self) -> bool {
        true
    }

    /// Effective collision cylinder `(radius_uu, half_height_uu)`, preferring cooked [`EnemyBlueprint`]
    /// `CylinderComponent` dimensions when decoded from `.upk` data, or subtype overrides for Midget/Bruiser/Technical (`UNVERIFIED`).
    pub fn collision_cylinder_uu(&self) -> (f64, f64) {
        if let Some(cyl) = self.blueprint.as_ref().and_then(|bp| bp.collision_cylinder_uu) {
            return cyl;
        }
        match self.subtype {
            FirstHourEnemySubtype::BanditMidget => (22.0, 44.0),
            FirstHourEnemySubtype::BanditBruiser => (44.0, 92.0),
            FirstHourEnemySubtype::BanditTechnical => (110.0, 72.0),
            _ => self.archetype.collision_cylinder_uu(),
        }
    }

    /// Collision cylinder [`Shape`] used when sweeping this instance against [`CollisionWorld`].
    pub fn collision_shape(&self) -> Shape {
        let (radius, half_height) = self.collision_cylinder_uu();
        Shape::Cylinder { radius, half_height }
    }

    /// Effective aggro radius (uu), preferring cooked `AIDefinition.TargetSearchRadius` when present,
    /// clamped to `64.0..=MAX_BLUEPRINT_AGGRO_RADIUS_UU`.
    pub fn aggro_radius_uu(&self, director_default: f64) -> f64 {
        self.blueprint
            .as_ref()
            .and_then(|bp| bp.aggro_radius_uu)
            .filter(|r| r.is_finite() && *r > 0.0)
            .map(|r| r.clamp(64.0, MAX_BLUEPRINT_AGGRO_RADIUS_UU))
            .unwrap_or(director_default)
    }

    /// Infers the individual dual-boss member key (`"boom"` vs `"bewm"`) when this enemy belongs to
    /// a multi-actor boss encounter such as Boom & Bewm (checking `scripted_id`, `spawn_id`, and
    /// `display_name()` so cooked dens with `scripted_id: None` never duplicate or double-kill members).
    pub fn inferred_boss_member_id(&self) -> Option<&'static str> {
        let boss_key = self
            .boss_id
            .as_deref()
            .or_else(|| canonical_boss_id_for_archetype(self.archetype))?;
        infer_dual_boss_member_id(
            boss_key,
            self.scripted_id.as_deref(),
            &self.spawn_id,
            self.display_name(),
        )
    }

    /// Effective base XP reward, preferring cooked `EnemyBlueprint::xp_reward` when present.
    pub fn xp_reward(&self) -> u32 {
        self.blueprint
            .as_ref()
            .and_then(|bp| bp.xp_reward)
            .unwrap_or_else(|| self.archetype.xp_reward())
    }

    /// Effective per-attack damage, preferring cooked `Attribute_EnemyNonWeaponDamageMultiplier` when present.
    pub fn attack_damage(&self) -> f32 {
        self.blueprint
            .as_ref()
            .and_then(|bp| bp.compute_applied_melee_damage(self.enemy_level))
            .unwrap_or_else(|| self.archetype.damage())
    }

    /// Effective `(engagement_forget_sec, provoked_forget_sec)`, preferring cooked den definition timers.
    pub fn den_forget_times_sec(&self) -> (f32, f32) {
        let profile = self.archetype.combat_profile();
        let eng = self
            .blueprint
            .as_ref()
            .and_then(|bp| bp.min_engagement_time_sec)
            .unwrap_or(profile.den_engagement_forget_sec);
        let prov = self
            .blueprint
            .as_ref()
            .and_then(|bp| bp.min_provoked_time_sec)
            .unwrap_or(profile.den_provoked_forget_sec);
        (eng, prov)
    }

    /// World-space raised hand/forearm rock release origin computed from `location`, `yaw_deg`, and the
    /// instance's collision cylinder (raised above shoulder height, never out of the feet; HOST STAND-IN, UNVERIFIED).
    pub fn hand_throw_origin(&self) -> [f64; 3] {
        let (radius, half_h) = self.collision_cylinder_uu();
        let yaw_rad = f64::from(self.yaw_deg) * (std::f64::consts::PI / 180.0);
        let fwd_x = cos_f64(yaw_rad);
        let fwd_y = sin_f64(yaw_rad);
        // Right-hand lateral offset perpendicular to forward yaw direction.
        let right_x = -fwd_y;
        let right_y = fwd_x;
        let fwd_off = radius * 0.65;
        let side_off = radius * 0.55;
        let up_off = (half_h * 0.90).max(40.0);
        [
            self.location[0] + fwd_x * fwd_off + right_x * side_off,
            self.location[1] + fwd_y * fwd_off + right_y * side_off,
            self.location[2] + up_off,
        ]
    }

    /// Maps this enemy's live AI & combat action state onto the canonical cooked [`crate::anim::pawns::EnemyAnimClipKind`]
    /// and playback time in seconds so skeletal pawns never freeze in Idle during attacks, leaps, or throws
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn recommended_anim_clip(&self) -> (crate::anim::pawns::EnemyAnimClipKind, f32) {
        use crate::anim::pawns::EnemyAnimClipKind;
        if !self.is_alive() {
            return (EnemyAnimClipKind::Death, self.death_elapsed_sec.max(0.0));
        }
        let alive_t = self.anim_elapsed_sec.max(0.0);
        match self.combat_action {
            EnemyCombatAction::Idle => (EnemyAnimClipKind::Idle, alive_t),
            EnemyCombatAction::Approaching | EnemyCombatAction::Leashing => (EnemyAnimClipKind::Run, alive_t),
            EnemyCombatAction::MeleeWindup { remaining_sec, total_sec } => {
                (EnemyAnimClipKind::MeleeWindup, (total_sec - remaining_sec).max(0.0))
            }
            EnemyCombatAction::MeleeRecovery { remaining_sec } => {
                let profile = self.archetype.combat_profile();
                let elapsed = (profile.melee_recovery_sec - remaining_sec).max(0.0);
                (EnemyAnimClipKind::MeleeStrike, elapsed)
            }
            EnemyCombatAction::LeapWindup { remaining_sec, .. } => {
                let profile = self.archetype.combat_profile();
                let elapsed = (profile.leap_launch_windup_sec - remaining_sec).max(0.0);
                (EnemyAnimClipKind::Leap, elapsed)
            }
            EnemyCombatAction::Leaping { elapsed_flight_sec, .. } => {
                (EnemyAnimClipKind::Leap, elapsed_flight_sec.max(0.0))
            }
            EnemyCombatAction::ThrowRock { elapsed_sec, .. } => {
                (EnemyAnimClipKind::ThrowRock, elapsed_sec.max(0.0))
            }
            EnemyCombatAction::RangedBurst { .. } => (EnemyAnimClipKind::MeleeStrike, alive_t),
            EnemyCombatAction::CoverPeek { peeking, .. } => {
                if peeking {
                    (EnemyAnimClipKind::Run, alive_t)
                } else {
                    (EnemyAnimClipKind::Idle, alive_t)
                }
            }
            EnemyCombatAction::CannonTelegraph { remaining_sec, total_sec, .. } => {
                (EnemyAnimClipKind::MeleeWindup, (total_sec - remaining_sec).max(0.0))
            }
            EnemyCombatAction::GrenadeWindup { remaining_sec, total_sec, .. } => {
                (EnemyAnimClipKind::ThrowRock, (total_sec - remaining_sec).max(0.0))
            }
            EnemyCombatAction::FlameCloakCharge { .. } => (EnemyAnimClipKind::Run, alive_t),
            EnemyCombatAction::TechnicalVolleyTelegraph { remaining_sec, total_sec, .. } => {
                (EnemyAnimClipKind::MeleeWindup, (total_sec - remaining_sec).max(0.0))
            }
            EnemyCombatAction::TechnicalVulnerable { .. } => (EnemyAnimClipKind::Idle, alive_t),
            EnemyCombatAction::Staggered { .. } => (EnemyAnimClipKind::HitStagger, alive_t),
            EnemyCombatAction::Phaselocked => (EnemyAnimClipKind::PhaselockLifted, self.phaselock_elapsed_sec.max(0.0)),
            EnemyCombatAction::CorpseSettling { .. } | EnemyCombatAction::CorpseSettled => {
                (EnemyAnimClipKind::Death, self.death_elapsed_sec.max(0.0))
            }
        }
    }

    /// Maps this world enemy instance onto the corresponding cooked 3D [`ow_assets::story_cast::StoryActorArchetype`]
    /// for unified `StoryActorLayer` rendering (Wave G2-1; **UNVERIFIED**).
    pub fn story_actor_archetype(&self) -> ow_assets::story_cast::StoryActorArchetype {
        use ow_assets::story_cast::StoryActorArchetype;
        match self.archetype {
            WorldEnemyKind::BullymongMonglet => StoryActorArchetype::BullymongMonglet,
            WorldEnemyKind::BullymongAdult => StoryActorArchetype::BullymongAdult,
            WorldEnemyKind::BossKnuckleDragger => StoryActorArchetype::BossKnuckleDragger,
            WorldEnemyKind::PsychoMelee => StoryActorArchetype::BanditPsycho,
            WorldEnemyKind::MarauderRanged | WorldEnemyKind::LoaderBot => {
                StoryActorArchetype::BanditMarauder
            }
            WorldEnemyKind::BossBoomBewm => {
                if self.inferred_boss_member_id() == Some("bewm") {
                    StoryActorArchetype::BossBewm
                } else {
                    StoryActorArchetype::BossBoom
                }
            }
            WorldEnemyKind::BossCaptainFlynt => StoryActorArchetype::BossCaptainFlynt,
            WorldEnemyKind::SkagPup => StoryActorArchetype::SkagPup,
        }
    }

    /// Computes world-space anatomical critical-hit weakpoint spheres `(center_uu, radius_uu)` from
    /// this enemy's archetype proportions, live center location, collision cylinder, and facing yaw
    /// (Bullymong / Knuckle Dragger forward face/head, Skag snout, Bandit head; Wave G2-1; **UNVERIFIED**).
    pub fn anatomical_crit_spheres(&self) -> Vec<([f32; 3], f32)> {
        if !self.location.iter().all(|c| c.is_finite()) {
            return Vec::new();
        }
        let (radius, half_h) = self.collision_cylinder_uu();
        let height = (half_h * 2.0).max(40.0);
        let feet_z = self.location[2] - half_h;
        let yaw_rad = f64::from(if self.yaw_deg.is_finite() { self.yaw_deg } else { 0.0 })
            * (std::f64::consts::PI / 180.0);
        let fwd_x = cos_f64(yaw_rad);
        let fwd_y = sin_f64(yaw_rad);

        if self.archetype == WorldEnemyKind::LoaderBot {
            // LoaderBot anatomical crit spots: central red eye + left/right shoulder joints.
            let right_x = -fwd_y;
            let right_y = fwd_x;
            let eye_r = (radius * 0.34).clamp(12.0, 22.0) as f32;
            let sh_r = (radius * 0.30).clamp(11.0, 20.0) as f32;
            let eye_z = (feet_z + height * 0.72) as f32;
            let sh_z = (feet_z + height * 0.78) as f32;
            let sh_off = radius * 0.65;
            return vec![
                (
                    [
                        (self.location[0] + fwd_x * (radius * 0.45)) as f32,
                        (self.location[1] + fwd_y * (radius * 0.45)) as f32,
                        eye_z,
                    ],
                    eye_r,
                ),
                (
                    [
                        (self.location[0] + right_x * sh_off) as f32,
                        (self.location[1] + right_y * sh_off) as f32,
                        sh_z,
                    ],
                    sh_r,
                ),
                (
                    [
                        (self.location[0] - right_x * sh_off) as f32,
                        (self.location[1] - right_y * sh_off) as f32,
                        sh_z,
                    ],
                    sh_r,
                ),
            ];
        }

        let (z_frac, fwd_mul, sphere_r) = match self.archetype {
            WorldEnemyKind::BossKnuckleDragger => (0.76, 0.48, (radius * 0.44).clamp(18.0, 32.0)),
            WorldEnemyKind::BullymongAdult => (0.74, 0.46, (radius * 0.42).clamp(15.0, 26.0)),
            WorldEnemyKind::BullymongMonglet => (0.70, 0.44, (radius * 0.42).clamp(12.0, 22.0)),
            WorldEnemyKind::SkagPup => (0.60, 0.52, (radius * 0.38).clamp(11.0, 18.0)),
            WorldEnemyKind::PsychoMelee
            | WorldEnemyKind::MarauderRanged
            | WorldEnemyKind::BossBoomBewm
            | WorldEnemyKind::BossCaptainFlynt
            | WorldEnemyKind::LoaderBot => (0.88, 0.14, (radius * 0.36).clamp(13.0, 22.0)),
        };
        let cx = self.location[0] + fwd_x * (radius * fwd_mul);
        let cy = self.location[1] + fwd_y * (radius * fwd_mul);
        let cz = feet_z + height * z_frac;
        if !(cx.is_finite() && cy.is_finite() && cz.is_finite() && sphere_r.is_finite() && sphere_r > 0.0) {
            return Vec::new();
        }
        vec![([cx as f32, cy as f32, cz as f32], sphere_r as f32)]
    }

    /// True if this enemy is a Bullymong-family creature (Monglet, Adult, or Knuckle Dragger).
    pub const fn is_bullymong_family(&self) -> bool {
        matches!(
            self.archetype,
            WorldEnemyKind::BullymongMonglet
                | WorldEnemyKind::BullymongAdult
                | WorldEnemyKind::BossKnuckleDragger
        )
    }

    /// True once a dead enemy has finished settling onto the floor and is permanently locked.
    pub fn is_corpse_settled(&self) -> bool {
        !self.is_alive() && matches!(self.combat_action, EnemyCombatAction::CorpseSettled)
    }

    /// True while a cryo / chill movement-slow debuff is active on this alive enemy (UNVERIFIED).
    pub fn is_cryo_slowed(&self) -> bool {
        self.is_alive() && self.cryo_slow_remaining_sec > 0.0 && self.cryo_slow_factor > 0.0
    }

    /// Effective locomotion speed (uu/s) after cooked `GroundSpeed`, first-hour subtype tuning,
    /// Bullymong injured-crawl (`0.5x` cooked), Captain Flynt Flame Cloak surge, and cryo slow (`UNVERIFIED`).
    pub fn effective_move_speed_uu(&self) -> f64 {
        let profile = self.archetype.combat_profile();
        let base_speed = self
            .blueprint
            .as_ref()
            .and_then(|bp| bp.move_speed_uu)
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| s.clamp(10.0, MAX_BLUEPRINT_MOVE_SPEED_UU))
            .unwrap_or_else(|| match self.subtype {
                FirstHourEnemySubtype::BanditBruiser => 260.0,
                FirstHourEnemySubtype::BanditMidget => 540.0,
                FirstHourEnemySubtype::BewmGrenadier => 420.0,
                FirstHourEnemySubtype::BoomOnFoot => 360.0,
                FirstHourEnemySubtype::BanditTechnical => 620.0,
                _ => self.archetype.move_speed_uu(),
            });
        let mut speed = f64::from(base_speed);
        if self.enraged {
            speed *= 1.30;
        }
        if self.is_flynt_flame_cloak_active() {
            speed *= 1.45;
        }
        if self.is_technical_vulnerable_window() {
            // Post-volley overheat / reload slowdown for Bandit Technical (`UNVERIFIED`).
            speed *= 0.45;
        }
        if !self.is_boss && self.injured_crawl && profile.injured_speed_scale.is_finite() && profile.injured_speed_scale > 0.0 {
            speed *= f64::from(profile.injured_speed_scale);
        }
        if self.is_cryo_slowed() {
            let slow = f64::from(self.cryo_slow_factor).clamp(0.0, 0.75);
            speed *= 1.0 - slow;
        }
        speed.max(1.0)
    }

    /// World-space eye position used for LOS traces and projectile launch origins (HOST STAND-IN, UNVERIFIED).
    pub fn eye_location(&self) -> [f64; 3] {
        let (_, half_h) = self.collision_cylinder_uu();
        [
            self.location[0],
            self.location[1],
            self.location[2] + (half_h * 0.80).max(32.0),
        ]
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

    pub fn display_name(&self) -> &str {
        self.blueprint
            .as_ref()
            .and_then(|bp| bp.display_name.as_deref())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| self.archetype.display_name())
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
    /// Enemies killed by elemental DoTs during this step: `(entity_id, archetype, location, loot)`.
    pub dot_killed: Vec<(u64, WorldEnemyKind, [f64; 3], Option<EnemyLootExplosion>)>,
    /// Per-enemy elemental DoT tick events emitted during this step: `(entity_id, world_pos_uu, kind, applied_damage)`.
    pub dot_ticks: Vec<(u64, [f32; 3], ElementalDotKind, f32)>,
    /// 3D-spatialized combat SFX events emitted on live AI transitions (roar, pound, rock grab, death).
    pub world_sfx_events: Vec<crate::early_campaign::StoryWorldSfxEvent>,
    /// Boss & elite windup telegraphs (Big Bertha cannon, Bewm MIRV grenade, Flynt flame cloak, Bullymong leap/rock, Technical rocket volley; `UNVERIFIED`).
    pub boss_telegraphs: Vec<BossTelegraphEvent>,
    /// Multi-wave reinforcement events triggered during this step (Liar's Berg, Flynt's Ship, etc.; `UNVERIFIED`).
    pub wave_pacing_events: Vec<WavePacingEvent>,
    pub xp_awarded: u32,
}

#[derive(Debug, Clone)]
struct DenRuntimeState {
    active_entity_ids: Vec<u64>,
    respawn_timer_sec: f32,
    activated_once: bool,
    enabled: bool,
    encounter_tag: Option<String>,
    boss_id: Option<String>,
}

impl Default for DenRuntimeState {
    fn default() -> Self {
        Self {
            active_entity_ids: Vec::new(),
            respawn_timer_sec: 0.0,
            activated_once: false,
            enabled: true,
            encounter_tag: None,
            boss_id: None,
        }
    }
}

fn canonical_boss_id_for_archetype(archetype: WorldEnemyKind) -> Option<&'static str> {
    match archetype {
        WorldEnemyKind::BossKnuckleDragger => Some("knuckle_dragger"),
        WorldEnemyKind::BossBoomBewm => Some("boom_bewm"),
        WorldEnemyKind::BossCaptainFlynt => Some("captain_flynt"),
        _ => None,
    }
}

/// Infers the individual dual-boss member key (`"boom"` vs `"bewm"`) from `scripted_id`,
/// `spawn_id`, or `display_name` when `boss_id == "boom_bewm"` so cooked single-member dens
/// (`PopDef_Boom`, `PopDef_Bewm`) match their own member cleanly instead of duplicating or
/// simultaneously defeating both brothers.
pub fn infer_dual_boss_member_id(
    boss_id: &str,
    scripted_id: Option<&str>,
    spawn_id: &str,
    display_name: &str,
) -> Option<&'static str> {
    if !boss_id.eq_ignore_ascii_case("boom_bewm") {
        return None;
    }
    if let Some(sid) = scripted_id {
        if sid.eq_ignore_ascii_case("boom") {
            return Some("boom");
        }
        if sid.eq_ignore_ascii_case("bewm") {
            return Some("bewm");
        }
    }
    for candidate in [display_name, spawn_id] {
        let lower = candidate.to_ascii_lowercase();
        let has_boom = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == "boom");
        let has_bewm = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == "bewm");
        match (has_boom, has_bewm) {
            (true, false) => return Some("boom"),
            (false, true) => return Some("bewm"),
            _ => {}
        }
    }
    None
}

fn spawn_id_matches_token_boundary(spawn_id: &str, needle: &str) -> bool {
    if spawn_id.eq_ignore_ascii_case(needle) {
        return true;
    }
    let lower_spawn = spawn_id.to_ascii_lowercase();
    if lower_spawn
        .split(['.', '_', '-', '/'])
        .any(|tok| !tok.is_empty() && tok == needle)
    {
        return true;
    }
    // Also allow exact dot-segment match (e.g. `PopDef_KnuckleDragger` or `knuckle_dragger` in
    // `Glacial_Dynamic.PopDef_KnuckleDragger`), but never arbitrary short substrings.
    if needle.len() >= 6
        && lower_spawn
            .split(['.', '/'])
            .any(|seg| seg == needle || seg.ends_with(&format!("_{needle}")))
    {
        return true;
    }
    false
}

fn encounter_matches_tag_or_id(
    tag_or_id: &str,
    spawn_id: &str,
    archetype: WorldEnemyKind,
    encounter_tag: Option<&str>,
    boss_id: Option<&str>,
    scripted_id: Option<&str>,
) -> bool {
    let needle = tag_or_id.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return false;
    }
    if spawn_id_matches_token_boundary(spawn_id, &needle) {
        return true;
    }
    if encounter_tag.is_some_and(|t| t.eq_ignore_ascii_case(&needle)) {
        return true;
    }
    if boss_id.is_some_and(|b| b.eq_ignore_ascii_case(&needle)) {
        return true;
    }
    if scripted_id.is_some_and(|s| s.eq_ignore_ascii_case(&needle)) {
        return true;
    }
    if let Some(canon_boss) = canonical_boss_id_for_archetype(archetype)
        && (needle == canon_boss
            || needle == format!("{canon_boss}_wave")
            || (canon_boss == "knuckle_dragger" && needle == "knuckledragger")
            || (canon_boss == "boom_bewm"
                && matches!(needle.as_str(), "boom" | "bewm" | "boombewm" | "boom_and_bewm"))
            || (canon_boss == "captain_flynt"
                && matches!(needle.as_str(), "flynt" | "captainflynt")))
    {
        return true;
    }
    false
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
    close_threat_radius_uu: f64,
    total_kills: u64,
    total_xp_awarded: u64,
    pending_sfx_events: Vec<crate::early_campaign::StoryWorldSfxEvent>,
    multi_wave_encounters: Vec<MultiWaveRuntimeState>,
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
            let inferred_boss = canonical_boss_id_for_archetype(sp.archetype).map(str::to_string);
            den_states.insert(
                sp.id.clone(),
                DenRuntimeState {
                    boss_id: inferred_boss,
                    ..DenRuntimeState::default()
                },
            );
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
            close_threat_radius_uu: AI_CLOSE_HEAR_RANGE_UU,
            total_kills: 0,
            total_xp_awarded: 0,
            pending_sfx_events: Vec::new(),
            multi_wave_encounters: Vec::new(),
        }
    }

    /// Drains any pending 3D spatial combat SFX events emitted outside `step_with_collision`
    /// (e.g. Knuckle Dragger `< 50%` enrage roar or creature death vocal during `apply_damage`).
    pub fn drain_pending_sfx_events(&mut self) -> Vec<crate::early_campaign::StoryWorldSfxEvent> {
        std::mem::take(&mut self.pending_sfx_events)
    }

    /// Sets the encounter enemy level (clamped to `>= 1`; HOST STAND-IN scaling, UNVERIFIED in game).
    pub fn with_enemy_level(mut self, level: u32) -> Self {
        self.enemy_level = level.max(1);
        self
    }

    /// Enables or disables every den matching `tag_or_id` (spawn ID, encounter tag, boss ID, or boss alias)
    /// inside this unified director so story controllers or Kismet `WillowSeqAct_Population*` gate encounters
    /// in place instead of spawning duplicate copies.
    ///
    /// When `enabled == false`, prevents matching dens from spawning and despawns any active enemies from
    /// matching dens/tags so gated encounters stay completely inactive until unlocked.
    pub fn set_encounter_enabled(&mut self, tag_or_id: &str, enabled: bool) -> usize {
        let mut matched = 0usize;
        let mut disabled_spawn_ids: DetSet<String> = DetSet::new();
        for sp in &self.spawns {
            let ds = self.den_states.get(&sp.id);
            let etag = ds.and_then(|d| d.encounter_tag.as_deref());
            let bid = ds.and_then(|d| d.boss_id.as_deref());
            if encounter_matches_tag_or_id(tag_or_id, &sp.id, sp.archetype, etag, bid, None) {
                matched += 1;
                if let Some(ds_mut) = self.den_states.get_mut(&sp.id) {
                    ds_mut.enabled = enabled;
                    if !enabled {
                        ds_mut.active_entity_ids.clear();
                        ds_mut.activated_once = false;
                        ds_mut.respawn_timer_sec = 0.0;
                    }
                }
                if !enabled {
                    disabled_spawn_ids.insert(sp.id.clone());
                }
            }
        }
        if !enabled {
            self.enemies.retain(|_, enemy| {
                let hit = disabled_spawn_ids.contains(&enemy.spawn_id)
                    || encounter_matches_tag_or_id(
                        tag_or_id,
                        &enemy.spawn_id,
                        enemy.archetype,
                        enemy.encounter_tag.as_deref(),
                        enemy.boss_id.as_deref(),
                        enemy.scripted_id.as_deref(),
                    );
                if hit {
                    matched += 1;
                    // Preserve freshly killed bosses/enemies during their death-collapse animation
                    // instead of vanishing them on the kill frame when their encounter disables.
                    !enemy.is_alive() && enemy.death_elapsed_sec <= 6.0
                } else {
                    true
                }
            });
        }
        matched
    }

    /// Spawns (or returns the existing ID of) a scripted story enemy or boss directly inside this unified
    /// [`WorldEncounterDirector`], grounded onto `collision` when supplied so scripted encounters share the
    /// exact same floor sweeping, animation clips, and 3D ballistic rock simulation as open-world dens.
    ///
    /// Bounded by [`MAX_LIVE_WORLD_ENEMIES`]: returns `None` when the director is already at capacity
    /// and no existing enemy matches `spec.scripted_id`.
    pub fn spawn_scripted_enemy(
        &mut self,
        spec: ScriptedEnemySpawn,
        collision: Option<&CollisionWorld>,
    ) -> Option<u64> {
        if let Some((&existing_id, _)) = self.enemies.iter().find(|(_, e)| {
            e.scripted_id
                .as_deref()
                .is_some_and(|sid| sid.eq_ignore_ascii_case(&spec.scripted_id))
        }) {
            return Some(existing_id);
        }
        if self.enemies.len() >= MAX_LIVE_WORLD_ENEMIES {
            return None;
        }
        let level = spec.level.max(1);
        let level_scale = 1.0 + 0.12 * ((level - 1) as f32);
        let mut blueprint = spec.blueprint;
        if let Some(dn_override) = spec.display_name_override.filter(|s| !s.trim().is_empty()) {
            let mut bp = blueprint
                .as_deref()
                .cloned()
                .unwrap_or_else(|| EnemyBlueprint {
                    balance_path: format!("scripted.{}", spec.scripted_id),
                    ai_class_path: None,
                    ai_def_path: None,
                    den_def_path: None,
                    display_name: None,
                    health_multiplier: None,
                    base_health: None,
                    shield_capacity: None,
                    non_weapon_damage_multiplier: None,
                    move_speed_uu: None,
                    collision_cylinder_uu: None,
                    aggro_radius_uu: None,
                    min_engagement_time_sec: None,
                    min_provoked_time_sec: None,
                    xp_reward: None,
                    is_champion: spec.boss_id.is_some() || spec.archetype.is_boss(),
                    behavior_hooks: EnemyBehaviorHooks::default(),
                });
            bp.display_name = Some(dn_override);
            blueprint = Some(Arc::new(bp));
        }

        let max_hp = spec
            .max_hp_override
            .filter(|v| v.is_finite() && *v > 0.0)
            .or_else(|| blueprint.as_ref().and_then(|bp| bp.compute_max_hp(level)))
            .unwrap_or_else(|| spec.archetype.base_hp() * level_scale);
        let max_shield = spec
            .max_shield_override
            .filter(|v| v.is_finite() && *v >= 0.0)
            .or_else(|| {
                blueprint
                    .as_ref()
                    .and_then(|bp| bp.shield_capacity)
                    .map(|s| s * level_scale)
                    .filter(|v| v.is_finite() && *v >= 0.0)
            })
            .unwrap_or_else(|| spec.archetype.shield_hp() * level_scale);
        let (cyl_r, cyl_hh) = blueprint
            .as_ref()
            .and_then(|bp| bp.collision_cylinder_uu)
            .unwrap_or_else(|| spec.archetype.collision_cylinder_uu());
        let shape = Shape::Cylinder {
            radius: cyl_r,
            half_height: cyl_hh,
        };
        let safe_loc = if spec.location.iter().all(|c| c.is_finite()) {
            spec.location
        } else {
            [0.0, 0.0, 0.0]
        };
        let loc = if let Some(world) = collision {
            ground_spawn_point(world, &shape, safe_loc)
        } else {
            safe_loc
        };

        let entity_id = self.next_entity_id;
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        let strafe_dir = if (self.next_u64() & 1) == 0 { 1.0 } else { -1.0 };
        let strafe_timer = 1.4 + self.next_unit_f32() * 1.1;
        let spawn_id = format!("scripted.{}", spec.scripted_id);
        let boss_id = spec
            .boss_id
            .or_else(|| canonical_boss_id_for_archetype(spec.archetype).map(str::to_string));
        let is_boss = boss_id.is_some() || spec.archetype.is_boss();

        let mut behavior_hooks = blueprint
            .as_ref()
            .map(|bp| bp.behavior_hooks.clone())
            .unwrap_or_default();
        let fired_behavior_events = behavior_hooks.fire_on_spawn();
        let dn_hint = blueprint
            .as_ref()
            .and_then(|bp| bp.display_name.as_deref())
            .unwrap_or_else(|| spec.archetype.display_name());
        let subtype = infer_first_hour_subtype(
            spec.archetype,
            Some(&spec.scripted_id),
            &spawn_id,
            dn_hint,
        );
        let boom_turret_mounted = subtype == FirstHourEnemySubtype::BoomTurret;
        let flynt_state = (subtype == FirstHourEnemySubtype::CaptainFlynt).then(FlyntBossState::default);
        let technical_state = (subtype == FirstHourEnemySubtype::BanditTechnical).then(|| BanditTechnicalState {
            orbit_dir: strafe_dir,
            ..BanditTechnicalState::default()
        });
        let eff_max_hp = if subtype == FirstHourEnemySubtype::BanditBruiser && spec.max_hp_override.is_none() {
            max_hp * 1.85
        } else if subtype == FirstHourEnemySubtype::BanditMidget && spec.max_hp_override.is_none() {
            max_hp * 0.75
        } else if subtype == FirstHourEnemySubtype::BanditTechnical && spec.max_hp_override.is_none() {
            max_hp * 3.0
        } else {
            max_hp
        };

        let inst = WorldEnemyInstance {
            entity_id,
            spawn_id,
            level_name: spec.level_name,
            archetype: spec.archetype,
            is_boss,
            enemy_level: level,
            home_location: loc,
            location: loc,
            yaw_deg: if spec.yaw_deg.is_finite() { spec.yaw_deg } else { 0.0 },
            hp: eff_max_hp,
            max_hp: eff_max_hp,
            shield: max_shield,
            max_shield,
            shield_recharge_delay_sec: 0.0,
            state: WorldEnemyAiState::Idle,
            attack_cooldown_sec: 0.85,
            boulder_cooldown_sec: 0.0,
            strafe_dir,
            strafe_timer_sec: strafe_timer,
            active_dots: Vec::new(),
            loot_emitted: false,
            phaselock_remaining_sec: 0.0,
            phaselock_elapsed_sec: 0.0,
            phaselock_hover_lift_uu: 0.0,
            phaselock_base_z: loc[2],
            knockback_velocity_uu_s: [0.0; 3],
            vertical_velocity_uu_s: 0.0,
            grounded_z: loc[2],
            airborne: false,
            last_known_player_pos: None,
            has_los_to_player: collision.is_none(),
            provoked: false,
            combat_action: EnemyCombatAction::Idle,
            leap_cooldown_sec: 0.0,
            stagger_remaining_sec: 0.0,
            stagger_immunity_sec: 0.0,
            cryo_slow_remaining_sec: 0.0,
            cryo_slow_factor: 0.0,
            time_since_los_sec: 0.0,
            burst_shots_remaining: 0,
            burst_shot_timer_sec: 0.0,
            cover_peeking: true,
            cover_peek_timer_sec: BL2_BANDIT_COVER_FIRE_MIN_SEC,
            injured_crawl: false,
            enraged: false,
            anim_elapsed_sec: 0.0,
            death_elapsed_sec: 0.0,
            blueprint,
            behavior_hooks,
            fired_behavior_events,
            encounter_tag: spec.encounter_tag,
            boss_id,
            scripted_id: Some(spec.scripted_id),
            subtype,
            boom_turret_mounted,
            boom_cannon_cooldown_sec: 0.0,
            boom_dismount_reason: None,
            grenade_cooldown_sec: 0.0,
            flynt_state,
            technical_state,
            leash_range_override_uu: None,
            patrol_waypoints: Vec::new(),
            patrol_waypoint_index: 0,
            patrol_wait_sec: 0.0,
            leash_reaggro_grace_sec: 0.0,
        };
        self.enemies.insert(entity_id, inst);
        Some(entity_id)
    }

    /// Force-activates any enabled, unactivated dens matching `tag_or_id`, spawning their grounded enemies
    /// immediately (used by story triggers when entering an arena).
    pub fn force_activate_encounter(
        &mut self,
        tag_or_id: &str,
        collision: Option<&CollisionWorld>,
    ) -> Vec<u64> {
        let mut spawned = Vec::new();
        for den_idx in 0..self.spawns.len() {
            let (sp_id, arch) = (self.spawns[den_idx].id.clone(), self.spawns[den_idx].archetype);
            let Some(ds) = self.den_states.get(&sp_id) else {
                continue;
            };
            if !ds.enabled || ds.activated_once {
                continue;
            }
            if encounter_matches_tag_or_id(
                tag_or_id,
                &sp_id,
                arch,
                ds.encounter_tag.as_deref(),
                ds.boss_id.as_deref(),
                None,
            ) {
                spawned.extend(self.spawn_from_den(den_idx, collision));
            }
        }
        spawned
    }

    /// Returns `true` when at least one enemy matching `tag_or_id` has spawned and ALL matching enemies are dead.
    pub fn is_encounter_defeated(&self, tag_or_id: &str) -> bool {
        let mut saw_any = false;
        for enemy in self.enemies.values() {
            if encounter_matches_tag_or_id(
                tag_or_id,
                &enemy.spawn_id,
                enemy.archetype,
                enemy.encounter_tag.as_deref(),
                enemy.boss_id.as_deref(),
                enemy.scripted_id.as_deref(),
            ) {
                saw_any = true;
                if enemy.is_alive() {
                    return false;
                }
            }
        }
        saw_any
    }

    /// Returns every enemy instance (alive or dead) matching `boss_id` (e.g. `"knuckle_dragger"`,
    /// `"boom_bewm"`, `"captain_flynt"`).
    ///
    /// Note: callers managing multi-actor bosses (such as `"boom_bewm"`) should match individual
    /// members via [`WorldEnemyInstance::inferred_boss_member_id`] / `scripted_id` rather than
    /// assuming the returned vector length alone identifies which brother is present.
    pub fn enemies_matching_boss_id(&self, boss_id: &str) -> Vec<&WorldEnemyInstance> {
        self.enemies
            .values()
            .filter(|enemy| {
                encounter_matches_tag_or_id(
                    boss_id,
                    &enemy.spawn_id,
                    enemy.archetype,
                    enemy.encounter_tag.as_deref(),
                    enemy.boss_id.as_deref(),
                    enemy.scripted_id.as_deref(),
                )
            })
            .collect()
    }

    /// Returns any cooked [`EnemyBlueprint`] already present on a den matching `archetype`.
    pub fn blueprint_for_archetype(&self, archetype: WorldEnemyKind) -> Option<Arc<EnemyBlueprint>> {
        self.spawns
            .iter()
            .find(|sp| sp.archetype == archetype && sp.blueprint.is_some())
            .and_then(|sp| sp.blueprint.clone())
    }

    /// Turns an alive enemy smoothly to face `target` (used when boss intro freeze starts).
    pub fn set_enemy_yaw_toward(&mut self, entity_id: u64, target: [f64; 3]) {
        if let Some(enemy) = self.enemies.get_mut(&entity_id)
            && enemy.is_alive()
            && let Some((ux, uy)) = unit_dir_2d(enemy.location, target)
        {
            enemy.yaw_deg = yaw_deg_from_xy(ux, uy);
        }
    }

    /// Applies a minimum attack/boulder windup cooldown across all alive enemies (e.g. post boss-intro).
    pub fn suppress_enemy_attacks_for(&mut self, duration_sec: f32) {
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return;
        }
        for enemy in self.enemies.values_mut() {
            if enemy.is_alive() {
                enemy.attack_cooldown_sec = enemy.attack_cooldown_sec.max(duration_sec);
                enemy.boulder_cooldown_sec = enemy.boulder_cooldown_sec.max(duration_sec);
            }
        }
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

    /// Overrides the non-LOS close-proximity notice radius (uu) when finite and non-negative.
    pub fn with_close_threat_radius(mut self, radius_uu: f64) -> Self {
        if radius_uu.is_finite() && radius_uu >= 0.0 {
            self.close_threat_radius_uu = radius_uu;
        }
        self
    }

    /// Enables live-confirmed BL2 `AICloseThreatRadius = 768.0` (`AI_AWARENESS_LIVE.md` sec 0 & 8) for
    /// proximity aggro (`dist_3d - collision_radius < 768.0`).
    pub fn with_bl2_close_threat_radius(self) -> Self {
        self.with_close_threat_radius(BL2_AI_CLOSE_THREAT_RADIUS_UU)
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

    fn spawn_from_den(&mut self, den_idx: usize, collision: Option<&CollisionWorld>) -> Vec<u64> {
        let sp = self.spawns[den_idx].clone();
        let count = sp.max_active.clamp(1, MAX_ACTIVE_ENEMIES_PER_DEN);
        let spread = f64::from(sp.den_radius_uu) * 0.35;
        let level = self.enemy_level.max(1);
        let level_scale = 1.0 + 0.12 * ((level - 1) as f32);
        let max_hp = sp
            .blueprint
            .as_ref()
            .and_then(|bp| bp.compute_max_hp(level))
            .unwrap_or_else(|| sp.archetype.base_hp() * level_scale);
        let max_shield = sp
            .blueprint
            .as_ref()
            .and_then(|bp| bp.shield_capacity)
            .map(|s| s * level_scale)
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or_else(|| sp.archetype.shield_hp() * level_scale);
        let (cyl_r, cyl_hh) = sp
            .blueprint
            .as_ref()
            .and_then(|bp| bp.collision_cylinder_uu)
            .unwrap_or_else(|| sp.archetype.collision_cylinder_uu());
        let shape = Shape::Cylinder {
            radius: cyl_r,
            half_height: cyl_hh,
        };
        let (den_tag, den_boss_id) = self
            .den_states
            .get(&sp.id)
            .map(|ds| (ds.encounter_tag.clone(), ds.boss_id.clone()))
            .unwrap_or((None, None));
        let boss_id = den_boss_id
            .or_else(|| canonical_boss_id_for_archetype(sp.archetype).map(str::to_string));

        // Ground den origin once when world collision is present so spread offsets sweep along the real floor.
        let den_center = if let Some(world) = collision {
            ground_spawn_point(world, &shape, sp.location)
        } else {
            sp.location
        };

        let mut spawned = Vec::with_capacity(count);
        for slot in 0..count {
            let entity_id = self.next_entity_id;
            self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);

            let loc = if count == 1 || sp.is_boss {
                den_center
            } else {
                let angle = (slot as f64) * (std::f64::consts::TAU / (count as f64));
                let dx = cos_f64(angle) * spread;
                let dy = sin_f64(angle) * spread;
                if let Some(world) = collision {
                    let (slid, _) = move_enemy_horizontal_with_slide(world, &shape, den_center, [dx, dy]);
                    ground_spawn_point(world, &shape, slid)
                } else {
                    [den_center[0] + dx, den_center[1] + dy, den_center[2]]
                }
            };

            let strafe_dir = if (self.next_u64() & 1) == 0 { 1.0 } else { -1.0 };
            let strafe_timer = 1.4 + self.next_unit_f32() * 1.1;
            let mut behavior_hooks = sp
                .blueprint
                .as_ref()
                .map(|bp| bp.behavior_hooks.clone())
                .unwrap_or_default();
            let fired_behavior_events = behavior_hooks.fire_on_spawn();
            let dn_hint = sp
                .blueprint
                .as_ref()
                .and_then(|bp| bp.display_name.as_deref())
                .unwrap_or_else(|| sp.archetype.display_name());
            let subtype = infer_first_hour_subtype(sp.archetype, None, &sp.id, dn_hint);
            let boom_turret_mounted = subtype == FirstHourEnemySubtype::BoomTurret;
            let flynt_state = (subtype == FirstHourEnemySubtype::CaptainFlynt).then(FlyntBossState::default);
            let technical_state = (subtype == FirstHourEnemySubtype::BanditTechnical).then(|| BanditTechnicalState {
                orbit_dir: strafe_dir,
                ..BanditTechnicalState::default()
            });
            let eff_max_hp = if subtype == FirstHourEnemySubtype::BanditBruiser {
                max_hp * 1.85
            } else if subtype == FirstHourEnemySubtype::BanditMidget {
                max_hp * 0.75
            } else if subtype == FirstHourEnemySubtype::BanditTechnical {
                max_hp * 3.0
            } else {
                max_hp
            };

            let inst = WorldEnemyInstance {
                entity_id,
                spawn_id: sp.id.clone(),
                level_name: sp.level_name.clone(),
                archetype: sp.archetype,
                is_boss: sp.is_boss || sp.archetype.is_boss() || sp.blueprint.as_ref().is_some_and(|b| b.is_champion),
                enemy_level: level,
                home_location: loc,
                location: loc,
                yaw_deg: sp.yaw_deg,
                hp: eff_max_hp,
                max_hp: eff_max_hp,
                shield: max_shield,
                max_shield,
                shield_recharge_delay_sec: 0.0,
                state: WorldEnemyAiState::Idle,
                attack_cooldown_sec: 0.0,
                boulder_cooldown_sec: 0.0,
                strafe_dir,
                strafe_timer_sec: strafe_timer,
                active_dots: Vec::new(),
                loot_emitted: false,
                phaselock_remaining_sec: 0.0,
                phaselock_elapsed_sec: 0.0,
                phaselock_hover_lift_uu: 0.0,
                phaselock_base_z: loc[2],
                knockback_velocity_uu_s: [0.0; 3],
                vertical_velocity_uu_s: 0.0,
                grounded_z: loc[2],
                airborne: false,
                last_known_player_pos: None,
                has_los_to_player: collision.is_none(),
                provoked: false,
                combat_action: EnemyCombatAction::Idle,
                leap_cooldown_sec: 0.0,
                stagger_remaining_sec: 0.0,
                stagger_immunity_sec: 0.0,
                cryo_slow_remaining_sec: 0.0,
                cryo_slow_factor: 0.0,
                time_since_los_sec: 0.0,
                burst_shots_remaining: 0,
                burst_shot_timer_sec: 0.0,
                cover_peeking: true,
                cover_peek_timer_sec: BL2_BANDIT_COVER_FIRE_MIN_SEC,
                injured_crawl: false,
                enraged: false,
                anim_elapsed_sec: 0.0,
                death_elapsed_sec: 0.0,
                blueprint: sp.blueprint.clone(),
                behavior_hooks,
                fired_behavior_events,
                encounter_tag: den_tag.clone(),
                boss_id: boss_id.clone(),
                scripted_id: None,
                subtype,
                boom_turret_mounted,
                boom_cannon_cooldown_sec: 0.0,
                boom_dismount_reason: None,
                grenade_cooldown_sec: 0.0,
                flynt_state,
                technical_state,
                leash_range_override_uu: None,
                patrol_waypoints: Vec::new(),
                patrol_waypoint_index: 0,
                patrol_wait_sec: 0.0,
                leash_reaggro_grace_sec: 0.0,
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
    /// Rejects non-finite values, negative DPS, non-positive durations, unknown/dead enemies, or Fire DoTs
    /// while Captain Flynt's Flame Cloak is actively granting temporary fire immunity (`UNVERIFIED`).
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
        if dot.kind == ElementalDotKind::Fire && enemy.is_flynt_flame_cloak_active() {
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

    /// Explicitly sets an enemy's [`FirstHourEnemySubtype`] (e.g. `BanditBruiser`, `BanditMidget`,
    /// `BoomTurret`, `BewmGrenadier`, `CaptainFlynt`) and updates subtype-specific turret/boss state (`UNVERIFIED`).
    pub fn set_enemy_subtype(&mut self, entity_id: u64, subtype: FirstHourEnemySubtype) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        enemy.subtype = subtype;
        enemy.boom_turret_mounted = subtype == FirstHourEnemySubtype::BoomTurret;
        if subtype == FirstHourEnemySubtype::CaptainFlynt && enemy.flynt_state.is_none() {
            enemy.flynt_state = Some(FlyntBossState::default());
        }
        if subtype == FirstHourEnemySubtype::BanditTechnical && enemy.technical_state.is_none() {
            enemy.technical_state = Some(BanditTechnicalState {
                orbit_dir: enemy.strafe_dir,
                ..BanditTechnicalState::default()
            });
        }
        true
    }

    /// Configures idle/return patrol waypoints for one enemy (filtering non-finite coordinates; `UNVERIFIED`).
    pub fn set_enemy_patrol_waypoints(&mut self, entity_id: u64, waypoints: Vec<[f64; 3]>) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        enemy.patrol_waypoints = waypoints
            .into_iter()
            .filter(|wp| wp.iter().all(|c| c.is_finite()))
            .collect();
        enemy.patrol_waypoint_index = 0;
        enemy.patrol_wait_sec = 0.0;
        true
    }

    /// Sets a per-enemy aggro leash distance override in uu (`300.0..=20_000.0`; `UNVERIFIED`).
    pub fn set_enemy_leash_range(&mut self, entity_id: u64, leash_range_uu: f64) -> bool {
        if !leash_range_uu.is_finite() || leash_range_uu <= 0.0 {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        enemy.leash_range_override_uu = Some(leash_range_uu.clamp(300.0, 20_000.0));
        true
    }

    /// Registers a multi-wave encounter (such as Liar's Berg or Flynt's Ship), spawns its `initial_wave`
    /// immediately, and tracks `reinforcement_waves` to trigger automatically as active wave count drops
    /// at or below each stage's `trigger_alive_threshold` (`UNVERIFIED`).
    pub fn register_multi_wave_encounter(
        &mut self,
        spec: MultiWaveEncounterSpec,
        collision: Option<&CollisionWorld>,
    ) -> Vec<u64> {
        let mut initial_ids = Vec::new();
        for mut spawn in spec.initial_wave {
            if spawn.encounter_tag.is_none() {
                spawn.encounter_tag = Some(spec.encounter_tag.clone());
            }
            if let Some(eid) = self.spawn_scripted_enemy(spawn, collision) {
                if let Some(leash) = spec.leash_range_uu.filter(|l| l.is_finite() && *l > 0.0)
                    && let Some(e) = self.enemies.get_mut(&eid)
                {
                    e.leash_range_override_uu = Some(leash.clamp(300.0, 20_000.0));
                }
                initial_ids.push(eid);
            }
        }
        let total_waves = 1 + spec.reinforcement_waves.len();
        self.multi_wave_encounters.push(MultiWaveRuntimeState {
            encounter_tag: spec.encounter_tag,
            leash_range_uu: spec.leash_range_uu.filter(|l| l.is_finite() && *l > 0.0),
            next_stage_cursor: 0,
            total_waves,
            elapsed_since_last_wave_sec: 0.0,
            stages: spec.reinforcement_waves,
        });
        initial_ids
    }

    /// Evaluates registered multi-wave encounters, spawning the next reinforcement wave whenever active
    /// alive enemies in that encounter drop to `<= trigger_alive_threshold` after `min_delay_after_prev_sec`
    /// (`UNVERIFIED`). Also called automatically during [`Self::step_with_collision`].
    pub fn step_multi_wave_reinforcements(
        &mut self,
        dt_sec: f32,
        collision: Option<&CollisionWorld>,
    ) -> Vec<WavePacingEvent> {
        let mut events = Vec::new();
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 { dt_sec } else { 0.0 };
        let count = self.multi_wave_encounters.len();
        for idx in 0..count {
            let (tag, leash_override, stage_to_spawn, alive_before) = {
                let state = &mut self.multi_wave_encounters[idx];
                state.elapsed_since_last_wave_sec += dt;
                if state.next_stage_cursor >= state.stages.len() {
                    continue;
                }
                let alive_count = self
                    .enemies
                    .values()
                    .filter(|e| {
                        e.is_alive()
                            && e.encounter_tag
                                .as_deref()
                                .is_some_and(|t| t.eq_ignore_ascii_case(&state.encounter_tag))
                    })
                    .count();
                let next_stage = &state.stages[state.next_stage_cursor];
                if alive_count <= next_stage.trigger_alive_threshold
                    && state.elapsed_since_last_wave_sec >= next_stage.min_delay_after_prev_sec.max(0.0)
                {
                    let cloned_stage = next_stage.clone();
                    state.next_stage_cursor += 1;
                    state.elapsed_since_last_wave_sec = 0.0;
                    (
                        state.encounter_tag.clone(),
                        state.leash_range_uu,
                        Some(cloned_stage),
                        alive_count,
                    )
                } else {
                    continue;
                }
            };

            if let Some(stage) = stage_to_spawn {
                let mut spawned_ids = Vec::new();
                for mut spawn in stage.spawns {
                    if spawn.encounter_tag.is_none() {
                        spawn.encounter_tag = Some(tag.clone());
                    }
                    if let Some(eid) = self.spawn_scripted_enemy(spawn, collision) {
                        if let Some(leash) = leash_override
                            && let Some(e) = self.enemies.get_mut(&eid)
                        {
                            e.leash_range_override_uu = Some(leash.clamp(300.0, 20_000.0));
                        }
                        spawned_ids.push(eid);
                    }
                }
                events.push(WavePacingEvent {
                    encounter_tag: tag,
                    wave_index: stage.wave_index,
                    spawned_entity_ids: spawned_ids,
                    alive_before_spawn: alive_before,
                });
            }
        }
        events
    }

    /// Returns `(current_wave_number, total_waves, alive_count)` for a registered multi-wave encounter (`UNVERIFIED`).
    pub fn multi_wave_status(&self, encounter_tag: &str) -> Option<(usize, usize, usize)> {
        let state = self
            .multi_wave_encounters
            .iter()
            .find(|s| s.encounter_tag.eq_ignore_ascii_case(encounter_tag))?;
        let alive = self
            .enemies
            .values()
            .filter(|e| {
                e.is_alive()
                    && e.encounter_tag
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case(encounter_tag))
            })
            .count();
        Some((1 + state.next_stage_cursor, state.total_waves, alive))
    }

    /// Forces Boom to dismount Big Bertha and fight on foot, recording `reason` (`UNVERIFIED`).
    pub fn trigger_boom_dismount(&mut self, entity_id: u64, reason: BoomDismountReason) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() || !enemy.boom_turret_mounted {
            return false;
        }
        enemy.boom_turret_mounted = false;
        enemy.subtype = FirstHourEnemySubtype::BoomOnFoot;
        enemy.boom_dismount_reason = Some(reason);
        if matches!(enemy.combat_action, EnemyCombatAction::CannonTelegraph { .. }) {
            enemy.combat_action = EnemyCombatAction::Approaching;
        }
        true
    }

    /// Explicitly activates Captain Flynt's Incendiary Flame Cloak (`FLYNT_FLAME_CLOAK_DURATION_SEC`,
    /// granting temporary 100% fire immunity + clearing active Fire DoTs; `UNVERIFIED`).
    pub fn activate_flynt_flame_cloak(&mut self, entity_id: u64) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() || enemy.archetype != WorldEnemyKind::BossCaptainFlynt {
            return false;
        }
        let state = enemy.flynt_state.get_or_insert_with(FlyntBossState::default);
        if state.phase == FlyntPhase::FlameCloakActive {
            return false;
        }
        state.phase = FlyntPhase::FlameCloakActive;
        state.cloak_remaining_sec = FLYNT_FLAME_CLOAK_DURATION_SEC;
        state.cloak_cooldown_sec = 0.0;
        state.aura_tick_accum_sec = 0.0;
        enemy.active_dots.retain(|d| d.kind != ElementalDotKind::Fire);
        enemy.provoked = true;
        true
    }

    /// Applies direct or elemental damage to an alive enemy, respecting Slag `2.0x`, Shock vs shield,
    /// Fire vs flesh, Corrosive vs armor, and Captain Flynt's Flame Cloak fire immunity (HOST STAND-IN, UNVERIFIED).
    /// Emits a deterministic [`EnemyLootExplosion`] once when the hit kills the enemy.
    pub fn apply_damage(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
    ) -> Option<WorldEnemyDamageOutcome> {
        self.apply_damage_detailed(entity_id, raw_damage, element, false)
    }

    /// Applies direct or elemental damage with explicit critical-hit flag (`is_crit`).
    /// On `BanditPsycho`, critical hits trigger immediate stagger (unless stagger-immune);
    /// on `BanditBruiser`, high stagger resistance requires heavy burst damage (`>= 45%` max HP);
    /// on `BossCaptainFlynt`, active Flame Cloak grants temporary 100% Fire immunity (`UNVERIFIED`).
    pub fn apply_damage_detailed(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        is_crit: bool,
    ) -> Option<WorldEnemyDamageOutcome> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let is_slagged = self.enemies.get(&entity_id)?.is_slagged();
        self.apply_damage_with_slag_and_crit(entity_id, raw_damage, element, is_slagged, is_crit)
    }

    fn apply_damage_with_slag(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        is_slagged: bool,
    ) -> Option<WorldEnemyDamageOutcome> {
        self.apply_damage_with_slag_and_crit(entity_id, raw_damage, element, is_slagged, false)
    }

    fn apply_damage_with_slag_and_crit(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        is_slagged: bool,
        is_crit: bool,
    ) -> Option<WorldEnemyDamageOutcome> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let enemy = self.enemies.get_mut(&entity_id)?;
        if !enemy.is_alive() {
            return None;
        }

        let profile = enemy.archetype.combat_profile();
        let flynt_cloaked = enemy.is_flynt_flame_cloak_active();
        let fire_resist = if element == Some(ElementalDotKind::Fire) {
            if flynt_cloaked {
                // Captain Flynt Ignited Flame Cloak grants temporary 100% Fire immunity (`UNVERIFIED`).
                0.0
            } else {
                enemy.archetype.fire_damage_multiplier()
            }
        } else if flynt_cloaked {
            // Active Flame Cloak lightly dampens non-fire damage compared to the clear cooldown window (`UNVERIFIED`).
            0.75
        } else {
            1.0
        };

        let slag_mult = if is_slagged && element != Some(ElementalDotKind::Slag) {
            SLAG_DAMAGE_MULTIPLIER
        } else {
            1.0
        };

        let tech_vuln_mult = if enemy.is_technical_vulnerable_window() {
            TECHNICAL_VULNERABLE_DAMAGE_MULT
        } else {
            1.0
        };

        enemy.provoked = true;

        let mut remaining_raw = raw_damage * fire_resist * tech_vuln_mult;
        if remaining_raw <= 0.0 {
            return Some(WorldEnemyDamageOutcome {
                shield_damage: 0.0,
                health_damage: 0.0,
                total_damage: 0.0,
                killed: false,
                loot: None,
            });
        }
        enemy.shield_recharge_delay_sec = ENEMY_SHIELD_RECHARGE_DELAY_SEC;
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
        let hp_frac_after = enemy.health_fraction();
        let mut loot = None;
        if killed {
            let death_hooks = enemy.behavior_hooks.fire_on_death();
            if enemy.fired_behavior_events.len() < 64 {
                enemy.fired_behavior_events.extend(death_hooks);
            }
            enemy.state = WorldEnemyAiState::Dead;
            enemy.active_dots.clear();
            enemy.phaselock_remaining_sec = 0.0;
            enemy.phaselock_elapsed_sec = 0.0;
            enemy.phaselock_hover_lift_uu = 0.0;
            enemy.knockback_velocity_uu_s = [0.0; 3];
            enemy.stagger_remaining_sec = 0.0;
            enemy.cryo_slow_remaining_sec = 0.0;
            enemy.cryo_slow_factor = 0.0;
            enemy.burst_shots_remaining = 0;
            enemy.burst_shot_timer_sec = 0.0;
            enemy.attack_cooldown_sec = 0.0;
            enemy.death_elapsed_sec = 0.0;
            if enemy.is_bullymong_family() {
                let pos = [enemy.location[0] as f32, enemy.location[1] as f32, enemy.location[2] as f32];
                self.pending_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                    event_name: "Ak_Play_Mon_BMong_Vox_Death",
                    position_uu: pos,
                    gain: if enemy.is_boss { 0.96 } else { 0.84 },
                    max_distance_uu: if enemy.is_boss { 4_000.0 } else { 2_400.0 },
                });
            }
            if enemy.location[2] > enemy.grounded_z + 1.0 {
                // Killed mid-air (e.g. during Phaselock or leap): drop vertically onto floor with zero horizontal slide.
                enemy.airborne = true;
                enemy.vertical_velocity_uu_s = enemy.vertical_velocity_uu_s.min(0.0);
                enemy.combat_action = EnemyCombatAction::CorpseSettling { remaining_sec: 1.5 };
            } else {
                enemy.vertical_velocity_uu_s = 0.0;
                enemy.airborne = false;
                enemy.combat_action = EnemyCombatAction::CorpseSettled;
            }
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
                let base_xp = enemy.xp_reward();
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
        } else {
            let dmg_hooks = enemy.behavior_hooks.fire_on_damaged(hp_frac_after);
            if enemy.fired_behavior_events.len() < 64 {
                enemy.fired_behavior_events.extend(dmg_hooks);
            }
            // Knuckle Dragger `< 50%` HP enrage: speed boost, faster attack cadence, exempt from
            // `injured_crawl`, and roar SFX (single unified path).
            if (enemy.archetype == WorldEnemyKind::BossKnuckleDragger
                || enemy.boss_id.as_deref() == Some("knuckle_dragger"))
                && !enemy.enraged
                && hp_frac_after < 0.50
            {
                enemy.enraged = true;
                enemy.injured_crawl = false;
                let pos = [enemy.location[0] as f32, enemy.location[1] as f32, enemy.location[2] as f32];
                self.pending_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                    event_name: "Ak_Play_Mon_BMong_Vox_Roar",
                    position_uu: pos,
                    gain: 0.96,
                    max_distance_uu: 4_200.0,
                });
            }
            // Cooked `BodyClass_PrimalBeast*.InjuredHealthPct = 0.20`: non-boss Bullymongs drop into
            // injured crawl at <= 20% HP; boss enemies (Knuckle Dragger) are strictly exempt.
            if !enemy.is_boss
                && profile.injured_health_pct > 0.0
                && enemy.health_fraction() <= profile.injured_health_pct
            {
                enemy.injured_crawl = true;
                // Cooked `AIDef_PrimalBeastAdult`: injured Bullymongs cannot initiate or continue a leap windup.
                if matches!(enemy.combat_action, EnemyCombatAction::LeapWindup { .. }) {
                    enemy.combat_action = EnemyCombatAction::Approaching;
                }
            }
            // Boom Big Bertha dismount when health drops to <= 60% (`UNVERIFIED` host boss phase).
            if enemy.boom_turret_mounted
                && enemy.subtype == FirstHourEnemySubtype::BoomTurret
                && hp_frac_after <= BOOM_DISMOUNT_HEALTH_FRAC
            {
                enemy.boom_turret_mounted = false;
                enemy.subtype = FirstHourEnemySubtype::BoomOnFoot;
                enemy.boom_dismount_reason = Some(BoomDismountReason::TurretHealthThreshold);
                if matches!(enemy.combat_action, EnemyCombatAction::CannonTelegraph { .. }) {
                    enemy.combat_action = EnemyCombatAction::Approaching;
                }
            }
            // Heavy-hit stagger / flinch interrupt (UNVERIFIED host threshold; Slag lowers threshold by 25%;
            // Bandit Psychos stagger reliably on critical hits while Bandit Bruisers resist stagger).
            let (stagger_frac, stagger_dur, stagger_imm) = enemy.effective_stagger_params();
            let slag_stagger_scale = if is_slagged { 0.75 } else { 1.0 };
            let threshold = enemy.max_hp * stagger_frac * slag_stagger_scale;
            let psycho_crit_stagger = is_crit
                && matches!(enemy.subtype, FirstHourEnemySubtype::BanditPsycho)
                && total_damage > 0.0;
            if (psycho_crit_stagger || (total_damage >= threshold && threshold > 0.0))
                && !enemy.is_phaselocked()
                && enemy.stagger_immunity_sec <= 0.0
                && !matches!(enemy.combat_action, EnemyCombatAction::Leaping { .. })
            {
                let dur = stagger_dur
                    .clamp(BL2_STAGGER_REST_TIME_MIN_SEC, BL2_STAGGER_REST_TIME_MAX_SEC);
                enemy.stagger_remaining_sec = dur;
                enemy.stagger_immunity_sec = stagger_imm;
                enemy.anim_elapsed_sec = 0.0;
                enemy.burst_shots_remaining = 0;
                enemy.burst_shot_timer_sec = 0.0;
                enemy.combat_action = EnemyCombatAction::Staggered { remaining_sec: dur };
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

    /// Explicitly interrupts an alive, non-phaselocked enemy with a stagger / flinch window
    /// (cancelling active melee windups, leap windups, mid-air leap slams, and ranged bursts).
    /// Respects `stagger_immunity_sec` to prevent infinite stun-locking; clamps duration to
    /// `[0.1, BL2_STAGGER_REST_TIME_MAX_SEC]` (cooked `Default__StaggerDefinition.StaggeredRestTimeMax = 3.0`;
    /// host interrupt wiring UNVERIFIED).
    pub fn apply_stagger(&mut self, entity_id: u64, duration_sec: f32) -> bool {
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() || enemy.is_phaselocked() || enemy.stagger_immunity_sec > 0.0 {
            return false;
        }
        let profile = enemy.archetype.combat_profile();
        let clamped = duration_sec.clamp(0.1, BL2_STAGGER_REST_TIME_MAX_SEC);
        if matches!(enemy.combat_action, EnemyCombatAction::Leaping { .. }) {
            // Interrupted mid-flight: cancel leap landing slam and drop cleanly under normal gravity.
            enemy.airborne = true;
            enemy.vertical_velocity_uu_s = enemy.vertical_velocity_uu_s.min(0.0);
        }
        enemy.stagger_remaining_sec = clamped;
        enemy.stagger_immunity_sec = profile.stagger_immunity_sec;
        enemy.anim_elapsed_sec = 0.0;
        enemy.burst_shots_remaining = 0;
        enemy.burst_shot_timer_sec = 0.0;
        enemy.combat_action = EnemyCombatAction::Staggered { remaining_sec: clamped };
        enemy.provoked = true;
        true
    }

    /// Triggers a hit-flinch stagger and optional horizontal knockback impulse on an alive enemy
    /// when struck by a crit or heavy impact (Wave G2-1; **UNVERIFIED**).
    pub fn trigger_hit_flinch(
        &mut self,
        entity_id: u64,
        impulse_dir_xy: [f64; 2],
        impulse_speed_uu_s: f64,
        flinch_sec: f32,
    ) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() || enemy.is_phaselocked() {
            return false;
        }
        let mut applied = false;
        if impulse_speed_uu_s.is_finite()
            && impulse_speed_uu_s > 0.0
            && impulse_dir_xy.iter().all(|c| c.is_finite())
        {
            let len = sqrt_f64(impulse_dir_xy[0] * impulse_dir_xy[0] + impulse_dir_xy[1] * impulse_dir_xy[1]);
            if len > 1e-4 {
                let scale = if enemy.is_boss { 0.35 } else { 1.0 };
                let spd = (impulse_speed_uu_s * scale).clamp(0.0, 520.0);
                enemy.knockback_velocity_uu_s[0] = (impulse_dir_xy[0] / len) * spd;
                enemy.knockback_velocity_uu_s[1] = (impulse_dir_xy[1] / len) * spd;
                applied = true;
            }
        }
        if flinch_sec.is_finite() && flinch_sec > 0.0 && enemy.stagger_immunity_sec <= 0.0 {
            let profile = enemy.archetype.combat_profile();
            let clamped = flinch_sec.clamp(0.12, BL2_STAGGER_REST_TIME_MAX_SEC);
            enemy.stagger_remaining_sec = enemy.stagger_remaining_sec.max(clamped);
            enemy.stagger_immunity_sec = profile.stagger_immunity_sec;
            enemy.anim_elapsed_sec = 0.0;
            enemy.combat_action = EnemyCombatAction::Staggered {
                remaining_sec: enemy.stagger_remaining_sec,
            };
            applied = true;
        }
        applied
    }

    /// Initiates death collapse animation on a defeated enemy so its skeletal corpse plays through
    /// its `Death` clip and stays visible while collapsing rather than vanishing or freezing upright
    /// (Wave G2-1; **UNVERIFIED**).
    pub fn trigger_death_collapse(&mut self, entity_id: u64) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if enemy.is_alive() {
            return false;
        }
        enemy.death_elapsed_sec = 0.0;
        enemy.knockback_velocity_uu_s = [0.0; 3];
        if enemy.location[2] > enemy.grounded_z + 1.0 {
            enemy.airborne = true;
            enemy.combat_action = EnemyCombatAction::CorpseSettling { remaining_sec: 1.5 };
        } else {
            enemy.airborne = false;
            enemy.combat_action = EnemyCombatAction::CorpseSettled;
        }
        true
    }

    /// Applies a cryo / chill movement-slow debuff (`slow_fraction` clamped to `[0.0, 0.75]`) onto an alive enemy
    /// (aligned with BL2's `EStatusEffectType::Slow = 5` slot in `NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` sec 2;
    /// host slow fraction and duration tuning UNVERIFIED in game).
    pub fn apply_cryo_slow(&mut self, entity_id: u64, slow_fraction: f32, duration_sec: f32) -> bool {
        if !slow_fraction.is_finite()
            || slow_fraction <= 0.0
            || !duration_sec.is_finite()
            || duration_sec <= 0.0
        {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() {
            return false;
        }
        enemy.cryo_slow_factor = enemy.cryo_slow_factor.max(slow_fraction.clamp(0.0, 0.75));
        enemy.cryo_slow_remaining_sec = enemy.cryo_slow_remaining_sec.max(duration_sec);
        enemy.provoked = true;
        true
    }

    /// Explicitly requests a ballistic gap-closing leap toward `target` for a leap-capable enemy (Bullymong,
    /// Knuckle Dragger, Captain Flynt, SkagPup), respecting cooked range bands, injured-crawl suppression,
    /// cooldowns, and Phaselock/stagger locks (`NATIVE_AI_LEAP_THROW.md` sec 2–3; UNVERIFIED live).
    pub fn trigger_leap(&mut self, entity_id: u64, target: [f64; 3]) -> bool {
        if !target.iter().all(|c| c.is_finite()) {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive()
            || enemy.is_phaselocked()
            || enemy.is_staggered()
            || enemy.airborne
            || enemy.injured_crawl
            || enemy.leap_cooldown_sec > 0.0
        {
            return false;
        }
        let profile = enemy.archetype.combat_profile();
        if !profile.can_leap {
            return false;
        }
        let horiz = dist_2d(enemy.location, target);
        if !horiz.is_finite() || horiz < profile.leap_min_range_uu || horiz > profile.leap_max_range_uu {
            return false;
        }
        if enemy.state == WorldEnemyAiState::Idle {
            enemy.state = if enemy.archetype.is_ranged() {
                WorldEnemyAiState::StrafeCover
            } else {
                WorldEnemyAiState::RushMelee
            };
        }
        enemy.burst_shots_remaining = 0;
        enemy.burst_shot_timer_sec = 0.0;
        enemy.combat_action = EnemyCombatAction::LeapWindup {
            remaining_sec: profile.leap_launch_windup_sec,
            target,
        };
        enemy.provoked = true;
        true
    }

    /// Applies Phaselock to an alive enemy: freezes AI attacks & horizontal locomotion, smoothly lifts the enemy
    /// upward by `hover_lift_uu` (clamped to `[0.0, 512.0]`, e.g. [`DEFAULT_PHASELOCK_HOVER_LIFT_UU`] `~140 uu`)
    /// while active, and restores gravity/grounding when expired or cancelled (HOST STAND-IN, UNVERIFIED in game).
    ///
    /// Releases any other previously Phaselocked enemy so at most one target is actively lifted at a time.
    /// Rejects non-finite/non-positive durations, non-finite/negative lifts, or unknown/dead targets.
    pub fn apply_phaselock(&mut self, target_id: u64, duration_sec: f32, hover_lift_uu: f64) -> bool {
        if !duration_sec.is_finite()
            || duration_sec <= 0.0
            || !hover_lift_uu.is_finite()
            || hover_lift_uu < 0.0
        {
            return false;
        }
        if !self.enemies.get(&target_id).is_some_and(WorldEnemyInstance::is_alive) {
            return false;
        }
        let clamped_lift = hover_lift_uu.clamp(0.0, 512.0);
        // Release any other currently phaselocked enemy cleanly back to gravity.
        for (&id, other) in &mut self.enemies {
            if id != target_id && other.phaselock_remaining_sec > 0.0 {
                other.phaselock_remaining_sec = 0.0;
                other.phaselock_elapsed_sec = 0.0;
                other.phaselock_hover_lift_uu = 0.0;
                other.grounded_z = other.phaselock_base_z;
                if other.location[2] > other.phaselock_base_z + 1e-3 {
                    other.airborne = true;
                }
                if other.is_alive() {
                    other.combat_action = EnemyCombatAction::Approaching;
                }
            }
        }
        if let Some(enemy) = self.enemies.get_mut(&target_id) {
            if enemy.phaselock_remaining_sec <= 0.0 {
                enemy.phaselock_base_z = enemy.location[2];
                enemy.grounded_z = enemy.location[2];
                enemy.phaselock_elapsed_sec = 0.0;
            }
            enemy.phaselock_remaining_sec = duration_sec;
            enemy.phaselock_hover_lift_uu = clamped_lift;
            enemy.knockback_velocity_uu_s = [0.0; 3];
            enemy.vertical_velocity_uu_s = 0.0;
            enemy.airborne = false;
            // Phaselock immediately interrupts melee windups, leaps, bursts, and stagger.
            enemy.stagger_remaining_sec = 0.0;
            enemy.burst_shots_remaining = 0;
            enemy.burst_shot_timer_sec = 0.0;
            enemy.combat_action = EnemyCombatAction::Phaselocked;
            enemy.provoked = true;
            return true;
        }
        false
    }

    /// Cancels an active Phaselock on `target_id`, restoring gravity/grounding on subsequent ticks
    /// (HOST STAND-IN, UNVERIFIED in game). Returns `true` if `target_id` was actively Phaselocked.
    pub fn cancel_phaselock(&mut self, target_id: u64) -> bool {
        let Some(enemy) = self.enemies.get_mut(&target_id) else {
            return false;
        };
        if !enemy.is_phaselocked() {
            return false;
        }
        enemy.phaselock_remaining_sec = 0.0;
        enemy.phaselock_elapsed_sec = 0.0;
        enemy.phaselock_hover_lift_uu = 0.0;
        enemy.grounded_z = enemy.phaselock_base_z;
        if enemy.location[2] > enemy.phaselock_base_z + 1e-3 {
            enemy.airborne = true;
        }
        enemy.combat_action = EnemyCombatAction::Approaching;
        enemy.cover_peeking = true;
        enemy.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
        true
    }

    /// Cancels whichever enemy is currently Phaselocked, returning its entity ID if one was released
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn clear_phaselock(&mut self) -> Option<u64> {
        let target = self.active_phaselock_target()?;
        self.cancel_phaselock(target).then_some(target)
    }

    /// Returns `true` when `target_id` is an alive enemy currently held in Phaselock (HOST STAND-IN, UNVERIFIED).
    pub fn is_phaselocked(&self, target_id: u64) -> bool {
        self.enemies
            .get(&target_id)
            .is_some_and(WorldEnemyInstance::is_phaselocked)
    }

    /// Returns the entity ID of the currently Phaselocked alive enemy, if any (HOST STAND-IN, UNVERIFIED).
    pub fn active_phaselock_target(&self) -> Option<u64> {
        self.enemies
            .iter()
            .find_map(|(&id, enemy)| enemy.is_phaselocked().then_some(id))
    }

    /// Pulls nearby alive, non-phaselocked enemies within `radius_uu` radially toward `center`, respecting
    /// `collision` wall geometry when supplied so enemies are never yanked inside solid walls
    /// (HOST STAND-IN, UNVERIFIED in game).
    ///
    /// - When `pull_strength` is in `(0.0, 1.0]`, each eligible enemy is pulled inward by that fraction of its
    ///   pullable horizontal distance `(dist_xy - CONVERGE_MIN_STANDOFF_UU)`.
    /// - When `pull_strength > 1.0`, it is treated as a maximum horizontal pull distance in uu (clamped to never
    ///   overshoot [`CONVERGE_MIN_STANDOFF_UU`]).
    /// - Returns the deterministic ascending list of entity IDs that were displaced.
    pub fn apply_converge_pull(
        &mut self,
        center: [f64; 3],
        radius_uu: f64,
        pull_strength: f64,
        collision: Option<&CollisionWorld>,
    ) -> Vec<u64> {
        if !center.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !pull_strength.is_finite()
            || pull_strength <= 0.0
        {
            return Vec::new();
        }
        let mut pulled = Vec::new();
        for (&entity_id, enemy) in &mut self.enemies {
            if !enemy.is_alive() || enemy.is_phaselocked() {
                continue;
            }
            if !enemy.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            let dist = dist_3d(enemy.location, center);
            if !dist.is_finite() || dist > radius_uu {
                continue;
            }
            let dx = center[0] - enemy.location[0];
            let dy = center[1] - enemy.location[1];
            let dist_xy = sqrt_f64(dx * dx + dy * dy);
            if !dist_xy.is_finite() || dist_xy <= CONVERGE_MIN_STANDOFF_UU {
                continue;
            }
            let pullable = (dist_xy - CONVERGE_MIN_STANDOFF_UU).max(0.0);
            let pull_dist = if pull_strength <= 1.0 {
                pullable * pull_strength
            } else {
                pullable.min(pull_strength)
            };
            if pull_dist <= 1e-3 {
                continue;
            }
            let delta_xy = [(dx / dist_xy) * pull_dist, (dy / dist_xy) * pull_dist];
            let prev = enemy.location;
            if let Some(world) = collision {
                let shape = enemy.collision_shape();
                let start = ensure_enemy_floor_clearance(world, &shape, prev);
                let (mut moved, _) = move_enemy_horizontal_with_slide(world, &shape, start, delta_xy);
                if let Some(snapped) = snap_grounded_enemy_to_floor(world, &shape, moved) {
                    moved = snapped;
                }
                if moved.iter().all(|c| c.is_finite()) {
                    enemy.location = moved;
                    enemy.grounded_z = moved[2];
                }
            } else {
                enemy.location[0] += delta_xy[0];
                enemy.location[1] += delta_xy[1];
            }
            let moved_xy = dist_2d(prev, enemy.location);
            if moved_xy > 1e-3 {
                enemy.provoked = true;
                pulled.push(entity_id);
            }
        }
        pulled
    }

    /// Imparts a decaying horizontal/upward knockback velocity impulse `(vx, vy, vz)` (uu/s) onto an alive,
    /// non-phaselocked enemy for melee hits, shotgun blasts, or explosions (HOST STAND-IN, UNVERIFIED in game).
    /// Knockback displacement respects `CollisionWorld` wall slides and decays cleanly during [`Self::step_with_collision`].
    pub fn apply_knockback_impulse(&mut self, target_id: u64, impulse_vel_uu_s: [f64; 3]) -> bool {
        if !impulse_vel_uu_s.iter().all(|c| c.is_finite()) {
            return false;
        }
        let mag_sq = impulse_vel_uu_s[0] * impulse_vel_uu_s[0]
            + impulse_vel_uu_s[1] * impulse_vel_uu_s[1]
            + impulse_vel_uu_s[2] * impulse_vel_uu_s[2];
        if !mag_sq.is_finite() || mag_sq <= 1e-6 {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&target_id) else {
            return false;
        };
        if !enemy.is_alive() || enemy.is_phaselocked() {
            return false;
        }
        let mut vx = enemy.knockback_velocity_uu_s[0] + impulse_vel_uu_s[0];
        let mut vy = enemy.knockback_velocity_uu_s[1] + impulse_vel_uu_s[1];
        let h_speed = sqrt_f64(vx * vx + vy * vy);
        if h_speed > MAX_KNOCKBACK_SPEED_UU_S {
            let scale = MAX_KNOCKBACK_SPEED_UU_S / h_speed;
            vx *= scale;
            vy *= scale;
        }
        enemy.knockback_velocity_uu_s[0] = vx;
        enemy.knockback_velocity_uu_s[1] = vy;
        if impulse_vel_uu_s[2] > 0.0 {
            if !enemy.airborne {
                enemy.grounded_z = enemy.location[2];
            }
            let vz = (enemy.vertical_velocity_uu_s + impulse_vel_uu_s[2]).min(MAX_KNOCKBACK_UP_SPEED_UU_S);
            enemy.vertical_velocity_uu_s = vz;
            enemy.knockback_velocity_uu_s[2] = vz;
            enemy.airborne = true;
        }
        enemy.provoked = true;
        true
    }

    /// Imparts a radial outward knockback velocity impulse with linear distance falloff to all alive,
    /// non-phaselocked enemies within `radius_uu` of `origin` (HOST STAND-IN, UNVERIFIED in game).
    /// Returns the deterministic ascending list of affected entity IDs.
    pub fn apply_radial_knockback(
        &mut self,
        origin: [f64; 3],
        radius_uu: f64,
        max_speed_uu_s: f64,
    ) -> Vec<u64> {
        if !origin.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !max_speed_uu_s.is_finite()
            || max_speed_uu_s <= 0.0
        {
            return Vec::new();
        }
        let targets: Vec<(u64, [f64; 3])> = self
            .enemies
            .iter()
            .filter_map(|(&id, enemy)| {
                if !enemy.is_alive() || enemy.is_phaselocked() || !enemy.location.iter().all(|c| c.is_finite()) {
                    return None;
                }
                let dist = dist_3d(enemy.location, origin);
                if !dist.is_finite() || dist >= radius_uu {
                    return None;
                }
                let falloff = (1.0 - dist / radius_uu).clamp(0.0, 1.0);
                if falloff <= 1e-4 {
                    return None;
                }
                let dx = enemy.location[0] - origin[0];
                let dy = enemy.location[1] - origin[1];
                let dxy = sqrt_f64(dx * dx + dy * dy);
                let (ux, uy) = if dxy > 1e-6 { (dx / dxy, dy / dxy) } else { (1.0, 0.0) };
                let horiz = max_speed_uu_s * falloff;
                let up = (horiz * 0.30).min(360.0);
                Some((id, [ux * horiz, uy * horiz, up]))
            })
            .collect();

        let mut affected = Vec::with_capacity(targets.len());
        for (id, impulse) in targets {
            if self.apply_knockback_impulse(id, impulse) {
                affected.push(id);
            }
        }
        affected
    }

    /// Advances den proximity activation/respawn, elemental DoT ticks, shield recharge, and enemy combat AI by
    /// `dt_sec` seconds for the player at `player_location` without world collision geometry.
    ///
    /// Forwards to [`Self::step_with_collision`] with `collision = None` so existing callers remain unchanged.
    pub fn step(&mut self, player_location: [f64; 3], dt_sec: f32) -> WorldEncounterStepReport {
        self.step_with_collision(player_location, dt_sec, None)
    }

    /// Advances den proximity activation/respawn, elemental DoT ticks, shield recharge, Phaselock lift/freeze,
    /// decaying knockback, LOS-gated combat AI, parabolic Bullymong boulders, and swept wall-sliding / floor-snapping
    /// locomotion by `dt_sec` seconds for the player at `player_location` (HOST STAND-IN, UNVERIFIED in game).
    ///
    /// Ignores non-finite coordinates or non-positive/non-finite `dt_sec` without mutating state, and clamps
    /// finite `dt_sec` to `5.0` seconds (`UNVERIFIED` host guardrail) to prevent teleportation or overflow on
    /// frame hitches.
    pub fn step_with_collision(
        &mut self,
        player_location: [f64; 3],
        dt_sec: f32,
        collision: Option<&CollisionWorld>,
    ) -> WorldEncounterStepReport {
        const MAX_ENCOUNTER_STEP_DT_SEC: f32 = 5.0;
        let mut report = WorldEncounterStepReport::default();
        if !dt_sec.is_finite() || dt_sec <= 0.0 || !player_location.iter().all(|c| c.is_finite()) {
            return report;
        }
        let dt_sec = dt_sec.min(MAX_ENCOUNTER_STEP_DT_SEC);
        if !self.pending_sfx_events.is_empty() {
            report.world_sfx_events.extend(self.pending_sfx_events.drain(..));
        }

        // Advance death-collapse animation clock on all defeated corpses so `Death` clips animate
        // smoothly instead of freezing at `0.0` (Wave G2-1; **UNVERIFIED**).
        for enemy in self.enemies.values_mut() {
            if !enemy.is_alive() {
                enemy.death_elapsed_sec = (enemy.death_elapsed_sec + dt_sec).min(30.0);
            }
        }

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

            let (enabled, activated_once, ready_to_respawn) = {
                let Some(ds) = self.den_states.get_mut(&spawn_id) else {
                    continue;
                };
                if !ds.enabled {
                    (false, ds.activated_once, false)
                } else if !ds.activated_once {
                    (true, false, false)
                } else if respawn_delay > 0.0 {
                    ds.respawn_timer_sec += dt_sec;
                    (true, true, ds.respawn_timer_sec >= respawn_delay)
                } else {
                    (true, true, false)
                }
            };

            let should_spawn =
                enabled && dist_to_den <= self.activation_range_uu && (!activated_once || ready_to_respawn);
            if should_spawn {
                let spawned = self.spawn_from_den(den_idx, collision);
                report.spawned_ids.extend(spawned);
            }
        }

        // 1b. Dead corpse vertical settling: dead enemies never slide horizontally, turn yaw, or attack.
        let settling_dead_ids: Vec<u64> = self
            .enemies
            .iter()
            .filter_map(|(&id, e)| {
                (!e.is_alive() && matches!(e.combat_action, EnemyCombatAction::CorpseSettling { .. })).then_some(id)
            })
            .collect();
        let dt_f64 = f64::from(dt_sec);
        for id in settling_dead_ids {
            let Some(mut dead) = self.enemies.get(&id).cloned() else {
                continue;
            };
            let shape = dead.collision_shape();
            dead.knockback_velocity_uu_s = [0.0; 3];
            dead.burst_shots_remaining = 0;
            dead.burst_shot_timer_sec = 0.0;
            dead.stagger_remaining_sec = 0.0;
            let rem_settle = match dead.combat_action {
                EnemyCombatAction::CorpseSettling { remaining_sec } => (remaining_sec - dt_sec).max(0.0),
                _ => 0.0,
            };
            let mut vz = dead.vertical_velocity_uu_s.min(0.0);
            let mut landed = false;
            let mut rem = dt_f64;
            while rem > 1e-9 {
                let sub = rem.min(0.05);
                rem -= sub;
                vz = (vz - AI_GRAVITY_UU_S2 * sub).max(-AI_TERMINAL_FALL_SPEED_UU_S);
                let dz = vz * sub;
                if let Some(world) = collision {
                    let target = [dead.location[0], dead.location[1], dead.location[2] + dz];
                    let hit = world.trace(&shape, dead.location, target);
                    if !hit.start_solid && hit.blocked() {
                        dead.location = hit.end;
                        if hit.normal[2] >= AI_WALKABLE_FLOOR_Z {
                            vz = 0.0;
                            dead.grounded_z = dead.location[2];
                            landed = true;
                            break;
                        }
                    } else if !hit.start_solid {
                        dead.location = hit.end;
                        if dead.location[2] <= dead.grounded_z
                            && probe_walkable_floor_z(
                                world,
                                dead.location,
                                shape.half_height(),
                                16.0,
                                AI_GROUND_RECOVERY_DOWN_UU,
                            )
                            .is_none()
                        {
                            dead.location[2] = dead.grounded_z;
                            vz = 0.0;
                            landed = true;
                            break;
                        }
                    } else {
                        vz = 0.0;
                        landed = true;
                        break;
                    }
                } else {
                    dead.location[2] += dz;
                    if dead.location[2] <= dead.grounded_z {
                        dead.location[2] = dead.grounded_z;
                        vz = 0.0;
                        landed = true;
                        break;
                    }
                }
            }
            if landed || rem_settle <= 0.0 {
                if !landed && dead.location[2] > dead.grounded_z {
                    dead.location[2] = dead.grounded_z;
                }
                dead.vertical_velocity_uu_s = 0.0;
                dead.airborne = false;
                dead.combat_action = EnemyCombatAction::CorpseSettled;
            } else {
                dead.vertical_velocity_uu_s = vz;
                dead.airborne = true;
                dead.combat_action = EnemyCombatAction::CorpseSettling { remaining_sec: rem_settle };
            }
            if dead.location.iter().all(|c| c.is_finite()) {
                self.enemies.insert(id, dead);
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
                    if outcome.total_damage > 0.0
                        && let Some(e) = self.enemies.get(&id)
                    {
                        report.dot_ticks.push((
                            id,
                            [
                                e.location[0] as f32,
                                e.location[1] as f32,
                                (e.location[2] + 44.0) as f32,
                            ],
                            kind,
                            outcome.total_damage,
                        ));
                    }
                    if let Some(loot) = outcome.loot.clone() {
                        report.xp_awarded = report.xp_awarded.saturating_add(loot.xp_awarded);
                        report.loot_explosions.push(loot);
                    }
                    if outcome.killed {
                        if let Some(dead_enemy) = self.enemies.get(&id) {
                            report.dot_killed.push((
                                id,
                                dead_enemy.archetype,
                                dead_enemy.location,
                                outcome.loot,
                            ));
                        }
                        break;
                    }
                }
            }
            if !self.pending_sfx_events.is_empty() {
                report.world_sfx_events.extend(self.pending_sfx_events.drain(..));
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

        // 3. Phaselock freeze/lift, knockback integration, LOS-gated AI state machine, locomotion & grounding.
        // Precompute which encounter tags have a defeated Bewm so Boom only dismounts for his own encounter
        // (never prematurely dismounting from an unrelated encounter elsewhere in the world).
        let defeated_bewm_tags: DetSet<Option<String>> = self
            .enemies
            .values()
            .filter(|e| {
                !e.is_alive()
                    && (e.subtype == FirstHourEnemySubtype::BewmGrenadier
                        || e.inferred_boss_member_id() == Some("bewm"))
            })
            .map(|e| e.encounter_tag.as_deref().map(str::to_ascii_lowercase))
            .collect();
        // Precompute Bullymong pack positions & adult leap/boulder telegraph flags for pack flanking + separation (`UNVERIFIED`).
        let bullymong_pack_snapshot: Vec<(u64, WorldEnemyKind, [f64; 3], bool)> = self
            .enemies
            .values()
            .filter(|e| e.is_alive() && e.is_bullymong_family())
            .map(|e| {
                let adult_telegraphing = matches!(
                    e.archetype,
                    WorldEnemyKind::BullymongAdult | WorldEnemyKind::BossKnuckleDragger
                ) && matches!(
                    e.combat_action,
                    EnemyCombatAction::LeapWindup { .. }
                        | EnemyCombatAction::Leaping { .. }
                        | EnemyCombatAction::ThrowRock { .. }
                );
                (e.entity_id, e.archetype, e.location, adult_telegraphing)
            })
            .collect();
        let player_eye = [
            player_location[0],
            player_location[1],
            player_location[2] + DEFAULT_EYE_HEIGHT,
        ];
        for &id in &ids {
            let Some(snapshot) = self.enemies.get(&id).cloned() else {
                continue;
            };
            if !snapshot.is_alive() {
                continue;
            }

            let shape = snapshot.collision_shape();
            let profile = snapshot.archetype.combat_profile();
            let mut next = snapshot;
            next.behavior_hooks.tick_cooldowns(dt_sec);
            next.anim_elapsed_sec = (next.anim_elapsed_sec + dt_sec) % 3600.0;
            let mut cd_rate = if next.enraged { 1.33 } else { 1.0 };
            if next.is_cryo_slowed() {
                let slow = next.cryo_slow_factor.clamp(0.0, 0.75);
                cd_rate *= 1.0 - slow;
            }
            next.attack_cooldown_sec = (next.attack_cooldown_sec - dt_sec * cd_rate).max(0.0);
            next.boulder_cooldown_sec = (next.boulder_cooldown_sec - dt_sec * cd_rate).max(0.0);
            next.leap_cooldown_sec = (next.leap_cooldown_sec - dt_sec * cd_rate).max(0.0);
            next.boom_cannon_cooldown_sec = (next.boom_cannon_cooldown_sec - dt_sec * cd_rate).max(0.0);
            next.grenade_cooldown_sec = (next.grenade_cooldown_sec - dt_sec * cd_rate).max(0.0);
            next.stagger_immunity_sec = (next.stagger_immunity_sec - dt_sec).max(0.0);
            next.leash_reaggro_grace_sec = (next.leash_reaggro_grace_sec - dt_sec).max(0.0);
            if let Some(ref mut ts) = next.technical_state {
                ts.mg_burst_cooldown_sec = (ts.mg_burst_cooldown_sec - dt_sec * cd_rate).max(0.0);
                ts.volley_cooldown_sec = (ts.volley_cooldown_sec - dt_sec * cd_rate).max(0.0);
            }
            // Boom Big Bertha dismount triggers: same-encounter Bewm defeated OR close turret pressure while damaged (`UNVERIFIED`).
            if next.boom_turret_mounted && next.subtype == FirstHourEnemySubtype::BoomTurret {
                let d_player = dist_3d(next.location, player_location);
                let encounter_key = next.encounter_tag.as_deref().map(str::to_ascii_lowercase);
                let bewm_defeated_in_encounter = defeated_bewm_tags.contains(&encounter_key);
                if bewm_defeated_in_encounter {
                    next.boom_turret_mounted = false;
                    next.subtype = FirstHourEnemySubtype::BoomOnFoot;
                    next.boom_dismount_reason = Some(BoomDismountReason::BewmDefeated);
                    if matches!(next.combat_action, EnemyCombatAction::CannonTelegraph { .. }) {
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else if d_player <= 260.0 && next.health_fraction() < 0.85 {
                    next.boom_turret_mounted = false;
                    next.subtype = FirstHourEnemySubtype::BoomOnFoot;
                    next.boom_dismount_reason = Some(BoomDismountReason::CloseRangePressure);
                    if matches!(next.combat_action, EnemyCombatAction::CannonTelegraph { .. }) {
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                }
            }
            // Captain Flynt Flame Cloak phase & cooldown vulnerability timer progression (`UNVERIFIED`).
            let flynt_base_attack_dmg = next.attack_damage();
            if let Some(ref mut fs) = next.flynt_state {
                fs.charge_shockwave_cooldown_sec = (fs.charge_shockwave_cooldown_sec - dt_sec).max(0.0);
                if next.state != WorldEnemyAiState::Idle && next.state != WorldEnemyAiState::LeashReturn {
                    fs.engaged_sec += dt_sec;
                }
                match fs.phase {
                    FlyntPhase::FlameCloakActive => {
                        fs.cloak_remaining_sec = (fs.cloak_remaining_sec - dt_sec).max(0.0);
                        // Active incendiary DoT aura hurts players standing too close (`<= 260 uu`; `UNVERIFIED`).
                        let aura_dist = dist_3d(next.location, player_location);
                        if aura_dist <= FLYNT_FLAME_AURA_RADIUS_UU {
                            fs.aura_tick_accum_sec += dt_sec;
                            if fs.aura_tick_accum_sec >= FLYNT_FLAME_AURA_TICK_SEC {
                                fs.aura_tick_accum_sec -= FLYNT_FLAME_AURA_TICK_SEC;
                                let aura_dmg = (flynt_base_attack_dmg * 0.30).max(6.0);
                                report.player_melee_damage += aura_dmg;
                                report.melee_hits.push(EnemyMeleeHit {
                                    attacker_id: next.entity_id,
                                    archetype: next.archetype,
                                    origin: [
                                        next.location[0] as f32,
                                        next.location[1] as f32,
                                        next.location[2] as f32,
                                    ],
                                    damage: aura_dmg,
                                    element: Some(ElementalDotKind::Fire),
                                });
                            }
                        } else {
                            fs.aura_tick_accum_sec = 0.0;
                        }
                        if fs.cloak_remaining_sec <= 0.0 {
                            fs.phase = FlyntPhase::FlameCloakCooldownVulnerable;
                            fs.cloak_cooldown_sec = FLYNT_FLAME_CLOAK_COOLDOWN_SEC;
                            fs.aura_tick_accum_sec = 0.0;
                            if matches!(next.combat_action, EnemyCombatAction::FlameCloakCharge { .. }) {
                                next.combat_action = EnemyCombatAction::Approaching;
                            }
                        }
                    }
                    FlyntPhase::FlameCloakCooldownVulnerable => {
                        fs.cloak_cooldown_sec = (fs.cloak_cooldown_sec - dt_sec).max(0.0);
                        if fs.cloak_cooldown_sec <= 0.0 {
                            fs.phase = FlyntPhase::NormalCombat;
                        }
                    }
                    FlyntPhase::PerchIntro | FlyntPhase::NormalCombat => {}
                }
            }
            if next.cryo_slow_remaining_sec > 0.0 {
                next.cryo_slow_remaining_sec = (next.cryo_slow_remaining_sec - dt_sec).max(0.0);
                if next.cryo_slow_remaining_sec <= 0.0 {
                    next.cryo_slow_factor = 0.0;
                }
            }
            if !next.is_boss
                && profile.injured_health_pct > 0.0
                && next.health_fraction() <= profile.injured_health_pct
            {
                next.injured_crawl = true;
            }

            // 3a. Active Phaselock: freeze attacks & horizontal locomotion, smoothly lift enemy, skip floor snap.
            if next.phaselock_remaining_sec > 0.0 {
                next.phaselock_remaining_sec -= dt_sec;
                next.phaselock_elapsed_sec += dt_sec;
                if next.phaselock_remaining_sec > 0.0 {
                    let u = (f64::from(next.phaselock_elapsed_sec) / f64::from(PHASELOCK_LIFT_RISE_DURATION_SEC))
                        .clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - u) * (1.0 - u);
                    let desired_z = next.phaselock_base_z + next.phaselock_hover_lift_uu * ease;
                    if let Some(world) = collision {
                        let start = ensure_enemy_floor_clearance(world, &shape, next.location);
                        let lift_target = [start[0], start[1], desired_z];
                        let up_hit = world.trace(&shape, start, lift_target);
                        if !up_hit.start_solid && up_hit.end[2].is_finite() {
                            next.location = up_hit.end;
                        }
                    } else {
                        next.location[2] = desired_z;
                    }
                    next.knockback_velocity_uu_s = [0.0; 3];
                    next.vertical_velocity_uu_s = 0.0;
                    next.airborne = false;
                    next.stagger_remaining_sec = 0.0;
                    next.burst_shots_remaining = 0;
                    next.burst_shot_timer_sec = 0.0;
                    next.combat_action = EnemyCombatAction::Phaselocked;
                    if next.location.iter().all(|c| c.is_finite()) && next.yaw_deg.is_finite() {
                        self.enemies.insert(id, next);
                    }
                    continue;
                }
                // Phaselock expired on this tick: release to gravity & floor grounding.
                next.phaselock_remaining_sec = 0.0;
                next.phaselock_elapsed_sec = 0.0;
                next.phaselock_hover_lift_uu = 0.0;
                next.grounded_z = next.phaselock_base_z;
                if next.location[2] > next.phaselock_base_z + 1e-3 {
                    next.airborne = true;
                }
                next.combat_action = EnemyCombatAction::Approaching;
                next.cover_peeking = true;
                next.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
            }

            // Ensure non-embedded start on floor brushes before horizontal traces when collision is supplied.
            if let Some(world) = collision
                && !next.airborne
            {
                next.location = ensure_enemy_floor_clearance(world, &shape, next.location);
            }

            // 3b. Decaying horizontal knockback integration (respects wall collision).
            let kb_horiz_speed = sqrt_f64(
                next.knockback_velocity_uu_s[0] * next.knockback_velocity_uu_s[0]
                    + next.knockback_velocity_uu_s[1] * next.knockback_velocity_uu_s[1],
            );
            let knockback_staggered = kb_horiz_speed > 60.0;
            if kb_horiz_speed > 1e-6 {
                let mut kb_vx = next.knockback_velocity_uu_s[0];
                let mut kb_vy = next.knockback_velocity_uu_s[1];
                let mut rem = dt_f64;
                let mut disp = [0.0f64; 2];
                while rem > 1e-9 {
                    let sub = rem.min(0.05);
                    rem -= sub;
                    disp[0] += kb_vx * sub;
                    disp[1] += kb_vy * sub;
                    let damp = (1.0 - KNOCKBACK_HORIZONTAL_DECAY_RATE * sub).max(0.0);
                    kb_vx *= damp;
                    kb_vy *= damp;
                }
                let post_speed = sqrt_f64(kb_vx * kb_vx + kb_vy * kb_vy);
                if post_speed < KNOCKBACK_STOP_SPEED_UU_S {
                    kb_vx = 0.0;
                    kb_vy = 0.0;
                }
                if let Some(world) = collision {
                    let (moved, hit_wall) = move_enemy_horizontal_with_slide(world, &shape, next.location, disp);
                    next.location = moved;
                    if hit_wall {
                        kb_vx *= 0.25;
                        kb_vy *= 0.25;
                    }
                } else {
                    next.location[0] += disp[0];
                    next.location[1] += disp[1];
                }
                next.knockback_velocity_uu_s[0] = kb_vx;
                next.knockback_velocity_uu_s[1] = kb_vy;
            }

            // 3c. Evaluate eye-to-eye LOS against CollisionWorld (when provided) and den forget timer.
            let has_los = match collision {
                Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                None => true,
            };
            next.has_los_to_player = has_los;
            if has_los {
                next.last_known_player_pos = Some(player_location);
                next.time_since_los_sec = 0.0;
            } else if !matches!(next.state, WorldEnemyAiState::Idle | WorldEnemyAiState::LeashReturn) {
                next.time_since_los_sec += dt_sec;
            }

            let dist_player = dist_3d(next.location, player_location);
            let dist_home = dist_3d(next.location, next.home_location);
            let (eng_forget, prov_forget) = next.den_forget_times_sec();
            let forget_limit = if next.provoked { prov_forget } else { eng_forget };
            let los_forgotten = !matches!(next.state, WorldEnemyAiState::Idle | WorldEnemyAiState::LeashReturn)
                && !has_los
                && next.time_since_los_sec >= forget_limit
                && !matches!(next.combat_action, EnemyCombatAction::Leaping { .. });

            let effective_leash_uu = next
                .leash_range_override_uu
                .unwrap_or(self.leash_range_uu)
                .clamp(300.0, 20_000.0);
            if dist_home > effective_leash_uu
                || (next.state != WorldEnemyAiState::Idle && dist_player > effective_leash_uu)
                || los_forgotten
            {
                next.state = WorldEnemyAiState::LeashReturn;
                next.combat_action = EnemyCombatAction::Leashing;
                next.burst_shots_remaining = 0;
                next.burst_shot_timer_sec = 0.0;
            }

            // 3d. AI state transitions, stagger/leap/windup/burst combat actions & swept locomotion.
            let mut skip_default_gravity = false;
            if !knockback_staggered {
                if next.state == WorldEnemyAiState::LeashReturn {
                    let speed = next.effective_move_speed_uu() * 1.15;
                    let horiz_home = dist_2d(next.location, next.home_location);
                    let reached = if collision.is_some() {
                        horiz_home <= 48.0 && (next.location[2] - next.home_location[2]).abs() <= 180.0
                    } else {
                        let step_dist = (speed * dt_f64).min(dist_home);
                        dist_home <= 48.0 || step_dist >= dist_home - 1e-3
                    };
                    if reached {
                        next.location = next.home_location;
                        next.state = WorldEnemyAiState::Idle;
                        next.combat_action = EnemyCombatAction::Idle;
                        next.hp = next.max_hp;
                        next.shield = next.max_shield;
                        next.shield_recharge_delay_sec = 0.0;
                        next.active_dots.clear();
                        next.provoked = false;
                        next.last_known_player_pos = None;
                        next.time_since_los_sec = 0.0;
                        next.injured_crawl = false;
                        next.burst_shots_remaining = 0;
                        next.burst_shot_timer_sec = 0.0;
                        next.stagger_remaining_sec = 0.0;
                        next.cryo_slow_remaining_sec = 0.0;
                        next.cryo_slow_factor = 0.0;
                        next.cover_peeking = true;
                        next.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
                        next.leash_reaggro_grace_sec = LEASH_REAGGRO_GRACE_SEC;
                        next.patrol_wait_sec = 0.0;
                    } else if let Some(world) = collision {
                        let step_dist = (speed * dt_f64).min(horiz_home);
                        if let Some((ux, uy)) = unit_dir_2d(next.location, next.home_location) {
                            let (moved, _) = move_enemy_horizontal_with_slide(
                                world,
                                &shape,
                                next.location,
                                [ux * step_dist, uy * step_dist],
                            );
                            next.location = moved;
                            next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        }
                        next.combat_action = EnemyCombatAction::Leashing;
                    } else if let Some((ux, uy)) = unit_dir_2d(next.location, next.home_location) {
                        let step_dist = (speed * dt_f64).min(horiz_home);
                        next.location = [
                            next.location[0] + ux * step_dist,
                            next.location[1] + uy * step_dist,
                            next.grounded_z,
                        ];
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        next.combat_action = EnemyCombatAction::Leashing;
                    }
                } else if next.stagger_remaining_sec > 0.0 {
                    // Active stagger / flinch interrupt: hold voluntary movement & attacks until recovery ends.
                    next.stagger_remaining_sec = (next.stagger_remaining_sec - dt_sec).max(0.0);
                    if next.stagger_remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::Staggered {
                            remaining_sec: next.stagger_remaining_sec,
                        };
                    } else {
                        next.combat_action = EnemyCombatAction::Approaching;
                        next.cover_peeking = true;
                        next.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
                    }
                } else if let EnemyCombatAction::LeapWindup {
                    mut remaining_sec,
                    target,
                } = next.combat_action
                {
                    if next.injured_crawl {
                        next.combat_action = EnemyCombatAction::Approaching;
                    } else {
                        if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                            next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        }
                        remaining_sec -= dt_sec;
                        if remaining_sec > 0.0 {
                            next.combat_action = EnemyCombatAction::LeapWindup { remaining_sec, target };
                        } else if let Some(raw_arc) = solve_bl2_fixed_speed_arc(
                            next.location,
                            target,
                            profile.leap_speed_uu_s,
                            profile.leap_angle_pct,
                        ) {
                            let (bounded_vel, bounded_g, bounded_t) =
                                clamp_leap_arc_to_physical_bounds(next.location, target, raw_arc);
                            let start_z = next.location[2];
                            next.grounded_z = start_z;
                            next.airborne = true;
                            next.vertical_velocity_uu_s = bounded_vel[2];
                            next.combat_action = EnemyCombatAction::Leaping {
                                remaining_flight_sec: bounded_t,
                                velocity_uu_s: bounded_vel,
                                gravity_uu_s2: bounded_g,
                                start_z,
                                elapsed_flight_sec: 0.0,
                            };
                            skip_default_gravity = true;
                        } else {
                            next.combat_action = EnemyCombatAction::Approaching;
                            next.leap_cooldown_sec = profile.leap_cooldown_sec;
                        }
                    }
                } else if let EnemyCombatAction::Leaping {
                    mut remaining_flight_sec,
                    mut velocity_uu_s,
                    gravity_uu_s2,
                    start_z,
                    mut elapsed_flight_sec,
                } = next.combat_action
                {
                    skip_default_gravity = true;
                    let eff_g = gravity_uu_s2.max(AI_GRAVITY_UU_S2);
                    let max_leap_z = start_z + MAX_BULLYMONG_LEAP_APEX_UU;
                    let mut landed = false;
                    let mut timed_out = false;
                    let mut rem = dt_f64;
                    while rem > 1e-9 {
                        let sub = rem.min(0.05);
                        rem -= sub;
                        remaining_flight_sec -= sub as f32;
                        elapsed_flight_sec += sub as f32;
                        let dx = velocity_uu_s[0] * sub;
                        let dy = velocity_uu_s[1] * sub;
                        if let Some(world) = collision {
                            // Pure horizontal airborne sweep (no stair step-up or ramp-boost lifting Z
                            // past the leap's physical apex cap!).
                            let h_target = [next.location[0] + dx, next.location[1] + dy, next.location[2]];
                            let h_hit = world.trace(&shape, next.location, h_target);
                            if !h_hit.start_solid {
                                next.location = h_hit.end;
                                if h_hit.blocked() {
                                    if h_hit.normal[2] >= AI_WALKABLE_FLOOR_Z && velocity_uu_s[2] <= 0.0 {
                                        landed = true;
                                        break;
                                    }
                                    velocity_uu_s[0] *= 0.25;
                                    velocity_uu_s[1] *= 0.25;
                                }
                            } else {
                                velocity_uu_s[0] *= 0.25;
                                velocity_uu_s[1] *= 0.25;
                            }
                        } else {
                            next.location[0] += dx;
                            next.location[1] += dy;
                        }
                        let mut dz = velocity_uu_s[2] * sub - 0.5 * eff_g * sub * sub;
                        velocity_uu_s[2] =
                            (velocity_uu_s[2] - eff_g * sub).max(-AI_TERMINAL_FALL_SPEED_UU_S);
                        // Strict physical apex cap (`<= MAX_BULLYMONG_LEAP_APEX_UU` above launch floor).
                        if next.location[2] + dz > max_leap_z {
                            dz = (max_leap_z - next.location[2]).max(0.0);
                            velocity_uu_s[2] = velocity_uu_s[2].min(0.0);
                        }
                        if let Some(world) = collision {
                            let z_target = [next.location[0], next.location[1], next.location[2] + dz];
                            let hit = world.trace(&shape, next.location, z_target);
                            if !hit.start_solid && hit.blocked() {
                                next.location = hit.end;
                                if dz <= 0.0 && hit.normal[2] >= AI_WALKABLE_FLOOR_Z {
                                    landed = true;
                                    break;
                                } else if dz > 0.0 {
                                    // Swept ceiling hit: kill upward velocity so gravity pulls pawn straight down.
                                    velocity_uu_s[2] = 0.0;
                                }
                            } else if !hit.start_solid {
                                next.location = hit.end;
                                if velocity_uu_s[2] <= 0.0
                                    && next.location[2] <= next.grounded_z
                                    && probe_walkable_floor_z(
                                        world,
                                        next.location,
                                        shape.half_height(),
                                        16.0,
                                        AI_GROUND_RECOVERY_DOWN_UU,
                                    )
                                    .is_none()
                                {
                                    next.location[2] = next.grounded_z;
                                    landed = true;
                                    break;
                                }
                            }
                        } else {
                            next.location[2] += dz;
                            if velocity_uu_s[2] <= 0.0 && next.location[2] <= next.grounded_z {
                                next.location[2] = next.grounded_z;
                                landed = true;
                                break;
                            }
                        }
                        if elapsed_flight_sec >= MAX_BULLYMONG_LEAP_AIRBORNE_SEC || remaining_flight_sec <= -0.35 {
                            timed_out = true;
                            landed = true;
                            break;
                        }
                    }

                    if landed {
                        // NEVER freeze in mid-air on wall-hit or timeout: sweep cleanly onto the walkable floor!
                        if let Some(world) = collision {
                            if let Some(snapped) = snap_grounded_enemy_to_floor(world, &shape, next.location) {
                                next.location = snapped;
                            } else if timed_out {
                                next.location =
                                    ground_after_leap_timeout(world, &shape, next.location, next.grounded_z);
                            } else {
                                next.location = ground_spawn_point(world, &shape, next.location);
                            }
                        } else {
                            next.location[2] = next.grounded_z;
                        }
                        next.airborne = false;
                        next.vertical_velocity_uu_s = 0.0;
                        next.grounded_z = next.location[2];
                        next.leap_cooldown_sec = profile.leap_cooldown_sec;
                        next.attack_cooldown_sec = next.attack_cooldown_sec.max(profile.melee_recovery_sec);
                        next.combat_action = EnemyCombatAction::MeleeRecovery {
                            remaining_sec: BL2_BULLYMONG_LEAP_LAND_RECOVERY_SEC,
                        };
                        if next.is_bullymong_family() {
                            report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                event_name: "Ak_Play_Mon_BMong_Double_Pound_01",
                                position_uu: [
                                    next.location[0] as f32,
                                    next.location[1] as f32,
                                    next.location[2] as f32,
                                ],
                                gain: if next.is_boss { 0.94 } else { 0.82 },
                                max_distance_uu: 2_800.0,
                            });
                        }
                        let post_los = match collision {
                            Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                            None => true,
                        };
                        next.has_los_to_player = post_los;
                        // Cooked `MeleeDef_PrimalBeast_RadiusLeap`: 320 uu radius centered 200 uu ahead, height 192 uu.
                        let yaw_rad = f64::from(next.yaw_deg) * (std::f64::consts::PI / 180.0);
                        let slam_center = [
                            next.location[0] + cos_f64(yaw_rad) * 200.0,
                            next.location[1] + sin_f64(yaw_rad) * 200.0,
                            next.location[2],
                        ];
                        let in_slam_xy = dist_2d(slam_center, player_location)
                            <= BL2_BULLYMONG_LEAP_LANDING_RADIUS_UU
                            || dist_2d(next.location, player_location) <= BL2_BULLYMONG_LEAP_LANDING_RADIUS_UU;
                        let in_slam_z = (player_location[2] - next.location[2]).abs() <= 192.0;
                        if post_los && in_slam_xy && in_slam_z {
                            let dmg = next.attack_damage();
                            let elem = next.archetype.attack_element();
                            report.player_melee_damage += dmg;
                            report.melee_hits.push(EnemyMeleeHit {
                                attacker_id: next.entity_id,
                                archetype: next.archetype,
                                origin: [next.location[0] as f32, next.location[1] as f32, next.location[2] as f32],
                                damage: dmg,
                                element: elem,
                            });
                        }
                    } else {
                        next.vertical_velocity_uu_s = velocity_uu_s[2];
                        next.combat_action = EnemyCombatAction::Leaping {
                            remaining_flight_sec,
                            velocity_uu_s,
                            gravity_uu_s2: eff_g,
                            start_z,
                            elapsed_flight_sec,
                        };
                    }
                } else if let EnemyCombatAction::ThrowRock {
                    mut elapsed_sec,
                    release_sec,
                    total_sec,
                    mut released,
                    mut target,
                } = next.combat_action
                {
                    // Animation-driven rock throw: play wind-up (`0..release_sec`), release boulder at the exact
                    // release frame from the raised hand/forearm world position, and finish follow-through.
                    if !released {
                        target = player_location;
                        if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                            next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        }
                    }
                    elapsed_sec += dt_sec;
                    if !released && elapsed_sec + 1e-4 >= release_sec {
                        released = true;
                        let eye = next.eye_location();
                        let raw_hand = next.hand_throw_origin();
                        let hand_origin = if let Some(world) = collision {
                            let hand_hit = world.trace(&AI_LOS_PROBE_SHAPE, eye, raw_hand);
                            if hand_hit.start_solid || hand_hit.blocked() {
                                hand_hit.end
                            } else {
                                raw_hand
                            }
                        } else {
                            raw_hand
                        };
                        let release_los = match collision {
                            Some(world) => {
                                has_line_of_sight_world(world, eye, player_eye)
                                    || has_line_of_sight_world(world, hand_origin, player_eye)
                            }
                            None => true,
                        };
                        next.has_los_to_player = release_los;
                        if release_los {
                            let aim_target = [target[0], target[1], target[2] + 48.0];
                            if let Some((vel, flight_t)) = solve_ballistic_velocity(
                                hand_origin,
                                aim_target,
                                f64::from(BOULDER_NOMINAL_SPEED_UU_S),
                                f64::from(BOULDER_GRAVITY_UU_S2),
                            ) {
                                let launch_speed =
                                    sqrt_f64(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
                                if launch_speed.is_finite() && launch_speed > 1e-3 {
                                    report.projectiles.push(EnemyProjectileShot {
                                        attacker_id: next.entity_id,
                                        origin: [
                                            hand_origin[0] as f32,
                                            hand_origin[1] as f32,
                                            hand_origin[2] as f32,
                                        ],
                                        direction: [
                                            (vel[0] / launch_speed) as f32,
                                            (vel[1] / launch_speed) as f32,
                                            (vel[2] / launch_speed) as f32,
                                        ],
                                        speed_uu: launch_speed as f32,
                                        initial_velocity: [vel[0] as f32, vel[1] as f32, vel[2] as f32],
                                        gravity_uu_s2: BOULDER_GRAVITY_UU_S2,
                                        flight_time_sec: flight_t as f32,
                                        is_ballistic: true,
                                        damage: (next.attack_damage() * 0.85).max(4.0),
                                        element: next.archetype.attack_element(),
                                        projectile_kind: EnemyProjectileKind::ThrownBoulder,
                                        blast_radius_uu: 110.0,
                                        knockback_speed_uu_s: 260.0,
                                        fuse_time_sec: 0.0,
                                        mirv_child_count: 0,
                                    });
                                }
                            }
                        }
                        next.boulder_cooldown_sec = next.archetype.boulder_cooldown_sec();
                    }
                    if elapsed_sec + 1e-4 >= total_sec {
                        next.combat_action = EnemyCombatAction::Approaching;
                    } else {
                        next.combat_action = EnemyCombatAction::ThrowRock {
                            elapsed_sec,
                            release_sec,
                            total_sec,
                            released,
                            target,
                        };
                    }
                } else if let EnemyCombatAction::CannonTelegraph {
                    mut remaining_sec,
                    total_sec,
                    target,
                    blast_radius_uu,
                } = next.combat_action
                {
                    // Boom Big Bertha artillery telegraph windup -> fires arcing explosive shell (`UNVERIFIED`).
                    if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                    }
                    remaining_sec -= dt_sec;
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::CannonTelegraph {
                            remaining_sec,
                            total_sec,
                            target,
                            blast_radius_uu,
                        };
                    } else {
                        let muzzle = [next.location[0], next.location[1], next.location[2] + 92.0];
                        let aim_target = [target[0], target[1], target[2] + 24.0];
                        if let Some((vel, flight_t)) = solve_ballistic_velocity(
                            muzzle,
                            aim_target,
                            f64::from(BOOM_CANNON_SPEED_UU_S),
                            f64::from(BOOM_CANNON_GRAVITY_UU_S2),
                        ) {
                            let launch_speed =
                                sqrt_f64(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
                            if launch_speed.is_finite() && launch_speed > 1e-3 {
                                report.projectiles.push(EnemyProjectileShot {
                                    attacker_id: next.entity_id,
                                    origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                    direction: [
                                        (vel[0] / launch_speed) as f32,
                                        (vel[1] / launch_speed) as f32,
                                        (vel[2] / launch_speed) as f32,
                                    ],
                                    speed_uu: launch_speed as f32,
                                    initial_velocity: [vel[0] as f32, vel[1] as f32, vel[2] as f32],
                                    gravity_uu_s2: BOOM_CANNON_GRAVITY_UU_S2,
                                    flight_time_sec: flight_t as f32,
                                    is_ballistic: true,
                                    damage: (next.attack_damage() * 1.45).max(18.0),
                                    element: None,
                                    projectile_kind: EnemyProjectileKind::BigBerthaCannonShell,
                                    blast_radius_uu,
                                    knockback_speed_uu_s: BOOM_CANNON_KNOCKBACK_SPEED_UU_S,
                                    fuse_time_sec: 0.0,
                                    mirv_child_count: 0,
                                });
                            }
                        }
                        next.boom_cannon_cooldown_sec = BOOM_CANNON_COOLDOWN_SEC;
                        next.attack_cooldown_sec = BOOM_CANNON_COOLDOWN_SEC * 0.5;
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else if let EnemyCombatAction::GrenadeWindup {
                    mut remaining_sec,
                    total_sec,
                    target,
                    fuse_time_sec,
                    blast_radius_uu,
                } = next.combat_action
                {
                    // Bewm Bonus Package MIRV grenade throw telegraph -> lobs bouncing timed MIRV grenade (`UNVERIFIED`).
                    if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                    }
                    remaining_sec -= dt_sec;
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::GrenadeWindup {
                            remaining_sec,
                            total_sec,
                            target,
                            fuse_time_sec,
                            blast_radius_uu,
                        };
                    } else {
                        let throw_origin = next.hand_throw_origin();
                        let aim_target = [target[0], target[1], target[2] + 32.0];
                        if let Some((vel, flight_t)) = solve_ballistic_velocity(
                            throw_origin,
                            aim_target,
                            1_350.0,
                            800.0,
                        ) {
                            let launch_speed =
                                sqrt_f64(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
                            if launch_speed.is_finite() && launch_speed > 1e-3 {
                                report.projectiles.push(EnemyProjectileShot {
                                    attacker_id: next.entity_id,
                                    origin: [
                                        throw_origin[0] as f32,
                                        throw_origin[1] as f32,
                                        throw_origin[2] as f32,
                                    ],
                                    direction: [
                                        (vel[0] / launch_speed) as f32,
                                        (vel[1] / launch_speed) as f32,
                                        (vel[2] / launch_speed) as f32,
                                    ],
                                    speed_uu: launch_speed as f32,
                                    initial_velocity: [vel[0] as f32, vel[1] as f32, vel[2] as f32],
                                    gravity_uu_s2: 800.0,
                                    flight_time_sec: flight_t as f32,
                                    is_ballistic: true,
                                    damage: (next.attack_damage() * 1.25).max(16.0),
                                    element: None,
                                    projectile_kind: EnemyProjectileKind::BonusPackageGrenade,
                                    blast_radius_uu,
                                    knockback_speed_uu_s: 360.0,
                                    fuse_time_sec,
                                    mirv_child_count: BEWM_GRENADE_MIRV_CHILDREN,
                                });
                            }
                        }
                        next.grenade_cooldown_sec = BEWM_GRENADE_COOLDOWN_SEC;
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else if let EnemyCombatAction::FlameCloakCharge {
                    mut remaining_sec,
                    target: _,
                } = next.combat_action
                {
                    // Captain Flynt blazing Flame Cloak charge: sprints at player and unleashes fire melee shockwave (`UNVERIFIED`).
                    let charge_speed = next.effective_move_speed_uu();
                    if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        let horiz = dist_2d(next.location, player_location);
                        let stop_gap = 120.0;
                        if horiz > stop_gap {
                            let step_dist = (charge_speed * dt_f64).min(horiz - stop_gap);
                            if let Some(world) = collision {
                                let (moved, _) = move_enemy_horizontal_with_slide(
                                    world,
                                    &shape,
                                    next.location,
                                    [ux * step_dist, uy * step_dist],
                                );
                                next.location = moved;
                            } else {
                                next.location[0] += ux * step_dist;
                                next.location[1] += uy * step_dist;
                            }
                        }
                    }
                    let post_dist = dist_3d(next.location, player_location);
                    remaining_sec -= dt_sec;
                    let shock_ready = next
                        .flynt_state
                        .is_some_and(|fs| fs.charge_shockwave_cooldown_sec <= 0.0);
                    if post_dist <= FLYNT_SHOCKWAVE_RADIUS_UU && shock_ready {
                        let dmg = (next.attack_damage() * 1.35).max(20.0);
                        report.player_melee_damage += dmg;
                        report.melee_hits.push(EnemyMeleeHit {
                            attacker_id: next.entity_id,
                            archetype: next.archetype,
                            origin: [
                                next.location[0] as f32,
                                next.location[1] as f32,
                                next.location[2] as f32,
                            ],
                            damage: dmg,
                            element: Some(ElementalDotKind::Fire),
                        });
                        if let Some(ref mut fs) = next.flynt_state {
                            fs.charge_shockwave_cooldown_sec = 2.0;
                        }
                        next.combat_action = EnemyCombatAction::MeleeRecovery { remaining_sec: 0.40 };
                    } else if remaining_sec <= 0.0 || !next.is_flynt_flame_cloak_active() {
                        next.combat_action = EnemyCombatAction::Approaching;
                    } else {
                        next.combat_action = EnemyCombatAction::FlameCloakCharge {
                            remaining_sec,
                            target: player_location,
                        };
                    }
                } else if let EnemyCombatAction::TechnicalVolleyTelegraph {
                    mut remaining_sec,
                    total_sec,
                    target,
                    blast_radius_uu,
                } = next.combat_action
                {
                    // Three Horns Divide (`Ice_P`) Bandit Technical rocket volley telegraph -> transitions to VolleyFiring (`UNVERIFIED`).
                    if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                    }
                    remaining_sec -= dt_sec;
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::TechnicalVolleyTelegraph {
                            remaining_sec,
                            total_sec,
                            target,
                            blast_radius_uu,
                        };
                    } else {
                        if let Some(ref mut ts) = next.technical_state {
                            ts.phase = TechnicalRaiderPhase::VolleyFiring;
                            ts.rockets_remaining = TECHNICAL_ROCKET_VOLLEY_COUNT;
                            ts.rocket_interval_sec = 0.0;
                        }
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else if let EnemyCombatAction::TechnicalVulnerable { mut remaining_sec } = next.combat_action {
                    // Bandit Technical post-volley vulnerable overheat/reload window (`UNVERIFIED`).
                    remaining_sec -= dt_sec;
                    if let Some(ref mut ts) = next.technical_state {
                        ts.vulnerable_remaining_sec = remaining_sec.max(0.0);
                    }
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::TechnicalVulnerable { remaining_sec };
                    } else {
                        if let Some(ref mut ts) = next.technical_state {
                            ts.phase = TechnicalRaiderPhase::OrbitStrafe;
                            ts.vulnerable_remaining_sec = 0.0;
                        }
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else if let EnemyCombatAction::MeleeRecovery { mut remaining_sec } = next.combat_action {
                    if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                    }
                    remaining_sec -= dt_sec;
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::MeleeRecovery { remaining_sec };
                    } else {
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else {
                    match next.state {
                        WorldEnemyAiState::Dead | WorldEnemyAiState::LeashReturn => {}
                        WorldEnemyAiState::Idle => {
                            let edge_dist = (dist_player - shape.extent()[0]).max(0.0);
                            let eff_aggro = next.aggro_radius_uu(self.aggro_range_uu);
                            let grace_blocks_auto_aggro = next.leash_reaggro_grace_sec > 0.0 && !next.provoked;
                            let can_acquire = !grace_blocks_auto_aggro
                                && dist_player <= eff_aggro
                                && (has_los || next.provoked || edge_dist < self.close_threat_radius_uu);
                            if can_acquire {
                                next.state = if next.archetype.is_ranged() || next.is_bandit_technical() {
                                    WorldEnemyAiState::StrafeCover
                                } else {
                                    WorldEnemyAiState::RushMelee
                                };
                                next.combat_action = EnemyCombatAction::Approaching;
                                next.time_since_los_sec = 0.0;
                                if next.is_bullymong_family() {
                                    report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                        event_name: "Ak_Play_Mon_BMong_Vox_Roar",
                                        position_uu: [
                                            next.location[0] as f32,
                                            next.location[1] as f32,
                                            next.location[2] as f32,
                                        ],
                                        gain: if next.is_boss { 0.94 } else { 0.80 },
                                        max_distance_uu: if next.is_boss { 4_000.0 } else { 2_600.0 },
                                    });
                                }
                            } else if !next.patrol_waypoints.is_empty() {
                                // Smooth idle/post-leash patrol along configured waypoints (`UNVERIFIED`).
                                if next.patrol_wait_sec > 0.0 {
                                    next.patrol_wait_sec = (next.patrol_wait_sec - dt_sec).max(0.0);
                                } else {
                                    let wp_idx = next.patrol_waypoint_index % next.patrol_waypoints.len();
                                    let wp = next.patrol_waypoints[wp_idx];
                                    let horiz_wp = dist_2d(next.location, wp);
                                    if horiz_wp <= 36.0 {
                                        next.patrol_waypoint_index = (wp_idx + 1) % next.patrol_waypoints.len();
                                        next.patrol_wait_sec = 0.8;
                                    } else if let Some((ux, uy)) = unit_dir_2d(next.location, wp) {
                                        let patrol_speed = next.effective_move_speed_uu() * 0.42;
                                        let step_dist = (patrol_speed * dt_f64).min(horiz_wp);
                                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                        if let Some(world) = collision {
                                            let (moved, _) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [ux * step_dist, uy * step_dist],
                                            );
                                            next.location = moved;
                                        } else {
                                            next.location[0] += ux * step_dist;
                                            next.location[1] += uy * step_dist;
                                        }
                                    }
                                }
                            }
                        }
                        WorldEnemyAiState::RushMelee => {
                            let attack_range = f64::from(next.archetype.attack_range_uu());
                            let eff_speed = next.effective_move_speed_uu();

                            if let EnemyCombatAction::MeleeWindup {
                                mut remaining_sec,
                                total_sec,
                            } = next.combat_action
                            {
                                // Telegraphed melee windup + forward lunge before impact (live-confirmed Bullymong 0.41 s).
                                let lunge_speed = eff_speed * f64::from(profile.melee_lunge_speed_mult) * 0.55;
                                let min_lunge_gap = attack_range * 0.45;
                                if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                    next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                    let horiz_gap = dist_2d(next.location, player_location);
                                    if horiz_gap > min_lunge_gap {
                                        let step_dist = (lunge_speed * dt_f64).min(horiz_gap - min_lunge_gap);
                                        if let Some(world) = collision {
                                            let (moved, _) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [ux * step_dist, uy * step_dist],
                                            );
                                            next.location = moved;
                                        } else {
                                            next.location[0] += ux * step_dist;
                                            next.location[1] += uy * step_dist;
                                        }
                                    }
                                }
                                let post_los = match collision {
                                    Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                    None => true,
                                };
                                next.has_los_to_player = post_los;
                                if post_los {
                                    next.last_known_player_pos = Some(player_location);
                                }
                                let cur_dist = dist_3d(next.location, player_location);
                                remaining_sec -= dt_sec;
                                if remaining_sec <= 0.0 {
                                    if post_los && cur_dist <= attack_range * 1.15 {
                                        let dmg = next.attack_damage();
                                        let elem = next.archetype.attack_element();
                                        report.player_melee_damage += dmg;
                                        report.melee_hits.push(EnemyMeleeHit {
                                            attacker_id: next.entity_id,
                                            archetype: next.archetype,
                                            origin: [
                                                next.location[0] as f32,
                                                next.location[1] as f32,
                                                next.location[2] as f32,
                                            ],
                                            damage: dmg,
                                            element: elem,
                                        });
                                        if next.is_bullymong_family() {
                                            report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                                event_name: "Ak_Play_Mon_BMong_Double_Pound_01",
                                                position_uu: [
                                                    next.location[0] as f32,
                                                    next.location[1] as f32,
                                                    next.location[2] as f32,
                                                ],
                                                gain: if next.is_boss { 0.92 } else { 0.80 },
                                                max_distance_uu: 2_400.0,
                                            });
                                        }
                                        next.attack_cooldown_sec = next.archetype.attack_cooldown_sec();
                                        next.combat_action = EnemyCombatAction::MeleeRecovery {
                                            remaining_sec: (profile.melee_recovery_sec - total_sec).max(0.25),
                                        };
                                    } else {
                                        // Target dodged outside lunge reach or broke LOS during windup.
                                        next.attack_cooldown_sec = (profile.melee_recovery_sec * 0.5).max(0.3);
                                        next.combat_action = EnemyCombatAction::Approaching;
                                    }
                                } else {
                                    next.combat_action = EnemyCombatAction::MeleeWindup {
                                        remaining_sec,
                                        total_sec,
                                    };
                                }
                            } else {
                                let pursue_target = if has_los {
                                    player_location
                                } else {
                                    next.last_known_player_pos.unwrap_or(player_location)
                                };
                                // Bullymong pack coordination: when a nearby adult Bullymong/Brute telegraphs
                                // a leap or boulder throw, Monglets blend a lateral flanking vector instead of
                                // running straight down the adult's center-line (`UNVERIFIED`).
                                let monglet_flank_sign = if next.archetype == WorldEnemyKind::BullymongMonglet
                                    && has_los
                                    && bullymong_pack_snapshot.iter().any(|&(other_id, _, other_loc, adult_tel)| {
                                        other_id != next.entity_id
                                            && adult_tel
                                            && dist_2d(next.location, other_loc) <= 1_800.0
                                    }) {
                                    let parity = if next.entity_id % 2 == 0 { 1.0 } else { -1.0 };
                                    Some(parity * f64::from(next.strafe_dir.signum()))
                                } else {
                                    None
                                };
                                let mut cur_dist = dist_player;
                                if let Some(world) = collision {
                                    let horiz_target = dist_2d(next.location, pursue_target);
                                    if let Some((ux, uy)) = unit_dir_2d(next.location, pursue_target) {
                                        let (move_ux, move_uy) = if let Some(flank_sign) = monglet_flank_sign {
                                            let bx = ux * 0.60 - uy * 0.80 * flank_sign;
                                            let by = uy * 0.60 + ux * 0.80 * flank_sign;
                                            let blen = sqrt_f64(bx * bx + by * by).max(1e-6);
                                            (bx / blen, by / blen)
                                        } else {
                                            (ux, uy)
                                        };
                                        next.yaw_deg = yaw_deg_from_xy(move_ux, move_uy);
                                        let desired_gap = if has_los { attack_range * 0.85 } else { 24.0 };
                                        if horiz_target > desired_gap {
                                            let speed_mult = if next.archetype.can_throw_boulder()
                                                && !next.injured_crawl
                                                && has_los
                                                && cur_dist <= attack_range * 2.5
                                            {
                                                1.25
                                            } else if next.subtype == FirstHourEnemySubtype::BanditPsycho
                                                && has_los
                                                && cur_dist <= 800.0
                                            {
                                                // Bandit Psycho sprint-rush surge (`UNVERIFIED`).
                                                1.18
                                            } else {
                                                1.0
                                            };
                                            let max_move = (horiz_target - desired_gap).max(0.0);
                                            let step_dist = (eff_speed * speed_mult * dt_f64).min(max_move);
                                            let pre_move_loc = next.location;
                                            let (moved, hit_wall) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [move_ux * step_dist, move_uy * step_dist],
                                            );
                                            next.location = moved;
                                            // When occluded and blocked head-on by a wall, attempt a lateral flank around it.
                                            if !has_los && hit_wall && dist_2d(pre_move_loc, moved) < step_dist * 0.25 {
                                                let flank_step = eff_speed * 0.75 * dt_f64 * f64::from(next.strafe_dir);
                                                let (flanked, flank_wall) = move_enemy_horizontal_with_slide(
                                                    world,
                                                    &shape,
                                                    next.location,
                                                    [-uy * flank_step, ux * flank_step],
                                                );
                                                next.location = flanked;
                                                if flank_wall {
                                                    next.strafe_dir = -next.strafe_dir;
                                                }
                                            }
                                            cur_dist = dist_3d(next.location, player_location);
                                        }
                                    }
                                } else if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                    let (move_ux, move_uy) = if let Some(flank_sign) = monglet_flank_sign {
                                        let bx = ux * 0.60 - uy * 0.80 * flank_sign;
                                        let by = uy * 0.60 + ux * 0.80 * flank_sign;
                                        let blen = sqrt_f64(bx * bx + by * by).max(1e-6);
                                        (bx / blen, by / blen)
                                    } else {
                                        (ux, uy)
                                    };
                                    next.yaw_deg = yaw_deg_from_xy(move_ux, move_uy);
                                    let horiz_dist = dist_2d(next.location, player_location);
                                    if horiz_dist > attack_range {
                                        let speed_mult = if next.archetype.can_throw_boulder()
                                            && !next.injured_crawl
                                            && cur_dist <= attack_range * 2.5
                                        {
                                            1.25
                                        } else if next.subtype == FirstHourEnemySubtype::BanditPsycho
                                            && cur_dist <= 800.0
                                        {
                                            // Bandit Psycho sprint-rush surge (`UNVERIFIED`).
                                            1.18
                                        } else {
                                            1.0
                                        };
                                        let desired_gap = attack_range * 0.85;
                                        let max_move = (horiz_dist - desired_gap).max(0.0);
                                        let step_dist = (eff_speed * speed_mult * dt_f64).min(max_move);
                                        next.location = [
                                            next.location[0] + move_ux * step_dist,
                                            next.location[1] + move_uy * step_dist,
                                            next.grounded_z,
                                        ];
                                        cur_dist = dist_3d(next.location, player_location);
                                    }
                                }

                                // Re-check LOS from post-move eye position before melee windup, leap, or boulder throw.
                                let post_los = match collision {
                                    Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                    None => true,
                                };
                                next.has_los_to_player = post_los;
                                if post_los {
                                    next.last_known_player_pos = Some(player_location);
                                }

                                if post_los && cur_dist <= attack_range && next.attack_cooldown_sec <= 0.0 {
                                    if cur_dist < 1.0 {
                                        // Point-blank exact overlap executes an immediate close-quarters strike.
                                        let dmg = next.attack_damage();
                                        let elem = next.archetype.attack_element();
                                        report.player_melee_damage += dmg;
                                        report.melee_hits.push(EnemyMeleeHit {
                                            attacker_id: next.entity_id,
                                            archetype: next.archetype,
                                            origin: [
                                                next.location[0] as f32,
                                                next.location[1] as f32,
                                                next.location[2] as f32,
                                            ],
                                            damage: dmg,
                                            element: elem,
                                        });
                                        if next.is_bullymong_family() {
                                            report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                                event_name: "Ak_Play_Mon_BMong_Double_Pound_01",
                                                position_uu: [
                                                    next.location[0] as f32,
                                                    next.location[1] as f32,
                                                    next.location[2] as f32,
                                                ],
                                                gain: if next.is_boss { 0.92 } else { 0.80 },
                                                max_distance_uu: 2_400.0,
                                            });
                                        }
                                        next.attack_cooldown_sec = next.archetype.attack_cooldown_sec();
                                        next.combat_action = EnemyCombatAction::MeleeRecovery {
                                            remaining_sec: (profile.melee_recovery_sec - profile.melee_windup_sec)
                                                .max(0.25),
                                        };
                                    } else {
                                        // Normal combat range opens a telegraphed, dodgeable & interruptible windup.
                                        next.combat_action = EnemyCombatAction::MeleeWindup {
                                            remaining_sec: profile.melee_windup_sec,
                                            total_sec: profile.melee_windup_sec,
                                        };
                                    }
                                } else if post_los
                                    && profile.can_leap
                                    && !next.injured_crawl
                                    && !next.airborne
                                    && next.leap_cooldown_sec <= 0.0
                                    && cur_dist >= profile.leap_min_range_uu
                                    && cur_dist <= profile.leap_max_range_uu
                                {
                                    // Cooked Bullymong / Knuckle Dragger gap-closing leap windup (`Attack_Leap_Start = 0.833 s`).
                                    next.combat_action = EnemyCombatAction::LeapWindup {
                                        remaining_sec: profile.leap_launch_windup_sec,
                                        target: player_location,
                                    };
                                    report.boss_telegraphs.push(BossTelegraphEvent {
                                        attacker_id: next.entity_id,
                                        kind: BossTelegraphKind::BullymongLeap,
                                        origin: [
                                            next.location[0] as f32,
                                            next.location[1] as f32,
                                            next.location[2] as f32,
                                        ],
                                        target: [
                                            player_location[0] as f32,
                                            player_location[1] as f32,
                                            player_location[2] as f32,
                                        ],
                                        radius_uu: BL2_BULLYMONG_LEAP_LANDING_RADIUS_UU as f32,
                                        windup_sec: profile.leap_launch_windup_sec,
                                    });
                                } else if post_los
                                    && next.archetype.can_throw_boulder()
                                    && !next.airborne
                                    && cur_dist
                                        >= if next.archetype == WorldEnemyKind::BullymongMonglet {
                                            // Cooked `AIDef_PrimalBeastBaby`: close grab inside 480 uu, backup throw >= 512 uu.
                                            512.0
                                        } else {
                                            BOULDER_MIN_RANGE_UU
                                        }
                                    && cur_dist <= BOULDER_MAX_RANGE_UU
                                    && next.boulder_cooldown_sec <= 0.0
                                {
                                    // Enter animation-driven rock throw wind-up (`0..release_sec`), releasing
                                    // the boulder strictly at the release frame rather than out of Idle/Approaching.
                                    let total_sec = BULLYMONG_THROW_DURATION_SEC;
                                    let release_sec = total_sec * BULLYMONG_THROW_RELEASE_FRAC;
                                    next.combat_action = EnemyCombatAction::ThrowRock {
                                        elapsed_sec: 0.0,
                                        release_sec,
                                        total_sec,
                                        released: false,
                                        target: player_location,
                                    };
                                    report.boss_telegraphs.push(BossTelegraphEvent {
                                        attacker_id: next.entity_id,
                                        kind: BossTelegraphKind::BullymongBoulder,
                                        origin: [
                                            next.location[0] as f32,
                                            next.location[1] as f32,
                                            next.location[2] as f32,
                                        ],
                                        target: [
                                            player_location[0] as f32,
                                            player_location[1] as f32,
                                            player_location[2] as f32,
                                        ],
                                        radius_uu: 110.0,
                                        windup_sec: release_sec,
                                    });
                                    if next.is_bullymong_family() {
                                        report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                            event_name: "Ak_Play_Mon_BMong_Rock_Grab",
                                            position_uu: [
                                                next.location[0] as f32,
                                                next.location[1] as f32,
                                                next.location[2] as f32,
                                            ],
                                            gain: 0.84,
                                            max_distance_uu: 2_600.0,
                                        });
                                    }
                                } else {
                                    next.combat_action = EnemyCombatAction::Approaching;
                                }
                            }
                        }
                        WorldEnemyAiState::StrafeCover => {
                            // Boom mounted on Big Bertha turret: stays anchored on turret and telegraphs arcing
                            // explosive cannon shells until dismounted (`UNVERIFIED` host boss phase).
                            if next.is_boom_mounted() {
                                if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                    next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                }
                                let post_los = match collision {
                                    Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                    None => true,
                                };
                                next.has_los_to_player = post_los;
                                let post_dist = dist_3d(next.location, player_location);
                                if post_los
                                    && post_dist <= f64::from(next.archetype.attack_range_uu()) * 1.15
                                    && next.boom_cannon_cooldown_sec <= 0.0
                                {
                                    next.combat_action = EnemyCombatAction::CannonTelegraph {
                                        remaining_sec: BOOM_CANNON_TELEGRAPH_SEC,
                                        total_sec: BOOM_CANNON_TELEGRAPH_SEC,
                                        target: player_location,
                                        blast_radius_uu: BOOM_CANNON_BLAST_RADIUS_UU,
                                    };
                                    report.boss_telegraphs.push(BossTelegraphEvent {
                                        attacker_id: next.entity_id,
                                        kind: BossTelegraphKind::BigBerthaCannon,
                                        origin: [
                                            next.location[0] as f32,
                                            next.location[1] as f32,
                                            (next.location[2] + 92.0) as f32,
                                        ],
                                        target: [
                                            player_location[0] as f32,
                                            player_location[1] as f32,
                                            player_location[2] as f32,
                                        ],
                                        radius_uu: BOOM_CANNON_BLAST_RADIUS_UU,
                                        windup_sec: BOOM_CANNON_TELEGRAPH_SEC,
                                    });
                                } else {
                                    next.combat_action = EnemyCombatAction::Idle;
                                }
                            } else if next.archetype == WorldEnemyKind::BossCaptainFlynt
                                && next.flynt_state.is_some_and(|fs| {
                                    !fs.has_jumped_from_perch && (next.location[2] - player_location[2]) > 160.0
                                })
                                && has_los
                                && !next.airborne
                            {
                                // Captain Flynt jumps down from his ship perch into the arena (`UNVERIFIED`).
                                if let Some(ref mut fs) = next.flynt_state {
                                    fs.has_jumped_from_perch = true;
                                    fs.phase = FlyntPhase::NormalCombat;
                                }
                                next.combat_action = EnemyCombatAction::LeapWindup {
                                    remaining_sec: 0.45,
                                    target: player_location,
                                };
                                report.boss_telegraphs.push(BossTelegraphEvent {
                                    attacker_id: next.entity_id,
                                    kind: BossTelegraphKind::FlyntPerchJump,
                                    origin: [
                                        next.location[0] as f32,
                                        next.location[1] as f32,
                                        next.location[2] as f32,
                                    ],
                                    target: [
                                        player_location[0] as f32,
                                        player_location[1] as f32,
                                        player_location[2] as f32,
                                    ],
                                    radius_uu: FLYNT_SHOCKWAVE_RADIUS_UU as f32,
                                    windup_sec: 0.45,
                                });
                            } else if next.archetype == WorldEnemyKind::BossCaptainFlynt
                                && next.flynt_state.is_some_and(|fs| {
                                    fs.phase == FlyntPhase::NormalCombat
                                        && fs.cloak_cooldown_sec <= 0.0
                                        && (next.health_fraction() <= 0.85 || fs.engaged_sec >= 4.0)
                                })
                                && has_los
                            {
                                // Captain Flynt ignites his Incendiary Flame Cloak + begins blazing charge (`UNVERIFIED`).
                                if let Some(ref mut fs) = next.flynt_state {
                                    fs.phase = FlyntPhase::FlameCloakActive;
                                    fs.cloak_remaining_sec = FLYNT_FLAME_CLOAK_DURATION_SEC;
                                    fs.cloak_cooldown_sec = 0.0;
                                    fs.aura_tick_accum_sec = 0.0;
                                }
                                next.active_dots.retain(|d| d.kind != ElementalDotKind::Fire);
                                next.combat_action = EnemyCombatAction::FlameCloakCharge {
                                    remaining_sec: 2.2,
                                    target: player_location,
                                };
                                report.boss_telegraphs.push(BossTelegraphEvent {
                                    attacker_id: next.entity_id,
                                    kind: BossTelegraphKind::FlyntFlameCloak,
                                    origin: [
                                        next.location[0] as f32,
                                        next.location[1] as f32,
                                        next.location[2] as f32,
                                    ],
                                    target: [
                                        player_location[0] as f32,
                                        player_location[1] as f32,
                                        player_location[2] as f32,
                                    ],
                                    radius_uu: FLYNT_SHOCKWAVE_RADIUS_UU as f32,
                                    windup_sec: FLYNT_FLAME_CLOAK_DURATION_SEC,
                                });
                            } else if next.is_flynt_flame_cloak_active() && has_los {
                                next.combat_action = EnemyCombatAction::FlameCloakCharge {
                                    remaining_sec: 1.5,
                                    target: player_location,
                                };
                            } else if next.is_bandit_technical() {
                                // Three Horns Divide (`Ice_P`) Bandit Technical vehicle-raider (`PopPoint_130` style):
                                // orbits/strafes around player firing MG bursts, telegraphs a 3-rocket volley, then
                                // enters a clear vulnerable overheat/reload cooldown window (`UNVERIFIED`).
                                let ts = next.technical_state.get_or_insert_with(|| BanditTechnicalState {
                                    orbit_dir: next.strafe_dir,
                                    ..BanditTechnicalState::default()
                                });
                                ts.orbit_switch_timer_sec -= dt_sec;
                                if ts.orbit_switch_timer_sec <= 0.0 {
                                    ts.orbit_dir = -ts.orbit_dir;
                                    ts.orbit_switch_timer_sec = 4.0 + self.next_unit_f32() * 2.0;
                                }
                                let orbit_dir = ts.orbit_dir;
                                let tech_phase = ts.phase;
                                let speed = next.effective_move_speed_uu();
                                if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                    next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                    let radial_factor = if dist_player > TECHNICAL_ORBIT_MAX_RANGE_UU {
                                        0.70
                                    } else if dist_player < TECHNICAL_ORBIT_MIN_RANGE_UU {
                                        -0.55
                                    } else {
                                        0.0
                                    };
                                    let tangent_factor = 0.85 * f64::from(orbit_dir);
                                    let raw_dx = ux * radial_factor - uy * tangent_factor;
                                    let raw_dy = uy * radial_factor + ux * tangent_factor;
                                    let dlen = sqrt_f64(raw_dx * raw_dx + raw_dy * raw_dy).max(1e-6);
                                    let step_dist = speed * dt_f64;
                                    let delta_xy = [(raw_dx / dlen) * step_dist, (raw_dy / dlen) * step_dist];
                                    if let Some(world) = collision {
                                        let (moved, hit_wall) = move_enemy_horizontal_with_slide(
                                            world,
                                            &shape,
                                            next.location,
                                            delta_xy,
                                        );
                                        next.location = moved;
                                        if hit_wall && let Some(ref mut ts_mut) = next.technical_state {
                                            ts_mut.orbit_dir = -ts_mut.orbit_dir;
                                        }
                                    } else {
                                        next.location[0] += delta_xy[0];
                                        next.location[1] += delta_xy[1];
                                    }
                                }
                                let post_los = match collision {
                                    Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                    None => true,
                                };
                                next.has_los_to_player = post_los;
                                let post_dist = dist_3d(next.location, player_location);
                                let muzzle = [next.location[0], next.location[1], next.location[2] + 84.0];
                                let aim_target = [player_location[0], player_location[1], player_location[2] + 40.0];
                                let tech_attack_dmg = next.attack_damage();

                                match tech_phase {
                                    TechnicalRaiderPhase::VolleyFiring => {
                                        if let Some(ref mut ts_mut) = next.technical_state {
                                            ts_mut.rocket_interval_sec -= dt_sec;
                                            if ts_mut.rockets_remaining > 0 && ts_mut.rocket_interval_sec <= 0.0 {
                                                let idx = TECHNICAL_ROCKET_VOLLEY_COUNT
                                                    .saturating_sub(ts_mut.rockets_remaining);
                                                let spread_yaw = (f64::from(idx) - 1.0) * 0.06;
                                                if let Some(shot_dir) = unit_dir_3d(muzzle, aim_target) {
                                                    let (sy, cy) = (sin_f64(spread_yaw), cos_f64(spread_yaw));
                                                    let r_dir = [
                                                        shot_dir[0] * cy - shot_dir[1] * sy,
                                                        shot_dir[0] * sy + shot_dir[1] * cy,
                                                        shot_dir[2],
                                                    ];
                                                    let r_speed = TECHNICAL_ROCKET_SPEED_UU_S;
                                                    let flight_t = (dist_3d(muzzle, aim_target) / f64::from(r_speed)) as f32;
                                                    report.projectiles.push(EnemyProjectileShot {
                                                        attacker_id: next.entity_id,
                                                        origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                                        direction: [r_dir[0] as f32, r_dir[1] as f32, r_dir[2] as f32],
                                                        speed_uu: r_speed,
                                                        initial_velocity: [
                                                            (r_dir[0] * f64::from(r_speed)) as f32,
                                                            (r_dir[1] * f64::from(r_speed)) as f32,
                                                            (r_dir[2] * f64::from(r_speed)) as f32,
                                                        ],
                                                        gravity_uu_s2: 0.0,
                                                        flight_time_sec: flight_t,
                                                        is_ballistic: false,
                                                        damage: (tech_attack_dmg * 1.35).max(16.0),
                                                        element: None,
                                                        projectile_kind: EnemyProjectileKind::TechnicalRocket,
                                                        blast_radius_uu: TECHNICAL_ROCKET_BLAST_RADIUS_UU,
                                                        knockback_speed_uu_s: 380.0,
                                                        fuse_time_sec: 0.0,
                                                        mirv_child_count: 0,
                                                    });
                                                }
                                                ts_mut.rockets_remaining -= 1;
                                                ts_mut.rocket_interval_sec = 0.22;
                                                if ts_mut.rockets_remaining == 0 {
                                                    ts_mut.phase = TechnicalRaiderPhase::VulnerableCooldown;
                                                    ts_mut.vulnerable_remaining_sec = TECHNICAL_VULNERABLE_WINDOW_SEC;
                                                    ts_mut.volley_cooldown_sec = TECHNICAL_VOLLEY_COOLDOWN_SEC;
                                                    next.combat_action = EnemyCombatAction::TechnicalVulnerable {
                                                        remaining_sec: TECHNICAL_VULNERABLE_WINDOW_SEC,
                                                    };
                                                }
                                            }
                                        }
                                    }
                                    TechnicalRaiderPhase::OrbitStrafe => {
                                        let volley_ready = next
                                            .technical_state
                                            .is_some_and(|t| t.volley_cooldown_sec <= 0.0);
                                        let mg_ready = next
                                            .technical_state
                                            .is_some_and(|t| t.mg_burst_cooldown_sec <= 0.0);
                                        if post_los && post_dist <= 1_900.0 && volley_ready {
                                            if let Some(ref mut ts_mut) = next.technical_state {
                                                ts_mut.phase = TechnicalRaiderPhase::VolleyTelegraph;
                                            }
                                            next.combat_action = EnemyCombatAction::TechnicalVolleyTelegraph {
                                                remaining_sec: TECHNICAL_VOLLEY_TELEGRAPH_SEC,
                                                total_sec: TECHNICAL_VOLLEY_TELEGRAPH_SEC,
                                                target: player_location,
                                                blast_radius_uu: TECHNICAL_ROCKET_BLAST_RADIUS_UU,
                                            };
                                            report.boss_telegraphs.push(BossTelegraphEvent {
                                                attacker_id: next.entity_id,
                                                kind: BossTelegraphKind::TechnicalRocketVolley,
                                                origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                                target: [
                                                    player_location[0] as f32,
                                                    player_location[1] as f32,
                                                    player_location[2] as f32,
                                                ],
                                                radius_uu: TECHNICAL_ROCKET_BLAST_RADIUS_UU,
                                                windup_sec: TECHNICAL_VOLLEY_TELEGRAPH_SEC,
                                            });
                                        } else if post_los && post_dist <= 1_800.0 && mg_ready {
                                            if let Some(shot_dir) = unit_dir_3d(muzzle, aim_target) {
                                                let mg_speed = TECHNICAL_MG_BURST_SPEED_UU_S;
                                                let flight_t = (dist_3d(muzzle, aim_target) / f64::from(mg_speed)) as f32;
                                                for &yaw_off in &[-0.025_f64, 0.025_f64] {
                                                    let (sy, cy) = (sin_f64(yaw_off), cos_f64(yaw_off));
                                                    let b_dir = [
                                                        shot_dir[0] * cy - shot_dir[1] * sy,
                                                        shot_dir[0] * sy + shot_dir[1] * cy,
                                                        shot_dir[2],
                                                    ];
                                                    report.projectiles.push(EnemyProjectileShot {
                                                        attacker_id: next.entity_id,
                                                        origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                                        direction: [b_dir[0] as f32, b_dir[1] as f32, b_dir[2] as f32],
                                                        speed_uu: mg_speed,
                                                        initial_velocity: [
                                                            (b_dir[0] * f64::from(mg_speed)) as f32,
                                                            (b_dir[1] * f64::from(mg_speed)) as f32,
                                                            (b_dir[2] * f64::from(mg_speed)) as f32,
                                                        ],
                                                        gravity_uu_s2: 0.0,
                                                        flight_time_sec: flight_t,
                                                        is_ballistic: false,
                                                        damage: (next.attack_damage() * 0.55).max(5.0),
                                                        element: None,
                                                        projectile_kind: EnemyProjectileKind::TechnicalMgBurst,
                                                        blast_radius_uu: 0.0,
                                                        knockback_speed_uu_s: 0.0,
                                                        fuse_time_sec: 0.0,
                                                        mirv_child_count: 0,
                                                    });
                                                }
                                            }
                                            if let Some(ref mut ts_mut) = next.technical_state {
                                                ts_mut.mg_burst_cooldown_sec = 0.55;
                                            }
                                            next.combat_action = EnemyCombatAction::RangedBurst {
                                                shots_remaining: 2,
                                                shot_timer_sec: 0.12,
                                            };
                                        }
                                    }
                                    TechnicalRaiderPhase::VolleyTelegraph
                                    | TechnicalRaiderPhase::VulnerableCooldown => {}
                                }
                            } else {
                            next.strafe_timer_sec -= dt_sec;
                            if next.strafe_timer_sec <= 0.0 {
                                next.strafe_dir = -next.strafe_dir;
                                next.strafe_timer_sec = 1.4 + self.next_unit_f32() * 1.1;
                            }
                            if has_los {
                                next.cover_peek_timer_sec -= dt_sec;
                                if next.cover_peek_timer_sec <= 0.0 {
                                    next.cover_peeking = !next.cover_peeking;
                                    if next.cover_peeking {
                                        next.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
                                    } else {
                                        // Brief open-field cover-reposition pause (UNVERIFIED; cooked cover-slot idle is 6..12 s).
                                        next.cover_peek_timer_sec = 1.2;
                                        next.burst_shots_remaining = 0;
                                        next.burst_shot_timer_sec = 0.0;
                                    }
                                }
                            } else {
                                next.burst_shots_remaining = 0;
                                next.burst_shot_timer_sec = 0.0;
                            }

                            let attack_range = if next.subtype == FirstHourEnemySubtype::BanditBruiser {
                                750.0
                            } else {
                                f64::from(next.archetype.attack_range_uu())
                            };
                            let speed = next.effective_move_speed_uu();
                            let (min_pref, max_pref) = if next.subtype == FirstHourEnemySubtype::BanditBruiser {
                                // Bandit Bruiser advances steadily into close-mid shotgun push range (`UNVERIFIED`).
                                (160.0, 420.0)
                            } else {
                                (
                                    attack_range * profile.preferred_range_min_frac.clamp(0.15, 0.55),
                                    attack_range * profile.preferred_range_max_frac.clamp(0.60, 0.95),
                                )
                            };

                            if let Some(world) = collision {
                                if !has_los {
                                    // Occluded by world geometry: suppress ranged fire and advance/flank toward last known player position.
                                    let goal = next.last_known_player_pos.unwrap_or(player_location);
                                    let horiz_goal = dist_2d(next.location, goal);
                                    if let Some((ux, uy)) = unit_dir_2d(next.location, goal) {
                                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                        let step_dist = (speed * 0.65 * dt_f64).min(horiz_goal);
                                        if horiz_goal > 64.0 {
                                            let (moved, hit_wall) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [ux * step_dist, uy * step_dist],
                                            );
                                            next.location = moved;
                                            if hit_wall {
                                                let flank_dist = speed * 0.55 * dt_f64 * f64::from(next.strafe_dir);
                                                let (flanked, flank_wall) = move_enemy_horizontal_with_slide(
                                                    world,
                                                    &shape,
                                                    next.location,
                                                    [-uy * flank_dist, ux * flank_dist],
                                                );
                                                next.location = flanked;
                                                if flank_wall {
                                                    next.strafe_dir = -next.strafe_dir;
                                                }
                                            }
                                        } else {
                                            let flank_dist = speed * 0.55 * dt_f64 * f64::from(next.strafe_dir);
                                            let (flanked, flank_wall) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [-uy * flank_dist, ux * flank_dist],
                                            );
                                            next.location = flanked;
                                            if flank_wall {
                                                next.strafe_dir = -next.strafe_dir;
                                            }
                                        }
                                    }
                                } else if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                    next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                    let delta_xy = if dist_player > max_pref {
                                        let step_dist = (speed * dt_f64).min(dist_player - max_pref);
                                        [ux * step_dist, uy * step_dist]
                                    } else if dist_player < min_pref {
                                        let step_dist = (speed * 0.65 * dt_f64).min(min_pref - dist_player);
                                        [-ux * step_dist, -uy * step_dist]
                                    } else {
                                        // Combat strafe pace (~45% of full GroundSpeed run rate).
                                        let step_dist = speed * 0.45 * dt_f64 * f64::from(next.strafe_dir);
                                        [-uy * step_dist, ux * step_dist]
                                    };
                                    let (moved, hit_wall) =
                                        move_enemy_horizontal_with_slide(world, &shape, next.location, delta_xy);
                                    next.location = moved;
                                    if hit_wall && dist_player >= min_pref && dist_player <= max_pref {
                                        next.strafe_dir = -next.strafe_dir;
                                    }
                                }
                            } else if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                let horiz_dist = dist_2d(next.location, player_location);
                                if horiz_dist > max_pref {
                                    let step_dist = (speed * dt_f64).min(horiz_dist - max_pref);
                                    next.location = [
                                        next.location[0] + ux * step_dist,
                                        next.location[1] + uy * step_dist,
                                        next.grounded_z,
                                    ];
                                } else if horiz_dist < min_pref {
                                    let step_dist = (speed * 0.65 * dt_f64).min(min_pref - horiz_dist);
                                    next.location = [
                                        next.location[0] - ux * step_dist,
                                        next.location[1] - uy * step_dist,
                                        next.grounded_z,
                                    ];
                                } else {
                                    // Lateral strafe perpendicular to player horizontal vector.
                                    let step_dist = speed * 0.45 * dt_f64 * f64::from(next.strafe_dir);
                                    next.location = [
                                        next.location[0] - uy * step_dist,
                                        next.location[1] + ux * step_dist,
                                        next.grounded_z,
                                    ];
                                }
                            }

                            // Re-check LOS from post-move eye position before emitting ranged burst shot.
                            let post_los = match collision {
                                Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                None => true,
                            };
                            next.has_los_to_player = post_los;
                            if post_los {
                                next.last_known_player_pos = Some(player_location);
                            }

                            let post_dist = dist_3d(next.location, player_location);
                            if !post_los {
                                next.burst_shots_remaining = 0;
                                next.burst_shot_timer_sec = 0.0;
                                next.combat_action = EnemyCombatAction::Approaching;
                            } else if next.subtype == FirstHourEnemySubtype::BewmGrenadier
                                && post_dist >= 220.0
                                && post_dist <= 1_500.0
                                && next.grenade_cooldown_sec <= 0.0
                                && next.burst_shots_remaining == 0
                            {
                                // Bewm flanks and telegraphs a bouncing/timed Bonus Package MIRV grenade (`UNVERIFIED`).
                                next.combat_action = EnemyCombatAction::GrenadeWindup {
                                    remaining_sec: BEWM_GRENADE_WINDUP_SEC,
                                    total_sec: BEWM_GRENADE_WINDUP_SEC,
                                    target: player_location,
                                    fuse_time_sec: BEWM_GRENADE_FUSE_SEC,
                                    blast_radius_uu: BEWM_GRENADE_BLAST_RADIUS_UU,
                                };
                                report.boss_telegraphs.push(BossTelegraphEvent {
                                    attacker_id: next.entity_id,
                                    kind: BossTelegraphKind::BewmGrenade,
                                    origin: [
                                        next.location[0] as f32,
                                        next.location[1] as f32,
                                        (next.location[2] + 64.0) as f32,
                                    ],
                                    target: [
                                        player_location[0] as f32,
                                        player_location[1] as f32,
                                        player_location[2] as f32,
                                    ],
                                    radius_uu: BEWM_GRENADE_BLAST_RADIUS_UU,
                                    windup_sec: BEWM_GRENADE_WINDUP_SEC,
                                });
                            } else if next.archetype == WorldEnemyKind::BossCaptainFlynt
                                && post_dist <= 280.0
                                && next.attack_cooldown_sec <= 0.0
                                && next.burst_shots_remaining == 0
                            {
                                // Captain Flynt close-quarters fire melee/nova strike (cooked `MeleeDef_Flynt_FireNova`).
                                let dmg = next.archetype.damage();
                                report.player_melee_damage += dmg;
                                report.melee_hits.push(EnemyMeleeHit {
                                    attacker_id: next.entity_id,
                                    archetype: next.archetype,
                                    origin: [
                                        next.location[0] as f32,
                                        next.location[1] as f32,
                                        next.location[2] as f32,
                                    ],
                                    damage: dmg,
                                    element: next.archetype.attack_element(),
                                });
                                next.attack_cooldown_sec = next.archetype.attack_cooldown_sec();
                                next.combat_action = EnemyCombatAction::MeleeRecovery { remaining_sec: 0.45 };
                            } else if post_dist <= attack_range
                                && (next.cover_peeking || next.subtype == FirstHourEnemySubtype::BanditBruiser)
                            {
                                let mut fire_now = false;
                                if next.burst_shots_remaining > 0 {
                                    next.burst_shot_timer_sec -= dt_sec;
                                    if next.burst_shot_timer_sec <= 0.0 {
                                        fire_now = true;
                                        next.burst_shots_remaining -= 1;
                                        if next.burst_shots_remaining > 0 {
                                            next.burst_shot_timer_sec =
                                                profile.ranged_burst_shot_interval_sec.max(0.05);
                                        } else {
                                            next.attack_cooldown_sec = profile.ranged_burst_pause_sec.max(0.1);
                                        }
                                    }
                                } else if next.attack_cooldown_sec <= 0.0 {
                                    // Bruiser fires single heavy multi-pellet shotgun blasts; Marauder fires 3..5 round bursts.
                                    let burst_total = if next.subtype == FirstHourEnemySubtype::BanditBruiser {
                                        1
                                    } else if next.archetype == WorldEnemyKind::MarauderRanged {
                                        let span = BL2_BANDIT_BURST_COUNT_MAX - BL2_BANDIT_BURST_COUNT_MIN + 1;
                                        BL2_BANDIT_BURST_COUNT_MIN + ((self.next_u64() as u32) % span)
                                    } else {
                                        profile.ranged_burst_shots.max(1)
                                    };
                                    fire_now = true;
                                    next.burst_shots_remaining = burst_total.saturating_sub(1);
                                    if next.burst_shots_remaining > 0 {
                                        next.burst_shot_timer_sec =
                                            profile.ranged_burst_shot_interval_sec.max(0.05);
                                    } else if next.subtype == FirstHourEnemySubtype::BanditBruiser {
                                        next.attack_cooldown_sec = 1.35;
                                    } else {
                                        next.attack_cooldown_sec = profile.ranged_burst_pause_sec.max(0.1);
                                    }
                                }

                                if fire_now {
                                    let muzzle = [next.location[0], next.location[1], next.location[2] + 64.0];
                                    let aim_target =
                                        [player_location[0], player_location[1], player_location[2] + 48.0];
                                    if let Some(shot_dir) = unit_dir_3d(muzzle, aim_target) {
                                        let proj_speed = next.archetype.projectile_speed_uu();
                                        let flight_t = if proj_speed > 0.0 {
                                            (dist_3d(muzzle, aim_target) / f64::from(proj_speed)) as f32
                                        } else {
                                            0.0
                                        };
                                        let elem = next.archetype.attack_element();
                                        let proj_kind = if elem == Some(ElementalDotKind::Fire) {
                                            EnemyProjectileKind::IncendiaryShot
                                        } else {
                                            EnemyProjectileKind::StandardBullet
                                        };
                                        let pellet_spreads: &[f64] =
                                            if next.subtype == FirstHourEnemySubtype::BanditBruiser {
                                                &[-0.10, -0.05, 0.0, 0.05, 0.10]
                                            } else {
                                                &[0.0]
                                            };
                                        let base_dmg = next.attack_damage();
                                        let per_pellet_dmg = if pellet_spreads.len() > 1 {
                                            (base_dmg * 0.45).max(4.0)
                                        } else {
                                            base_dmg
                                        };
                                        for &yaw_off in pellet_spreads {
                                            let (sy, cy) = (sin_f64(yaw_off), cos_f64(yaw_off));
                                            let p_dir = [
                                                shot_dir[0] * cy - shot_dir[1] * sy,
                                                shot_dir[0] * sy + shot_dir[1] * cy,
                                                shot_dir[2],
                                            ];
                                            let init_vel = [
                                                (p_dir[0] * f64::from(proj_speed)) as f32,
                                                (p_dir[1] * f64::from(proj_speed)) as f32,
                                                (p_dir[2] * f64::from(proj_speed)) as f32,
                                            ];
                                            report.projectiles.push(EnemyProjectileShot {
                                                attacker_id: next.entity_id,
                                                origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                                direction: [p_dir[0] as f32, p_dir[1] as f32, p_dir[2] as f32],
                                                speed_uu: proj_speed,
                                                initial_velocity: init_vel,
                                                gravity_uu_s2: 0.0,
                                                flight_time_sec: flight_t,
                                                is_ballistic: false,
                                                damage: per_pellet_dmg,
                                                element: elem,
                                                projectile_kind: proj_kind,
                                                blast_radius_uu: 0.0,
                                                knockback_speed_uu_s: 0.0,
                                                fuse_time_sec: 0.0,
                                                mirv_child_count: 0,
                                            });
                                        }
                                    }
                                }

                                if next.burst_shots_remaining > 0 {
                                    next.combat_action = EnemyCombatAction::RangedBurst {
                                        shots_remaining: next.burst_shots_remaining,
                                        shot_timer_sec: next.burst_shot_timer_sec,
                                    };
                                } else {
                                    next.combat_action = EnemyCombatAction::CoverPeek {
                                        peeking: next.cover_peeking,
                                        timer_sec: next.cover_peek_timer_sec,
                                    };
                                }
                            } else {
                                next.combat_action = EnemyCombatAction::CoverPeek {
                                    peeking: next.cover_peeking,
                                    timer_sec: next.cover_peek_timer_sec,
                                };
                            }
                            }
                        }
                    }
                }
            }

            // 3d-bis. Bullymong pack horizontal separation so pack members never stack onto the exact same pixel (`UNVERIFIED`).
            if next.is_bullymong_family()
                && !next.is_phaselocked()
                && !matches!(
                    next.combat_action,
                    EnemyCombatAction::Leaping { .. }
                        | EnemyCombatAction::CorpseSettling { .. }
                        | EnemyCombatAction::CorpseSettled
                )
            {
                let mut sep_x = 0.0_f64;
                let mut sep_y = 0.0_f64;
                for &(other_id, _, other_loc, _) in &bullymong_pack_snapshot {
                    if other_id == next.entity_id {
                        continue;
                    }
                    let dx = next.location[0] - other_loc[0];
                    let dy = next.location[1] - other_loc[1];
                    let d2 = dx * dx + dy * dy;
                    if d2 < BULLYMONG_PACK_MIN_SEPARATION_UU * BULLYMONG_PACK_MIN_SEPARATION_UU {
                        let d = sqrt_f64(d2);
                        let (nx, ny) = if d > 1e-3 {
                            (dx / d, dy / d)
                        } else {
                            // Deterministic golden-angle tie-breaker when spawned on identical XY coordinates.
                            let angle = (next.entity_id as f64) * 2.399_963_229_728_653;
                            (cos_f64(angle), sin_f64(angle))
                        };
                        let strength = (BULLYMONG_PACK_MIN_SEPARATION_UU - d) / BULLYMONG_PACK_MIN_SEPARATION_UU;
                        sep_x += nx * strength;
                        sep_y += ny * strength;
                    }
                }
                let sep_len = sqrt_f64(sep_x * sep_x + sep_y * sep_y);
                if sep_len > 1e-4 {
                    let push = (BULLYMONG_PACK_SEPARATION_SPEED_UU_S * dt_f64)
                        .min(BULLYMONG_PACK_MIN_SEPARATION_UU * 0.5);
                    let delta = [(sep_x / sep_len) * push, (sep_y / sep_len) * push];
                    if let Some(world) = collision {
                        let (moved, _) =
                            move_enemy_horizontal_with_slide(world, &shape, next.location, delta);
                        next.location = moved;
                    } else {
                        next.location[0] += delta[0];
                        next.location[1] += delta[1];
                    }
                }
            }

            // 3e. Every-tick strict collision-swept grounding & real-gravity vertical integration.
            //     Grounded non-Phaselocked enemies snap onto walkable floors (`normal.z >= 0.50`) every tick;
            //     stepping over a drop transitions to gravity fall immediately on the same tick;
            //     without `CollisionWorld`, grounded enemies stay clamped to `grounded_z` and never drift upward.
            if !skip_default_gravity && !next.airborne && next.vertical_velocity_uu_s.abs() <= 1e-6 {
                if let Some(world) = collision {
                    if let Some(snapped) = snap_grounded_enemy_to_floor(world, &shape, next.location) {
                        next.location = snapped;
                        next.grounded_z = snapped[2];
                    } else if let Some((floor_z, _)) = probe_walkable_floor_z(
                        world,
                        next.location,
                        shape.half_height(),
                        AI_MAX_STEP_HEIGHT_UU,
                        AI_GROUND_RECOVERY_DOWN_UU,
                    ) {
                        let expected_center_z = floor_z + shape.half_height() + SKIN;
                        if (next.location[2] - expected_center_z).abs() <= AI_FLOOR_SNAP_DOWN_UU {
                            if let Some(grounded) =
                                resting_center_on_floor(world, &shape, next.location[0], next.location[1], floor_z)
                            {
                                next.location = grounded;
                                next.grounded_z = grounded[2];
                            }
                        } else if next.location[2] > expected_center_z {
                            // Stepped off a drop onto a lower walkable surface: fall under gravity immediately.
                            next.airborne = true;
                        } else if let Some(grounded) =
                            resting_center_on_floor(world, &shape, next.location[0], next.location[1], floor_z)
                        {
                            // Recovered from slight slope dip below walkable surface.
                            next.location = grounded;
                            next.grounded_z = grounded[2];
                        }
                    }
                } else {
                    // Floorless unit-test mode: ground enemies never drift upward off `grounded_z`.
                    next.location[2] = next.grounded_z;
                }
            }

            if !skip_default_gravity && (next.airborne || next.vertical_velocity_uu_s.abs() > 1e-6) {
                let mut vz = next.vertical_velocity_uu_s;
                let mut rem = dt_f64;
                while rem > 1e-9 {
                    let sub = rem.min(0.05);
                    rem -= sub;
                    vz = (vz - AI_GRAVITY_UU_S2 * sub).max(-AI_TERMINAL_FALL_SPEED_UU_S);
                    let dz = vz * sub;
                    if let Some(world) = collision {
                        let target = [next.location[0], next.location[1], next.location[2] + dz];
                        let hit = world.trace(&shape, next.location, target);
                        if !hit.start_solid && hit.blocked() {
                            next.location = hit.end;
                            if dz < 0.0 && hit.normal[2] >= AI_WALKABLE_FLOOR_Z {
                                vz = 0.0;
                                next.airborne = false;
                                next.grounded_z = next.location[2];
                                break;
                            } else if dz > 0.0 {
                                vz = 0.0;
                            }
                        } else if !hit.start_solid {
                            next.location = hit.end;
                            // In a floorless synthetic world (no walkable brush below), settle cleanly at grounded_z.
                            if vz <= 0.0
                                && next.location[2] <= next.grounded_z
                                && probe_walkable_floor_z(
                                    world,
                                    next.location,
                                    shape.half_height(),
                                    16.0,
                                    AI_GROUND_RECOVERY_DOWN_UU,
                                )
                                .is_none()
                            {
                                next.location[2] = next.grounded_z;
                                vz = 0.0;
                                next.airborne = false;
                                break;
                            }
                        }
                    } else {
                        next.location[2] += dz;
                        if vz <= 0.0 && next.location[2] <= next.grounded_z {
                            next.location[2] = next.grounded_z;
                            vz = 0.0;
                            next.airborne = false;
                            break;
                        }
                    }
                }
                next.vertical_velocity_uu_s = vz;
                next.knockback_velocity_uu_s[2] = vz;
            }

            if next.location.iter().all(|c| c.is_finite()) && next.yaw_deg.is_finite() {
                self.enemies.insert(id, next);
            }
        }

        // 4. Den-shared awareness propagation (live-confirmed `AI_AWARENESS_LIVE.md` sec 2 `WillowAIDenComponent`):
        //    when one den member acquires the player, idle members of the same den alert together.
        let alerted_dens: DetSet<String> = self
            .enemies
            .values()
            .filter(|e| {
                e.is_alive() && matches!(e.state, WorldEnemyAiState::RushMelee | WorldEnemyAiState::StrafeCover)
            })
            .map(|e| e.spawn_id.clone())
            .collect();
        if !alerted_dens.is_empty() {
            for enemy in self.enemies.values_mut() {
                if enemy.is_alive()
                    && enemy.state == WorldEnemyAiState::Idle
                    && alerted_dens.contains(&enemy.spawn_id)
                    && dist_3d(enemy.location, player_location) <= self.leash_range_uu
                {
                    enemy.state = if enemy.archetype.is_ranged() {
                        WorldEnemyAiState::StrafeCover
                    } else {
                        WorldEnemyAiState::RushMelee
                    };
                    enemy.combat_action = EnemyCombatAction::Approaching;
                    enemy.last_known_player_pos = Some(player_location);
                    enemy.time_since_los_sec = 0.0;
                }
            }
        }

        // 5. Evaluate registered multi-wave encounter reinforcements (Liar's Berg, Flynt's Ship, etc.; `UNVERIFIED`).
        let wave_events = self.step_multi_wave_reinforcements(dt_sec, collision);
        for ev in &wave_events {
            report.spawned_ids.extend_from_slice(&ev.spawned_entity_ids);
        }
        report.wave_pacing_events = wave_events;

        report
    }
}

/// Traces a world line-of-sight segment from `from` to `to` against `world` using a small 1 uu capsule probe
/// (so both convex hull brushes and zero-thickness `Brush::from_triangle` walls/cliffs block sightlines cleanly).
/// Returns `false` if non-finite, starting inside solid geometry, or occluded at `fraction < AI_LOS_OCCLUDED_FRACTION`
/// (`0.98`; HOST STAND-IN, UNVERIFIED in game).
pub fn has_line_of_sight_world(world: &CollisionWorld, from: V3, to: V3) -> bool {
    if !from.iter().chain(to.iter()).all(|c| c.is_finite()) {
        return false;
    }
    let hit = world.trace(&AI_LOS_PROBE_SHAPE, from, to);
    if hit.start_solid {
        return false;
    }
    !(hit.blocked() && hit.fraction < AI_LOS_OCCLUDED_FRACTION)
}

/// Computes ballistic launch velocity `(vx, vy, vz)` and flight duration `T` solving parabolic flight under
/// downward gravity `gravity_uu_s2` from `origin` to `target` over
/// `T = clamp(dist / nominal_speed_uu_s, 0.35, 1.8)` with `vz = (dz + 0.5 * g * T * T) / T`
/// (HOST STAND-IN, UNVERIFIED in game).
///
/// Returns `None` for non-finite inputs, `nominal_speed_uu_s <= 0.0`, `gravity_uu_s2 < 0.0`, or coincident
/// endpoints (`dist < 1e-3`).
pub fn solve_ballistic_velocity(
    origin: [f64; 3],
    target: [f64; 3],
    nominal_speed_uu_s: f64,
    gravity_uu_s2: f64,
) -> Option<([f64; 3], f64)> {
    if !origin.iter().chain(target.iter()).all(|c| c.is_finite())
        || !nominal_speed_uu_s.is_finite()
        || nominal_speed_uu_s <= 0.0
        || !gravity_uu_s2.is_finite()
        || gravity_uu_s2 < 0.0
    {
        return None;
    }
    let dx = target[0] - origin[0];
    let dy = target[1] - origin[1];
    let dz = target[2] - origin[2];
    let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
    if !dist.is_finite() || dist < 1e-3 {
        return None;
    }
    let t_flight = (dist / nominal_speed_uu_s).clamp(
        f64::from(BOULDER_MIN_FLIGHT_TIME_SEC),
        f64::from(BOULDER_MAX_FLIGHT_TIME_SEC),
    );
    let vx = dx / t_flight;
    let vy = dy / t_flight;
    let vz = (dz + 0.5 * gravity_uu_s2 * t_flight * t_flight) / t_flight;
    let vel = [vx, vy, vz];
    if vel.iter().all(|c| c.is_finite()) && t_flight.is_finite() {
        Some((vel, t_flight))
    } else {
        None
    }
}

/// Returns `true` when a target at 3D distance `dist_3d_uu` with collision cylinder radius `target_radius_uu`
/// satisfies BL2's live-confirmed close-proximity threat condition `dist_3d - radius < 768.0`
/// (`AI_AWARENESS_LIVE.md` sec 0 & 8: `GD_Globals.General.Globals.AICloseThreatRadius`).
pub fn is_within_bl2_close_threat(dist_3d_uu: f64, target_radius_uu: f64) -> bool {
    if !dist_3d_uu.is_finite() || dist_3d_uu < 0.0 || !target_radius_uu.is_finite() || target_radius_uu < 0.0 {
        return false;
    }
    (dist_3d_uu - target_radius_uu).max(0.0) < BL2_AI_CLOSE_THREAT_RADIUS_UU
}

/// Evaluates the live-confirmed BL2 Phaselock hover bob target Z at `elapsed_sec` after lift completion:
/// `lift_end_z + 30.0 * sin(elapsed_sec * 0.5 * PI)` (`REALGAME_GROUND_TRUTH.md`, `0.001 uu` RMS over 435 frames).
pub fn phaselock_bob_target_z(lift_end_z: f64, elapsed_sec: f64) -> f64 {
    if !lift_end_z.is_finite() || !elapsed_sec.is_finite() {
        return lift_end_z;
    }
    lift_end_z + BL2_PHASELOCK_BOB_AMPLITUDE_UU * sin_f64(elapsed_sec * BL2_PHASELOCK_BOB_FREQ_RAD_PER_SEC)
}

/// Evaluates one frame of BL2's live-confirmed Phaselock vertical bob smoothing `VInterpTo(current_z, target_z, dt, 1.0)`
/// (`REALGAME_GROUND_TRUTH.md`, `0.001 uu` RMS over 435 frames).
pub fn phaselock_bob_vinterp(current_z: f64, target_z: f64, dt_sec: f64) -> f64 {
    if !current_z.is_finite() || !target_z.is_finite() || !dt_sec.is_finite() || dt_sec <= 0.0 {
        return current_z;
    }
    let alpha = (dt_sec * BL2_PHASELOCK_BOB_INTERP_SPEED).clamp(0.0, 1.0);
    current_z + (target_z - current_z) * alpha
}

/// Result of BL2's fixed-speed custom-gravity trajectory solver (`NATIVE_AI_LEAP_THROW.md` sec 3.2 & 4.2;
/// read from `Borderlands2.exe` / `WillowGame.upk`; UNVERIFIED live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bl2FixedSpeedArc {
    /// Launch velocity `(vx, vy, vz)` (uu/s) with fixed magnitude `speed_uu_s`.
    pub initial_velocity: [f64; 3],
    /// Exact horizontal flight duration `d_horiz / v_horiz` (seconds).
    pub flight_time_sec: f64,
    /// Solved downward gravity magnitude (uu/s^2, positive downward) landing the arc on `target`.
    pub gravity_uu_s2: f64,
    /// Equivalent UE3 custom gravity scale `gravity_uu_s2 / 1000.0`.
    pub custom_gravity_scale: f64,
    /// Launch elevation angle (radians), clamped to `[1 deg, 85 deg]`.
    pub launch_angle_rad: f64,
    /// Peak height above `origin[2]` reached along the arc (uu; `d_horiz * tan(angle) / 4` on flat ground).
    pub apex_height_above_origin_uu: f64,
}

/// Solves BL2's fixed-speed, custom-gravity ballistic arc used by Bullymong leaps (`Action_LeapAtTarget`) and
/// thrown ice rocks (`Behavior_AIThrowProjectileAtTarget`):
/// - `angle = elev + angle_pct * (PI/2 - elev)`, clamped to `[1 deg, 85 deg]`;
/// - `v_horiz = speed * cos(angle)`, `v_vert = speed * sin(angle)`;
/// - `t = d_horiz / v_horiz`;
/// - `g_down = -2 * (dz - t * v_vert) / t^2`, `custom_gravity_scale = g_down / 1000`.
///
/// Read from `Borderlands2.exe` & `WillowGame.upk` (`NATIVE_AI_LEAP_THROW.md` sec 3.2 & 4.2; UNVERIFIED live).
pub fn solve_bl2_fixed_speed_arc(
    origin: [f64; 3],
    target: [f64; 3],
    speed_uu_s: f64,
    angle_pct: f64,
) -> Option<Bl2FixedSpeedArc> {
    if !origin.iter().chain(target.iter()).all(|c| c.is_finite())
        || !speed_uu_s.is_finite()
        || speed_uu_s <= 1.0
        || !angle_pct.is_finite()
        || angle_pct <= 0.0
        || angle_pct >= 1.0
    {
        return None;
    }
    let dx = target[0] - origin[0];
    let dy = target[1] - origin[1];
    let dz = target[2] - origin[2];
    let d_horiz = sqrt_f64(dx * dx + dy * dy);
    if !d_horiz.is_finite() || d_horiz < 1.0 {
        return None;
    }
    let elev = atan2_f64(dz, d_horiz);
    let min_rad = std::f64::consts::PI / 180.0;
    let max_rad = 85.0 * (std::f64::consts::PI / 180.0);
    let launch_angle_rad = (elev + angle_pct * (std::f64::consts::FRAC_PI_2 - elev)).clamp(min_rad, max_rad);
    let v_horiz = speed_uu_s * cos_f64(launch_angle_rad);
    let v_vert = speed_uu_s * sin_f64(launch_angle_rad);
    if !v_horiz.is_finite() || v_horiz <= 1e-3 || !v_vert.is_finite() {
        return None;
    }
    let flight_time_sec = d_horiz / v_horiz;
    if !flight_time_sec.is_finite() || flight_time_sec <= 1e-4 {
        return None;
    }
    let gravity_uu_s2 = -2.0 * (dz - flight_time_sec * v_vert) / (flight_time_sec * flight_time_sec);
    if !gravity_uu_s2.is_finite() || gravity_uu_s2 <= 1e-3 {
        return None;
    }
    let ux = dx / d_horiz;
    let uy = dy / d_horiz;
    let initial_velocity = [ux * v_horiz, uy * v_horiz, v_vert];
    let apex_height_above_origin_uu = if v_vert > 0.0 {
        (v_vert * v_vert) / (2.0 * gravity_uu_s2)
    } else {
        0.0
    };
    if !initial_velocity.iter().all(|c| c.is_finite()) || !apex_height_above_origin_uu.is_finite() {
        return None;
    }
    Some(Bl2FixedSpeedArc {
        initial_velocity,
        flight_time_sec,
        gravity_uu_s2,
        custom_gravity_scale: gravity_uu_s2 / 1000.0,
        launch_angle_rad,
        apex_height_above_origin_uu,
    })
}

/// Probes downward for a walkable floor surface Z beneath `(pos[0], pos[1])` using a thin center-line probe
/// (`radius = 0, half_height = 8`) followed by a character-footprint probe (`radius = 24, half_height = 8`)
/// so both box brushes and zero-thickness `Brush::from_triangle` terrain meshes register cleanly (HOST STAND-IN, UNVERIFIED).
fn probe_walkable_floor_z(
    world: &CollisionWorld,
    pos: V3,
    half_height: f64,
    probe_up: f64,
    probe_down: f64,
) -> Option<(f64, V3)> {
    if !pos.iter().all(|c| c.is_finite()) || world.brushes().is_empty() {
        return None;
    }
    const PROBE_HH: f64 = 8.0;
    const PROBES: [Shape; 2] = [
        Shape::Cylinder { radius: 0.0, half_height: PROBE_HH },
        Shape::Cylinder { radius: 24.0, half_height: PROBE_HH },
    ];
    let x = pos[0];
    let y = pos[1];
    let z = pos[2];
    for probe in &PROBES {
        // Choose a ceiling-safe start Z: trace upward from current Z if clear, else lift above floor surface.
        let start_z = if !world.trace(probe, [x, y, z], [x, y, z]).start_solid {
            let up = world.trace(probe, [x, y, z], [x, y, z + probe_up]);
            up.end[2]
        } else {
            let mut found = None;
            for lift in [half_height + PROBE_HH, 2.0 * half_height + PROBE_HH] {
                let cand = [x, y, z + lift];
                if !world.trace(probe, cand, cand).start_solid {
                    found = Some(cand[2]);
                    break;
                }
            }
            match found {
                Some(sz) => sz,
                None => continue,
            }
        };
        let end_z = z - half_height - probe_down;
        if end_z >= start_z {
            continue;
        }
        let tr = world.trace(probe, [x, y, start_z], [x, y, end_z]);
        if !tr.start_solid
            && tr.blocked()
            && tr.end[2].is_finite()
            && tr.normal[2].is_finite()
            && tr.normal[2] >= AI_WALKABLE_FLOOR_Z
        {
            let floor_surface_z = tr.end[2] - PROBE_HH;
            if floor_surface_z.is_finite() {
                return Some((floor_surface_z, tr.normal));
            }
        }
    }
    None
}

/// Computes a non-penetrating standing centre Z on a walkable floor surface for `shape` (exact on both flat
/// floors and sloped ramps; HOST STAND-IN, UNVERIFIED in game).
fn resting_center_on_floor(world: &CollisionWorld, shape: &Shape, x: f64, y: f64, floor_surface_z: f64) -> Option<V3> {
    let hh = shape.half_height();
    let flat_cand = [x, y, floor_surface_z + hh + SKIN];
    if !world.trace(shape, flat_cand, flat_cand).start_solid {
        return Some(flat_cand);
    }
    // On a tilted ramp, the cylinder rim reaches lower than its centre; sweep shape downward from above the ramp.
    let radius = shape.extent()[0];
    let lift_z = floor_surface_z + hh + radius + 16.0;
    let start = [x, y, lift_z];
    if !world.trace(shape, start, start).start_solid {
        let down = world.trace(shape, start, [x, y, floor_surface_z]);
        if !down.start_solid && down.blocked() && down.normal[2] >= AI_WALKABLE_FLOOR_Z {
            return Some(down.end);
        }
    }
    None
}

/// Clamps a solved Bullymong/ground-enemy leap arc to strict physical safety bounds:
/// - gravity `>= AI_GRAVITY_UU_S2` (`980 uu/s^2`),
/// - airborne duration `<= MAX_BULLYMONG_LEAP_AIRBORNE_SEC` (`1.35 s`),
/// - peak apex `<= MAX_BULLYMONG_LEAP_APEX_UU` (`220 uu`) above launch floor `origin[2]`.
///
/// Guarantees a leaping enemy can never fly unboundedly into the sky on long or uphill arcs
/// (HOST STAND-IN guardrail, UNVERIFIED in game).
fn clamp_leap_arc_to_physical_bounds(
    origin: [f64; 3],
    target: [f64; 3],
    arc: Bl2FixedSpeedArc,
) -> ([f64; 3], f64, f32) {
    let max_t_for_apex = sqrt_f64((8.0 * MAX_BULLYMONG_LEAP_APEX_UU) / AI_GRAVITY_UU_S2);
    let max_t = max_t_for_apex.min(f64::from(MAX_BULLYMONG_LEAP_AIRBORNE_SEC));
    let mut t = arc.flight_time_sec.clamp(0.18, max_t);
    let mut vx = arc.initial_velocity[0];
    let mut vy = arc.initial_velocity[1];
    let mut g = arc.gravity_uu_s2.max(AI_GRAVITY_UU_S2);
    let dz = (target[2] - origin[2]).clamp(-AI_GROUND_RECOVERY_DOWN_UU, MAX_BULLYMONG_LEAP_APEX_UU * 0.90);

    // Re-solve vertical velocity for `(dz, t, g)` and cap apex strictly to `<= MAX_BULLYMONG_LEAP_APEX_UU`.
    let mut vz = (dz / t) + 0.5 * g * t;
    let apex = if vz > 0.0 { (vz * vz) / (2.0 * g) } else { 0.0 };
    if apex > MAX_BULLYMONG_LEAP_APEX_UU {
        // Compute the exact gravity `g_cap >= AI_GRAVITY_UU_S2` keeping apex <= MAX_BULLYMONG_LEAP_APEX_UU.
        let target_apex = MAX_BULLYMONG_LEAP_APEX_UU;
        let flat_g = (8.0 * target_apex) / (t * t);
        if flat_g >= AI_GRAVITY_UU_S2 {
            g = flat_g;
            vz = ((dz / t) + 0.5 * g * t).min(sqrt_f64(2.0 * g * target_apex));
        } else {
            g = AI_GRAVITY_UU_S2;
            t = t.min(max_t_for_apex);
            vz = ((dz / t) + 0.5 * g * t).min(sqrt_f64(2.0 * g * target_apex));
        }
    }

    // Keep horizontal launch speed finite and sane if flight time was clamped.
    let h_speed = sqrt_f64(vx * vx + vy * vy);
    if !h_speed.is_finite() {
        vx = 0.0;
        vy = 0.0;
    } else if h_speed > BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S {
        let scale = BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S / h_speed;
        vx *= scale;
        vy *= scale;
    }
    ([vx, vy, vz], g, t as f32)
}

/// Sweeps a leaping enemy cleanly down onto the nearest walkable floor on leap timeout/wall-stall,
/// falling back to `fallback_grounded_z` only when no floor brush exists beneath it (HOST STAND-IN, UNVERIFIED).
fn ground_after_leap_timeout(
    world: &CollisionWorld,
    shape: &Shape,
    pos: V3,
    fallback_grounded_z: f64,
) -> V3 {
    let down = world.trace(shape, pos, [pos[0], pos[1], pos[2] - AI_GROUND_RECOVERY_DOWN_UU]);
    if !down.start_solid && down.blocked() && down.normal[2] >= AI_WALKABLE_FLOOR_Z {
        return down.end;
    }
    let hh = shape.half_height();
    if let Some((floor_z, _)) = probe_walkable_floor_z(world, pos, hh, AI_MAX_STEP_HEIGHT_UU, AI_GROUND_RECOVERY_DOWN_UU)
        && let Some(grounded) = resting_center_on_floor(world, shape, pos[0], pos[1], floor_z)
    {
        return grounded;
    }
    [pos[0], pos[1], pos[2].min(fallback_grounded_z)]
}

/// Grounds a newly spawned enemy location onto walkable collision geometry if present (HOST STAND-IN, UNVERIFIED).
fn ground_spawn_point(world: &CollisionWorld, shape: &Shape, loc: V3) -> V3 {
    let hh = shape.half_height();
    if let Some((floor_z, _)) = probe_walkable_floor_z(world, loc, hh, 256.0, 2048.0)
        && let Some(grounded) = resting_center_on_floor(world, shape, loc[0], loc[1], floor_z)
    {
        return grounded;
    }
    ensure_enemy_floor_clearance(world, shape, loc)
}

/// Lifts a pawn sitting flush on or embedded in a floor brush onto the standing skin margin without teleporting
/// through walls or ceilings (HOST STAND-IN, UNVERIFIED in game).
fn ensure_enemy_floor_clearance(world: &CollisionWorld, shape: &Shape, pos: V3) -> V3 {
    if !world.trace(shape, pos, pos).start_solid {
        return pos;
    }
    let skin_lift = [pos[0], pos[1], pos[2] + 2.0 * SKIN];
    if !world.trace(shape, skin_lift, skin_lift).start_solid {
        return skin_lift;
    }
    let hh = shape.half_height();
    if let Some((floor_z, _)) = probe_walkable_floor_z(world, pos, hh, 48.0, AI_GROUND_RECOVERY_DOWN_UU)
        && let Some(grounded) = resting_center_on_floor(world, shape, pos[0], pos[1], floor_z)
    {
        return grounded;
    }
    pos
}

/// Traces downward from a grounded enemy's position by [`AI_FLOOR_SNAP_DOWN_UU`] to keep it seated on terrain,
/// slopes, and descending stairs (HOST STAND-IN, UNVERIFIED in game).
fn snap_grounded_enemy_to_floor(world: &CollisionWorld, shape: &Shape, pos: V3) -> Option<V3> {
    if world.brushes().is_empty() {
        return None;
    }
    let down = world.trace(shape, pos, [pos[0], pos[1], pos[2] - AI_FLOOR_SNAP_DOWN_UU]);
    if !down.start_solid && down.blocked() && down.normal[2] >= AI_WALKABLE_FLOOR_Z {
        return Some(down.end);
    }
    // Also retry with the thin/footprint floor probe when the cylinder grazed a steep edge or started flush.
    let hh = shape.half_height();
    if let Some((floor_z, _)) = probe_walkable_floor_z(world, pos, hh, 48.0, AI_FLOOR_SNAP_DOWN_UU)
        && let Some(grounded) = resting_center_on_floor(world, shape, pos[0], pos[1], floor_z)
    {
        return Some(grounded);
    }
    None
}

/// Attempts a bounded stair/curb step-up (`AI_MAX_STEP_HEIGHT_UU`) over a blocking riser onto a walkable floor
/// (HOST STAND-IN, UNVERIFIED in game). Returns `Some((new_pos, remaining_after_over))` on success.
fn try_enemy_step_up(world: &CollisionWorld, shape: &Shape, pos: V3, across_xy: [f64; 2]) -> Option<(V3, V3)> {
    let across_len = sqrt_f64(across_xy[0] * across_xy[0] + across_xy[1] * across_xy[1]);
    if across_len <= 1e-6 {
        return None;
    }
    let up = world.trace(shape, pos, [pos[0], pos[1], pos[2] + AI_MAX_STEP_HEIGHT_UU]);
    if up.start_solid {
        return None;
    }
    let lifted = up.end[2] - pos[2];
    if lifted <= SKIN {
        return None;
    }
    let over = world.trace(
        shape,
        up.end,
        [up.end[0] + across_xy[0], up.end[1] + across_xy[1], up.end[2]],
    );
    if over.start_solid {
        return None;
    }
    let moved_xy = dist_2d(up.end, over.end);
    if moved_xy < 0.25 * across_len.min(1.0) {
        return None;
    }
    let down = world.trace(
        shape,
        over.end,
        [over.end[0], over.end[1], over.end[2] - lifted - 2.0 * SKIN],
    );
    if down.start_solid || !down.blocked() || down.normal[2] < AI_WALKABLE_FLOOR_Z {
        return None;
    }
    let rem_frac = (1.0 - over.fraction).max(0.0);
    let rem = if over.blocked() && rem_frac > 1e-6 {
        // Project remaining move along the upper wall normal hit during `over`.
        let n_len = sqrt_f64(over.normal[0] * over.normal[0] + over.normal[1] * over.normal[1]);
        if n_len > 1e-6 {
            let nx = over.normal[0] / n_len;
            let ny = over.normal[1] / n_len;
            let lx = across_xy[0] * rem_frac;
            let ly = across_xy[1] * rem_frac;
            let into = lx * nx + ly * ny;
            if into < 0.0 {
                [lx - nx * into, ly - ny * into, 0.0]
            } else {
                [lx, ly, 0.0]
            }
        } else {
            [0.0; 3]
        }
    } else {
        [0.0; 3]
    };
    Some((down.end, rem))
}

/// Sweeps an enemy collision cylinder horizontally through `world` with ramp deflection, stair step-up, and up
/// to 2 wall-slide iterations along hit normals (HOST STAND-IN, UNVERIFIED in game).
/// Returns `(final_pos, hit_wall)`.
fn move_enemy_horizontal_with_slide(
    world: &CollisionWorld,
    shape: &Shape,
    start: V3,
    delta_xy: [f64; 2],
) -> (V3, bool) {
    if !start.iter().all(|c| c.is_finite())
        || !delta_xy[0].is_finite()
        || !delta_xy[1].is_finite()
    {
        return (start, false);
    }
    let mut pos = start;
    let mut remaining = [delta_xy[0], delta_xy[1], 0.0];
    let mut wall_normals: [[f64; 2]; 2] = [[0.0; 2]; 2];
    let mut wall_count = 0usize;
    let mut hit_wall = false;
    let mut stepped = false;

    // 1 initial sweep + up to 2 slide iterations.
    for _ in 0..3 {
        let rem_len = sqrt_f64(
            remaining[0] * remaining[0] + remaining[1] * remaining[1] + remaining[2] * remaining[2],
        );
        if rem_len <= 1e-6 {
            break;
        }
        let target = [
            pos[0] + remaining[0],
            pos[1] + remaining[1],
            pos[2] + remaining[2],
        ];
        let hit = world.trace(shape, pos, target);
        if hit.start_solid {
            if !hit.blocked() {
                pos = hit.end;
            } else {
                hit_wall = true;
            }
            break;
        }
        pos = hit.end;
        if !hit.blocked() {
            break;
        }

        let rem_frac = (1.0 - hit.fraction).max(0.0);
        let left = [
            remaining[0] * rem_frac,
            remaining[1] * rem_frac,
            remaining[2] * rem_frac,
        ];

        // Walkable ramp: redirect horizontal remainder up along the ramp plane.
        if hit.normal[2] >= AI_WALKABLE_FLOOR_Z {
            let rise = -(hit.normal[0] * left[0] + hit.normal[1] * left[1]) / hit.normal[2];
            if rise.is_finite() {
                remaining = [left[0], left[1], rise];
                continue;
            }
        }

        // Low riser / stair step: attempt one bounded step-up before sliding as a wall.
        if !stepped {
            stepped = true;
            if let Some((stepped_pos, after_step_rem)) = try_enemy_step_up(world, shape, pos, [left[0], left[1]]) {
                pos = stepped_pos;
                remaining = after_step_rem;
                continue;
            }
        }

        // Solid wall: slide horizontally along the wall tangent plane.
        hit_wall = true;
        let n_len = sqrt_f64(hit.normal[0] * hit.normal[0] + hit.normal[1] * hit.normal[1]);
        if n_len <= 1e-6 {
            break;
        }
        let nx = hit.normal[0] / n_len;
        let ny = hit.normal[1] / n_len;
        let into = left[0] * nx + left[1] * ny;
        let mut sx = if into < 0.0 { left[0] - nx * into } else { left[0] };
        let mut sy = if into < 0.0 { left[1] - ny * into } else { left[1] };

        // Corner crease guard: if the slide pushes back into a previously hit wall, stop cleanly.
        for prev in &wall_normals[..wall_count] {
            if sx * prev[0] + sy * prev[1] < -1e-9 {
                sx = 0.0;
                sy = 0.0;
                break;
            }
        }
        if wall_count < wall_normals.len() {
            wall_normals[wall_count] = [nx, ny];
            wall_count += 1;
        }
        remaining = [sx, sy, 0.0];
    }

    (pos, hit_wall)
}

fn unit_dir_2d(from: [f64; 3], to: [f64; 3]) -> Option<(f64, f64)> {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let len = sqrt_f64(dx * dx + dy * dy);
    if !len.is_finite() || len <= 1e-6 {
        None
    } else {
        Some((dx / len, dy / len))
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
            blueprint: None,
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
            blueprint: None,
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
            blueprint: None,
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
            blueprint: None,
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
            blueprint: None,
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
            blueprint: None,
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
            blueprint: None,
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
            blueprint: None,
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
            blueprint: None,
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
            blueprint: None,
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
    fn unified_director_story_encounter_control_and_blueprint_overrides() {
        assert!(is_glacial_story_map("Glacial_P"));
        assert!(is_glacial_story_map("Glacial_Dynamic.upk"));
        assert!(!is_glacial_story_map("SouthernShelf_P"));
        assert!(is_southern_shelf_story_map("SouthernShelf_P"));
        assert!(is_southern_shelf_story_map("SouthernShelf_Dynamic.upk"));
        assert!(!is_southern_shelf_story_map("Glacial_P"));

        // Cooked EnemyBlueprint overrides legacy WorldEnemyKind fallback stats + drives BehaviorHooks.
        let hooks = EnemyBehaviorHooks {
            provider_paths: vec!["Synth.Provider_0".to_string()],
            values_decoded: true,
            triggers: vec![
                EnemyBehaviorTrigger {
                    sequence_name: "Default".to_string(),
                    event_name: "OnSpawn".to_string(),
                    kind: EnemyBehaviorTriggerKind::OnSpawn,
                    behavior_classes: vec!["Synth.Behavior_SpawnFx".to_string()],
                    max_trigger_count: 1,
                    re_trigger_delay_sec: 0.0,
                    fired_count: 0,
                    cooldown_remaining_sec: 0.0,
                },
                EnemyBehaviorTrigger {
                    sequence_name: "Default".to_string(),
                    event_name: "OnTakeDamage".to_string(),
                    kind: EnemyBehaviorTriggerKind::OnHealthThreshold { fraction: 0.66 },
                    behavior_classes: vec!["WillowGame.Behavior_CompareFloat".to_string()],
                    max_trigger_count: 1,
                    re_trigger_delay_sec: 0.0,
                    fired_count: 0,
                    cooldown_remaining_sec: 0.0,
                },
                EnemyBehaviorTrigger {
                    sequence_name: "Default".to_string(),
                    event_name: "OnDeath".to_string(),
                    kind: EnemyBehaviorTriggerKind::OnDeath,
                    behavior_classes: vec!["Synth.Behavior_DropLoot".to_string()],
                    max_trigger_count: 1,
                    re_trigger_delay_sec: 0.0,
                    fired_count: 0,
                    cooldown_remaining_sec: 0.0,
                },
            ],
        };
        let bp = Arc::new(EnemyBlueprint {
            balance_path: "Synth.PawnBalance_FrostBeast".to_string(),
            ai_class_path: Some("Synth.CharClass_FrostBeast".to_string()),
            ai_def_path: Some("Synth.AIDef_FrostBeast".to_string()),
            den_def_path: Some("Synth.AIDenDef_FrostBeast".to_string()),
            display_name: Some("Cooked Frost Alpha".to_string()),
            health_multiplier: Some(4.0),
            base_health: None,
            shield_capacity: Some(0.0),
            non_weapon_damage_multiplier: Some(1.25),
            move_speed_uu: Some(460.0),
            collision_cylinder_uu: Some((88.0, 92.0)),
            aggro_radius_uu: Some(3200.0),
            min_engagement_time_sec: Some(12.0),
            min_provoked_time_sec: Some(28.0),
            xp_reward: Some(330),
            is_champion: true,
            behavior_hooks: hooks,
        });

        let kd_den = WorldEnemySpawnPoint {
            id: "Glacial_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_36.PopDef_PrimalBeastKnuckleDragger".to_string(),
            level_name: "Glacial_Dynamic".to_string(),
            location: [600.0, 0.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BossKnuckleDragger,
            is_boss: true,
            den_radius_uu: 200.0,
            max_active: 1,
            respawn_delay_sec: 0.0,
            blueprint: Some(Arc::clone(&bp)),
        };
        let mut dir = WorldEncounterDirector::new(vec![kd_den], 0x5150).with_enemy_level(2);

        // 1. Gated off during Eye-Rip: approaching within activation range must NOT spawn KD.
        assert_eq!(dir.set_encounter_enabled("knuckle_dragger", false), 1);
        let gated_rep = dir.step([500.0, 0.0, 0.0], 0.1);
        assert!(gated_rep.spawned_ids.is_empty());
        assert!(dir.enemies_matching_boss_id("knuckle_dragger").is_empty());
        assert!(!dir.is_encounter_defeated("knuckle_dragger"));

        // 2. Re-enable after Eye-Rip -> KD spawns with cooked EnemyBlueprint overrides & OnSpawn fired.
        assert_eq!(dir.set_encounter_enabled("knuckle_dragger", true), 1);
        let live_rep = dir.step([500.0, 0.0, 0.0], 0.1);
        assert_eq!(live_rep.spawned_ids.len(), 1);
        let kd_id = live_rep.spawned_ids[0];
        let kd = dir.enemy(kd_id).unwrap();
        assert_eq!(kd.display_name(), "Cooked Frost Alpha");
        assert_eq!(kd.collision_cylinder_uu(), (88.0, 92.0));
        assert!((kd.effective_move_speed_uu() - 460.0).abs() < 1e-3);
        assert_eq!(kd.aggro_radius_uu(1800.0), 3200.0);
        assert_eq!(kd.xp_reward(), 330);
        assert_eq!(kd.den_forget_times_sec(), (12.0, 28.0));
        assert_eq!(dir.enemies_matching_boss_id("knuckle_dragger").len(), 1);
        assert!(kd.fired_behavior_events.iter().any(|e| e == "Default:OnSpawn"));

        // 3. Damage below 66% threshold fires OnHealthThreshold; lethal damage fires OnDeath & defeats encounter.
        let half_hp = kd.max_hp * 0.5;
        let _ = dir.apply_damage(kd_id, half_hp, None).unwrap();
        assert!(
            dir.enemy(kd_id)
                .unwrap()
                .fired_behavior_events
                .iter()
                .any(|e| e == "Default:OnTakeDamage")
        );
        let kill = dir.apply_damage(kd_id, 9999.0, None).unwrap();
        assert!(kill.killed);
        assert!(
            dir.enemy(kd_id)
                .unwrap()
                .fired_behavior_events
                .iter()
                .any(|e| e == "Default:OnDeath")
        );
        assert!(dir.is_encounter_defeated("knuckle_dragger"));

        // 4. spawn_scripted_enemy is idempotent and integrates cleanly with boss/tag queries.
        let s1 = dir
            .spawn_scripted_enemy(
                ScriptedEnemySpawn {
                    scripted_id: "synth_boss_boom".to_string(),
                    level_name: "SouthernShelf_P".to_string(),
                    location: [1200.0, 0.0, 0.0],
                    yaw_deg: 90.0,
                    archetype: WorldEnemyKind::BossBoomBewm,
                    level: 4,
                    max_hp_override: Some(420.0),
                    max_shield_override: Some(40.0),
                    display_name_override: Some("Boom".to_string()),
                    boss_id: Some("boom_bewm".to_string()),
                    encounter_tag: Some("boom_bewm_wave".to_string()),
                    blueprint: None,
                },
                None,
            )
            .expect("spawn scripted Boom");
        let s2 = dir
            .spawn_scripted_enemy(
                ScriptedEnemySpawn {
                    scripted_id: "synth_boss_boom".to_string(),
                    level_name: "SouthernShelf_P".to_string(),
                    location: [1200.0, 0.0, 0.0],
                    yaw_deg: 90.0,
                    archetype: WorldEnemyKind::BossBoomBewm,
                    level: 4,
                    max_hp_override: Some(420.0),
                    max_shield_override: Some(40.0),
                    display_name_override: Some("Boom".to_string()),
                    boss_id: Some("boom_bewm".to_string()),
                    encounter_tag: Some("boom_bewm_wave".to_string()),
                    blueprint: None,
                },
                None,
            )
            .expect("idempotent scripted Boom lookup");
        assert_eq!(s1, s2, "spawn_scripted_enemy must be idempotent by scripted_id");
        assert_eq!(dir.enemies_matching_boss_id("boom_bewm").len(), 1);
        assert_eq!(dir.enemy(s1).unwrap().display_name(), "Boom");
    }

    #[test]
    fn decode_behavior_hooks_reads_bvar_flag_with_dynamic_enum_and_refuses_missing_enum() {
        use ow_package::testkit::{Export, PackageBuilder};

        // Build a synthetic BehaviorProviderDefinition whose single sequence has:
        //   var 0: BVAR_Flag  (8 bytes in VALUE_SIZES)
        //   var 1: BVAR_Float (4 bytes, value = 0.66_f32)
        // linked to Behavior_CompareFloat on OnTakeDamage -> trailing value block is 12 bytes.
        let build_pkg = |include_enum: bool| -> (Package, i32) {
            let mut b = PackageBuilder::new_empty();
            let pkg_core = b.add_import("Core", "Package", 0, "Core");
            let pkg_gfw = b.add_import("Core", "Package", 0, "GearboxFramework");
            let cls_enum = b.add_import("Core", "Class", pkg_core, "Enum");
            let cls_bpd = b.add_import("Core", "Class", pkg_gfw, "BehaviorProviderDefinition");
            let cls_cmp = b.add_import("Core", "Class", pkg_gfw, "Behavior_CompareFloat");

            if include_enum {
                // Create outer `BehaviorProviderDefinition` and child `Enum` named `EBehaviorVariableType`
                // with a deliberately NON-DEFAULT ordering to prove no hardcoded byte table is used!
                let outer_bpd_class = b.add_export(cls_bpd, "BehaviorProviderDefinition", [0u8; 4]);
                let mut enum_payload = Vec::new();
                enum_payload.extend_from_slice(&0i32.to_le_bytes()); // NetIndex
                enum_payload.extend_from_slice(&b.none()); // None
                enum_payload.extend_from_slice(&0i32.to_le_bytes()); // Next
                let names = ["BVAR_None", "BVAR_Flag", "BVAR_Float"];
                enum_payload.extend_from_slice(&(names.len() as i32).to_le_bytes());
                for &n in &names {
                    enum_payload.extend_from_slice(&b.fname(n, 0));
                }
                let mut exp = Export::new(cls_enum, "EBehaviorVariableType", enum_payload);
                exp.outer = outer_bpd_class;
                let _ = b.add_export_with(exp);
            }

            let mut cmp_payload = vec![0u8; 4];
            cmp_payload.extend_from_slice(&b.none());
            let e_cmp = b.add_export(cls_cmp, "Behavior_CompareFloat_0", cmp_payload);

            // VariableData[0] = { Type = 1 (BVAR_Flag) }, VariableData[1] = { Type = 2 (BVAR_Float) }
            let mut var_bytes = Vec::new();
            for t in [1i32, 2i32] {
                var_bytes.extend_from_slice(&b.int_tag("Type", t));
                var_bytes.extend_from_slice(&b.none());
            }

            // ConsolidatedLinkedVariables = [1] (pointing to var 1 = BVAR_Float)
            let lv_bytes = 1i32.to_le_bytes().to_vec();

            // ConsolidatedVariableLinkData[0] = { LinkedVariables = { ArrayIndexAndLength = (0 << 16) | 1 } }
            let mut vl_sub = b.int_tag("ArrayIndexAndLength", 1);
            vl_sub.extend_from_slice(&b.none());
            let mut vl_bytes = b.struct_tag("LinkedVariables", "BehaviorSubArray", &vl_sub);
            vl_bytes.extend_from_slice(&b.none());

            // BehaviorData2[0] = { Behavior = e_cmp, LinkedVariables = { ArrayIndexAndLength = (0 << 16) | 1 } }
            let mut beh_sub = b.int_tag("ArrayIndexAndLength", 1);
            beh_sub.extend_from_slice(&b.none());
            let mut beh_bytes = b.object_tag("Behavior", e_cmp);
            beh_bytes.extend_from_slice(&b.struct_tag("LinkedVariables", "BehaviorSubArray", &beh_sub));
            beh_bytes.extend_from_slice(&b.none());

            // ConsolidatedOutputLinkData[0] = { LinkIdAndLinkedBehavior = 0 } (behavior idx 0)
            let mut ol_bytes = b.int_tag("LinkIdAndLinkedBehavior", 0);
            ol_bytes.extend_from_slice(&b.none());

            // EventData2[0] = { UserData = { EventName = "OnTakeDamage" }, OutputLinks = { ArrayIndexAndLength = 1 } }
            let mut ud_bytes = b.name_tag("EventName", "OnTakeDamage");
            ud_bytes.extend_from_slice(&b.none());
            let mut ev_sub = b.int_tag("ArrayIndexAndLength", 1);
            ev_sub.extend_from_slice(&b.none());
            let mut ev_bytes = b.struct_tag("UserData", "BehaviorEventUserData", &ud_bytes);
            ev_bytes.extend_from_slice(&b.struct_tag("OutputLinks", "BehaviorSubArray", &ev_sub));
            ev_bytes.extend_from_slice(&b.none());

            // BehaviorSequences[0]
            let mut seq_bytes = b.name_tag("BehaviorSequenceName", "Default");
            seq_bytes.extend_from_slice(&b.array_tag("VariableData", 2, &var_bytes));
            seq_bytes.extend_from_slice(&b.array_tag("ConsolidatedLinkedVariables", 1, &lv_bytes));
            seq_bytes.extend_from_slice(&b.array_tag("ConsolidatedVariableLinkData", 1, &vl_bytes));
            seq_bytes.extend_from_slice(&b.array_tag("BehaviorData2", 1, &beh_bytes));
            seq_bytes.extend_from_slice(&b.array_tag("ConsolidatedOutputLinkData", 1, &ol_bytes));
            seq_bytes.extend_from_slice(&b.array_tag("EventData2", 1, &ev_bytes));
            seq_bytes.extend_from_slice(&b.none());

            let mut bpd_payload = vec![0u8; 4];
            bpd_payload.extend_from_slice(&b.array_tag("BehaviorSequences", 1, &seq_bytes));
            bpd_payload.extend_from_slice(&b.none());
            // Trailing untagged value block: 8 bytes for BVAR_Flag + 4 bytes for BVAR_Float (0.66) = 12 bytes!
            bpd_payload.extend_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
            bpd_payload.extend_from_slice(&0.66_f32.to_bits().to_le_bytes());

            let e_bpd = b.add_export(cls_bpd, "BehaviorProviderDefinition_Synth", bpd_payload);
            let raw = b.build();
            let pkg = Package::from_bytes(
                PathBuf::from("SynthBpd.upk"),
                "SynthBpd".to_string(),
                &raw,
            )
            .expect("valid synthetic package");
            (pkg, e_bpd)
        };

        // 1. With dynamically read enum (`BVAR_Flag` = 8 bytes + `BVAR_Float` = 4 bytes), exact consumption passes!
        let (pkg_with_enum, idx_with) = build_pkg(true);
        let hooks_ok = decode_behavior_hooks_from_package(&pkg_with_enum, idx_with)
            .expect("decode behavior hooks with enum");
        assert!(
            hooks_ok.values_decoded,
            "dynamically read enum with BVAR_Flag (8 B) + BVAR_Float (4 B) must satisfy exact value-block oracle"
        );
        assert_eq!(hooks_ok.triggers.len(), 1);
        match &hooks_ok.triggers[0].kind {
            EnemyBehaviorTriggerKind::OnHealthThreshold { fraction } => {
                assert!((fraction - 0.66).abs() < 1e-4);
            }
            other => panic!("expected OnHealthThreshold(0.66), got {other:?}"),
        }

        // 2. Without `EBehaviorVariableType` enum, MUST refuse to guess byte order (`values_decoded == false`)!
        let (pkg_no_enum, idx_no) = build_pkg(false);
        let hooks_no_enum = decode_behavior_hooks_from_package(&pkg_no_enum, idx_no)
            .expect("decode behavior hooks metadata without enum");
        assert!(
            !hooks_no_enum.values_decoded,
            "missing EBehaviorVariableType enum must refuse value-block decoding (values_decoded == false)"
        );
        assert_eq!(hooks_no_enum.triggers.len(), 1);
        assert_eq!(hooks_no_enum.triggers[0].kind, EnemyBehaviorTriggerKind::OnDamaged);
    }

    #[test]
    fn encounter_matches_tag_or_id_requires_token_boundaries_and_dual_boss_member_inference() {
        // Short tags must NOT substring-match unrelated den IDs!
        assert!(!encounter_matches_tag_or_id(
            "a",
            "Glacial_Dynamic.PopulationOpportunityDen_0",
            WorldEnemyKind::BullymongAdult,
            None,
            None,
            None,
        ));
        assert!(!encounter_matches_tag_or_id(
            "den",
            "Glacial_Dynamic.PopulationOpportunityDen_0",
            WorldEnemyKind::BullymongAdult,
            None,
            None,
            None,
        ));
        // Exact token-boundary / boss alias matches still work cleanly.
        assert!(encounter_matches_tag_or_id(
            "knuckle_dragger",
            "Glacial_Dynamic.PopDef_KnuckleDragger",
            WorldEnemyKind::BossKnuckleDragger,
            None,
            Some("knuckle_dragger"),
            None,
        ));
        // Dual-boss member inference distinguishes cooked Boom vs Bewm dens cleanly.
        assert_eq!(
            infer_dual_boss_member_id("boom_bewm", None, "SouthernShelf_P.PopDef_Boom", "Boom"),
            Some("boom")
        );
        assert_eq!(
            infer_dual_boss_member_id("boom_bewm", None, "SouthernShelf_P.PopDef_Bewm", "Bewm"),
            Some("bewm")
        );
        assert_eq!(
            infer_dual_boss_member_id("boom_bewm", Some("bewm"), "scripted.bewm", "Bewm"),
            Some("bewm")
        );
        assert_eq!(
            infer_dual_boss_member_id("boom_bewm", None, "SouthernShelf_P.PopDef_BoomAndBewm", "Boom & Bewm"),
            None
        );
    }

    #[test]
    fn extract_enemy_blueprint_from_synthetic_upk_chain_and_cache() {
        use ow_package::testkit::PackageBuilder;

        let mut b = PackageBuilder::new_empty();
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_den = b.add_import("Core", "Class", pkg_willow, "PopulationOpportunityDen");
        let cls_pop = b.add_import("Core", "Class", pkg_willow, "WillowPopulationDefinition");
        let cls_fac = b.add_import("Core", "Class", pkg_willow, "PopulationFactoryBalancedAIPawn");
        let cls_bal = b.add_import("Core", "Class", pkg_willow, "AIPawnBalanceDefinition");
        let cls_pawn = b.add_import("Core", "Class", pkg_willow, "WillowAIPawn");
        let cls_cyl = b.add_import("Core", "Class", pkg_engine, "CylinderComponent");
        let cls_aic = b.add_import("Core", "Class", pkg_willow, "AIClassDefinition");
        let cls_aid = b.add_import("Core", "Class", pkg_willow, "WillowAIDefinition");
        let cls_ddef = b.add_import("Core", "Class", pkg_willow, "WillowAIDenDefinition");

        let build_payload = |b: &mut PackageBuilder, prefix: &[u8], tags: Vec<Vec<u8>>| -> Vec<u8> {
            let mut out = prefix.to_vec();
            for t in tags {
                out.extend_from_slice(&t);
            }
            out.extend_from_slice(&b.none());
            out
        };

        let p_ddef = {
            let t = vec![
                b.float_tag("MinEngagementTime", 11.0),
                b.float_tag("MinProvokedTime", 27.0),
            ];
            build_payload(&mut b, &[0u8; 4], t)
        };
        let e_ddef = b.add_export(cls_ddef, "AIDenDef_SynthBeast", p_ddef);

        let p_aid = {
            let t = vec![b.float_tag("TargetSearchRadius", 3840.0)];
            build_payload(&mut b, &[0u8; 4], t)
        };
        let e_aid = b.add_export(cls_aid, "AIDef_SynthBeast", p_aid);

        let p_aic = {
            let t = vec![
                b.str_tag("DefaultDisplayName", "Synth Beast Class"),
                b.float_tag("GroundSpeed", 475.0),
                b.object_tag("AIDef", e_aid),
            ];
            build_payload(&mut b, &[0u8; 4], t)
        };
        let e_aic = b.add_export(cls_aic, "CharClass_SynthBeast", p_aic);

        let p_cyl = {
            let t = vec![
                b.float_tag("CollisionRadius", 92.0),
                b.float_tag("CollisionHeight", 88.0),
            ];
            build_payload(&mut b, &[0u8; 8], t)
        };
        let e_cyl = b.add_export(cls_cyl, "CylinderComponent_0", p_cyl);

        let p_pawn = {
            let t = vec![
                b.object_tag("AIClass", e_aic),
                b.object_tag("CylinderComponent", e_cyl),
            ];
            build_payload(&mut b, &[0u8; 4], t)
        };
        let e_pawn = b.add_export(cls_pawn, "Pawn_SynthBeast", p_pawn);

        let p_bal = {
            let t = vec![
                b.bool_tag("Champion", true),
                b.float_tag("HealthMultiplier", 5.5),
                b.int_tag("ExperienceAwarded", 390),
                b.object_tag("AIPawnArchetype", e_pawn),
            ];
            build_payload(&mut b, &[0u8; 4], t)
        };
        let e_bal = b.add_export(cls_bal, "PawnBalance_SynthBeast", p_bal);

        let p_fac = {
            let t = vec![b.object_tag("PawnBalanceDefinition", e_bal)];
            build_payload(&mut b, &[0u8; 4], t)
        };
        let e_fac = b.add_export(cls_fac, "PopulationFactoryBalancedAIPawn_0", p_fac);

        let p_pop = {
            let mut elem = b.object_tag("SpawnFactory", e_fac);
            elem.extend_from_slice(&b.none());
            let t = vec![
                b.object_tag("AIDef", e_ddef),
                b.array_tag("ActorArchetypeList", 1, &elem),
            ];
            build_payload(&mut b, &[0u8; 4], t)
        };
        let e_pop = b.add_export(cls_pop, "PopDef_PrimalBeast_Synth", p_pop);

        let p_den = {
            let mut vec3_bytes = Vec::with_capacity(12);
            for f in [100.0_f32, 200.0_f32, 300.0_f32] {
                vec3_bytes.extend_from_slice(&f.to_le_bytes());
            }
            let t = vec![
                b.object_tag("PopulationDef", e_pop),
                b.struct_tag("Location", "Vector", &vec3_bytes),
            ];
            build_payload(&mut b, &[0u8; 26], t)
        };
        let e_den = b.add_export(cls_den, "PopulationOpportunityDen_0", p_den);

        let raw = b.build();
        let pkg = Package::from_bytes(
            PathBuf::from("SynthBlueprint_Dynamic.upk"),
            "SynthBlueprint_Dynamic".to_string(),
            &raw,
        )
        .expect("valid synthetic package");
        let mut cache = EnemyBlueprintCache::new();
        let bp1 = extract_enemy_blueprint_from_package(&pkg, e_den, &mut cache)
            .expect("synthetic UPK chain must decode into EnemyBlueprint");
        let bp2 = extract_enemy_blueprint_from_package(&pkg, e_den, &mut cache)
            .expect("second lookup must hit cache");
        assert!(Arc::ptr_eq(&bp1, &bp2), "EnemyBlueprintCache must reuse Arc on repeat lookup");
        assert_eq!(bp1.display_name.as_deref(), Some("Synth Beast Class"));
        assert_eq!(bp1.health_multiplier, Some(5.5));
        assert_eq!(bp1.move_speed_uu, Some(475.0));
        assert_eq!(bp1.collision_cylinder_uu, Some((92.0, 88.0)));
        assert_eq!(bp1.aggro_radius_uu, Some(3840.0));
        assert_eq!(bp1.min_engagement_time_sec, Some(11.0));
        assert_eq!(bp1.min_provoked_time_sec, Some(27.0));
        assert_eq!(bp1.xp_reward, Some(390));
        assert!(bp1.is_champion);

        let extracted = extract_population_dens_from_package(&pkg);
        assert_eq!(extracted.len(), 1);
        assert!(extracted[0].blueprint.is_some());
        assert_eq!(
            extracted[0].blueprint.as_ref().unwrap().move_speed_uu,
            Some(475.0)
        );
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

    fn synth_test_spawn(id: &str, loc: [f64; 3], archetype: WorldEnemyKind, max_active: usize) -> WorldEnemySpawnPoint {
        WorldEnemySpawnPoint {
            id: id.to_string(),
            level_name: "SynthParity_P".to_string(),
            location: loc,
            yaw_deg: 0.0,
            archetype,
            is_boss: archetype.is_boss(),
            den_radius_uu: 120.0,
            max_active,
            respawn_delay_sec: 120.0,
            blueprint: None,
        }
    }

    fn synth_box(min: [f64; 3], max: [f64; 3]) -> crate::movement::Brush {
        let mut pts = Vec::with_capacity(8);
        for i in 0..8 {
            pts.push([
                if i & 1 == 0 { min[0] } else { max[0] },
                if i & 2 == 0 { min[1] } else { max[1] },
                if i & 4 == 0 { min[2] } else { max[2] },
            ]);
        }
        crate::movement::Brush::from_hull(&pts, &[], 1).expect("synthetic brush")
    }

    #[test]
    fn bl2_cooked_archetype_speeds_profiles_and_flynt_fire_resistance() {
        assert_eq!(AI_MAX_STEP_HEIGHT_UU, 70.0);
        assert_eq!(WorldEnemyKind::BullymongMonglet.move_speed_uu(), 300.0);
        assert_eq!(WorldEnemyKind::BullymongAdult.move_speed_uu(), 375.0);
        assert_eq!(WorldEnemyKind::PsychoMelee.move_speed_uu(), 622.0);
        assert_eq!(WorldEnemyKind::MarauderRanged.move_speed_uu(), 400.0);
        assert_eq!(WorldEnemyKind::BossKnuckleDragger.move_speed_uu(), 500.0);
        assert_eq!(WorldEnemyKind::BossBoomBewm.move_speed_uu(), 350.0);
        assert_eq!(WorldEnemyKind::BossCaptainFlynt.move_speed_uu(), 350.0);

        let adult_prof = WorldEnemyKind::BullymongAdult.combat_profile();
        assert_eq!(adult_prof.melee_windup_sec, BL2_BULLYMONG_MELEE_WINDUP_SEC);
        assert_eq!(adult_prof.melee_recovery_sec, BL2_BULLYMONG_MELEE_INTERVAL_SEC);
        assert!(adult_prof.can_leap);
        assert_eq!(adult_prof.leap_min_range_uu, 1024.0);
        assert_eq!(adult_prof.leap_max_range_uu, 2048.0);
        assert_eq!(adult_prof.injured_health_pct, 0.20);
        assert_eq!(adult_prof.injured_speed_scale, 0.50);

        let psycho_prof = WorldEnemyKind::PsychoMelee.combat_profile();
        assert!(!psycho_prof.can_leap);
        assert_eq!(psycho_prof.injured_health_pct, 0.0);

        assert!(is_within_bl2_close_threat(800.0, 44.0)); // 800 - 44 = 756 < 768
        assert!(!is_within_bl2_close_threat(820.0, 44.0)); // 820 - 44 = 776 >= 768
        assert!(!is_within_bl2_close_threat(f64::NAN, 44.0));

        // Captain Flynt has cooked 95% Fire resistance (`0.05x` multiplier).
        let mut dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.flynt_fire",
                [400.0, 0.0, 0.0],
                WorldEnemyKind::BossCaptainFlynt,
                1,
            )],
            701,
        );
        let r0 = dir.step([0.0, 0.0, 0.0], 0.05);
        let fid = r0.spawned_ids[0];
        // Strip Flynt's 300 shield with kinetic damage first.
        let _ = dir.apply_damage(fid, 300.0, None);
        assert_eq!(dir.enemy(fid).unwrap().shield, 0.0);
        let hp_before = dir.enemy(fid).unwrap().hp;
        // 100 Fire damage * 0.05 (Flynt resist) * 1.5 (Fire vs flesh) = 7.5 HP damage.
        let fire_out = dir
            .apply_damage(fid, 100.0, Some(ElementalDotKind::Fire))
            .unwrap();
        assert!(
            (fire_out.health_damage - 7.5).abs() < 1e-3,
            "expected Flynt 95% fire resistance (7.5 HP), got {:?}",
            fire_out.health_damage
        );
        assert!((hp_before - dir.enemy(fid).unwrap().hp - 7.5).abs() < 1e-3);
    }

    #[test]
    fn melee_telegraphed_windup_lunge_dodge_and_interrupt_cancellation() {
        // 1. BullymongAdult enters telegraphed MeleeWindup (~0.41 s) with zero hit during telegraph,
        //    lunges forward, and deals melee damage once windup finishes.
        let mut dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.windup_bm",
                [150.0, 0.0, 0.0],
                WorldEnemyKind::BullymongAdult,
                1,
            )],
            702,
        );
        let init = dir.step([0.0, 0.0, 0.0], 0.05);
        let eid = init.spawned_ids[0];
        // Step into RushMelee and start windup.
        let r1 = dir.step([0.0, 0.0, 0.0], 0.05);
        assert_eq!(r1.player_melee_damage, 0.0);
        assert!(
            dir.enemy(eid).unwrap().is_winding_up_melee(),
            "expected MeleeWindup telegraph, got {:?}",
            dir.enemy(eid).unwrap().combat_action
        );
        let x_start_windup = dir.enemy(eid).unwrap().location[0];

        // Mid-windup (0.20 s elapsed < 0.41 s): still winding up, lunged closer, 0 damage so far.
        let r2 = dir.step([0.0, 0.0, 0.0], 0.20);
        assert_eq!(r2.player_melee_damage, 0.0);
        assert!(dir.enemy(eid).unwrap().is_winding_up_melee());
        assert!(
            dir.enemy(eid).unwrap().location[0] < x_start_windup,
            "melee windup must lunge forward toward player"
        );

        // Complete windup (+0.25 s -> 0.45 s >= 0.41 s): hit lands and enters MeleeRecovery.
        let r3 = dir.step([0.0, 0.0, 0.0], 0.25);
        assert!(r3.player_melee_damage > 0.0);
        assert!(matches!(
            dir.enemy(eid).unwrap().combat_action,
            EnemyCombatAction::MeleeRecovery { .. }
        ));

        // 2. Dodging outside melee reach mid-windup whiffs cleanly with zero damage.
        let mut dodge_dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.dodge_bm",
                [140.0, 0.0, 0.0],
                WorldEnemyKind::BullymongAdult,
                1,
            )],
            703,
        );
        let d0 = dodge_dir.step([0.0, 0.0, 0.0], 0.05);
        let did = d0.spawned_ids[0];
        let _ = dodge_dir.step([0.0, 0.0, 0.0], 0.05);
        assert!(dodge_dir.enemy(did).unwrap().is_winding_up_melee());
        let whiff = dodge_dir.step([-450.0, 0.0, 0.0], 0.50);
        assert_eq!(whiff.player_melee_damage, 0.0, "dodging outside windup reach must whiff cleanly");

        // 3. Stagger and Phaselock interrupt active melee windup cleanly (0 melee damage).
        let mut int_dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.interrupt_bm",
                [140.0, 0.0, 0.0],
                WorldEnemyKind::BullymongAdult,
                1,
            )],
            704,
        );
        let i0 = int_dir.step([0.0, 0.0, 0.0], 0.05);
        let iid = i0.spawned_ids[0];
        let _ = int_dir.step([0.0, 0.0, 0.0], 0.05);
        assert!(int_dir.enemy(iid).unwrap().is_winding_up_melee());
        assert!(int_dir.apply_stagger(iid, 0.6));
        assert!(int_dir.enemy(iid).unwrap().is_staggered());
        assert!(!int_dir.enemy(iid).unwrap().is_winding_up_melee());
        let st_rep = int_dir.step([0.0, 0.0, 0.0], 0.50);
        assert_eq!(st_rep.player_melee_damage, 0.0);

        // Phaselock also cancels windup immediately.
        assert!(int_dir.apply_phaselock(iid, 1.5, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
        assert_eq!(int_dir.enemy(iid).unwrap().combat_action, EnemyCombatAction::Phaselocked);
        let pl_rep = int_dir.step([0.0, 0.0, 0.0], 0.50);
        assert_eq!(pl_rep.player_melee_damage, 0.0);
    }

    #[test]
    fn bullymong_leap_arc_solver_flight_landing_slam_and_injured_crawl_suppression() {
        // 1. Direct verification of BL2 fixed-speed custom-gravity solver against NATIVE_AI_LEAP_THROW.md tables.
        let adult_arc = solve_bl2_fixed_speed_arc(
            [0.0, 0.0, 0.0],
            [1024.0, 0.0, 0.0],
            BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
            BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
        )
        .expect("adult leap arc");
        assert!((adult_arc.flight_time_sec - 0.5063).abs() < 0.01);
        assert!((adult_arc.apex_height_above_origin_uu - 186.0).abs() < 1.0);
        // Verify exact landing on target at t = flight_time_sec.
        let t = adult_arc.flight_time_sec;
        let land_x = adult_arc.initial_velocity[0] * t;
        let land_z = adult_arc.initial_velocity[2] * t - 0.5 * adult_arc.gravity_uu_s2 * t * t;
        assert!((land_x - 1024.0).abs() < 1e-6);
        assert!(land_z.abs() < 1e-6);

        let baby_arc = solve_bl2_fixed_speed_arc(
            [0.0, 0.0, 0.0],
            [1024.0, 0.0, 0.0],
            BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
            BL2_BULLYMONG_LEAP_ANGLE_PCT_BABY,
        )
        .expect("baby leap arc");
        assert!((baby_arc.flight_time_sec - 0.5387).abs() < 0.01);
        assert!((baby_arc.apex_height_above_origin_uu - 218.7).abs() < 1.0);

        let rock_arc = solve_bl2_fixed_speed_arc(
            [0.0, 0.0, 0.0],
            [1024.0, 0.0, 0.0],
            BL2_BULLYMONG_ROCK_SPEED_UU_S,
            BL2_BULLYMONG_ROCK_ANGLE_PCT,
        )
        .expect("rock arc");
        assert!((rock_arc.flight_time_sec - 0.5746).abs() < 0.01);
        assert!((rock_arc.apex_height_above_origin_uu - 130.4).abs() < 1.0);

        // 2. Live BullymongAdult at 1250 uu enters LeapWindup -> Leaping -> landing slam -> MeleeRecovery.
        let floor = synth_box([-500.0, -500.0, -100.0], [2000.0, 500.0, 0.0]);
        let world = CollisionWorld::new(vec![floor]);
        let player_loc = [0.0, 0.0, 80.0];
        let mut dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.leap_bm",
                [1250.0, 0.0, 76.0],
                WorldEnemyKind::BullymongAdult,
                1,
            )],
            705,
        );
        let init = dir.step_with_collision(player_loc, 0.05, Some(&world));
        let eid = init.spawned_ids[0];
        let mut saw_windup = false;
        let mut saw_leaping = false;
        let mut max_z = dir.enemy(eid).unwrap().location[2];
        let mut slam_dmg = 0.0f32;
        for _ in 0..45 {
            let rep = dir.step_with_collision(player_loc, 0.05, Some(&world));
            slam_dmg += rep.player_melee_damage;
            let e = dir.enemy(eid).unwrap();
            if e.location[2] > max_z {
                max_z = e.location[2];
            }
            match e.combat_action {
                EnemyCombatAction::LeapWindup { .. } => saw_windup = true,
                EnemyCombatAction::Leaping { .. } => saw_leaping = true,
                _ => {}
            }
        }
        assert!(saw_windup, "BullymongAdult at 1250 uu must enter LeapWindup");
        assert!(saw_leaping, "BullymongAdult must transition into Leaping ballistic flight");
        assert!(max_z > 150.0, "leaping Bullymong must ascend into ballistic arc, max_z={:?}", max_z);
        assert!(slam_dmg > 0.0, "Bullymong leap landing AoE must deal slam damage");
        assert!(dir.enemy(eid).unwrap().leap_cooldown_sec > 0.0);

        // 3. Injured Bullymong (<= 20% HP) enters injured_crawl at 0.5x speed and cannot leap.
        let mut inj_dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.inj_bm",
                [1300.0, 0.0, 0.0],
                WorldEnemyKind::BullymongAdult,
                1,
            )],
            706,
        );
        let i0 = inj_dir.step([0.0, 0.0, 0.0], 0.05);
        let iid = i0.spawned_ids[0];
        // Drop HP from 180 down to 30 (16.7% <= 20%).
        let _ = inj_dir.apply_damage(iid, 150.0, None);
        let injured = inj_dir.enemy(iid).unwrap();
        assert!(injured.injured_crawl);
        assert!((injured.effective_move_speed_uu() - 187.5).abs() < 1e-3);
        assert!(
            !inj_dir.trigger_leap(iid, [0.0, 0.0, 0.0]),
            "injured Bullymong must not be allowed to leap"
        );
    }

    #[test]
    fn bandit_marauder_burst_cadence_cover_peek_and_mid_burst_los_cancel() {
        let floor = synth_box([-500.0, -500.0, -100.0], [1600.0, 500.0, 0.0]);
        let wall = synth_box([350.0, -400.0, 0.0], [400.0, 400.0, 320.0]);
        let open_world = CollisionWorld::new(vec![floor.clone()]);
        let walled_world = CollisionWorld::new(vec![floor, wall]);

        let mut dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.burst_marauder",
                [100.0, 0.0, 80.0],
                WorldEnemyKind::MarauderRanged,
                1,
            )],
            707,
        );
        let player_loc = [800.0, 0.0, 80.0];
        let init = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
        let mid = init.spawned_ids[0];

        // Observe first burst until it finishes: 3..=5 rapid shots spaced ~0.15 s apart.
        let mut shot_ticks = Vec::new();
        let mut saw_burst_action = false;
        for tick in 0..20 {
            let rep = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
            if !rep.projectiles.is_empty() {
                shot_ticks.push(tick);
            }
            if matches!(dir.enemy(mid).unwrap().combat_action, EnemyCombatAction::RangedBurst { .. }) {
                saw_burst_action = true;
            }
            if !shot_ticks.is_empty() && dir.enemy(mid).unwrap().burst_shots_remaining == 0 {
                break;
            }
        }
        assert!(saw_burst_action, "Marauder must enter EnemyCombatAction::RangedBurst");
        assert!(
            shot_ticks.len() >= BL2_BANDIT_BURST_COUNT_MIN as usize
                && shot_ticks.len() <= BL2_BANDIT_BURST_COUNT_MAX as usize,
            "first Marauder burst must emit 3..=5 shots, got {:?}",
            shot_ticks
        );

        // Next 0.60 s (< 0.85 s inter-burst pause) right after burst 1 ends must hold fire.
        let mut pause_shots = 0usize;
        for _ in 0..12 {
            let rep = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
            pause_shots += rep.projectiles.len();
        }
        assert_eq!(pause_shots, 0, "inter-burst pause must hold fire between volleys");

        // Advancing past 0.85 s resumes burst 2 cleanly.
        let mut next_burst_shots = 0usize;
        for _ in 0..10 {
            let rep = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
            next_burst_shots += rep.projectiles.len();
        }
        assert!(next_burst_shots > 0, "Marauder must resume next burst after inter-burst pause");

        // Advance past BL2_BANDIT_COVER_FIRE_MIN_SEC (4.0 s) and verify cover_peeking toggles cleanly.
        let mut saw_cover_dip = false;
        for _ in 0..70 {
            let _ = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
            if !dir.enemy(mid).unwrap().cover_peeking {
                saw_cover_dip = true;
                break;
            }
        }
        assert!(saw_cover_dip, "Marauder should alternate into brief cover dip after sustained fire window");

        // Trigger a fresh burst on a new Marauder, then slam wall in front mid-burst -> burst cancels with 0 shots.
        let mut cut_dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.cut_marauder",
                [100.0, 0.0, 80.0],
                WorldEnemyKind::MarauderRanged,
                1,
            )],
            708,
        );
        let c0 = cut_dir.step_with_collision(player_loc, 0.05, Some(&open_world));
        let cid = c0.spawned_ids[0];
        let _ = cut_dir.step_with_collision(player_loc, 0.05, Some(&open_world));
        assert!(
            cut_dir.enemy(cid).unwrap().burst_shots_remaining > 0,
            "Marauder should be mid-burst right after first shot"
        );
        let occluded_rep = cut_dir.step_with_collision(player_loc, 0.15, Some(&walled_world));
        assert!(occluded_rep.projectiles.is_empty());
        assert_eq!(
            cut_dir.enemy(cid).unwrap().burst_shots_remaining,
            0,
            "losing LOS mid-burst must cancel remaining burst shots"
        );
    }

    #[test]
    fn heavy_hit_stagger_slag_threshold_cryo_slow_and_stagger_immunity() {
        // PsychoMelee max_hp = 130.0, threshold = 0.20 (26.0 unslagged, 19.5 when Slagged).
        let mut dir = WorldEncounterDirector::new(
            vec![
                synth_test_spawn("den.st_unslagged", [300.0, 0.0, 0.0], WorldEnemyKind::PsychoMelee, 1),
                synth_test_spawn("den.st_slagged", [300.0, 200.0, 0.0], WorldEnemyKind::PsychoMelee, 1),
            ],
            709,
        );
        let init = dir.step([0.0, 0.0, 0.0], 0.05);
        let uid = init.spawned_ids[0];
        let sid = init.spawned_ids[1];

        // 22 raw kinetic damage on unslagged Psycho (< 26.0) does NOT stagger.
        let _ = dir.apply_damage(uid, 22.0, None);
        assert!(!dir.enemy(uid).unwrap().is_staggered());

        // Slag + 11 raw kinetic damage (= 22.0 effective >= 19.5 Slag threshold) DOES stagger!
        assert!(dir.apply_elemental_dot(
            sid,
            ActiveElementalDot {
                kind: ElementalDotKind::Slag,
                dps: 0.0,
                remaining_sec: 4.0,
            }
        ));
        let _ = dir.apply_damage(sid, 11.0, None);
        assert!(dir.enemy(sid).unwrap().is_staggered());
        assert!(dir.enemy(sid).unwrap().stagger_immunity_sec > 0.0);

        // Stagger immunity blocks immediate re-stagger.
        assert!(!dir.apply_stagger(sid, 1.0));

        // Cryo slow halves movement speed and recovers cleanly on expiry.
        assert!(dir.apply_cryo_slow(uid, 0.5, 0.4));
        assert!(dir.enemy(uid).unwrap().is_cryo_slowed());
        assert!((dir.enemy(uid).unwrap().effective_move_speed_uu() - 311.0).abs() < 1e-3);
        let _ = dir.step([0.0, 0.0, 0.0], 0.5);
        assert!(!dir.enemy(uid).unwrap().is_cryo_slowed());
        assert!((dir.enemy(uid).unwrap().effective_move_speed_uu() - 622.0).abs() < 1e-3);
    }

    #[test]
    fn den_shared_aggro_bl2_close_threat_and_los_forget_leash_reset() {
        let floor = synth_box([-500.0, -1000.0, -100.0], [1600.0, 1000.0, 0.0]);
        let tall_wall = synth_box([350.0, -900.0, 0.0], [400.0, 900.0, 320.0]);
        let walled_world = CollisionWorld::new(vec![floor.clone(), tall_wall]);
        let open_world = CollisionWorld::new(vec![floor]);

        // 1. Den-shared aggro + BL2 live-confirmed close-threat radius (768 uu).
        let mut den_dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.shared_monglets",
                [100.0, 0.0, 48.0],
                WorldEnemyKind::BullymongMonglet,
                2,
            )],
            710,
        )
        .with_bl2_close_threat_radius();
        // Player at x=750 behind solid wall: distance ~650 - 28 = 622 < 768 -> close threat triggers & alerts whole den.
        let r0 = den_dir.step_with_collision([750.0, 0.0, 80.0], 0.05, Some(&walled_world));
        assert_eq!(r0.spawned_ids.len(), 2);
        let _ = den_dir.step_with_collision([750.0, 0.0, 80.0], 0.05, Some(&walled_world));
        for id in &r0.spawned_ids {
            assert_eq!(
                den_dir.enemy(*id).unwrap().state,
                WorldEnemyAiState::RushMelee,
                "both den members must share aggro alert"
            );
        }

        // 2. LOS forget leash: Marauder engaged in open world, then hidden behind wide wall for > 5.0 s -> LeashReturn -> Idle.
        let mut forget_dir = WorldEncounterDirector::new(
            vec![synth_test_spawn(
                "den.forget_marauder",
                [100.0, 0.0, 80.0],
                WorldEnemyKind::MarauderRanged,
                1,
            )],
            711,
        );
        let f0 = forget_dir.step_with_collision([800.0, 0.0, 80.0], 0.05, Some(&open_world));
        let fid = f0.spawned_ids[0];
        let _ = forget_dir.step_with_collision([800.0, 0.0, 80.0], 0.10, Some(&open_world));
        assert_eq!(forget_dir.enemy(fid).unwrap().state, WorldEnemyAiState::StrafeCover);

        // Hide behind wide wall for 5.5 s (> BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC = 5.0 s).
        let mut saw_leash = false;
        for _ in 0..30 {
            let _ = forget_dir.step_with_collision([800.0, 0.0, 80.0], 0.20, Some(&walled_world));
            if forget_dir.enemy(fid).unwrap().state == WorldEnemyAiState::LeashReturn {
                saw_leash = true;
                break;
            }
        }
        assert!(saw_leash, "Marauder occluded past 5.0 s unprovoked must enter LeashReturn");

        // Let it finish walking home and reset cleanly to Idle.
        for _ in 0..25 {
            let _ = forget_dir.step_with_collision([800.0, 0.0, 80.0], 0.20, Some(&walled_world));
        }
        let home = forget_dir.enemy(fid).unwrap();
        assert_eq!(home.state, WorldEnemyAiState::Idle);
        assert_eq!(home.combat_action, EnemyCombatAction::Idle);
        assert_eq!(home.time_since_los_sec, 0.0);
    }

    #[test]
    fn dead_corpse_vertical_settle_locks_without_horizontal_slide_or_attacks() {
        let floor = synth_box([-500.0, -500.0, -100.0], [1000.0, 500.0, 0.0]);
        let world = CollisionWorld::new(vec![floor]);
        let player_loc = [0.0, 0.0, 80.0];

        let mut dir = WorldEncounterDirector::new(
            vec![
                synth_test_spawn("den.dead_air", [400.0, 0.0, 80.0], WorldEnemyKind::MarauderRanged, 1),
                synth_test_spawn("den.dead_ground", [120.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee, 1),
            ],
            712,
        );
        let init = dir.step_with_collision(player_loc, 0.05, Some(&world));
        let air_id = init.spawned_ids[0];
        let gnd_id = init.spawned_ids[1];

        // Lift Marauder with Phaselock to +140 uu, then kill mid-air.
        assert!(dir.apply_phaselock(air_id, 3.0, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
        for _ in 0..5 {
            let _ = dir.step_with_collision(player_loc, 0.1, Some(&world));
        }
        let pre_kill_loc = dir.enemy(air_id).unwrap().location;
        let pre_kill_yaw = dir.enemy(air_id).unwrap().yaw_deg;
        assert!(pre_kill_loc[2] > 180.0);

        let air_kill = dir.apply_damage(air_id, 5000.0, None).unwrap();
        assert!(air_kill.killed);
        assert!(matches!(
            dir.enemy(air_id).unwrap().combat_action,
            EnemyCombatAction::CorpseSettling { .. }
        ));

        // Kill grounded Psycho -> immediately CorpseSettled.
        let gnd_kill = dir.apply_damage(gnd_id, 5000.0, None).unwrap();
        assert!(gnd_kill.killed);
        assert!(dir.enemy(gnd_id).unwrap().is_corpse_settled());
        let gnd_dead_loc = dir.enemy(gnd_id).unwrap().location;

        // Dead corpses reject knockback, stagger, and Phaselock.
        assert!(!dir.apply_knockback_impulse(air_id, [900.0, 0.0, 200.0]));
        assert!(!dir.apply_stagger(air_id, 1.0));
        assert!(!dir.apply_phaselock(air_id, 2.0, 140.0));

        // Step world: airborne corpse drops strictly vertically to floor, zero XY slide, zero yaw turn, zero attacks.
        for _ in 0..25 {
            let rep = dir.step_with_collision(player_loc, 0.1, Some(&world));
            assert!(rep.projectiles.is_empty(), "dead corpses must never fire projectiles");
            assert!(rep.melee_hits.is_empty(), "dead corpses must never deal melee hits");
            let air_cur = dir.enemy(air_id).unwrap();
            assert!((air_cur.location[0] - pre_kill_loc[0]).abs() < 1e-6);
            assert!((air_cur.location[1] - pre_kill_loc[1]).abs() < 1e-6);
            assert_eq!(air_cur.yaw_deg, pre_kill_yaw);
            assert_eq!(dir.enemy(gnd_id).unwrap().location, gnd_dead_loc);
        }

        let settled = dir.enemy(air_id).unwrap();
        assert!(settled.is_corpse_settled());
        assert!((settled.location[2] - 80.0).abs() < 1.0);
        assert_eq!(settled.knockback_velocity_uu_s, [0.0; 3]);
    }

    #[test]
    fn phaselock_bob_live_formula_matches_real_game_parameters() {
        let base_z = 220.0;
        assert!((phaselock_bob_target_z(base_z, 0.0) - 220.0).abs() < 1e-9);
        assert!((phaselock_bob_target_z(base_z, 1.0) - 250.0).abs() < 1e-6);
        assert!((phaselock_bob_target_z(base_z, 2.0) - 220.0).abs() < 1e-6);
        assert!((phaselock_bob_target_z(base_z, 3.0) - 190.0).abs() < 1e-6);
        assert!((phaselock_bob_target_z(base_z, 4.0) - 220.0).abs() < 1e-6);

        let z1 = phaselock_bob_vinterp(220.0, 250.0, 0.25);
        assert!((z1 - 227.5).abs() < 1e-9);
        assert_eq!(phaselock_bob_vinterp(220.0, 250.0, 0.0), 220.0);
    }
}
