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

        let Some(track) = self.tracks.get(&pawn).cloned() else {
            return Err(bad(WHAT, "pawn path track missing after initialization"));
        };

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

        let mut remaining = if params.speed.is_finite() && params.speed > 0.0 && dt.is_finite() && dt > 0.0 {
            let prod = params.speed * dt;
            if prod.is_finite() { prod } else { 0.0 }
        } else {
            0.0
        };
        let mut moved = 0.0f64;
        let mut last_dir: Option<[f64; 2]> = None;
        let mut blocked_reason: Option<String> = None;
        let mut iter_guard = 0usize;
        let max_iters = path.waypoints.len().saturating_add(4);

        while remaining > 1e-9 && wp_idx < path.waypoints.len() && iter_guard < max_iters {
            iter_guard += 1;
            let wp = path.waypoints[wp_idx];
            if !wp.iter().all(|c| c.is_finite()) || !pos.iter().all(|c| c.is_finite()) {
                blocked_reason = Some("non-finite waypoint or pawn position during follow".to_string());
                break;
            }
            let target = [wp[0], wp[1], wp[2] + lift];
            let seg = [target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]];
            let seg_sq = seg[0] * seg[0] + seg[1] * seg[1] + seg[2] * seg[2];
            if !seg_sq.is_finite() {
                blocked_reason = Some("non-finite waypoint segment during follow".to_string());
                break;
            }
            let seg_len = sqrt_f64(seg_sq);
            if !seg_len.is_finite() {
                blocked_reason = Some("non-finite waypoint segment length during follow".to_string());
                break;
            }
            if seg_len <= 1e-9 {
                wp_idx += 1;
                continue;
            }
            let step_len = remaining.min(seg_len);
            let frac = step_len / seg_len;
            if !frac.is_finite() {
                blocked_reason = Some("non-finite waypoint interpolation during follow".to_string());
                break;
            }
            let candidate = [
                pos[0] + seg[0] * frac,
                pos[1] + seg[1] * frac,
                pos[2] + seg[2] * frac,
            ];
            if !candidate.iter().all(|c| c.is_finite()) {
                blocked_reason = Some("non-finite candidate position during follow".to_string());
                break;
            }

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

mod blueprint;
mod combat_juice;
mod director;
mod encounter_types;
mod physics;
mod population;
mod squad_tactics;

pub use blueprint::*;
pub use combat_juice::*;
pub use director::*;
pub use encounter_types::*;
pub use physics::*;
pub use population::*;
pub use squad_tactics::*;

#[cfg(test)]
mod world_enemy_tests;

use blueprint::{MultiPackageExportResolver, extract_enemy_blueprint_with_resolver};
use combat_juice::interrupt_enemy_for_stagger;
use encounter_types::{DenRuntimeState, MultiWaveRuntimeState, canonical_boss_id_for_archetype, encounter_matches_tag_or_id};
use physics::{
    clamp_leap_arc_to_physical_bounds, dist_3d, ensure_enemy_floor_clearance,
    ground_after_leap_timeout, ground_spawn_point, move_enemy_horizontal_with_slide,
    probe_walkable_floor_z, resting_center_on_floor, snap_grounded_enemy_to_floor, splitmix64,
    unit_dir_2d, unit_dir_3d, yaw_deg_from_xy,
};
