//! Owner: lane H-DOWN. Host down-state (Fight For Your Life / FFYL) and New-U travel-station respawn facade
//! ([`HostDownState`] / [`DownController`]) for `ow-host --play` in `ParityMode::Off`, ready for Wave-2
//! `PlayWorld` / `WorldLink` wiring (`docs/rust-port/SLICE_RUN_PLAN.md`, section 4, H-DOWN; slice Links 13
//! `go_down` and 14 `bleed_out_respawn`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-07-07-host-down-state-and-respawn-h-down.md`.
//!
//! **Clean-room sources and UNVERIFIED status.** Built from the recorded clean-room notes
//! `docs/verification/COMBAT_DOWN_RESPAWN.md`, `docs/verification/NATIVE_DOWN_TIMERS.md`,
//! `docs/verification/NATIVE_RESPAWN_STATIONS.md`, and the ported `ow-combat`, `ow-world`, and `ow-mission::stations`
//! rules. Every host stand-in rule and game rule below stays **UNVERIFIED** in the running game unless a cited record
//! explicitly names a live confirmation:
//! - **FFYL camera, crawl, and input gating (Link 13, HOST STAND-IN, UNVERIFIED):** native FFYL eye-height, crawl
//!   speed, and pitch clamp constants are unread. While `DownPhase::Downed`, the host lowers eye height to
//!   [`FFYL_EYE_HEIGHT`] (from [`STANDING_EYE_HEIGHT`]), scales movement speed by [`FFYL_CRAWL_SPEED_SCALE`], disables
//!   jump and sprint, clamps camera pitch to [`FFYL_CAMERA_PITCH_MIN`]..=[`FFYL_CAMERA_PITCH_MAX`], and keeps firing
//!   enabled so the player can score a Second Wind kill.
//! - **Bleed-out and station respawn (Link 14):** drives the pawn's loaded `injured` state callbacks
//!   (`SwitchToSidearm`, `Tick`, `InjuredDeathAnimDone`, `CalcInjuredDeadCamera`, `ShowRespawnDialog`) and actor
//!   timers (`ow_world::timers::update_pass`) using the live-observed stand-in delays (`SPECIAL_MOVE_END`,
//!   `RAGDOLL_DELAY`, `RESPAWN_HOLD_DURATION`, `RESPAWN_INPUT_RETURN_DELAY`, `RESPAWN_DIALOG_DELAY`, UNVERIFIED as
//!   native rules). Resolves the respawn station transform from `ow_world::World` following the script selection order
//!   in `ow_mission::stations` (`ActiveRespawnCheckpointTeleportActor` -> first active travel station -> nearest
//!   capable `ResurrectTravelStation` / initially-active `FastTravelStation`, then round-robin `ExitPoints` via
//!   `ExitPointsCounter`). Unread `Actor.CollidingActors` overlap checks are omitted as a labelled host stand-in
//!   (UNVERIFIED); missing stations (SLICE_RUN_PLAN.md question 16), empty `ExitPoints`, unloaded objects, and unread
//!   native rules stay strictly `NotYet` under architecture rule R3.
//! - **Strict preflight and `ParityMode::Reference` invariance:** every VM-facing entry point refuses
//!   `ParityMode::Reference` write-free and load-free with `NotYet::not_read` (no C++ host down layer exists in
//!   `src/`). In `ParityMode::Off`, every read checks residency (`!is_unloaded`, `!is_failed`, full slot count,
//!   defined layout), decode-skip taint (`DefStore::is_skipped_or_inherited`), scalar `array_dim == 1`, exact
//!   `PropKind`, and finite floats before any write; every commit dry-runs heap writes via `Heap::check_write_in`
//!   and pool hook preflight via `ow_world::pools::current_hook_refusal_for`; any `NotYet` raised after an actual
//!   write/draw/load carries `"stopped after partial writes: "` via `ow_world::pools::after_counted_writes`.

use std::fmt;
use std::path::Path;

use ow_core::units::Rotator;
use ow_core::{NotYet, ParityMode};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{FuncId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::pools::{Counters, after_counted_writes};
use ow_world::world::World;

use crate::frame::normalize_axis;
use crate::movement::geom::ZERO;
use crate::movement::mover::{MoveInput, MovementParams, Mover, Physics};
use crate::sim::{PlayInput, ViewPose};

#[cfg(test)]
mod tests;

/// Clean-room records for the down state and station respawn rules.
pub const RECORD: &str = "docs/verification/COMBAT_DOWN_RESPAWN.md; docs/verification/NATIVE_DOWN_TIMERS.md; \
                          docs/verification/NATIVE_RESPAWN_STATIONS.md; docs/rust-port/SLICE_RUN_PLAN.md";

/// Standing eye height above pawn center, uu (Maya's live `BaseEyeHeight`, `MovementParams::maya()`).
pub const STANDING_EYE_HEIGHT: f64 = 70.0;
/// Host stand-in lowered FFYL eye height above pawn center, uu (UNVERIFIED in game: native FFYL camera offset unread).
pub const FFYL_EYE_HEIGHT: f64 = 28.0;
/// Host stand-in FFYL crawl speed multiplier applied to `MovementParams::speed_fraction` (UNVERIFIED in game).
pub const FFYL_CRAWL_SPEED_SCALE: f64 = 0.25;
/// Host stand-in minimum FFYL camera pitch, rotator units (UNVERIFIED in game).
pub const FFYL_CAMERA_PITCH_MIN: i32 = -12000;
/// Host stand-in maximum FFYL camera pitch, rotator units (UNVERIFIED in game).
pub const FFYL_CAMERA_PITCH_MAX: i32 = 12000;

/// Live-observed injured special-move end (`SwitchToSidearm`) delay, seconds (`COMBAT_DOWN_RESPAWN.md`, UNVERIFIED from data).
pub const SPECIAL_MOVE_END: f64 = 2.28;
/// Live-observed injured-death animation end (`InjuredDeathAnimDone`) delay, seconds (`COMBAT_DOWN_RESPAWN.md`, UNVERIFIED from data).
pub const RAGDOLL_DELAY: f64 = 0.84;
/// Live-observed holding-cell duration from `ResurrectPlayer` to arrival, seconds (`COMBAT_DOWN_RESPAWN.md`, UNVERIFIED native rule).
pub const RESPAWN_HOLD_DURATION: f64 = 3.0;
/// Live-observed delay from arrival to `Player_ReRez` unhide, seconds (`COMBAT_DOWN_RESPAWN.md`, UNVERIFIED).
pub const RESPAWN_REVEAL_DELAY: f64 = 1.5;
/// Live-observed delay from arrival to `RezGear`, seconds (`COMBAT_DOWN_RESPAWN.md`, UNVERIFIED).
pub const RESPAWN_GEAR_DELAY: f64 = 4.5;
/// Host stand-in delay from arrival until input returns, seconds (inside live 6.4-7.4 s bracket in `COMBAT_DOWN_RESPAWN.md`, UNVERIFIED).
pub const RESPAWN_INPUT_RETURN_DELAY: f64 = 6.8;
/// Live-observed total delay from `ResurrectPlayer` to `ShowRespawnDialog`, seconds (`COMBAT_DOWN_RESPAWN.md`, UNVERIFIED).
pub const RESPAWN_DIALOG_DELAY: f64 = 11.8;

/// Second Wind health fraction (`RejuvenatedHealthPctOfMax`, confirmed live in `COMBAT_DOWN_RESPAWN.md`).
pub const SECOND_WIND_HEALTH_FRACTION: f32 = 0.25;
/// Second Wind shield fraction (confirmed live in `COMBAT_DOWN_RESPAWN.md` section D).
pub const SECOND_WIND_SHIELD_FRACTION: f32 = 0.90;
/// Respawn health fraction (`ResurrectedHealthPctOfMax`, confirmed live in `COMBAT_DOWN_RESPAWN.md`).
pub const RESPAWN_HEALTH_FRACTION: f32 = 1.0;
/// Respawn shield fraction (confirmed live in `COMBAT_DOWN_RESPAWN.md`).
pub const RESPAWN_SHIELD_FRACTION: f32 = 1.0;

/// Self-inflicted damage multiplier (`GlobalsDefinition.SelfInflictedDamageMultiplier = 0.5`;
/// `docs/verification/NATIVE_DAMAGE_DEATH.md:84`; **UNVERIFIED** live).
pub const SELF_INFLICTED_DAMAGE_MULT: f32 = 0.5;
/// Stage 15 health-gate protection threshold fraction (`GlobalsDefinition.ProtectionTimerThreshold = 0.5`;
/// `docs/verification/NATIVE_DAMAGE_DEATH.md:187-188`; **UNVERIFIED** live).
pub const HEALTH_GATE_THRESHOLD_FRAC: f32 = 0.5;
/// Stage 15 health-gate maintained floor fraction (`GlobalsDefinition.ProtectionTimerMaintainedMaxHealthPct = 0.1`;
/// `docs/verification/NATIVE_DAMAGE_DEATH.md:189`; **UNVERIFIED** live).
pub const HEALTH_GATE_FLOOR_FRAC: f32 = 0.1;
/// Stage 15 health-gate protection window duration in seconds (`GlobalsDefinition.ProtectionTimerDurationInSeconds = 2.0`;
/// `docs/verification/NATIVE_DAMAGE_DEATH.md:190`; **UNVERIFIED** live).
pub const HEALTH_GATE_DURATION_SEC: f32 = 2.0;

/// Timing tolerance matching `ow_combat::run::player::EPSILON`.
const EPSILON: f64 = 1e-9;

const PAWN_CLASS: &str = "Engine.Pawn";
const FAST_TRAVEL_STATION_CLASS: &str = "WillowGame.FastTravelStation";
const RESURRECT_STATION_CLASS: &str = "WillowGame.ResurrectTravelStation";
const TELEPORTER_DEST_CLASS: &str = "Engine.TeleporterDestination";
const STATION_DEST_CLASS: &str = "WillowGame.StationTeleporterDestination";
const SHIELD_POOL_CLASS: &str = "WillowGame.ShieldResourcePool";

/// Refusal text when no active or capable respawn station exists in the world (`SLICE_RUN_PLAN.md` question 16).
pub const NO_STATION_REFUSAL: &str =
    "host down respawn: no active or capable respawn station in world (no-station fallback is unread; SLICE_RUN_PLAN.md question 16)";
/// Refusal text when the chosen station has no `TeleportDest`.
pub const MISSING_TELEPORT_DEST_REFUSAL: &str =
    "host down respawn: chosen travel station has no TeleportDest (no-destination fallback is unread)";
/// Refusal text when `TeleporterDestination.ExitPoints` is empty or holds no valid exit actor.
pub const EMPTY_EXIT_POINTS_REFUSAL: &str =
    "TeleporterDestination.GetNextExitPoint: destination has no valid ExitPoints (empty-exit fallback is unread)";

/// Errors returned by pure host-side down-state config, input-gating, and mover-handoff helpers (outside VM calls).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownHostError {
    /// Non-finite or out-of-range coordinate, scale, delay, pitch bound, or fraction.
    InvalidInput(&'static str),
}

impl fmt::Display for DownHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DownHostError::InvalidInput(why) => write!(f, "invalid host down-state input: {why}"),
        }
    }
}

impl std::error::Error for DownHostError {}

/// High-level player down and respawn lifecycle phase tracked by [`DownController`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DownPhase {
    /// Player is healthy/upright; normal movement, camera, and input apply.
    #[default]
    Alive,
    /// Player is in Fight For Your Life (`bIsInjured == true`, `InjuredDeadState == 0`): lowered eye height,
    /// reduced crawl speed, jump/sprint disabled, firing still allowed.
    Downed,
    /// Bleed-out expired (`bIsInjured == true`, `InjuredDeadState != 0`): death camera / ragdoll sequence,
    /// all movement, look, and firing input disabled.
    BleedingOut,
    /// Respawned at a New-U / travel station, waiting through the holding-cell and re-rez input lock window.
    Respawning,
}

/// Host stand-in configuration for FFYL camera/movement gating and respawn wait timings (UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DownConfig {
    pub standing_eye_height: f64,
    pub ffyl_eye_height: f64,
    pub ffyl_crawl_speed_scale: f64,
    pub ffyl_pitch_min: i32,
    pub ffyl_pitch_max: i32,
    pub special_move_end_delay: f64,
    pub ragdoll_delay: f64,
    pub respawn_hold_duration: f64,
    pub respawn_reveal_delay: f64,
    pub respawn_input_return_delay: f64,
    pub respawn_dialog_delay: f64,
    pub respawn_health_fraction: f32,
    pub respawn_shield_fraction: f32,
}

impl Default for DownConfig {
    fn default() -> Self {
        Self {
            standing_eye_height: STANDING_EYE_HEIGHT,
            ffyl_eye_height: FFYL_EYE_HEIGHT,
            ffyl_crawl_speed_scale: FFYL_CRAWL_SPEED_SCALE,
            ffyl_pitch_min: FFYL_CAMERA_PITCH_MIN,
            ffyl_pitch_max: FFYL_CAMERA_PITCH_MAX,
            special_move_end_delay: SPECIAL_MOVE_END,
            ragdoll_delay: RAGDOLL_DELAY,
            respawn_hold_duration: RESPAWN_HOLD_DURATION,
            respawn_reveal_delay: RESPAWN_REVEAL_DELAY,
            respawn_input_return_delay: RESPAWN_INPUT_RETURN_DELAY,
            respawn_dialog_delay: RESPAWN_DIALOG_DELAY,
            respawn_health_fraction: RESPAWN_HEALTH_FRACTION,
            respawn_shield_fraction: RESPAWN_SHIELD_FRACTION,
        }
    }
}

impl DownConfig {
    /// Validates that every float is finite and every scale, delay, pitch bound, and restore fraction is in range.
    pub fn validate(&self) -> Result<(), DownHostError> {
        if !self.standing_eye_height.is_finite() || !self.ffyl_eye_height.is_finite() {
            return Err(DownHostError::InvalidInput("eye heights must be finite"));
        }
        if !(self.ffyl_crawl_speed_scale.is_finite()
            && self.ffyl_crawl_speed_scale > 0.0
            && self.ffyl_crawl_speed_scale <= 1.0)
        {
            return Err(DownHostError::InvalidInput("ffyl_crawl_speed_scale must be finite and in (0, 1]"));
        }
        if self.ffyl_pitch_min > self.ffyl_pitch_max {
            return Err(DownHostError::InvalidInput("ffyl_pitch_min must be <= ffyl_pitch_max"));
        }
        for d in [
            self.special_move_end_delay,
            self.ragdoll_delay,
            self.respawn_hold_duration,
            self.respawn_reveal_delay,
            self.respawn_input_return_delay,
            self.respawn_dialog_delay,
        ] {
            if !(d.is_finite() && d >= 0.0) {
                return Err(DownHostError::InvalidInput("timing delays must be finite and >= 0"));
            }
        }
        for frac in [self.respawn_health_fraction, self.respawn_shield_fraction] {
            if !(frac.is_finite() && frac > 0.0 && frac <= 1.0) {
                return Err(DownHostError::InvalidInput("respawn restore fractions must be finite and in (0, 1]"));
            }
        }
        Ok(())
    }
}

/// Movement, camera, and input constraints derived from the current [`DownPhase`] (HOST STAND-IN, UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DownConstraints {
    pub phase: DownPhase,
    pub eye_height: f64,
    pub speed_scale: f64,
    pub allow_move: bool,
    pub allow_look: bool,
    pub allow_jump: bool,
    pub allow_sprint: bool,
    pub allow_fire: bool,
    /// True while the player pawn is hidden in the holding-cell / pre-re-rez window during respawn.
    pub pawn_hidden: bool,
    pub pitch_min: i32,
    pub pitch_max: i32,
}

impl DownConstraints {
    /// Computes constraints for `phase` using `config` and whether the pawn is currently hidden during respawn.
    pub fn for_phase(phase: DownPhase, config: &DownConfig, pawn_hidden: bool) -> Self {
        let normal = MovementParams::maya();
        match phase {
            DownPhase::Alive => Self {
                phase,
                eye_height: config.standing_eye_height,
                speed_scale: 1.0,
                allow_move: true,
                allow_look: true,
                allow_jump: true,
                allow_sprint: true,
                allow_fire: true,
                pawn_hidden: false,
                pitch_min: normal.view_pitch_min,
                pitch_max: normal.view_pitch_max,
            },
            DownPhase::Downed => Self {
                phase,
                eye_height: config.ffyl_eye_height,
                speed_scale: config.ffyl_crawl_speed_scale,
                allow_move: true,
                allow_look: true,
                allow_jump: false,
                allow_sprint: false,
                allow_fire: true,
                pawn_hidden: false,
                pitch_min: config.ffyl_pitch_min,
                pitch_max: config.ffyl_pitch_max,
            },
            DownPhase::BleedingOut => Self {
                phase,
                eye_height: config.ffyl_eye_height,
                speed_scale: 0.0,
                allow_move: false,
                allow_look: false,
                allow_jump: false,
                allow_sprint: false,
                allow_fire: false,
                pawn_hidden: false,
                pitch_min: config.ffyl_pitch_min,
                pitch_max: config.ffyl_pitch_max,
            },
            DownPhase::Respawning => Self {
                phase,
                eye_height: config.standing_eye_height,
                speed_scale: 0.0,
                allow_move: false,
                allow_look: false,
                allow_jump: false,
                allow_sprint: false,
                allow_fire: false,
                pawn_hidden,
                pitch_min: normal.view_pitch_min,
                pitch_max: normal.view_pitch_max,
            },
        }
    }

    /// Gates a host [`PlayInput`] message according to these constraints. Debug `toggle_fly` is preserved.
    pub fn gate_play_input(&self, mut input: PlayInput) -> PlayInput {
        if !self.allow_move {
            input.forward = false;
            input.back = false;
            input.left = false;
            input.right = false;
            input.up = false;
            input.down = false;
        }
        if !self.allow_jump {
            input.jump = false;
        }
        if !self.allow_sprint {
            input.fast = false;
        }
        if !self.allow_fire {
            input.fire = false;
        }
        if !self.allow_look {
            input.yaw = 0;
            input.pitch = 0;
        }
        input
    }

    /// Gates a [`MoveInput`] step according to these constraints, rejecting non-finite axes.
    pub fn gate_move_input(&self, mut input: MoveInput) -> Result<MoveInput, DownHostError> {
        if !(input.forward.is_finite() && input.strafe.is_finite()) {
            return Err(DownHostError::InvalidInput("move input axes must be finite"));
        }
        if !self.allow_move {
            input.forward = 0.0;
            input.strafe = 0.0;
        }
        if !self.allow_jump {
            input.jump = false;
        }
        if !self.allow_look {
            input.yaw = 0;
            input.pitch = 0;
        }
        Ok(input)
    }

    /// Applies lowered eye height, crawl speed scale, and pitch clamp onto `base` movement parameters.
    pub fn apply_to_movement_params(&self, mut base: MovementParams) -> MovementParams {
        base.speed_fraction *= self.speed_scale;
        base.base_eye_height = self.eye_height;
        let min_p = self.pitch_min.max(base.view_pitch_min);
        let max_p = self.pitch_max.min(base.view_pitch_max);
        if min_p <= max_p {
            base.view_pitch_min = min_p;
            base.view_pitch_max = max_p;
        }
        base
    }

    /// Computes the camera eye position in uu from `pawn_location`.
    pub fn camera_eye(&self, pawn_location: [f64; 3]) -> Result<[f64; 3], DownHostError> {
        if !pawn_location.iter().all(|c| c.is_finite()) || !self.eye_height.is_finite() {
            return Err(DownHostError::InvalidInput("pawn location and eye height must be finite"));
        }
        let eye = [pawn_location[0], pawn_location[1], pawn_location[2] + self.eye_height];
        if !eye.iter().all(|c| c.is_finite()) {
            return Err(DownHostError::InvalidInput("camera eye overflows f64"));
        }
        Ok(eye)
    }

    /// Builds a clamped [`ViewPose`] for the current phase at `pawn_location` and `rotation`.
    pub fn view_pose(&self, pawn_location: [f64; 3], rotation: Rotator) -> Result<ViewPose, DownHostError> {
        if self.pitch_min > self.pitch_max {
            return Err(DownHostError::InvalidInput("pitch_min must be <= pitch_max"));
        }
        let eye = self.camera_eye(pawn_location)?;
        let eye_f32 = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
        if !eye_f32.iter().all(|c| c.is_finite()) {
            return Err(DownHostError::InvalidInput("camera eye overflows f32"));
        }
        let pitch = normalize_axis(rotation.pitch).clamp(self.pitch_min, self.pitch_max);
        let yaw = normalize_axis(rotation.yaw);
        Ok(ViewPose {
            eye: eye_f32,
            rotation: Rotator::new(pitch, yaw, 0),
            fly: false,
        })
    }
}

/// Which selection tier of `WillowPlayerPawn.GetBestPlayerPlacementPoint` (`ow_mission::stations`) chose the station.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StationSelectionSource {
    /// `WorldInfo.GRI.ActiveRespawnCheckpointTeleportActor` (`WillowGameReplicationInfo`).
    ActiveCheckpoint,
    /// First travel station in actor order with `bIsCurrentlyActive == true` or `bShouldBeActive == true`.
    ActiveStation,
    /// Nearest travel station to the pawn with `CanResurrectHere(false) == true` (`ResurrectTravelStation`,
    /// or `FastTravelStation` with `bInitiallyActive == true`).
    NearestCapableStation,
}

/// Read-only result of resolving the player's New-U / travel-station respawn point (`resolve_respawn_station`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedRespawnStation {
    pub source: StationSelectionSource,
    /// Chosen `FastTravelStation` / `ResurrectTravelStation`, or `None` when resolved directly from
    /// `WorldInfo.GRI.ActiveRespawnCheckpointTeleportActor`.
    pub station_actor: Option<ObjRef>,
    /// Chosen `TeleporterDestination` / `StationTeleporterDestination`.
    pub teleport_dest: ObjRef,
    /// Chosen exit point actor from `TeleportDest.ExitPoints`.
    pub exit_point: ObjRef,
    /// Zero-based index of `exit_point` inside `TeleportDest.ExitPoints`.
    pub exit_point_index: usize,
    /// Next round-robin `ExitPointsCounter` value `(exit_point_index + 1) % len`.
    pub next_exit_counter: i32,
    /// Respawn coordinates, uu.
    pub location: [f32; 3],
    /// Respawn rotation, rotator units.
    pub rotation: Rotator,
}

/// Host mover/camera handoff emitted when a bleed-out respawn resolves and commits at a travel station (Link 14).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct RespawnHandoff {
    pub source: StationSelectionSource,
    pub station_actor: Option<ObjRef>,
    pub teleport_dest: ObjRef,
    pub exit_point: ObjRef,
    pub exit_point_index: usize,
    pub location: [f32; 3],
    pub rotation: Rotator,
    pub restored_health: Option<f32>,
    pub max_health: Option<f32>,
    pub restored_shield: Option<f32>,
    pub max_shield: Option<f32>,
    pub respawn_fee: Option<i64>,
}

impl RespawnHandoff {
    /// Resets `mover` to this respawn transform with `standing_params`, zero velocity, and falling physics (to settle
    /// onto the station floor).
    pub fn apply_to_mover(&self, mover: &mut Mover, standing_params: MovementParams) -> Result<(), DownHostError> {
        if !self.location.iter().all(|c| c.is_finite()) {
            return Err(DownHostError::InvalidInput("respawn handoff location must be finite"));
        }
        if !standing_params.base_eye_height.is_finite() || !standing_params.speed_fraction.is_finite() {
            return Err(DownHostError::InvalidInput("standing movement params must be finite"));
        }
        mover.params = standing_params;
        mover.location = [
            f64::from(self.location[0]),
            f64::from(self.location[1]),
            f64::from(self.location[2]),
        ];
        mover.velocity = ZERO;
        mover.physics = Physics::Falling;
        mover.view = Rotator::new(0, normalize_axis(self.rotation.yaw), 0);
        Ok(())
    }

    /// Builds the post-respawn [`ViewPose`] at `self.location` plus `standing_eye_height`.
    pub fn view_pose(&self, standing_eye_height: f64) -> Result<ViewPose, DownHostError> {
        if !self.location.iter().all(|c| c.is_finite()) || !standing_eye_height.is_finite() {
            return Err(DownHostError::InvalidInput("respawn location and eye height must be finite"));
        }
        let eye_z = (f64::from(self.location[2]) + standing_eye_height) as f32;
        if !eye_z.is_finite() {
            return Err(DownHostError::InvalidInput("respawn camera eye overflows f32"));
        }
        Ok(ViewPose {
            eye: [self.location[0], self.location[1], eye_z],
            rotation: Rotator::new(0, normalize_axis(self.rotation.yaw), 0),
            fly: false,
        })
    }
}

/// Snapshot of the player pawn's down, bleed-out, Second Wind, and respawn state observed from `ow_world::World`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HostDownState {
    pub phase: DownPhase,
    pub is_injured: bool,
    pub is_dead: bool,
    pub injured_state: u8,
    pub injured_dead_state: u8,
    pub second_wind_reason: u8,
    pub bleedout_total: f32,
    pub bleedout_elapsed: f32,
    pub num_successive_injuries: i32,
    pub dead_camera_active: bool,
    pub revive_pct: Option<f32>,
    pub health: Option<f32>,
    pub max_health: Option<f32>,
    pub shield: Option<f32>,
    pub max_shield: Option<f32>,
    pub down_count: u32,
    pub second_wind_count: u32,
    pub respawn_count: u32,
    pub active_respawn_handoff: Option<RespawnHandoff>,
}

impl HostDownState {
    /// Remaining FFYL bleed-out time in seconds (`0.0` when `bleedout_total` is non-finite, `<= 0.0`, or expired).
    pub fn bleedout_remaining(&self) -> f32 {
        if self.bleedout_total.is_finite()
            && self.bleedout_total > 0.0
            && self.bleedout_elapsed.is_finite()
        {
            let rem = self.bleedout_total - self.bleedout_elapsed.max(0.0);
            if rem.is_finite() {
                rem.clamp(0.0, self.bleedout_total)
            } else {
                0.0
            }
        } else {
            0.0
        }
    }

    /// Remaining FFYL bleed-out fraction in `[0.0, 1.0]`.
    pub fn bleedout_fraction(&self) -> f32 {
        if self.bleedout_total.is_finite() && self.bleedout_total > 0.0 {
            let frac = self.bleedout_remaining() / self.bleedout_total;
            if frac.is_finite() {
                frac.clamp(0.0, 1.0)
            } else {
                0.0
            }
        } else {
            0.0
        }
    }

    /// Derives [`DownConstraints`] from this snapshot's phase and `config`.
    pub fn constraints(&self, config: &DownConfig) -> DownConstraints {
        DownConstraints::for_phase(self.phase, config, self.phase == DownPhase::Respawning)
    }
}

/// Discrete lifecycle transitions emitted by [`DownController::step`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum DownEvent {
    EnteredDown {
        down_number: u32,
        total_bleedout: f32,
        successive_injuries: i32,
    },
    TargetedStarted,
    SecondWindRecovered {
        reason: u8,
        restored_health: Option<f32>,
        restored_shield: Option<f32>,
    },
    BleedOutStarted {
        injured_dead_state: u8,
    },
    DeathRagdollStarted,
    DeathCameraEnded,
    RespawnReady(RespawnHandoff),
    RespawnInputRestored,
    RespawnFeeCharged {
        before: i64,
        charged: i64,
    },
}

/// Output of one [`DownController::step`] tick.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DownStepReport {
    pub state: HostDownState,
    pub constraints: DownConstraints,
    pub events: Vec<DownEvent>,
    /// Populated on the step when a bleed-out respawn resolves and hands off to the host mover/camera.
    pub handoff: Option<RespawnHandoff>,
}

// Cross-boundary types must stay `Send` (decision D18): checked at compile time.
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<DownHostError>();
    is_send::<DownPhase>();
    is_send::<DownConfig>();
    is_send::<DownConstraints>();
    is_send::<StationSelectionSource>();
    is_send::<ResolvedRespawnStation>();
    is_send::<RespawnHandoff>();
    is_send::<HostDownState>();
    is_send::<DownEvent>();
    is_send::<DownStepReport>();
    is_send::<HostPlayDownConfig>();
    is_send::<HostPlayDownEvent>();
    is_send::<HostPlayDownRuntime>();
    is_send::<DownCameraOverlay>();
    is_send::<RespawnSpeedMode>();
    is_send::<RespawnStage>();
    is_send::<RespawnCostNotice>();
    is_send::<RespawnDialogStrings>();
    is_send::<HealthGateTimer>();
    is_send::<ScreenFeedbackElement>();
    is_send::<CombatVignetteOutput>();
    is_send::<ElementalAfflictionChannel>();
    is_send::<PhaselockEdgePulseState>();
    is_send::<ElementalScreenFxState>();
    is_send::<CombatScreenFeedbackState>();
};

/// Scales self-inflicted damage by [`SELF_INFLICTED_DAMAGE_MULT`] (`0.5`), returning `0.0` for
/// non-finite or non-positive inputs (`WillowPlayerPawn.AdjustDamage`;
/// `docs/verification/NATIVE_DAMAGE_DEATH.md:84`; **UNVERIFIED** live).
pub fn scale_self_inflicted_damage(damage: f32) -> f32 {
    if !damage.is_finite() || damage <= 0.0 {
        return 0.0;
    }
    damage * SELF_INFLICTED_DAMAGE_MULT
}

// ---------------------------------------------------------------------------------------------------------------
// Alive combat screen feedback, BL2 Health Gate sliver helper, and player self-splash scaling (lane WD-5)
// ---------------------------------------------------------------------------------------------------------------

/// Alive low-HP crimson vignette and heartbeat activation threshold (`30%` HP; **UNVERIFIED** host visual/audio rule).
pub const COMBAT_LOW_HP_THRESHOLD: f32 = 0.30;
/// Alive critical-HP threshold below which crimson vignette and heartbeat intensify sharply (`15%` HP; **UNVERIFIED**).
pub const COMBAT_CRITICAL_HP_THRESHOLD: f32 = 0.15;
/// Minimum alive low-HP heartbeat pulse frequency in Hz (just below `30%` HP; **UNVERIFIED**).
pub const COMBAT_HEARTBEAT_MIN_HZ: f32 = 1.1;
/// Maximum alive low-HP heartbeat pulse frequency in Hz (at critical HP; **UNVERIFIED**).
pub const COMBAT_HEARTBEAT_MAX_HZ: f32 = 1.6;
/// Electric-cyan shield-break rim flash decay duration in seconds (**UNVERIFIED**).
pub const COMBAT_SHIELD_BREAK_FLASH_SEC: f32 = 0.55;
/// Electric-cyan shield-break rim colour in sRGB `0.0..=1.0` (**UNVERIFIED**).
pub const COMBAT_SHIELD_BREAK_CYAN_RGB: [f32; 3] = [0.16, 0.88, 1.0];
/// Peak electric-cyan shield-break rim alpha (**UNVERIFIED**).
pub const COMBAT_SHIELD_BREAK_PEAK_ALPHA: f32 = 0.65;
/// Short crimson hit-impact spike decay duration in seconds (**UNVERIFIED**).
pub const COMBAT_HIT_FLASH_SEC: f32 = 0.28;
/// Maximum crimson hit-impact spike alpha (**UNVERIFIED**).
pub const COMBAT_HIT_FLASH_MAX_ALPHA: f32 = 0.62;
/// Lingering incendiary (`Fire`) screen-rim vignette duration in seconds (**UNVERIFIED**).
pub const COMBAT_ELEMENT_FIRE_SEC: f32 = 2.2;
/// Lingering electric (`Shock`) screen-rim vignette duration in seconds (**UNVERIFIED**).
pub const COMBAT_ELEMENT_SHOCK_SEC: f32 = 1.6;
/// Lingering acid (`Corrosive`) screen-rim vignette duration in seconds (**UNVERIFIED**).
pub const COMBAT_ELEMENT_CORROSIVE_SEC: f32 = 2.6;
/// Lingering purple (`Slag`) screen-rim vignette duration in seconds (**UNVERIFIED**).
pub const COMBAT_ELEMENT_SLAG_SEC: f32 = 3.0;
/// Maximum lingering elemental screen-rim vignette alpha (**UNVERIFIED**).
pub const COMBAT_ELEMENT_MAX_ALPHA: f32 = 0.52;
/// Cutoff below which elemental affliction or Phaselock edge-pulse intensity snaps cleanly to `0.0`
/// (**UNVERIFIED** host rendering threshold; Wave 9B #5).
pub const ELEMENTAL_FX_CUTOFF: f32 = 1e-4;
/// Rhythmic Siren radial perimeter shimmer frequency in Hz while Maya's Phaselock is active
/// (**UNVERIFIED** procedural host aesthetic; Wave 9B #5).
pub const PHASELOCK_PULSE_HZ: f32 = 1.85;
/// Attack ramp duration in seconds when Maya's Phaselock edge shimmer activates (**UNVERIFIED**).
pub const PHASELOCK_PULSE_RAMP_IN_SEC: f32 = 0.14;
/// Smooth decay duration in seconds when Maya's Phaselock ends so shimmer dissolves cleanly to `0.0`
/// (**UNVERIFIED**).
pub const PHASELOCK_PULSE_DECAY_SEC: f32 = 0.40;
/// Immediate activation floor for Maya's Phaselock edge shimmer so the first frame of activation is
/// visible before full ramp-in (**UNVERIFIED**).
pub const PHASELOCK_ACTIVATION_FLOOR: f32 = 0.35;
/// Wrap period (24 hours in seconds) keeping the monotonic screen-edge FX clock finite and precise
/// over arbitrarily long sessions (**UNVERIFIED** host guard).
const FX_CLOCK_WRAP_SEC: f64 = 86_400.0;
/// BL2 iconic non-pit Health Gate sliver fraction (`max(1.0, max_hp * 0.01)`; **UNVERIFIED** host stand-in).
pub const BL2_HEALTH_GATE_SLIVER_FRAC: f32 = 0.01;
/// Brief BL2 Health Gate invulnerability window in seconds (**UNVERIFIED** host stand-in).
pub const BL2_HEALTH_GATE_INVULN_SEC: f32 = 1.5;
/// Player self-splash attenuation multiplier for rocket jumps and grenades (**UNVERIFIED** host stand-in).
pub const SELF_SPLASH_ROCKET_OR_GRENADE_MULT: f32 = 0.25;
/// Player self-splash attenuation multiplier for close-quarters explosive weapons (**UNVERIFIED** host stand-in).
pub const SELF_SPLASH_WEAPON_MULT: f32 = 0.40;

/// Attenuates player self-splash explosion damage so close-quarters Torgue/explosive weapons and
/// rocket jumps/grenades hurt without instantly one-shotting full-HP players (**UNVERIFIED** host
/// stand-in; pair with [`apply_bl2_health_gate`] or
/// [`HostPlayDownRuntime::apply_player_self_splash_damage`] to respect BL2 Health Gate;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// - Rocket jumps and player grenades (`is_rocket_jump_or_grenade == true`) scale by
///   [`SELF_SPLASH_ROCKET_OR_GRENADE_MULT`] (`0.25`).
/// - Close-quarters weapon self-splash (`is_rocket_jump_or_grenade == false`) scales by
///   [`SELF_SPLASH_WEAPON_MULT`] (`0.40`).
/// - Non-finite or `<= 0.0` inputs return `0.0`; finite positive outputs stay strictly finite and
///   bounded in `0.0..=raw_explosion_damage`.
pub fn scale_player_self_damage(
    raw_explosion_damage: f32,
    is_rocket_jump_or_grenade: bool,
) -> f32 {
    if !raw_explosion_damage.is_finite() || raw_explosion_damage <= 0.0 {
        return 0.0;
    }
    let mult = if is_rocket_jump_or_grenade {
        SELF_SPLASH_ROCKET_OR_GRENADE_MULT
    } else {
        SELF_SPLASH_WEAPON_MULT
    };
    let scaled = raw_explosion_damage * mult;
    if scaled.is_finite() {
        scaled.clamp(0.0, raw_explosion_damage)
    } else {
        0.0
    }
}

/// Applies Borderlands 2's iconic Health Gate rule for a single non-pit hit, returning the
/// resulting post-hit health in `0.0..=max_hp` (**UNVERIFIED** host stand-in; compare
/// [`HealthGateTimer`] for the Stage 15 `GlobalsDefinition` `0.50 / 0.10 / 2.0 s` model;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// - When `current_hp > max_hp * 0.50`, a single non-pit hit cannot drop the player straight from
///   above `50%` HP to `0` — instead it leaves them alive at a brief health-gate sliver
///   `max(1.0, max_hp * 0.01)` (clamped to `<= current_hp` so a hit can never heal).
/// - When `current_hp <= max_hp * 0.50`, the hit applies normally down to `0.0` (FFYL).
/// - Non-finite or non-positive `incoming_damage` leaves health unchanged; non-finite or
///   non-positive `current_hp` returns `0.0`.
pub fn apply_bl2_health_gate(current_hp: f32, max_hp: f32, incoming_damage: f32) -> f32 {
    if !current_hp.is_finite() || current_hp <= 0.0 {
        return 0.0;
    }
    if !max_hp.is_finite() || max_hp <= 0.0 {
        if !incoming_damage.is_finite() || incoming_damage <= 0.0 {
            return current_hp;
        }
        return (current_hp - incoming_damage).max(0.0);
    }
    let cur = current_hp.clamp(0.0, max_hp);
    if !incoming_damage.is_finite() || incoming_damage <= 0.0 {
        return cur;
    }
    let raw_next = (cur - incoming_damage).max(0.0);
    let threshold = max_hp * HEALTH_GATE_THRESHOLD_FRAC;
    let sliver = (max_hp * BL2_HEALTH_GATE_SLIVER_FRAC).max(1.0).min(cur);
    if cur > threshold && raw_next < sliver {
        sliver
    } else {
        raw_next
    }
}

/// Elemental damage channel for alive combat screen rim vignettes (**UNVERIFIED** host visual
/// tint approximation; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenFeedbackElement {
    /// Scorching orange-red incendiary rim tint.
    Fire,
    /// Crackling electric-blue shock rim tint.
    Shock,
    /// Toxic green corrosive rim tint.
    Corrosive,
    /// Vivid purple slag rim tint.
    Slag,
}

impl ScreenFeedbackElement {
    /// All four elemental feedback channels in fixed slot order.
    pub const ALL: [Self; 4] = [Self::Fire, Self::Shock, Self::Corrosive, Self::Slag];

    /// Fixed array index `0..4` for zero-allocation per-element decay tracking.
    pub const fn index(self) -> usize {
        match self {
            Self::Fire => 0,
            Self::Shock => 1,
            Self::Corrosive => 2,
            Self::Slag => 3,
        }
    }

    /// Distinct sRGB `0.0..=1.0` rim tint colour for this elemental status (**UNVERIFIED**).
    pub const fn tint_rgb(self) -> [f32; 3] {
        match self {
            Self::Fire => [1.0, 0.34, 0.06],
            Self::Shock => [0.18, 0.62, 1.0],
            Self::Corrosive => [0.32, 0.94, 0.14],
            Self::Slag => [0.72, 0.14, 0.96],
        }
    }

    /// Lingering rim decay duration in seconds (`1.6..=3.0 s`; **UNVERIFIED**).
    pub const fn default_duration_sec(self) -> f32 {
        match self {
            Self::Fire => COMBAT_ELEMENT_FIRE_SEC,
            Self::Shock => COMBAT_ELEMENT_SHOCK_SEC,
            Self::Corrosive => COMBAT_ELEMENT_CORROSIVE_SEC,
            Self::Slag => COMBAT_ELEMENT_SLAG_SEC,
        }
    }
}

/// Per-frame alive combat screen feedback snapshot produced by [`CombatScreenFeedbackState::step`]
/// for `PostProcessPass`, HUD/overlay, and `AudioEngine` (**UNVERIFIED** host visual/audio curves;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatVignetteOutput {
    /// Heartbeat-modulated crimson screen-edge vignette alpha when alive and `< 30%` HP (`0.0..=1.0`).
    pub low_hp_red_alpha: f32,
    /// Discrete edge trigger for heartbeat SFX (`~1.1..1.6 Hz`, scaling faster at critical HP).
    pub heartbeat_pulse_due: bool,
    /// Instantaneous low-HP heartbeat frequency in Hz (`0.0` when healthy or in FFYL).
    pub heartbeat_hz: f32,
    /// Decaying electric-cyan rim flash alpha when shields break (`0.0..=1.0`).
    pub shield_break_cyan_alpha: f32,
    /// Discrete edge trigger for shield-break crack SFX.
    pub shield_break_sfx_due: bool,
    /// Short crimson impact-spike alpha on incoming hits (`0.0..=1.0`).
    pub hit_flash_alpha: f32,
    /// Optional relative hit angle in radians while `hit_flash_alpha > 0.0`.
    pub hit_direction_rad: Option<f32>,
    /// Lingering elemental screen-rim tint RGB in sRGB `0.0..=1.0` (`[0.0; 3]` when inactive).
    pub element_vignette_rgb: [f32; 3],
    /// Lingering elemental screen-rim alpha (`0.0..=1.0`).
    pub element_vignette_alpha: f32,
    /// Dominant active elemental screen status, if any.
    pub active_element: Option<ScreenFeedbackElement>,
    /// True while the brief BL2 Health Gate invulnerability window (`~1.5 s`) is running.
    pub health_gate_invuln_active: bool,
}

impl Default for CombatVignetteOutput {
    fn default() -> Self {
        Self {
            low_hp_red_alpha: 0.0,
            heartbeat_pulse_due: false,
            heartbeat_hz: 0.0,
            shield_break_cyan_alpha: 0.0,
            shield_break_sfx_due: false,
            hit_flash_alpha: 0.0,
            hit_direction_rad: None,
            element_vignette_rgb: [0.0, 0.0, 0.0],
            element_vignette_alpha: 0.0,
            active_element: None,
            health_gate_invuln_active: false,
        }
    }
}

impl CombatVignetteOutput {
    /// Returns `true` when any alive combat screen visual channel is above the shader cutoff (`1e-4`).
    pub fn is_active(&self) -> bool {
        self.low_hp_red_alpha > 1e-4
            || self.shield_break_cyan_alpha > 1e-4
            || self.hit_flash_alpha > 1e-4
            || self.element_vignette_alpha > 1e-4
    }

    /// Composites all active rim channels (low-HP crimson, shield-break cyan, hit impact crimson,
    /// and lingering elemental rim tint) into a finite, clamped `(edge_tint_rgb, edge_tint_strength)`
    /// pair ready for [`crate::postprocess::DownPostProcessParams`] (**UNVERIFIED**).
    pub fn composite_edge_tint(&self) -> ([f32; 3], f32) {
        let clamp01 = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let w_low = clamp01(self.low_hp_red_alpha);
        let w_hit = clamp01(self.hit_flash_alpha);
        let w_shield = clamp01(self.shield_break_cyan_alpha);
        let w_elem = clamp01(self.element_vignette_alpha);

        let w_sum = w_low + w_hit + w_shield + w_elem;
        if w_sum <= 1e-6 {
            return ([0.0, 0.0, 0.0], 0.0);
        }

        const LOW_HP_RGB: [f32; 3] = [0.78, 0.05, 0.05];
        const HIT_RGB: [f32; 3] = [0.95, 0.08, 0.06];
        let elem_rgb = [
            clamp01(self.element_vignette_rgb[0]),
            clamp01(self.element_vignette_rgb[1]),
            clamp01(self.element_vignette_rgb[2]),
        ];

        let mut active_count = 0u32;
        let mut single_rgb = [0.0_f32; 3];
        let mut accum = [0.0_f32; 3];
        for (w, c_rgb) in [
            (w_low, LOW_HP_RGB),
            (w_hit, HIT_RGB),
            (w_shield, COMBAT_SHIELD_BREAK_CYAN_RGB),
            (w_elem, elem_rgb),
        ] {
            if w > 1e-6 {
                active_count += 1;
                single_rgb = c_rgb;
                for c in 0..3 {
                    accum[c] += w * c_rgb[c];
                }
            }
        }
        let rgb = if active_count == 1 {
            single_rgb
        } else {
            [
                (accum[0] / w_sum).clamp(0.0, 1.0),
                (accum[1] / w_sum).clamp(0.0, 1.0),
                (accum[2] / w_sum).clamp(0.0, 1.0),
            ]
        };
        let max_w = w_low.max(w_hit).max(w_shield).max(w_elem);
        let strength = max_w.max((w_sum * 0.78).min(0.85)).clamp(0.0, 0.85);
        (rgb, strength)
    }

    /// Blends alive combat screen feedback cleanly onto a [`crate::postprocess::DownPostProcessParams`]
    /// snapshot while leaving FFYL, Bleed-Out, and New-U tunnel passes untouched (**UNVERIFIED**).
    pub fn apply_to_post_process(
        &self,
        base: crate::postprocess::DownPostProcessParams,
    ) -> crate::postprocess::DownPostProcessParams {
        let mut out = base.sanitized();
        if !self.is_active() || out.new_u_tunnel_alpha > 1e-4 || out.desaturation > 0.25 {
            return out;
        }

        let (edge_rgb, edge_str) = self.composite_edge_tint();
        if edge_str > 1e-4 {
            if out.edge_tint_strength > 1e-4 {
                let total = out.edge_tint_strength + edge_str;
                for c in 0..3 {
                    out.edge_tint_rgb[c] = ((out.edge_tint_rgb[c] * out.edge_tint_strength
                        + edge_rgb[c] * edge_str)
                        / total)
                        .clamp(0.0, 1.0);
                }
                out.edge_tint_strength = out.edge_tint_strength.max(edge_str).clamp(0.0, 0.85);
            } else {
                out.edge_tint_rgb = edge_rgb;
                out.edge_tint_strength = edge_str;
            }
        }

        // Subtle crisp full-screen flash for heavy hits and shield breaks (capped for playability).
        let hit_flash = if self.hit_flash_alpha.is_finite() {
            (self.hit_flash_alpha.clamp(0.0, 1.0) * 0.22).clamp(0.0, 0.22)
        } else {
            0.0
        };
        let shield_flash = if self.shield_break_cyan_alpha.is_finite() {
            (self.shield_break_cyan_alpha.clamp(0.0, 1.0) * 0.18).clamp(0.0, 0.18)
        } else {
            0.0
        };
        let extra_flash_sum = hit_flash + shield_flash;
        if extra_flash_sum > 1e-4 {
            const HIT_FLASH_RGB: [f32; 3] = [0.88, 0.08, 0.06];
            let mut extra_rgb = [0.0_f32; 3];
            for c in 0..3 {
                extra_rgb[c] = ((hit_flash * HIT_FLASH_RGB[c]
                    + shield_flash * COMBAT_SHIELD_BREAK_CYAN_RGB[c])
                    / extra_flash_sum)
                    .clamp(0.0, 1.0);
            }
            let extra_alpha = hit_flash.max(shield_flash).clamp(0.0, 0.25);
            if out.flash_alpha > 1e-4 {
                let total = out.flash_alpha + extra_alpha;
                for c in 0..3 {
                    out.flash_rgb[c] = ((out.flash_rgb[c] * out.flash_alpha
                        + extra_rgb[c] * extra_alpha)
                        / total)
                        .clamp(0.0, 1.0);
                }
                out.flash_alpha = out.flash_alpha.max(extra_alpha);
            } else {
                out.flash_rgb = extra_rgb;
                out.flash_alpha = extra_alpha;
            }
        }

        // Gentle low-HP tunnel darkening & subtle desaturation (kept far lighter than FFYL).
        let low_hp = if self.low_hp_red_alpha.is_finite() {
            self.low_hp_red_alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if low_hp > 1e-4 {
            out.tunnel_vignette = out.tunnel_vignette.max((low_hp * 0.42).clamp(0.0, 0.35));
            out.desaturation = out.desaturation.max((low_hp * 0.24).clamp(0.0, 0.20));
        }

        out.sanitized()
    }
}

/// Animated screen-edge affliction channel descriptor for a single [`ScreenFeedbackElement`]
/// (Wave 9B #5; **UNVERIFIED** procedural host aesthetic; AI-assisted (Antigravity / remote zuhuPC worker)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalAfflictionChannel {
    /// Elemental channel (`Fire`, `Shock`, `Corrosive`, or `Slag`).
    pub element: ScreenFeedbackElement,
    /// Current normalized affliction intensity in `0.0..=1.0` (`0.0` when inactive).
    pub intensity: f32,
    /// Remaining affliction timer fraction in `0.0..=1.0` (`0.0` when inactive).
    pub remaining_frac: f32,
    /// Remaining affliction duration in seconds (`0.0` when inactive).
    pub remaining_sec: f32,
}

impl ElementalAfflictionChannel {
    /// Creates an inactive (`0.0`) affliction channel for `element`.
    pub const fn inactive(element: ScreenFeedbackElement) -> Self {
        Self {
            element,
            intensity: 0.0,
            remaining_frac: 0.0,
            remaining_sec: 0.0,
        }
    }

    /// Returns `true` when this channel's finite intensity exceeds [`ELEMENTAL_FX_CUTOFF`].
    pub fn is_active(&self) -> bool {
        self.intensity.is_finite() && self.intensity > ELEMENTAL_FX_CUTOFF
    }

    /// Returns a finite, range-clamped copy whose sub-cutoff or non-finite values snap to `0.0`.
    pub fn sanitized(self) -> Self {
        if !self.intensity.is_finite() || self.intensity <= ELEMENTAL_FX_CUTOFF {
            return Self::inactive(self.element);
        }
        let intensity = self.intensity.clamp(0.0, 1.0);
        let remaining_frac = if self.remaining_frac.is_finite() && self.remaining_frac >= 0.0 {
            self.remaining_frac.clamp(0.0, 1.0)
        } else {
            intensity
        };
        let remaining_sec = if self.remaining_sec.is_finite() && self.remaining_sec > 0.0 {
            self.remaining_sec.min(MAX_DOWN_TIMING_SEC)
        } else {
            0.0
        };
        Self {
            element: self.element,
            intensity,
            remaining_frac,
            remaining_sec,
        }
    }
}

/// Animated Siren radial screen-edge shimmer descriptor while Maya's Phaselock is active
/// (Wave 9B #5; **UNVERIFIED** procedural host aesthetic; AI-assisted (Antigravity / remote zuhuPC worker)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockEdgePulseState {
    /// `true` while Maya's Phaselock is actively holding a target.
    pub active: bool,
    /// Overall shimmer envelope intensity in `0.0..=1.0` (ramps in quickly, decays cleanly to `0.0`).
    pub intensity: f32,
    /// Rhythmic Siren pulse modulation in `0.0..=1.0` (`0.0` when inactive).
    pub pulse_wave: f32,
    /// Normalized remaining Phaselock duration fraction in `0.0..=1.0` (`0.0` when inactive).
    pub remaining_frac: f32,
    /// Normalized radial pulse phase cycle in `[0.0, 1.0)`.
    pub phase_cycle: f32,
}

impl Default for PhaselockEdgePulseState {
    fn default() -> Self {
        Self::inactive()
    }
}

impl PhaselockEdgePulseState {
    /// Creates an inactive (`0.0`) Phaselock edge-pulse state.
    pub const fn inactive() -> Self {
        Self {
            active: false,
            intensity: 0.0,
            pulse_wave: 0.0,
            remaining_frac: 0.0,
            phase_cycle: 0.0,
        }
    }

    /// Returns `true` when the finite Phaselock shimmer intensity exceeds [`ELEMENTAL_FX_CUTOFF`].
    pub fn is_active(&self) -> bool {
        self.intensity.is_finite() && self.intensity > ELEMENTAL_FX_CUTOFF
    }

    /// Returns a finite, range-clamped copy whose sub-cutoff or non-finite values snap to `0.0`.
    pub fn sanitized(self) -> Self {
        if !self.intensity.is_finite() || self.intensity <= ELEMENTAL_FX_CUTOFF {
            return Self::inactive();
        }
        let intensity = self.intensity.clamp(0.0, 1.0);
        let pulse_wave = if self.pulse_wave.is_finite() {
            self.pulse_wave.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let remaining_frac = if self.remaining_frac.is_finite() {
            self.remaining_frac.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let phase_cycle = if self.phase_cycle.is_finite() {
            (f64::from(self.phase_cycle).rem_euclid(1.0)) as f32
        } else {
            0.0
        };
        Self {
            active: self.active,
            intensity,
            pulse_wave,
            remaining_frac,
            phase_cycle,
        }
    }
}

/// Per-frame animated elemental affliction (`Fire`/`Shock`/`Corrosive`/`Slag`) plus Maya Phaselock
/// Siren radial perimeter shimmer descriptor produced by [`CombatScreenFeedbackState::screen_fx_state`]
/// for [`crate::overlay::rects_elemental_screen_fx`] (Wave 9B #5; **UNVERIFIED** procedural host
/// aesthetics; AI-assisted (Antigravity / remote zuhuPC worker)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalScreenFxState {
    /// Per-element channels in [`ScreenFeedbackElement::ALL`] slot order (`Fire`, `Shock`, `Corrosive`, `Slag`).
    pub channels: [ElementalAfflictionChannel; 4],
    /// Maya's Phaselock Siren radial perimeter shimmer state.
    pub phaselock: PhaselockEdgePulseState,
    /// Monotonic finite animation clock in seconds driving deterministic time-varying edge FX.
    pub time_sec: f32,
}

impl Default for ElementalScreenFxState {
    fn default() -> Self {
        Self::inactive()
    }
}

impl ElementalScreenFxState {
    /// Creates an inactive screen-edge FX descriptor emitting exact 0 overlay rectangles.
    pub const fn inactive() -> Self {
        Self {
            channels: [
                ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Fire),
                ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Shock),
                ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Corrosive),
                ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Slag),
            ],
            phaselock: PhaselockEdgePulseState::inactive(),
            time_sec: 0.0,
        }
    }

    /// Returns `true` when any elemental channel or the Phaselock Siren pulse is active above cutoff.
    pub fn is_active(&self) -> bool {
        self.channels.iter().any(ElementalAfflictionChannel::is_active) || self.phaselock.is_active()
    }

    /// Returns the affliction channel for `element`.
    pub const fn channel(&self, element: ScreenFeedbackElement) -> ElementalAfflictionChannel {
        self.channels[element.index()]
    }

    /// Builder setting a single elemental affliction channel with finite/NaN-safe clamping.
    pub fn with_element(
        mut self,
        element: ScreenFeedbackElement,
        intensity: f32,
        remaining_frac: f32,
    ) -> Self {
        let idx = element.index();
        if !intensity.is_finite() || intensity <= ELEMENTAL_FX_CUTOFF {
            self.channels[idx] = ElementalAfflictionChannel::inactive(element);
        } else {
            let clamped_i = intensity.clamp(0.0, 1.0);
            let clamped_f = if remaining_frac.is_finite() {
                remaining_frac.clamp(0.0, 1.0)
            } else {
                clamped_i
            };
            self.channels[idx] = ElementalAfflictionChannel {
                element,
                intensity: clamped_i,
                remaining_frac: clamped_f,
                remaining_sec: element.default_duration_sec() * clamped_f,
            };
        }
        self
    }

    /// Builder setting Maya's Phaselock Siren radial edge-pulse state with finite/NaN-safe clamping.
    pub fn with_phaselock(mut self, intensity: f32, remaining_frac: f32, phase_cycle: f32) -> Self {
        if !intensity.is_finite() || intensity <= ELEMENTAL_FX_CUTOFF {
            self.phaselock = PhaselockEdgePulseState::inactive();
        } else {
            let clamped_i = intensity.clamp(0.0, 1.0);
            let clamped_f = if remaining_frac.is_finite() {
                remaining_frac.clamp(0.0, 1.0)
            } else {
                1.0
            };
            let wrapped_phase = if phase_cycle.is_finite() {
                f64::from(phase_cycle).rem_euclid(1.0)
            } else {
                0.0
            };
            let pulse_wave =
                (0.5 + 0.5 * ow_core::num::sin_f64(wrapped_phase * std::f64::consts::TAU)) as f32;
            self.phaselock = PhaselockEdgePulseState {
                active: true,
                intensity: clamped_i,
                pulse_wave: pulse_wave.clamp(0.0, 1.0),
                remaining_frac: clamped_f,
                phase_cycle: wrapped_phase as f32,
            };
        }
        self
    }

    /// Builder setting the finite animation clock in seconds (non-finite inputs map to `0.0`).
    pub fn with_time_sec(mut self, time_sec: f32) -> Self {
        self.time_sec = if time_sec.is_finite() { time_sec } else { 0.0 };
        self
    }

    /// Returns a fully sanitized copy enforcing canonical element slots, finite values, and exact
    /// `0.0` snapping below [`ELEMENTAL_FX_CUTOFF`].
    pub fn sanitized(self) -> Self {
        let mut channels = [
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Fire),
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Shock),
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Corrosive),
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Slag),
        ];
        for elem in ScreenFeedbackElement::ALL {
            let idx = elem.index();
            let mut ch = self.channels[idx];
            ch.element = elem;
            channels[idx] = ch.sanitized();
        }
        Self {
            channels,
            phaselock: self.phaselock.sanitized(),
            time_sec: if self.time_sec.is_finite() { self.time_sec } else { 0.0 },
        }
    }
}

/// Zero-allocation alive combat screen feedback controller driving low-HP crimson heartbeat
/// pulsing, shield-break electric-cyan rim flashes, incoming hit spikes, lingering elemental
/// screen vignettes, animated elemental affliction / Phaselock Siren screen-edge descriptors,
/// and the brief BL2 Health Gate invulnerability window (**UNVERIFIED** host visual/audio/timing
/// approximations; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatScreenFeedbackState {
    heartbeat_cycle: f64,
    was_low_hp: bool,
    last_hp_frac: f32,
    last_shield_frac: Option<f32>,
    shield_break_timer_sec: f32,
    pending_shield_break_sfx: bool,
    hit_flash_timer_sec: f32,
    hit_flash_peak: f32,
    hit_direction_rad: Option<f32>,
    element_timer_sec: [f32; 4],
    element_duration_sec: [f32; 4],
    element_peak: [f32; 4],
    health_gate_invuln_sec: f32,
    fx_time_sec: f64,
    phaselock_active: bool,
    phaselock_intensity: f32,
    phaselock_remaining_frac: f32,
    phaselock_pulse_cycle: f64,
}

impl Default for CombatScreenFeedbackState {
    fn default() -> Self {
        Self::new()
    }
}

impl CombatScreenFeedbackState {
    /// Creates a clean, neutral alive combat screen feedback state with zero active alerts.
    pub const fn new() -> Self {
        Self {
            heartbeat_cycle: 0.0,
            was_low_hp: false,
            last_hp_frac: 1.0,
            last_shield_frac: None,
            shield_break_timer_sec: 0.0,
            pending_shield_break_sfx: false,
            hit_flash_timer_sec: 0.0,
            hit_flash_peak: 0.0,
            hit_direction_rad: None,
            element_timer_sec: [0.0; 4],
            element_duration_sec: [
                COMBAT_ELEMENT_FIRE_SEC,
                COMBAT_ELEMENT_SHOCK_SEC,
                COMBAT_ELEMENT_CORROSIVE_SEC,
                COMBAT_ELEMENT_SLAG_SEC,
            ],
            element_peak: [0.0; 4],
            health_gate_invuln_sec: 0.0,
            fx_time_sec: 0.0,
            phaselock_active: false,
            phaselock_intensity: 0.0,
            phaselock_remaining_frac: 0.0,
            phaselock_pulse_cycle: 0.0,
        }
    }

    /// Clears every combat screen alert, elemental vignette, heartbeat phase, shield-break flash,
    /// and health-gate invulnerability timer back to neutral.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Cleanly resets all combat screen alerts on Second Wind recovery (semantic alias for
    /// [`Self::reset`]).
    pub fn on_second_wind(&mut self) {
        self.reset();
    }

    /// Explicitly triggers the `~0.55 s` electric-cyan shield-break rim flash and one-shot
    /// `shield_break_sfx_due` trigger (`last_shield_frac` is stamped to `Some(0.0)` so an
    /// immediately following [`Self::step`] at `shield_frac == 0.0` will not double-fire).
    pub fn notify_shield_break(&mut self) {
        self.shield_break_timer_sec = COMBAT_SHIELD_BREAK_FLASH_SEC;
        self.pending_shield_break_sfx = true;
        self.last_shield_frac = Some(0.0);
    }

    /// Records an incoming hit (`damage_frac` in `0.0..=1.0`, optional [`ScreenFeedbackElement`]),
    /// driving a short crimson impact spike (`hit_flash_alpha`) plus a lingering elemental rim
    /// vignette decaying over `~1.6..3.0 s` (**UNVERIFIED**).
    pub fn notify_player_hit(&mut self, damage_frac: f32, element: Option<ScreenFeedbackElement>) {
        self.notify_player_hit_directional(damage_frac, element, None);
    }

    /// Records an incoming hit with an optional relative direction angle in radians (`hit_dir_rad`).
    /// Ignores non-finite or `<= 0.0` `damage_frac`.
    pub fn notify_player_hit_directional(
        &mut self,
        damage_frac: f32,
        element: Option<ScreenFeedbackElement>,
        hit_dir_rad: Option<f32>,
    ) {
        if !damage_frac.is_finite() || damage_frac <= 0.0 {
            return;
        }
        let d = damage_frac.clamp(0.0, 1.0);
        let root_d = ow_core::num::sqrt_f64(f64::from(d)) as f32;
        let spike_peak = (0.18 + 0.44 * root_d).clamp(0.0, COMBAT_HIT_FLASH_MAX_ALPHA);
        let cur_hit_alpha = self.compute_hit_flash_alpha();
        self.hit_flash_peak = cur_hit_alpha.max(spike_peak);
        self.hit_flash_timer_sec = COMBAT_HIT_FLASH_SEC;
        if let Some(ang) = hit_dir_rad.filter(|a| a.is_finite()) {
            self.hit_direction_rad = Some(ang);
        }

        if let Some(elem) = element {
            let idx = elem.index();
            let dur = elem.default_duration_sec();
            let elem_peak = (0.24 + 0.28 * root_d).clamp(0.0, COMBAT_ELEMENT_MAX_ALPHA);
            let cur_elem_alpha = self.compute_element_alpha(idx);
            self.element_peak[idx] = cur_elem_alpha.max(elem_peak);
            self.element_timer_sec[idx] = dur;
            self.element_duration_sec[idx] = dur;
        }
    }

    /// Triggers or refreshes an elemental affliction channel directly (for elemental DoT ticks or
    /// status effects without adding a crimson impact spike; Wave 9B #5; **UNVERIFIED**).
    ///
    /// Ignores non-finite or `<= 0.0` `intensity`; clamps `intensity` to `0.0..=1.0` and uses
    /// `element.default_duration_sec()` when `duration_sec` is `None`, non-finite, or `<= 0.0`.
    pub fn notify_elemental_affliction(
        &mut self,
        element: ScreenFeedbackElement,
        intensity: f32,
        duration_sec: Option<f32>,
    ) {
        if !intensity.is_finite() || intensity <= 0.0 {
            return;
        }
        let idx = element.index();
        let dur = duration_sec
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| d.min(MAX_DOWN_TIMING_SEC))
            .unwrap_or_else(|| element.default_duration_sec());
        let target_peak = (intensity.clamp(0.0, 1.0) * COMBAT_ELEMENT_MAX_ALPHA)
            .clamp(0.0, COMBAT_ELEMENT_MAX_ALPHA);
        let cur_alpha = self.compute_element_alpha(idx);
        self.element_peak[idx] = cur_alpha.max(target_peak);
        self.element_timer_sec[idx] = dur;
        self.element_duration_sec[idx] = dur;
    }

    /// Updates Maya's Phaselock Siren radial edge-pulse active flag and optional remaining duration
    /// fraction (`0.0..=1.0`; Wave 9B #5; **UNVERIFIED**).
    ///
    /// When activating (`false -> true`), immediately raises the shimmer intensity to at least
    /// [`PHASELOCK_ACTIVATION_FLOOR`] so the opening frame is visible, then ramps smoothly to `1.0`
    /// during [`Self::step`]. When deactivated (`active == false`), the shimmer decays cleanly to
    /// exact `0.0` over [`PHASELOCK_PULSE_DECAY_SEC`].
    pub fn set_phaselock_active(&mut self, active: bool, remaining_frac: Option<f32>) {
        if active {
            if !self.phaselock_active && self.phaselock_intensity <= ELEMENTAL_FX_CUTOFF {
                self.phaselock_pulse_cycle = 0.0;
            }
            self.phaselock_active = true;
            if !self.phaselock_intensity.is_finite()
                || self.phaselock_intensity < PHASELOCK_ACTIVATION_FLOOR
            {
                self.phaselock_intensity = PHASELOCK_ACTIVATION_FLOOR;
            }
            if let Some(rem) = remaining_frac.filter(|r| r.is_finite()) {
                self.phaselock_remaining_frac = rem.clamp(0.0, 1.0);
            } else if !self.phaselock_remaining_frac.is_finite()
                || self.phaselock_remaining_frac <= 0.0
            {
                self.phaselock_remaining_frac = 1.0;
            }
        } else {
            self.phaselock_active = false;
            self.phaselock_remaining_frac = 0.0;
        }
    }

    /// Immediately clears Maya's Phaselock Siren edge pulse back to exact `0.0`.
    pub fn clear_phaselock_pulse(&mut self) {
        self.phaselock_active = false;
        self.phaselock_intensity = 0.0;
        self.phaselock_remaining_frac = 0.0;
        self.phaselock_pulse_cycle = 0.0;
    }

    /// Current finite screen-edge FX animation clock in seconds.
    pub fn fx_time_sec(&self) -> f32 {
        if self.fx_time_sec.is_finite() {
            self.fx_time_sec as f32
        } else {
            0.0
        }
    }

    /// Arms the brief `~1.5 s` BL2 Health Gate invulnerability window (**UNVERIFIED**).
    pub fn trigger_health_gate_invuln(&mut self) {
        self.health_gate_invuln_sec = BL2_HEALTH_GATE_INVULN_SEC;
    }

    /// True while the brief BL2 Health Gate invulnerability window (`~1.5 s`) is active.
    pub fn is_health_gate_invulnerable(&self) -> bool {
        self.health_gate_invuln_sec.is_finite() && self.health_gate_invuln_sec > 0.0
    }

    /// Remaining BL2 Health Gate invulnerability duration in seconds (`0.0` when inactive).
    pub fn health_gate_invuln_remaining_sec(&self) -> f32 {
        if self.is_health_gate_invulnerable() {
            self.health_gate_invuln_sec
        } else {
            0.0
        }
    }

    /// Stateful wrapper around [`apply_bl2_health_gate`] that also honours and arms the brief
    /// `~1.5 s` BL2 Health Gate invulnerability window (**UNVERIFIED** host stand-in).
    ///
    /// - While the `~1.5 s` invulnerability window is active, follow-up hits deal `0` HP damage
    ///   (returning clamped `current_hp`) so rapid pellets/DoTs do not instantly bypass the gate.
    /// - When inactive and `current_hp > max_hp * 0.50` would be dropped below the sliver
    ///   `max(1.0, max_hp * 0.01)`, clamps health to the sliver and arms the `1.5 s` window.
    pub fn apply_health_gated_damage(
        &mut self,
        current_hp: f32,
        max_hp: f32,
        incoming_damage: f32,
    ) -> f32 {
        if !current_hp.is_finite() || current_hp <= 0.0 {
            return 0.0;
        }
        if !max_hp.is_finite() || max_hp <= 0.0 {
            return apply_bl2_health_gate(current_hp, max_hp, incoming_damage);
        }
        let cur = current_hp.clamp(0.0, max_hp);
        if !incoming_damage.is_finite() || incoming_damage <= 0.0 {
            return cur;
        }
        if self.is_health_gate_invulnerable() {
            return cur;
        }
        let threshold = max_hp * HEALTH_GATE_THRESHOLD_FRAC;
        let sliver = (max_hp * BL2_HEALTH_GATE_SLIVER_FRAC).max(1.0).min(cur);
        let next_hp = apply_bl2_health_gate(cur, max_hp, incoming_damage);
        if cur > threshold && (cur - incoming_damage) < sliver {
            self.health_gate_invuln_sec = BL2_HEALTH_GATE_INVULN_SEC;
        }
        next_hp
    }

    /// Advances all alive combat screen feedback timers by `dt` seconds and returns the
    /// [`CombatVignetteOutput`] for this frame (**UNVERIFIED**).
    ///
    /// - When `in_ffyl == true`, alive combat feedback alerts are cleared/suppressed so FFYL
    ///   post-process owns the screen cleanly.
    /// - Automatically detects shield-break transitions (`prev_shield > 0.0` -> `shield_frac == 0.0`)
    ///   without double-firing if [`Self::notify_shield_break`] was already invoked.
    /// - Non-finite or negative `dt` is treated as `0.0`; non-finite `hp_frac` defaults to `1.0`.
    pub fn step(
        &mut self,
        dt: f32,
        hp_frac: f32,
        shield_frac: f32,
        in_ffyl: bool,
    ) -> CombatVignetteOutput {
        let dt_safe = if dt.is_finite() && dt > 0.0 {
            dt.min(MAX_DOWN_TIMING_SEC)
        } else {
            0.0
        };

        if in_ffyl {
            self.heartbeat_cycle = 0.0;
            self.was_low_hp = false;
            self.last_hp_frac = 0.0;
            self.last_shield_frac = Some(0.0);
            self.shield_break_timer_sec = 0.0;
            self.pending_shield_break_sfx = false;
            self.hit_flash_timer_sec = 0.0;
            self.hit_flash_peak = 0.0;
            self.hit_direction_rad = None;
            self.element_timer_sec = [0.0; 4];
            self.element_peak = [0.0; 4];
            self.health_gate_invuln_sec = 0.0;
            self.fx_time_sec = 0.0;
            self.phaselock_active = false;
            self.phaselock_intensity = 0.0;
            self.phaselock_remaining_frac = 0.0;
            self.phaselock_pulse_cycle = 0.0;
            return CombatVignetteOutput::default();
        }

        if dt_safe > 0.0 {
            let base_t = if self.fx_time_sec.is_finite() {
                self.fx_time_sec
            } else {
                0.0
            };
            self.fx_time_sec = (base_t + f64::from(dt_safe)).rem_euclid(FX_CLOCK_WRAP_SEC);
        }

        let hp = if hp_frac.is_finite() {
            hp_frac.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.last_hp_frac = hp;

        // 1. Health-gate invulnerability window decay.
        if dt_safe > 0.0 && self.health_gate_invuln_sec > 0.0 {
            self.health_gate_invuln_sec = (self.health_gate_invuln_sec - dt_safe).max(0.0);
        }

        // 2. Shield-break edge detection (`> 0.0 -> 0.0`) and `~0.55 s` electric-cyan flash decay.
        let mut shield_break_sfx_due = false;
        let mut shield_edge_detected = false;
        if shield_frac.is_finite() {
            let cur_shield = shield_frac.clamp(0.0, 1.0);
            if let Some(prev_shield) = self.last_shield_frac
                && prev_shield > 0.0
                && cur_shield <= 0.0
            {
                self.shield_break_timer_sec = COMBAT_SHIELD_BREAK_FLASH_SEC;
                self.pending_shield_break_sfx = false;
                shield_break_sfx_due = true;
                shield_edge_detected = true;
            }
            self.last_shield_frac = Some(cur_shield);
        }
        if self.pending_shield_break_sfx {
            shield_break_sfx_due = true;
            self.pending_shield_break_sfx = false;
        }
        if !shield_edge_detected && dt_safe > 0.0 && self.shield_break_timer_sec > 0.0 {
            self.shield_break_timer_sec = (self.shield_break_timer_sec - dt_safe).max(0.0);
        }

        // 3. Incoming hit crimson spike decay.
        if dt_safe > 0.0 && self.hit_flash_timer_sec > 0.0 {
            self.hit_flash_timer_sec = (self.hit_flash_timer_sec - dt_safe).max(0.0);
            if self.hit_flash_timer_sec <= 0.0 {
                self.hit_flash_peak = 0.0;
                self.hit_direction_rad = None;
            }
        }

        // 4. Lingering elemental rim vignette decay (`~1.6..3.0 s`).
        if dt_safe > 0.0 {
            for idx in 0..4 {
                if self.element_timer_sec[idx] > 0.0 {
                    self.element_timer_sec[idx] = (self.element_timer_sec[idx] - dt_safe).max(0.0);
                    if self.element_timer_sec[idx] <= 0.0 {
                        self.element_peak[idx] = 0.0;
                    }
                }
            }
        }

        // 4b. Maya Phaselock Siren radial perimeter shimmer envelope and rhythmic phase cycle.
        if dt_safe > 0.0 {
            let base_cycle = if self.phaselock_pulse_cycle.is_finite() {
                self.phaselock_pulse_cycle
            } else {
                0.0
            };
            let base_intensity = if self.phaselock_intensity.is_finite() {
                self.phaselock_intensity.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if self.phaselock_active {
                let ramp = dt_safe / PHASELOCK_PULSE_RAMP_IN_SEC;
                self.phaselock_intensity = (base_intensity + ramp).clamp(0.0, 1.0);
                self.phaselock_pulse_cycle =
                    (base_cycle + f64::from(dt_safe) * f64::from(PHASELOCK_PULSE_HZ))
                        .rem_euclid(1.0);
            } else if base_intensity > 0.0 {
                let decay = dt_safe / PHASELOCK_PULSE_DECAY_SEC;
                let next_i = (base_intensity - decay).max(0.0);
                if next_i <= ELEMENTAL_FX_CUTOFF {
                    self.phaselock_intensity = 0.0;
                    self.phaselock_pulse_cycle = 0.0;
                    self.phaselock_remaining_frac = 0.0;
                } else {
                    self.phaselock_intensity = next_i;
                    self.phaselock_pulse_cycle =
                        (base_cycle + f64::from(dt_safe) * f64::from(PHASELOCK_PULSE_HZ) * 0.65)
                            .rem_euclid(1.0);
                }
            }
        }

        // 5. Low-HP crimson pulse (< 30%, stronger < 15%) and discrete heartbeat SFX edge trigger.
        let (low_hp_red_alpha, heartbeat_pulse_due, heartbeat_hz) =
            if hp < COMBAT_LOW_HP_THRESHOLD {
                let t = ((COMBAT_LOW_HP_THRESHOLD - hp) / COMBAT_LOW_HP_THRESHOLD).clamp(0.0, 1.0);
                let freq_hz =
                    COMBAT_HEARTBEAT_MIN_HZ + (COMBAT_HEARTBEAT_MAX_HZ - COMBAT_HEARTBEAT_MIN_HZ) * t;
                let mut pulse_due = false;
                if !self.was_low_hp {
                    self.was_low_hp = true;
                    self.heartbeat_cycle = 0.0;
                    if dt_safe > 0.0 {
                        pulse_due = true;
                    }
                }
                if dt_safe > 0.0 {
                    let next_cycle = self.heartbeat_cycle + f64::from(dt_safe) * f64::from(freq_hz);
                    if next_cycle >= 1.0 {
                        pulse_due = true;
                    }
                    self.heartbeat_cycle = next_cycle.rem_euclid(1.0);
                }
                let alpha = self.compute_low_hp_alpha(hp);
                (alpha, pulse_due, freq_hz)
            } else {
                self.was_low_hp = false;
                self.heartbeat_cycle = 0.0;
                (0.0, false, 0.0)
            };

        let (element_vignette_rgb, element_vignette_alpha, active_element) =
            self.compute_element_vignette();

        CombatVignetteOutput {
            low_hp_red_alpha,
            heartbeat_pulse_due,
            heartbeat_hz,
            shield_break_cyan_alpha: self.compute_shield_break_alpha(),
            shield_break_sfx_due,
            hit_flash_alpha: self.compute_hit_flash_alpha(),
            hit_direction_rad: self.hit_direction_rad,
            element_vignette_rgb,
            element_vignette_alpha,
            active_element,
            health_gate_invuln_active: self.is_health_gate_invulnerable(),
        }
    }

    /// Read-only snapshot of the current visual vignette state without advancing timers or
    /// consuming one-shot SFX triggers (`heartbeat_pulse_due` and `shield_break_sfx_due` are
    /// `false`).
    pub fn current_output(&self) -> CombatVignetteOutput {
        let hp = if self.last_hp_frac.is_finite() {
            self.last_hp_frac.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let (low_hp_red_alpha, heartbeat_hz) = if hp < COMBAT_LOW_HP_THRESHOLD {
            let t = ((COMBAT_LOW_HP_THRESHOLD - hp) / COMBAT_LOW_HP_THRESHOLD).clamp(0.0, 1.0);
            let freq_hz =
                COMBAT_HEARTBEAT_MIN_HZ + (COMBAT_HEARTBEAT_MAX_HZ - COMBAT_HEARTBEAT_MIN_HZ) * t;
            (self.compute_low_hp_alpha(hp), freq_hz)
        } else {
            (0.0, 0.0)
        };
        let (element_vignette_rgb, element_vignette_alpha, active_element) =
            self.compute_element_vignette();
        CombatVignetteOutput {
            low_hp_red_alpha,
            heartbeat_pulse_due: false,
            heartbeat_hz,
            shield_break_cyan_alpha: self.compute_shield_break_alpha(),
            shield_break_sfx_due: false,
            hit_flash_alpha: self.compute_hit_flash_alpha(),
            hit_direction_rad: self.hit_direction_rad,
            element_vignette_rgb,
            element_vignette_alpha,
            active_element,
            health_gate_invuln_active: self.is_health_gate_invulnerable(),
        }
    }

    /// Updates Maya's Phaselock state, advances all timers by `dt` seconds, and returns both the
    /// post-process [`CombatVignetteOutput`] and animated [`ElementalScreenFxState`] descriptor
    /// (Wave 9B #5; **UNVERIFIED**).
    pub fn step_with_phaselock(
        &mut self,
        dt: f32,
        hp_frac: f32,
        shield_frac: f32,
        in_ffyl: bool,
        phaselock_active: bool,
        phaselock_remaining_frac: Option<f32>,
    ) -> (CombatVignetteOutput, ElementalScreenFxState) {
        if !in_ffyl {
            self.set_phaselock_active(phaselock_active, phaselock_remaining_frac);
        }
        let vignette = self.step(dt, hp_frac, shield_frac, in_ffyl);
        let fx = self.screen_fx_state();
        (vignette, fx)
    }

    /// Builds a read-only animated [`ElementalScreenFxState`] snapshot for
    /// [`crate::overlay::rects_elemental_screen_fx`] without advancing timers (Wave 9B #5;
    /// **UNVERIFIED**).
    pub fn screen_fx_state(&self) -> ElementalScreenFxState {
        let mut channels = [
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Fire),
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Shock),
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Corrosive),
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Slag),
        ];
        for elem in ScreenFeedbackElement::ALL {
            let idx = elem.index();
            let alpha = self.compute_element_alpha(idx);
            let norm = if COMBAT_ELEMENT_MAX_ALPHA > 0.0 && alpha.is_finite() {
                (alpha / COMBAT_ELEMENT_MAX_ALPHA).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if norm > ELEMENTAL_FX_CUTOFF {
                let rem = self.element_timer_sec[idx];
                let dur = self.element_duration_sec[idx];
                let remaining_sec = if rem.is_finite() && rem > 0.0 {
                    rem.min(MAX_DOWN_TIMING_SEC)
                } else {
                    0.0
                };
                let remaining_frac = if remaining_sec > 0.0 && dur.is_finite() && dur > 0.0 {
                    (remaining_sec / dur).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                channels[idx] = ElementalAfflictionChannel {
                    element: elem,
                    intensity: norm,
                    remaining_frac,
                    remaining_sec,
                };
            }
        }

        let phaselock = if self.phaselock_intensity.is_finite()
            && self.phaselock_intensity > ELEMENTAL_FX_CUTOFF
        {
            let intensity = self.phaselock_intensity.clamp(0.0, 1.0);
            let cycle = if self.phaselock_pulse_cycle.is_finite() {
                self.phaselock_pulse_cycle.rem_euclid(1.0)
            } else {
                0.0
            };
            let pulse_wave =
                (0.5 + 0.5 * ow_core::num::sin_f64(cycle * std::f64::consts::TAU)) as f32;
            let remaining_frac = if self.phaselock_remaining_frac.is_finite() {
                self.phaselock_remaining_frac.clamp(0.0, 1.0)
            } else {
                0.0
            };
            PhaselockEdgePulseState {
                active: self.phaselock_active,
                intensity,
                pulse_wave: pulse_wave.clamp(0.0, 1.0),
                remaining_frac,
                phase_cycle: cycle as f32,
            }
        } else {
            PhaselockEdgePulseState::inactive()
        };

        ElementalScreenFxState {
            channels,
            phaselock,
            time_sec: self.fx_time_sec(),
        }
    }

    fn compute_low_hp_alpha(&self, hp: f32) -> f32 {
        if hp >= COMBAT_LOW_HP_THRESHOLD {
            return 0.0;
        }
        let t = ((COMBAT_LOW_HP_THRESHOLD - hp) / COMBAT_LOW_HP_THRESHOLD).clamp(0.0, 1.0);
        let crit_t = if hp < COMBAT_CRITICAL_HP_THRESHOLD {
            ((COMBAT_CRITICAL_HP_THRESHOLD - hp) / COMBAT_CRITICAL_HP_THRESHOLD).clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Phase-shifted by +PI/2 so the crimson pulse peaks right at `heartbeat_cycle == 0.0`
        // in lockstep with each `heartbeat_pulse_due` SFX beat (N3: via `ow_core::num::sin_f64`).
        let phase_rad = self.heartbeat_cycle * std::f64::consts::TAU + std::f64::consts::FRAC_PI_2;
        let wave = (0.5 + 0.5 * ow_core::num::sin_f64(phase_rad)) as f32;
        let pulse = wave * wave;
        let base_alpha = 0.14 * t + 0.20 * crit_t;
        let pulse_amp = 0.12 * t + 0.24 * crit_t;
        (base_alpha + pulse_amp * pulse).clamp(0.0, 0.72)
    }

    fn compute_shield_break_alpha(&self) -> f32 {
        if self.shield_break_timer_sec <= 0.0 || !self.shield_break_timer_sec.is_finite() {
            return 0.0;
        }
        let frac = (self.shield_break_timer_sec / COMBAT_SHIELD_BREAK_FLASH_SEC).clamp(0.0, 1.0);
        (COMBAT_SHIELD_BREAK_PEAK_ALPHA * frac * frac).clamp(0.0, 1.0)
    }

    fn compute_hit_flash_alpha(&self) -> f32 {
        if self.hit_flash_timer_sec <= 0.0
            || !self.hit_flash_timer_sec.is_finite()
            || !self.hit_flash_peak.is_finite()
        {
            return 0.0;
        }
        let frac = (self.hit_flash_timer_sec / COMBAT_HIT_FLASH_SEC).clamp(0.0, 1.0);
        (self.hit_flash_peak * frac * frac).clamp(0.0, COMBAT_HIT_FLASH_MAX_ALPHA)
    }

    fn compute_element_alpha(&self, idx: usize) -> f32 {
        let rem = self.element_timer_sec[idx];
        let dur = self.element_duration_sec[idx];
        let peak = self.element_peak[idx];
        if rem <= 0.0 || dur <= 0.0 || !rem.is_finite() || !dur.is_finite() || !peak.is_finite() {
            return 0.0;
        }
        let f = (rem / dur).clamp(0.0, 1.0);
        // Smooth strictly monotonic tail (`0.45 * f + 0.55 * f^2`) that lingers across 1.6..3.0 s.
        let curve = f * (0.45 + 0.55 * f);
        (peak * curve).clamp(0.0, COMBAT_ELEMENT_MAX_ALPHA)
    }

    fn compute_element_vignette(&self) -> ([f32; 3], f32, Option<ScreenFeedbackElement>) {
        let mut sum_w = 0.0_f32;
        let mut max_w = 0.0_f32;
        let mut active_count = 0u32;
        let mut dominant: Option<ScreenFeedbackElement> = None;
        let mut accum = [0.0_f32; 3];

        for elem in ScreenFeedbackElement::ALL {
            let alpha = self.compute_element_alpha(elem.index());
            if alpha > 1e-6 {
                let rgb = elem.tint_rgb();
                for c in 0..3 {
                    accum[c] += alpha * rgb[c];
                }
                sum_w += alpha;
                active_count += 1;
                if alpha > max_w {
                    max_w = alpha;
                    dominant = Some(elem);
                }
            }
        }

        if sum_w <= 1e-6 {
            return ([0.0, 0.0, 0.0], 0.0, None);
        }
        let rgb = if active_count == 1
            && let Some(elem) = dominant
        {
            elem.tint_rgb()
        } else {
            [
                (accum[0] / sum_w).clamp(0.0, 1.0),
                (accum[1] / sum_w).clamp(0.0, 1.0),
                (accum[2] / sum_w).clamp(0.0, 1.0),
            ]
        };
        let combined_alpha = max_w
            .max((sum_w * 0.85).min(COMBAT_ELEMENT_MAX_ALPHA))
            .clamp(0.0, COMBAT_ELEMENT_MAX_ALPHA);
        (rgb, combined_alpha, dominant)
    }
}

/// Stage 15 health-gate protection timer (`WillowDamagePipeline.AdjustDamage` stage 15;
/// `docs/verification/NATIVE_DAMAGE_DEATH.md:186-193`, `docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §2;
/// exact arming condition and host wiring remain **UNVERIFIED** live).
///
/// When an AI (non-vehicle) hit drops health from `>= 50%` max health (`HEALTH_GATE_THRESHOLD_FRAC`,
/// with `max_health * 0.5 > 1.0`) to `< 50%` max health, this arms a `2.0 s` (`HEALTH_GATE_DURATION_SEC`)
/// protection window maintaining at least `10%` max health (`HEALTH_GATE_FLOOR_FRAC`, minimum `1.0`,
/// capped at pre-hit health). While active, subsequent AI hits also cannot drop health below that floor;
/// after expiry, hits while already `< 50%` do not re-arm the gate.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HealthGateTimer {
    remaining_sec: f32,
    maintained_floor: f32,
}

impl HealthGateTimer {
    /// Creates an inactive health-gate timer.
    pub const fn new() -> Self {
        Self {
            remaining_sec: 0.0,
            maintained_floor: 0.0,
        }
    }

    /// True while the `2.0 s` health-gate protection window is currently running.
    pub fn is_active(&self) -> bool {
        self.remaining_sec.is_finite() && self.remaining_sec > 0.0
    }

    /// Remaining protection window duration in seconds (`0.0` when inactive).
    pub fn remaining_sec(&self) -> f32 {
        if self.is_active() {
            self.remaining_sec
        } else {
            0.0
        }
    }

    /// Maintained health floor while active (`0.0` when inactive).
    pub fn maintained_floor(&self) -> f32 {
        if self.is_active() && self.maintained_floor.is_finite() {
            self.maintained_floor.max(0.0)
        } else {
            0.0
        }
    }

    /// Clears any active protection timer.
    pub fn clear(&mut self) {
        self.remaining_sec = 0.0;
        self.maintained_floor = 0.0;
    }

    /// Advances the protection timer by `dt` seconds (ignoring non-finite or `<= 0.0` values,
    /// clamping extreme spikes to [`MAX_DOWN_TIMING_SEC`]).
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 || !self.is_active() {
            return;
        }
        let dt_safe = dt.min(MAX_DOWN_TIMING_SEC);
        self.remaining_sec = (self.remaining_sec - dt_safe).max(0.0);
        if self.remaining_sec <= 0.0 {
            self.maintained_floor = 0.0;
        }
    }

    /// Applies Stage 15 arming and clamping to an AI hit's post-shield `health_damage`, returning the
    /// clamped health damage (`0.0..=health_damage`).
    ///
    /// Vehicle-mounted AI instigators (`is_vehicle_ai == true`) bypass Stage 15 completely
    /// (`docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §2.1).
    pub fn apply_ai_health_damage(
        &mut self,
        pre_hit_health: f32,
        max_health: f32,
        health_damage: f32,
        is_vehicle_ai: bool,
    ) -> f32 {
        if !health_damage.is_finite() || health_damage <= 0.0 {
            return 0.0;
        }
        if is_vehicle_ai
            || !pre_hit_health.is_finite()
            || !max_health.is_finite()
            || max_health <= 0.0
        {
            return health_damage;
        }

        // Exact Stage 15 arming condition when not already active:
        // `cutoff_wide > 1.0`, `pre_hit_health >= cutoff`, and `(pre_hit_health - health_damage) < cutoff`.
        if !self.is_active() {
            let cutoff_wide = f64::from(max_health) * f64::from(HEALTH_GATE_THRESHOLD_FRAC);
            let cutoff = cutoff_wide as f32;
            if cutoff_wide > 1.0
                && pre_hit_health >= cutoff
                && (pre_hit_health - health_damage) < cutoff
            {
                self.remaining_sec = HEALTH_GATE_DURATION_SEC;
                self.maintained_floor =
                    (max_health * HEALTH_GATE_FLOOR_FRAC).max(1.0).min(pre_hit_health);
            }
        }

        if self.is_active() {
            let floor = self.maintained_floor();
            let cap = pre_hit_health - floor;
            health_damage.min(cap).max(0.0)
        } else {
            health_damage
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Standalone VM-optional interactive FFYL / Second Wind / New-U Respawn runtime (lane SL2-PLAY-FFYL-RESPAWN-HUD)
// ---------------------------------------------------------------------------------------------------------------

/// Default host stand-in FFYL bleed-out duration on a fresh down, seconds (**UNVERIFIED**).
pub const HOST_PLAY_BASE_FFYL_DURATION_SEC: f32 = 12.0;
/// Default host stand-in minimum FFYL bleed-out duration after repeated consecutive downs, seconds (**UNVERIFIED**).
pub const HOST_PLAY_MIN_FFYL_DURATION_SEC: f32 = 4.0;
/// Default host stand-in FFYL duration reduction per consecutive down inside the decay window, seconds (**UNVERIFIED**).
pub const HOST_PLAY_FFYL_DECAY_PER_DOWN_SEC: f32 = 2.5;
/// Default host stand-in upright duration required to reset diminishing FFYL decay, seconds (**UNVERIFIED**).
pub const HOST_PLAY_FFYL_DECAY_RESET_SEC: f32 = 45.0;
/// Polished host stand-in minimum FFYL bleed-out floor after repeated rapid downs, seconds (**UNVERIFIED**).
pub const HOST_PLAY_POLISH_MIN_FFYL_DURATION_SEC: f32 = 3.0;
/// Polished host stand-in FFYL bleed-out reduction per consecutive down inside the `60.0 s` window, seconds (**UNVERIFIED**).
pub const HOST_PLAY_POLISH_FFYL_DECAY_PER_DOWN_SEC: f32 = 3.0;
/// Polished host stand-in upright duration required to recover full `12.0 s` FFYL duration, seconds (**UNVERIFIED**).
pub const HOST_PLAY_POLISH_FFYL_DECAY_RESET_SEC: f32 = 60.0;
/// Default host stand-in bleed-out death animation wait before entering New-U reconstruction, seconds (**UNVERIFIED**).
pub const HOST_PLAY_BLEED_OUT_ANIM_SEC: f32 = 1.2;
/// Default host stand-in Second Wind HUD flash banner duration, seconds (**UNVERIFIED**).
pub const HOST_PLAY_SECOND_WIND_FLASH_SEC: f32 = 2.5;
/// Host stand-in brief invulnerability grace frame after Second Wind recovery so immediate
/// follow-up cannonballs or fire ticks do not insta-down the player (**UNVERIFIED**;
/// AI-assisted (Antigravity / Gemini 4 Neon Medium)).
pub const HOST_PLAY_SECOND_WIND_INVULN_SEC: f32 = 1.5;
/// Live-measured Borderlands 2 death camera duration from dead state to end of death camera,
/// seconds (`5.76` s in `docs/verification/COMBAT_DOWN_RESPAWN.md`, `down.camera.k`; host stand-in
/// camera pull-back and visual fade wiring remain **UNVERIFIED**).
pub const HOST_PLAY_DEATH_CAM_SEC: f32 = 5.76;
/// Host stand-in hold duration to trigger Give Up (skip remaining FFYL bleed-out), seconds (**UNVERIFIED**).
pub const HOST_PLAY_GIVE_UP_HOLD_SEC: f32 = 1.5;
/// Host stand-in New-U digistruct respawn screen flash decay duration after arrival, seconds (**UNVERIFIED**).
pub const HOST_PLAY_RESPAWN_FLASH_SEC: f32 = 0.85;
/// Default host stand-in 3rd-person `Player_ReRez` materialization duration at the Fast Travel station,
/// seconds (`3.5` s default for crisp playability; configurable up to [`HOST_PLAY_LIVE_REREZ_DURATION_SEC`];
/// **UNVERIFIED** host visual pacing).
pub const HOST_PLAY_REREZ_DURATION_SEC: f32 = 3.5;
/// Live-observed `Player_ReRez` effect-on duration at the Fast Travel station, seconds (`5.0` s in
/// `docs/verification/COMBAT_DOWN_RESPAWN.md`; host 3rd-person framing remains **UNVERIFIED**).
pub const HOST_PLAY_LIVE_REREZ_DURATION_SEC: f32 = 5.0;
/// Final zoom-in window at the end of `ReMaterializing` blending 3rd-person station framing into 1st-person
/// eye, seconds (**UNVERIFIED** host approximation).
pub const HOST_PLAY_REREZ_ZOOM_SEC: f32 = 0.5;
/// Cyan holographic arrival bloom decay window at the start of `ReMaterializing`, seconds (**UNVERIFIED**).
pub const HOST_PLAY_REREZ_FLASH_SEC: f32 = 0.7;
/// Live-observed `WillowHUDGFxMovie.AddTrainingText` duration for the `Reconstruction` cost notice,
/// seconds (`7.0` s in `docs/verification/COMBAT_DOWN_RESPAWN.md`).
pub const HOST_PLAY_COST_NOTICE_DURATION_SEC: f32 = 7.0;
/// Snappy custom OpenWillow Fast Warp death-camera duration before entering the New-U tunnel,
/// seconds (**UNVERIFIED** custom QOL timing, not BL2's default `5.76` s).
pub const FAST_WARP_DEATH_CAM_SEC: f32 = 0.85;
/// Snappy custom OpenWillow Fast Warp New-U hyperspace wormhole tunnel duration, seconds
/// (**UNVERIFIED** custom QOL timing, not BL2's default `3.0` s).
pub const FAST_WARP_TUNNEL_SEC: f32 = 0.65;
/// Snappy custom OpenWillow Fast Warp 3rd-person `Player_ReRez` materialization duration, seconds
/// (**UNVERIFIED** custom QOL timing, not BL2's default `3.5`-`5.0` s).
pub const FAST_WARP_REREZ_SEC: f32 = 0.90;
/// Snappy custom OpenWillow Fast Warp voluntary Fast Travel tunnel duration, seconds
/// (**UNVERIFIED** custom QOL timing).
pub const FAST_WARP_TRAVEL_TUNNEL_SEC: f32 = 0.55;
/// Classic Borderlands 2 voluntary Fast Travel tunnel duration, seconds
/// (**UNVERIFIED** host approximation).
pub const CLASSIC_TRAVEL_TUNNEL_SEC: f32 = 1.8;
/// Visual hyperspace wormhole time multiplier used during [`RespawnSpeedMode::FastWarp`] so the
/// `0.65` s tunnel feels energetic and fast (**UNVERIFIED** host visual pacing).
pub const FAST_WARP_TUNNEL_VISUAL_SPEED: f32 = 2.2;
/// Live-confirmed New-U respawn cash fee percentage (`0.07` of credits on hand, rounded half-up;
/// `docs/verification/COMBAT_DOWN_RESPAWN.md`, `down.fee.k` / "The host's fee and message").
pub const NEW_U_FEE_PERCENT: u64 = 7;
/// Script-read respawn ammo refill percentage (`Att_PercentAmmoRestoredOnDeath = 0.32` of pool max
/// on the 5 non-rocket/non-grenade ammo pools; `docs/verification/COMBAT_DOWN_RESPAWN.md`, **UNVERIFIED** live).
pub const RESPAWN_AMMO_REFILL_PERCENT: f32 = 0.32;

/// Upper safety bound (seconds) on timing durations and step deltas in [`HostPlayDownRuntime`]
/// so extreme `dt` spikes (`f32::MAX`) or malformed configs can never overflow into `Inf`/`NaN`
/// (**UNVERIFIED** host guard).
pub const MAX_DOWN_TIMING_SEC: f32 = 3600.0;
/// Recommended real-time single-tick `dt` clamp for [`HostPlayDownRuntime::step_clamped`],
/// preventing a 1-frame stall from instantly skipping FFYL bleed-out (**UNVERIFIED** host guard).
pub const HOST_PLAY_MAX_TICK_DT_SEC: f32 = 0.25;
/// Maximum `WillowGame.int` file size read at runtime (16 MiB safety cap).
const MAX_LOCALIZATION_BYTES: u64 = 16 * 1024 * 1024;

/// Computes the Borderlands 2 New-U reconstruction cash fee: `0.07` of `credits`, rounded half-up
/// and capped at `credits` (`docs/verification/COMBAT_DOWN_RESPAWN.md`, `down.fee.k`;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn compute_new_u_fee(credits: u32) -> u32 {
    ((u64::from(credits) * NEW_U_FEE_PERCENT + 50) / 100).min(u64::from(credits)) as u32
}

/// Computes a safe floored `7%` New-U respawn cash fee for unsigned `u32` balances, never
/// negative, never overflowing even at `u32::MAX`, and never exceeding `credits` (**UNVERIFIED**
/// floor variant alongside live half-up [`compute_new_u_fee`]).
pub const fn compute_new_u_fee_floored_u32(credits: u32) -> u32 {
    (((credits as u64) * NEW_U_FEE_PERCENT) / 100) as u32
}

/// Computes a safe floored `7%` New-U respawn cash fee for signed `i64` balances, returning `0`
/// for non-positive balances, never overflowing, never negative, and never exceeding `cash`
/// (**UNVERIFIED** floor variant alongside live half-up [`compute_new_u_fee`];
/// AI-assisted (Antigravity / Gemini 4 Neon Medium)).
pub fn compute_new_u_fee_floored_i64(cash: i64) -> i64 {
    if cash <= 0 {
        return 0;
    }
    let fee = ((cash as u128) * u128::from(NEW_U_FEE_PERCENT)) / 100;
    (fee.min(cash as u128)) as i64
}

/// Computes the Borderlands 2 station-respawn ammo refill for one of the 5 refilled ammo pools
/// (Assault Rifle, Shotgun, SMG, Pistol, Sniper Rifle — rockets and grenades are excluded):
/// `min(max, current + trunc(0.32 * max))` using single-precision script arithmetic
/// (`docs/verification/COMBAT_DOWN_RESPAWN.md`, "Ammo on respawn"; **UNVERIFIED** live;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Never lowers `current` (including when `current >= max` or `max <= 0`).
pub fn compute_respawn_ammo_refill(current: i32, max: i32) -> i32 {
    let cur = current.max(0);
    if max <= 0 || cur >= max {
        return cur;
    }
    let add_f: f32 = RESPAWN_AMMO_REFILL_PERCENT * (max as f32);
    let sum_f: f32 = (cur as f32) + add_f;
    let truncated = sum_f.trunc() as i32;
    truncated.min(max).max(cur)
}

/// Respawn and Fast Travel cinematic speed preset for [`HostPlayDownRuntime`]
/// (AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// - [`Self::ClassicBl2`] preserves Borderlands 2's live-measured timings (`5.76` s death cam,
///   `3.0` s holding-cell tunnel, `3.5` s Re-Rez, and `1.8` s voluntary Fast Travel tunnel).
/// - [`Self::FastWarp`] is an **UNVERIFIED** custom OpenWillow QOL warp (`0.85` s death cam +
///   `0.65` s tunnel + `0.90` s Re-Rez = `2.40` s total death-to-control wait, and `0.55` s
///   voluntary Fast Travel tunnel) that keeps every cinematic stage while cutting ~10 s of
///   non-interactive wait.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RespawnSpeedMode {
    /// Authentic live-measured Borderlands 2 respawn & Fast Travel timings (default).
    #[default]
    ClassicBl2,
    /// Snappy custom OpenWillow QOL warp (**UNVERIFIED** custom timing — not BL2's default).
    FastWarp,
}

impl RespawnSpeedMode {
    /// Returns the voluntary Fast Travel tunnel duration in seconds for this speed mode
    /// (`1.8` s for [`Self::ClassicBl2`], `0.55` s for [`Self::FastWarp`]; **UNVERIFIED**).
    pub const fn travel_tunnel_duration_sec(self) -> f32 {
        match self {
            Self::ClassicBl2 => CLASSIC_TRAVEL_TUNNEL_SEC,
            Self::FastWarp => FAST_WARP_TRAVEL_TUNNEL_SEC,
        }
    }

    /// Returns the visual hyperspace tunnel time multiplier for [`crate::postprocess::DownPostProcessParams`]
    /// (`1.0` for [`Self::ClassicBl2`], `2.2` for [`Self::FastWarp`]; **UNVERIFIED**).
    pub const fn tunnel_visual_speed_scale(self) -> f32 {
        match self {
            Self::ClassicBl2 => 1.0,
            Self::FastWarp => FAST_WARP_TUNNEL_VISUAL_SPEED,
        }
    }
}

/// Fine-grained New-U station respawn sequence stage tracked by [`HostPlayDownRuntime`] alongside
/// [`DownPhase`] (`docs/verification/COMBAT_DOWN_RESPAWN.md` lines 265-306; **UNVERIFIED** host visuals;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum RespawnStage {
    /// Not currently in a New-U station respawn sequence.
    #[default]
    None,
    /// `3.0 s` holding-cell New-U hyperspace wormhole tunnel (`DownPhase::Respawning`).
    Tunnel,
    /// 3rd-person `Player_ReRez` materialization at the Fast Travel station exit point.
    ReMaterializing {
        /// Normalized materialization progress in `0.0..=1.0`.
        progress: f32,
        /// Smooth zoom-in blend in `0.0..=1.0` over the final `0.5 s` from 3rd-person station framing
        /// into the 1st-person eye pose.
        camera_zoom_blend: f32,
    },
    /// Back in 1st-person `Alive` with full player control while the `7.0 s` `Reconstruction` cost
    /// notice and red `-$<fee>` HUD counter readout are displayed.
    PostArrivalCostNotice,
}

/// Localized strings for the post-respawn `Reconstruction` training text panel, read at runtime from
/// the player's installed `WillowGame\Localization\INT\WillowGame.int` (`[WillowHUD]` keys
/// `RespawnDialogTitleString`, `RespawnDialogString`, `RespawnDialogFeeWaivedString`) with a neutral
/// clean-room fallback when the install is absent (AGENTS.md rule 1; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RespawnDialogStrings {
    /// Panel header title (`RespawnDialogTitleString`).
    pub title: String,
    /// Body template when `fee > 0` (`RespawnDialogString`, substituting `%c` with `$<fee>`).
    pub fee_body_template: String,
    /// Body text when `fee == 0` (`RespawnDialogFeeWaivedString`).
    pub fee_waived_body: String,
    /// `true` only when all three keys were loaded from the player's installed `WillowGame.int`.
    pub from_game_install: bool,
}

impl Default for RespawnDialogStrings {
    fn default() -> Self {
        Self::clean_room_fallback()
    }
}

impl RespawnDialogStrings {
    /// Clean-room neutral fallback strings used when the player's BL2 installation is absent or unreadable.
    pub fn clean_room_fallback() -> Self {
        Self {
            title: "Reconstruction".to_string(),
            fee_body_template: "Station reconstruction complete. Fee charged: %c.".to_string(),
            fee_waived_body: "Station reconstruction complete. Fee waived.".to_string(),
            from_game_install: false,
        }
    }

    /// Formats the notice body for `fee` (`0` selects [`Self::fee_waived_body`]; non-zero replaces
    /// `$%c` or `%c` in [`Self::fee_body_template`] with `$<fee>` without doubling `$`).
    pub fn format_body(&self, fee: u32) -> String {
        if fee == 0 {
            return self.fee_waived_body.clone();
        }
        let currency = format!("${fee}");
        if self.fee_body_template.contains("$%c") || self.fee_body_template.contains("%c") {
            self.fee_body_template
                .replace("$%c", &currency)
                .replace("%c", &currency)
        } else {
            format!("{} ({currency})", self.fee_body_template)
        }
    }
}

/// One-shot post-arrival `Reconstruction` cost notice emitted by
/// [`HostPlayDownRuntime::take_respawn_cost_notice`] when `ShowRespawnDialog` fires
/// (AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq)]
pub struct RespawnCostNotice {
    pub fee: u32,
    pub remaining_cash: u32,
    pub title: String,
    pub body: String,
    pub duration_sec: f32,
}

fn decode_ini_bytes(raw: &[u8]) -> Option<String> {
    if raw.starts_with(&[0xFF, 0xFE]) {
        let body = &raw[2..];
        if body.len() % 2 != 0 {
            return None;
        }
        let u16s: Vec<u16> = body
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(String::from_utf16_lossy(&u16s))
    } else if raw.starts_with(&[0xFE, 0xFF]) {
        let body = &raw[2..];
        if body.len() % 2 != 0 {
            return None;
        }
        let u16s: Vec<u16> = body
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        Some(String::from_utf16_lossy(&u16s))
    } else {
        let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
        Some(String::from_utf8_lossy(body).into_owned())
    }
}

fn strip_ini_quotes(val: &str) -> String {
    let trimmed = val.trim();
    let unquoted = if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    unquoted.replace("\\r\\n", "\n").replace("\\n", "\n")
}

/// Loads `[WillowHUD]` respawn dialog strings at runtime from the player's installed
/// `WillowGame\Localization\INT\WillowGame.int` (falling back to [`RespawnDialogStrings::clean_room_fallback`]
/// when the install or keys are absent; AGENTS.md rule 1; AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn load_respawn_localization(game_root: &Path) -> RespawnDialogStrings {
    let candidates = [
        game_root
            .join("WillowGame")
            .join("Localization")
            .join("INT")
            .join("WillowGame.int"),
        game_root
            .join("Localization")
            .join("INT")
            .join("WillowGame.int"),
    ];
    let Some(path) = candidates.into_iter().find(|p| p.is_file()) else {
        return RespawnDialogStrings::clean_room_fallback();
    };
    let Ok(meta) = std::fs::metadata(&path) else {
        return RespawnDialogStrings::clean_room_fallback();
    };
    if meta.len() == 0 || meta.len() > MAX_LOCALIZATION_BYTES {
        return RespawnDialogStrings::clean_room_fallback();
    }
    let Ok(raw) = std::fs::read(&path) else {
        return RespawnDialogStrings::clean_room_fallback();
    };
    let Some(text) = decode_ini_bytes(&raw) else {
        return RespawnDialogStrings::clean_room_fallback();
    };

    let mut in_willow_hud = false;
    let mut title: Option<String> = None;
    let mut fee_body: Option<String> = None;
    let mut waived_body: Option<String> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = &line[1..line.len() - 1];
            in_willow_hud = section.trim().eq_ignore_ascii_case("WillowHUD");
            continue;
        }
        if !in_willow_hud {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let cleaned = strip_ini_quotes(val);
        if cleaned.is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("RespawnDialogTitleString") {
            title = Some(cleaned);
        } else if key.eq_ignore_ascii_case("RespawnDialogString") {
            fee_body = Some(cleaned);
        } else if key.eq_ignore_ascii_case("RespawnDialogFeeWaivedString") {
            waived_body = Some(cleaned);
        }
    }

    let fb = RespawnDialogStrings::clean_room_fallback();
    match (title, fee_body, waived_body) {
        (Some(title), Some(fee_body_template), Some(fee_waived_body)) => RespawnDialogStrings {
            title,
            fee_body_template,
            fee_waived_body,
            from_game_install: true,
        },
        (t, f, w) => RespawnDialogStrings {
            title: t.unwrap_or(fb.title),
            fee_body_template: f.unwrap_or(fb.fee_body_template),
            fee_waived_body: w.unwrap_or(fb.fee_waived_body),
            from_game_install: false,
        },
    }
}

/// Host camera overlay offsets emitted by [`HostPlayDownRuntime::camera_overlay`] for knock-down
/// eye-height drop, FFYL Dutch roll + breathing sway, and 3rd-person bleed-out death camera
/// pull-back (**UNVERIFIED** host visual approximation; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DownCameraOverlay {
    /// Target camera eye height above pawn center in uu.
    pub eye_height_uu: f64,
    /// Camera roll angle in radians (subtle Dutch tilt during FFYL, fading to `0.0` during bleed-out).
    pub roll_radians: f32,
    /// Third-person death camera backward pull distance in uu (`0.0` outside `BleedingOut`).
    pub pull_back_uu: f64,
    /// Third-person death camera vertical lift distance in uu (`0.0` outside `BleedingOut`).
    pub pull_up_uu: f64,
    /// Third-person death camera slow yaw orbit angle in radians (`0.0` outside `BleedingOut`).
    pub orbit_yaw_radians: f32,
}

/// Configuration for [`HostPlayDownRuntime`] (AI-assisted (Antigravity / Gemini 4 Neon); host stand-in timings are
/// **UNVERIFIED** in the running game except where noted on the underlying constants).
#[derive(Debug, Clone, PartialEq)]
pub struct HostPlayDownConfig {
    /// Base FFYL duration in seconds (default `12.0`, **UNVERIFIED** host stand-in; diminishes on consecutive downs
    /// within [`Self::ffyl_decay_reset_sec`], clamped to [`Self::min_ffyl_duration_sec`]).
    pub base_ffyl_duration_sec: f32,
    /// Minimum FFYL duration in seconds after repeated consecutive downs (default `4.0`, **UNVERIFIED**).
    pub min_ffyl_duration_sec: f32,
    /// Duration reduction per consecutive recent down in seconds (default `2.5`, **UNVERIFIED**).
    pub ffyl_decay_per_down_sec: f32,
    /// Upright survival time in seconds before consecutive-down FFYL decay resets (default `45.0`, **UNVERIFIED**).
    pub ffyl_decay_reset_sec: f32,
    /// Number of initial consecutive downs exempt from FFYL decay (`0` in [`Default`] for backward
    /// compatibility; `1` in [`Self::bl2_live_timings`] to reproduce the live `12/12/8` s curve from
    /// `docs/verification/COMBAT_DOWN_RESPAWN.md`).
    pub ffyl_grace_downs: u32,
    /// Bleed-out animation duration before transitioning to `Respawning`, seconds (default `1.2`, **UNVERIFIED**).
    pub bleed_out_anim_sec: f32,
    /// New-U reconstruction hold duration before completing respawn, seconds (default `RESPAWN_HOLD_DURATION as f32`).
    pub respawn_hold_sec: f32,
    /// 3rd-person `Player_ReRez` materialization duration at the Fast Travel station after arrival,
    /// seconds (default `HOST_PLAY_REREZ_DURATION_SEC` = `3.5`; configurable up to `5.0` matching live
    /// `Player_ReRez`; **UNVERIFIED**).
    pub rerez_duration_sec: f32,
    /// Second Wind banner / flash duration in seconds (default `2.5`, **UNVERIFIED**).
    pub second_wind_flash_sec: f32,
    /// Target New-U station coordinates in uu (finite default `[0.0, 0.0, 0.0]`; overridable per map).
    pub respawn_station_location: [f64; 3],
    /// Target New-U station facing rotation in UE3 rotator units.
    pub respawn_station_rotation: Rotator,
    /// Underlying [`DownConfig`] reused for [`DownConstraints::for_phase`] and restore fractions.
    pub down_config: DownConfig,
}

impl Default for HostPlayDownConfig {
    fn default() -> Self {
        Self {
            base_ffyl_duration_sec: HOST_PLAY_BASE_FFYL_DURATION_SEC,
            min_ffyl_duration_sec: HOST_PLAY_MIN_FFYL_DURATION_SEC,
            ffyl_decay_per_down_sec: HOST_PLAY_FFYL_DECAY_PER_DOWN_SEC,
            ffyl_decay_reset_sec: HOST_PLAY_FFYL_DECAY_RESET_SEC,
            ffyl_grace_downs: 0,
            bleed_out_anim_sec: HOST_PLAY_BLEED_OUT_ANIM_SEC,
            respawn_hold_sec: RESPAWN_HOLD_DURATION as f32,
            rerez_duration_sec: HOST_PLAY_REREZ_DURATION_SEC,
            second_wind_flash_sec: HOST_PLAY_SECOND_WIND_FLASH_SEC,
            respawn_station_location: [0.0, 0.0, 0.0],
            respawn_station_rotation: Rotator::default(),
            down_config: DownConfig::default(),
        }
    }
}

impl HostPlayDownConfig {
    /// Returns a configuration using the live-measured Borderlands 2 timings from
    /// `docs/verification/COMBAT_DOWN_RESPAWN.md` (`12/12/8` s bleed-out via `ffyl_grace_downs = 1`
    /// and `4.0` s decay per subsequent down, `5.76` s death camera, `3.0` s holding cell; `0.25`/`0.90`
    /// Second Wind and `1.0`/`1.0` Respawn restore fractions). The `1.0` s floor (not observed live),
    /// upright-only `30.0` s decay reset timer, host visual curves, and runtime wiring remain
    /// **UNVERIFIED** (AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn bl2_live_timings() -> Self {
        Self {
            base_ffyl_duration_sec: 12.0,
            min_ffyl_duration_sec: 1.0,
            ffyl_decay_per_down_sec: 4.0,
            ffyl_decay_reset_sec: 30.0,
            ffyl_grace_downs: 1,
            bleed_out_anim_sec: HOST_PLAY_DEATH_CAM_SEC,
            respawn_hold_sec: RESPAWN_HOLD_DURATION as f32,
            ..Self::default()
        }
    }

    /// Returns a configuration keeping BL2's live-measured `12/12/8` s FFYL bleed-out curve,
    /// `0.25`/`0.90` Second Wind, and `1.0`/`1.0` Respawn restore fractions from
    /// [`Self::bl2_live_timings`], while substituting OpenWillow's snappy [`RespawnSpeedMode::FastWarp`]
    /// death-cam (`0.85` s), tunnel (`0.65` s), and Re-Rez (`0.90` s) durations (`2.40` s total;
    /// **UNVERIFIED** custom QOL timing, not BL2's default; AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn fast_warp() -> Self {
        Self {
            bleed_out_anim_sec: FAST_WARP_DEATH_CAM_SEC,
            respawn_hold_sec: FAST_WARP_TUNNEL_SEC,
            rerez_duration_sec: FAST_WARP_REREZ_SEC,
            ..Self::bl2_live_timings()
        }
    }

    /// Returns [`Self::bl2_live_timings`] for [`RespawnSpeedMode::ClassicBl2`] and
    /// [`Self::fast_warp`] for [`RespawnSpeedMode::FastWarp`]
    /// (AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn for_speed_mode(mode: RespawnSpeedMode) -> Self {
        match mode {
            RespawnSpeedMode::ClassicBl2 => Self::bl2_live_timings(),
            RespawnSpeedMode::FastWarp => Self::fast_warp(),
        }
    }

    /// Returns a host stand-in combat-polish FFYL curve preset (`12.0 s` base, smoothly
    /// diminishing by `3.0 s` per consecutive down within `60.0 s` down to a `3.0 s` floor,
    /// recovering back to full `12.0 s` after staying upright for `60.0 s`; **UNVERIFIED**;
    /// AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn combat_polish_ffyl_curve() -> Self {
        Self {
            base_ffyl_duration_sec: HOST_PLAY_BASE_FFYL_DURATION_SEC,
            min_ffyl_duration_sec: HOST_PLAY_POLISH_MIN_FFYL_DURATION_SEC,
            ffyl_decay_per_down_sec: HOST_PLAY_POLISH_FFYL_DECAY_PER_DOWN_SEC,
            ffyl_decay_reset_sec: HOST_PLAY_POLISH_FFYL_DECAY_RESET_SEC,
            ffyl_grace_downs: 0,
            ..Self::default()
        }
    }
}

/// Discrete event flags emitted by [`HostPlayDownRuntime`] damage, kill, force-down, and tick calls.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HostPlayDownEvent {
    /// True on the call that transitioned `Alive -> Downed`.
    pub entered_ffyl: bool,
    /// `Some((health_fraction, shield_fraction))` = `Some((SECOND_WIND_HEALTH_FRACTION, SECOND_WIND_SHIELD_FRACTION))`
    /// when a kill during FFYL triggered Second Wind.
    pub second_wind: Option<(f32, f32)>,
    /// True on the tick that expired FFYL and transitioned `Downed -> BleedingOut`.
    pub bled_out: bool,
    /// Populated when New-U reconstruction completes (`Respawning -> Alive`).
    ///
    /// Note: unlike the VM-backed [`DownController`], [`HostPlayDownRuntime`] has no live `World`
    /// heap or absolute pool values; therefore `handoff.restored_health` / `handoff.restored_shield`
    /// carry normalized fractions (`0.0..=1.0` over `max_* = Some(1.0)`) and `teleport_dest` /
    /// `exit_point` are detached stand-in [`ObjRef`]s. Callers applying host health/shield pools
    /// should multiply by their max pools using [`Self::respawn_restore_fractions`].
    pub respawn_handoff: Option<RespawnHandoff>,
    /// `Some((health_fraction, shield_fraction))` = `Some((respawn_health_fraction, respawn_shield_fraction))`
    /// when New-U reconstruction completes (`Respawning -> Alive`), matching [`Self::second_wind`].
    pub respawn_restore_fractions: Option<(f32, f32)>,
}

fn sanitize_positive_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v.min(MAX_DOWN_TIMING_SEC)
    } else {
        fallback.min(MAX_DOWN_TIMING_SEC)
    }
}

fn sanitize_non_negative_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v >= 0.0 {
        v.min(MAX_DOWN_TIMING_SEC)
    } else {
        fallback.min(MAX_DOWN_TIMING_SEC)
    }
}

fn is_valid_station_location(location: [f64; 3]) -> bool {
    location.iter().all(|&c| c.is_finite() && (c as f32).is_finite())
}

/// Deterministic placeholder [`ObjRef`] used by [`HostPlayDownRuntime`] when emitting a VM-free [`RespawnHandoff`].
fn standalone_station_obj_ref() -> Option<ObjRef> {
    static REF: std::sync::OnceLock<Option<ObjRef>> = std::sync::OnceLock::new();
    *REF.get_or_init(|| {
        let mut space = ObjectSpace::new();
        let cls = space
            .classes
            .define("HostStandalone.NewUStation", None, Vec::new())
            .ok()?;
        let name = space.names.intern("NewUStation");
        space
            .heap
            .alloc_stand_in(&space.classes, cls, name, Origin::Default { class: cls })
            .ok()
    })
}

/// Cooked `StationTeleporterExitPoint` transform (`location` uu + UE3 `rotation`) registered on
/// [`HostPlayDownRuntime`] for round-robin New-U station respawn selection
/// (`docs/verification/SLICE_GATE.md:123-127`; exact counter-advancement rule on initial load
/// remains **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RespawnExitPoint {
    pub location: [f64; 3],
    pub rotation: Rotator,
}

impl RespawnExitPoint {
    /// Creates a new cooked respawn exit transform.
    pub const fn new(location: [f64; 3], rotation: Rotator) -> Self {
        Self { location, rotation }
    }
}

/// Self-contained, VM-optional interactive Fight-For-Your-Life (FFYL), Second Wind, and New-U Respawn runtime
/// alongside [`DownController`] (AI-assisted (Antigravity / Gemini 4 Neon); host stand-in timings are **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct HostPlayDownRuntime {
    phase: DownPhase,
    speed_mode: RespawnSpeedMode,
    respawn_stage: RespawnStage,
    ffyl_remaining_sec: f32,
    ffyl_total_sec: f32,
    recent_downs: u32,
    time_since_last_down_sec: f32,
    phase_elapsed_sec: f32,
    rerez_elapsed_sec: f32,
    cost_notice_remaining_sec: f32,
    second_wind_flash_sec: f32,
    second_wind_invuln_sec: f32,
    give_up_hold_sec: f32,
    respawn_flash_sec: f32,
    heartbeat_phase_rad: f64,
    respawn_count: u64,
    respawn_cash_before_fee: u32,
    respawn_strings: RespawnDialogStrings,
    pending_cost_notice: Option<RespawnCostNotice>,
    respawn_exit_points: Vec<RespawnExitPoint>,
    next_respawn_exit_index: usize,
    last_respawn_exit_index: Option<usize>,
    last_respawn_fee: Option<u32>,
    last_respawn_remaining_cash: Option<u32>,
    health_gate: HealthGateTimer,
    combat_feedback: CombatScreenFeedbackState,
    config: HostPlayDownConfig,
}

impl Default for HostPlayDownRuntime {
    fn default() -> Self {
        Self::new(HostPlayDownConfig::default())
    }
}

impl HostPlayDownRuntime {
    /// Creates a new interactive play down-state runtime, sanitizing any non-finite or out-of-range floats safely.
    pub fn new(mut config: HostPlayDownConfig) -> Self {
        let defaults = HostPlayDownConfig::default();
        config.min_ffyl_duration_sec =
            sanitize_positive_f32(config.min_ffyl_duration_sec, defaults.min_ffyl_duration_sec);
        config.base_ffyl_duration_sec = sanitize_positive_f32(
            config.base_ffyl_duration_sec,
            defaults.base_ffyl_duration_sec,
        )
        .max(config.min_ffyl_duration_sec);
        config.ffyl_decay_per_down_sec = sanitize_non_negative_f32(
            config.ffyl_decay_per_down_sec,
            defaults.ffyl_decay_per_down_sec,
        );
        config.ffyl_decay_reset_sec =
            sanitize_non_negative_f32(config.ffyl_decay_reset_sec, defaults.ffyl_decay_reset_sec);
        config.bleed_out_anim_sec =
            sanitize_non_negative_f32(config.bleed_out_anim_sec, defaults.bleed_out_anim_sec);
        config.respawn_hold_sec =
            sanitize_non_negative_f32(config.respawn_hold_sec, defaults.respawn_hold_sec);
        config.rerez_duration_sec =
            sanitize_non_negative_f32(config.rerez_duration_sec, defaults.rerez_duration_sec);
        config.second_wind_flash_sec = sanitize_non_negative_f32(
            config.second_wind_flash_sec,
            defaults.second_wind_flash_sec,
        );
        if !is_valid_station_location(config.respawn_station_location) {
            config.respawn_station_location = defaults.respawn_station_location;
        }
        if config.down_config.validate().is_err() {
            config.down_config = DownConfig::default();
        }
        let speed_mode = if (config.bleed_out_anim_sec - FAST_WARP_DEATH_CAM_SEC).abs() < 1e-4
            && (config.respawn_hold_sec - FAST_WARP_TUNNEL_SEC).abs() < 1e-4
            && (config.rerez_duration_sec - FAST_WARP_REREZ_SEC).abs() < 1e-4
        {
            RespawnSpeedMode::FastWarp
        } else {
            RespawnSpeedMode::ClassicBl2
        };
        Self {
            phase: DownPhase::Alive,
            speed_mode,
            respawn_stage: RespawnStage::None,
            ffyl_remaining_sec: 0.0,
            ffyl_total_sec: 0.0,
            recent_downs: 0,
            time_since_last_down_sec: 0.0,
            phase_elapsed_sec: 0.0,
            rerez_elapsed_sec: 0.0,
            cost_notice_remaining_sec: 0.0,
            second_wind_flash_sec: 0.0,
            second_wind_invuln_sec: 0.0,
            give_up_hold_sec: 0.0,
            respawn_flash_sec: 0.0,
            heartbeat_phase_rad: 0.0,
            respawn_count: 0,
            respawn_cash_before_fee: 0,
            respawn_strings: RespawnDialogStrings::clean_room_fallback(),
            pending_cost_notice: None,
            respawn_exit_points: Vec::new(),
            next_respawn_exit_index: 0,
            last_respawn_exit_index: None,
            last_respawn_fee: None,
            last_respawn_remaining_cash: None,
            health_gate: HealthGateTimer::new(),
            combat_feedback: CombatScreenFeedbackState::new(),
            config,
        }
    }

    /// Updates the fallback single New-U respawn station transform; ignores coordinates that are
    /// non-finite or overflow `f32`.
    pub fn set_respawn_station(&mut self, location: [f64; 3], rotation: Rotator) {
        if !is_valid_station_location(location) {
            return;
        }
        self.config.respawn_station_location = location;
        self.config.respawn_station_rotation = rotation;
    }

    /// Builder configuring cooked `StationTeleporterExitPoint`s for round-robin New-U respawn
    /// selection (`exit 1` on first respawn after initial start at `exit 0` per
    /// `docs/verification/SLICE_GATE.md:123-127`, wrapping cleanly modulo `len`; **UNVERIFIED**
    /// counter rule). Non-finite exit coordinates are filtered out; passing an empty list reverts
    /// cleanly to [`Self::set_respawn_station`].
    pub fn with_respawn_exit_points(
        mut self,
        exits: impl IntoIterator<Item = RespawnExitPoint>,
    ) -> Self {
        self.set_respawn_exit_points(exits);
        self
    }

    /// Replaces the ordered cooked `StationTeleporterExitPoint` list used for round-robin New-U
    /// respawns (`exit 1` on first respawn when `len > 1`, `exit 0` when `len == 1`). Non-finite
    /// locations are ignored; passing an empty iterator reverts to the single fallback station.
    pub fn set_respawn_exit_points(
        &mut self,
        exits: impl IntoIterator<Item = RespawnExitPoint>,
    ) {
        self.respawn_exit_points = exits
            .into_iter()
            .filter(|e| is_valid_station_location(e.location))
            .collect();
        self.next_respawn_exit_index = if self.respawn_exit_points.len() > 1 {
            1
        } else {
            0
        };
        self.last_respawn_exit_index = None;
    }

    /// Registered cooked `StationTeleporterExitPoint`s for round-robin New-U respawn selection.
    pub fn respawn_exit_points(&self) -> &[RespawnExitPoint] {
        &self.respawn_exit_points
    }

    /// Zero-based index inside [`Self::respawn_exit_points`] that the next New-U respawn will pick
    /// (`1` after registering `>= 2` exits so the first respawn after start never reuses exit `0`).
    pub fn next_respawn_exit_index(&self) -> usize {
        self.next_respawn_exit_index
    }

    /// Zero-based exit index used by the most recent completed New-U respawn, if any.
    pub fn last_respawn_exit_index(&self) -> Option<usize> {
        self.last_respawn_exit_index
    }

    /// 7% New-U reconstruction fee reported on the most recent completed respawn, if any.
    pub fn last_respawn_fee(&self) -> Option<u32> {
        self.last_respawn_fee
    }

    /// Remaining cash after deducting the 7% New-U fee on the most recent completed respawn.
    pub fn last_respawn_remaining_cash(&self) -> Option<u32> {
        self.last_respawn_remaining_cash
    }

    /// Current down/respawn lifecycle phase.
    pub fn phase(&self) -> DownPhase {
        self.phase
    }

    /// Active respawn & Fast Travel cinematic speed preset (`ClassicBl2` vs `FastWarp`).
    pub fn speed_mode(&self) -> RespawnSpeedMode {
        self.speed_mode
    }

    /// Updates `bleed_out_anim_sec`, `respawn_hold_sec`, `rerez_duration_sec`, and the active
    /// [`RespawnSpeedMode`] live without wiping `respawn_count`, `respawn_strings`,
    /// `respawn_station_location`, or `respawn_cash_before_fee`
    /// (AI-assisted (Antigravity / Gemini 4 Neon); `FastWarp` timings are **UNVERIFIED**).
    pub fn set_speed_mode(&mut self, mode: RespawnSpeedMode) {
        self.speed_mode = mode;
        match mode {
            RespawnSpeedMode::ClassicBl2 => {
                self.config.bleed_out_anim_sec = HOST_PLAY_DEATH_CAM_SEC;
                self.config.respawn_hold_sec = RESPAWN_HOLD_DURATION as f32;
                self.config.rerez_duration_sec = HOST_PLAY_REREZ_DURATION_SEC;
            }
            RespawnSpeedMode::FastWarp => {
                self.config.bleed_out_anim_sec = FAST_WARP_DEATH_CAM_SEC;
                self.config.respawn_hold_sec = FAST_WARP_TUNNEL_SEC;
                self.config.rerez_duration_sec = FAST_WARP_REREZ_SEC;
            }
        }
        if matches!(self.respawn_stage, RespawnStage::ReMaterializing { .. }) {
            self.respawn_stage = self.compute_rerez_stage();
        }
    }

    /// Toggles between [`RespawnSpeedMode::ClassicBl2`] and [`RespawnSpeedMode::FastWarp`] live
    /// without resetting session respawn counters, localization, station transform, or cash state,
    /// returning the newly active [`RespawnSpeedMode`].
    pub fn toggle_speed_mode(&mut self) -> RespawnSpeedMode {
        let next = match self.speed_mode {
            RespawnSpeedMode::ClassicBl2 => RespawnSpeedMode::FastWarp,
            RespawnSpeedMode::FastWarp => RespawnSpeedMode::ClassicBl2,
        };
        self.set_speed_mode(next);
        next
    }

    /// Configured duration of the 3rd-person `Player_ReRez` materialization window in seconds.
    pub fn rerez_duration_sec(&self) -> f32 {
        self.config.rerez_duration_sec
    }

    /// Fine-grained New-U station respawn sequence stage (`None`, `Tunnel`, `ReMaterializing`, or
    /// `PostArrivalCostNotice`; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host framing).
    pub fn respawn_stage(&self) -> RespawnStage {
        self.respawn_stage
    }

    /// Normalized `Player_ReRez` materialization progress in `0.0..=1.0` while in
    /// [`RespawnStage::ReMaterializing`], or `0.0` in all other stages (**UNVERIFIED**).
    pub fn rerez_progress(&self) -> f32 {
        match self.respawn_stage {
            RespawnStage::ReMaterializing { progress, .. } if progress.is_finite() => {
                progress.clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    /// Configures localized `Reconstruction` dialog strings read at runtime from the player's
    /// installed `WillowGame.int` (defaults to [`RespawnDialogStrings::clean_room_fallback`]).
    pub fn set_respawn_localization(&mut self, strings: RespawnDialogStrings) {
        self.respawn_strings = strings;
    }

    /// Returns the active localized `Reconstruction` dialog string bundle so callers overriding
    /// the charged reconstruction fee can keep `RespawnCostNotice::body` synchronized with
    /// `RespawnCostNotice::fee`.
    pub fn respawn_dialog_strings(&self) -> &RespawnDialogStrings {
        &self.respawn_strings
    }

    /// Records the player's cash balance prior to charging the 7% New-U reconstruction fee so the
    /// one-shot [`RespawnCostNotice`] emitted on `ShowRespawnDialog` carries exact `fee` and
    /// `remaining_cash` values.
    pub fn set_respawn_cash_before_fee(&mut self, cash: u32) {
        self.respawn_cash_before_fee = cash;
    }

    /// Emits the one-shot post-arrival `Reconstruction` cost notice (`7.0 s`) once when
    /// `ShowRespawnDialog` fires (`ReMaterializing -> PostArrivalCostNotice`).
    pub fn take_respawn_cost_notice(&mut self) -> Option<RespawnCostNotice> {
        self.pending_cost_notice.take()
    }

    /// Reads BL2's `WillowGame\Localization\INT\WillowGame.int` `[WillowHUD]` respawn strings at
    /// runtime with a neutral clean-room fallback when the install is absent (AGENTS.md rule 1).
    pub fn load_respawn_localization(game_root: &Path) -> RespawnDialogStrings {
        load_respawn_localization(game_root)
    }

    /// Computes BL2's station-respawn 32% ammo pool refill (`min(max, current + trunc(0.32 * max))`
    /// in single precision, never lowering `current`; `docs/verification/COMBAT_DOWN_RESPAWN.md`,
    /// **UNVERIFIED** live).
    pub fn compute_respawn_ammo_refill(current: i32, max: i32) -> i32 {
        compute_respawn_ammo_refill(current, max)
    }

    /// Computes the 3rd-person Sanctuary rotunda camera pose `(location, yaw_rad, pitch_rad)` during
    /// [`RespawnStage::ReMaterializing`], framing Maya at `exit_loc` with `station_loc` behind her
    /// and smoothly zooming into `eye_loc` / `exit_yaw_rad` over the final `0.5 s` (**UNVERIFIED**
    /// host visual approximation; AI-assisted (Antigravity / Gemini 4 Neon)).
    ///
    /// Returns `None` outside [`RespawnStage::ReMaterializing`] or when any coordinate/angle is non-finite.
    pub fn rerez_camera_pose(
        &self,
        station_loc: [f32; 3],
        exit_loc: [f32; 3],
        exit_yaw_rad: f32,
        eye_loc: [f32; 3],
    ) -> Option<([f32; 3], f32, f32)> {
        let RespawnStage::ReMaterializing {
            progress,
            camera_zoom_blend,
        } = self.respawn_stage
        else {
            return None;
        };
        if !station_loc.iter().all(|v| v.is_finite())
            || !exit_loc.iter().all(|v| v.is_finite())
            || !eye_loc.iter().all(|v| v.is_finite())
            || !exit_yaw_rad.is_finite()
        {
            return None;
        }
        let p = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // `camera_zoom_blend` is already smoothstepped by `compute_rerez_stage`.
        let blend = if camera_zoom_blend.is_finite() {
            camera_zoom_blend.clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Outward direction from FastTravelStation behind Maya toward the rotunda foreground.
        let dx = f64::from(exit_loc[0]) - f64::from(station_loc[0]);
        let dy = f64::from(exit_loc[1]) - f64::from(station_loc[1]);
        let dist_xy = ow_core::num::sqrt_f64(dx * dx + dy * dy);
        let (out_x, out_y) = if dist_xy > 1.0 {
            (dx / dist_xy, dy / dist_xy)
        } else {
            (
                ow_core::num::cos_f64(f64::from(exit_yaw_rad)),
                ow_core::num::sin_f64(f64::from(exit_yaw_rad)),
            )
        };
        // Slight three-quarter right offset so both Maya and FastTravelStation_0 behind her read clearly.
        let right_x = -out_y;
        let right_y = out_x;

        // Wide Sanctuary rotunda framing matching `14_real_rerez_at_station.png` &
        // `14b_real_rerez_late.png`: pull back near the outer circular floor rim with the New-U
        // kiosk centered and Maya's full body (head to boots) materializing slightly right.
        let forward_dist = 395.0 - 35.0 * f64::from(p);
        let side_offset = -30.0 * (1.0 - 0.25 * f64::from(p));
        let cam_z_offset = 122.0 - 6.0 * f64::from(p);

        let mid_x = 0.55 * f64::from(station_loc[0]) + 0.45 * f64::from(exit_loc[0]);
        let mid_y = 0.55 * f64::from(station_loc[1]) + 0.45 * f64::from(exit_loc[1]);

        let cam_3p = [
            mid_x + out_x * forward_dist + right_x * side_offset,
            mid_y + out_y * forward_dist + right_y * side_offset,
            f64::from(exit_loc[2]) + cam_z_offset,
        ];
        let target = [
            mid_x,
            mid_y,
            f64::from(exit_loc[2]) + 64.0,
        ];
        let look_x = target[0] - cam_3p[0];
        let look_y = target[1] - cam_3p[1];
        let look_z = target[2] - cam_3p[2];
        let horiz = ow_core::num::sqrt_f64(look_x * look_x + look_y * look_y).max(1e-3);
        let yaw_3p = ow_core::num::atan2_f64(look_y, look_x);
        let pitch_3p = ow_core::num::atan2_f64(look_z, horiz).clamp(-1.2, 1.2);

        let b = f64::from(blend);
        let cam_loc = [
            (cam_3p[0] + (f64::from(eye_loc[0]) - cam_3p[0]) * b) as f32,
            (cam_3p[1] + (f64::from(eye_loc[1]) - cam_3p[1]) * b) as f32,
            (cam_3p[2] + (f64::from(eye_loc[2]) - cam_3p[2]) * b) as f32,
        ];
        // Shortest-arc angular interpolation from 3rd-person look-back yaw to 1st-person exit_yaw_rad.
        let mut delta_yaw = (f64::from(exit_yaw_rad) - yaw_3p) % std::f64::consts::TAU;
        if delta_yaw > std::f64::consts::PI {
            delta_yaw -= std::f64::consts::TAU;
        } else if delta_yaw < -std::f64::consts::PI {
            delta_yaw += std::f64::consts::TAU;
        }
        let cam_yaw = (yaw_3p + delta_yaw * b) as f32;
        let cam_pitch = (pitch_3p * (1.0 - b)) as f32;

        if cam_loc.iter().all(|v| v.is_finite()) && cam_yaw.is_finite() && cam_pitch.is_finite() {
            Some((cam_loc, cam_yaw, cam_pitch))
        } else {
            None
        }
    }

    /// Resets any active FFYL, Bleed-Out, New-U tunnel, Re-Rez, Give-Up, Second Wind, health-gate,
    /// or combat-screen alert state back to a clean [`DownPhase::Alive`] baseline across map
    /// transitions (e.g. `Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`), preserving
    /// configuration, speed mode, localization strings, exit points, and session respawn count
    /// (**UNVERIFIED**).
    pub fn reset_for_map_transition(&mut self) {
        self.phase = DownPhase::Alive;
        self.respawn_stage = RespawnStage::None;
        self.ffyl_remaining_sec = 0.0;
        self.ffyl_total_sec = 0.0;
        self.recent_downs = 0;
        self.time_since_last_down_sec = 0.0;
        self.phase_elapsed_sec = 0.0;
        self.rerez_elapsed_sec = 0.0;
        self.cost_notice_remaining_sec = 0.0;
        self.second_wind_flash_sec = 0.0;
        self.second_wind_invuln_sec = 0.0;
        self.give_up_hold_sec = 0.0;
        self.respawn_flash_sec = 0.0;
        self.heartbeat_phase_rad = 0.0;
        self.pending_cost_notice = None;
        self.health_gate.clear();
        self.combat_feedback.reset();
    }

    /// Restores `health` and `shield` to the configured New-U respawn fractions (default `100%`
    /// HP and `100%` shield), strictly sanitizing non-finite or non-positive inputs.
    pub fn apply_respawn_restore(
        &self,
        health: &mut f32,
        max_health: f32,
        shield: &mut f32,
        max_shield: f32,
    ) {
        if max_health.is_finite() && max_health > 0.0 {
            let frac = self.config.down_config.respawn_health_fraction.clamp(0.0, 1.0);
            *health = (max_health * frac).clamp(0.0, max_health);
        } else {
            *health = 0.0;
        }
        if max_shield.is_finite() && max_shield > 0.0 {
            let frac = self.config.down_config.respawn_shield_fraction.clamp(0.0, 1.0);
            *shield = (max_shield * frac).clamp(0.0, max_shield);
        } else {
            *shield = 0.0;
        }
    }

    /// Deterministically enters [`RespawnStage::ReMaterializing`] at `progress = 0.0` for scripted
    /// screenshot verification of the 3rd-person `Player_ReRez` station materialization stage
    /// (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn force_rerez_stage(&mut self) {
        if self.config.rerez_duration_sec <= 0.0 {
            self.config.rerez_duration_sec = match self.speed_mode {
                RespawnSpeedMode::ClassicBl2 => HOST_PLAY_REREZ_DURATION_SEC,
                RespawnSpeedMode::FastWarp => FAST_WARP_REREZ_SEC,
            };
        }
        self.phase = DownPhase::Alive;
        self.respawn_stage = RespawnStage::ReMaterializing {
            progress: 0.0,
            camera_zoom_blend: 0.0,
        };
        self.phase_elapsed_sec = 0.0;
        self.rerez_elapsed_sec = 0.0;
        self.cost_notice_remaining_sec = 0.0;
        self.ffyl_remaining_sec = 0.0;
        self.ffyl_total_sec = 0.0;
        self.give_up_hold_sec = 0.0;
        self.second_wind_flash_sec = 0.0;
        self.respawn_flash_sec = 0.0;
        self.heartbeat_phase_rad = 0.0;
        self.pending_cost_notice = None;
        self.health_gate.clear();
        self.combat_feedback.reset();
    }

    /// Movement, camera, and input constraints for the current phase (delegates to [`DownConstraints::for_phase`],
    /// setting `pawn_hidden = true` during [`DownPhase::Respawning`] to match [`HostDownState::constraints`]).
    pub fn constraints(&self) -> DownConstraints {
        DownConstraints::for_phase(
            self.phase,
            &self.config.down_config,
            self.phase == DownPhase::Respawning,
        )
    }

    /// Remaining FFYL bleed-out fraction in `0.0..=1.0` while `DownPhase::Downed`, or `None` in all other phases.
    pub fn ffyl_remaining_ratio(&self) -> Option<f32> {
        if self.phase != DownPhase::Downed {
            return None;
        }
        if self.ffyl_total_sec.is_finite()
            && self.ffyl_total_sec > 0.0
            && self.ffyl_remaining_sec.is_finite()
        {
            Some((self.ffyl_remaining_sec / self.ffyl_total_sec).clamp(0.0, 1.0))
        } else {
            Some(0.0)
        }
    }

    /// Remaining Second Wind HUD flash timer in seconds (`0.0` when inactive).
    pub fn second_wind_flash_sec(&self) -> f32 {
        self.second_wind_flash_sec
    }

    /// Remaining New-U digistruct respawn screen flash timer in seconds (`0.0` when inactive; **UNVERIFIED**).
    pub fn respawn_flash_sec(&self) -> f32 {
        self.respawn_flash_sec
    }

    /// Normalized Give Up hold progress in `0.0..=1.0` while `DownPhase::Downed`, or `0.0` outside FFYL
    /// (**UNVERIFIED** host stand-in).
    pub fn give_up_progress(&self) -> f32 {
        if self.phase != DownPhase::Downed || !self.give_up_hold_sec.is_finite() {
            return 0.0;
        }
        (self.give_up_hold_sec / HOST_PLAY_GIVE_UP_HOLD_SEC).clamp(0.0, 1.0)
    }

    /// Remaining FFYL bleed-out time in seconds while `DownPhase::Downed`, or `0.0` otherwise.
    pub fn ffyl_remaining_sec(&self) -> f32 {
        if self.phase == DownPhase::Downed && self.ffyl_remaining_sec.is_finite() {
            self.ffyl_remaining_sec.max(0.0)
        } else {
            0.0
        }
    }

    /// Total FFYL bleed-out duration for the current down in seconds while `DownPhase::Downed`, or `0.0` otherwise.
    pub fn ffyl_total_sec(&self) -> f32 {
        if self.phase == DownPhase::Downed && self.ffyl_total_sec.is_finite() {
            self.ffyl_total_sec.max(0.0)
        } else {
            0.0
        }
    }

    /// Elapsed time spent inside the current [`DownPhase`] in seconds (`0.0` when `Alive`).
    pub fn phase_elapsed_sec(&self) -> f32 {
        if self.phase_elapsed_sec.is_finite() {
            self.phase_elapsed_sec.max(0.0)
        } else {
            0.0
        }
    }

    /// Normalized progress in `0.0..=1.0` through the current [`DownPhase`] (`0.0` when `Alive`).
    pub fn phase_progress(&self) -> f32 {
        match self.phase {
            DownPhase::Alive => 0.0,
            DownPhase::Downed => {
                if self.ffyl_total_sec.is_finite()
                    && self.ffyl_total_sec > 0.0
                    && self.ffyl_remaining_sec.is_finite()
                {
                    (1.0 - self.ffyl_remaining_sec / self.ffyl_total_sec).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }
            DownPhase::BleedingOut => {
                if self.config.bleed_out_anim_sec > 0.0 && self.phase_elapsed_sec.is_finite() {
                    (self.phase_elapsed_sec / self.config.bleed_out_anim_sec).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }
            DownPhase::Respawning => {
                if self.config.respawn_hold_sec > 0.0 && self.phase_elapsed_sec.is_finite() {
                    (self.phase_elapsed_sec / self.config.respawn_hold_sec).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }
        }
    }

    /// Advances or decays the FFYL Give Up hold timer (**UNVERIFIED** host stand-in).
    ///
    /// Ignores non-finite or `<= 0.0` `dt`. Outside [`DownPhase::Downed`], resets the hold timer
    /// to `0.0` and returns default. While `Downed`, holding advances `give_up_hold_sec += dt` and
    /// transitions immediately to [`DownPhase::BleedingOut`] (`bled_out = true`) once
    /// `>= HOST_PLAY_GIVE_UP_HOLD_SEC`; releasing decays at `3.0 * dt`.
    pub fn update_give_up(&mut self, holding: bool, dt: f32) -> HostPlayDownEvent {
        if !dt.is_finite() || dt <= 0.0 {
            return HostPlayDownEvent::default();
        }
        if self.phase != DownPhase::Downed {
            self.give_up_hold_sec = 0.0;
            return HostPlayDownEvent::default();
        }
        if !self.give_up_hold_sec.is_finite() || self.give_up_hold_sec < 0.0 {
            self.give_up_hold_sec = 0.0;
        }
        let dt_safe = dt.min(MAX_DOWN_TIMING_SEC);
        if holding {
            self.give_up_hold_sec = (self.give_up_hold_sec + dt_safe).min(HOST_PLAY_GIVE_UP_HOLD_SEC);
            if self.give_up_hold_sec >= HOST_PLAY_GIVE_UP_HOLD_SEC {
                self.phase = DownPhase::BleedingOut;
                self.ffyl_remaining_sec = 0.0;
                self.phase_elapsed_sec = 0.0;
                self.give_up_hold_sec = 0.0;
                return HostPlayDownEvent {
                    bled_out: true,
                    ..HostPlayDownEvent::default()
                };
            }
        } else {
            self.give_up_hold_sec = (self.give_up_hold_sec - 3.0 * dt_safe).max(0.0);
        }
        HostPlayDownEvent::default()
    }

    /// Total completed New-U respawns in this session.
    pub fn respawn_count(&self) -> u64 {
        self.respawn_count
    }

    /// Count of consecutive recent downs contributing to FFYL bleed-out decay (`0` after upright
    /// recovery or station respawn).
    pub fn recent_downs(&self) -> u32 {
        self.recent_downs
    }

    /// Upright survival time accumulated since the most recent down in seconds.
    pub fn time_since_last_down_sec(&self) -> f32 {
        if self.time_since_last_down_sec.is_finite() {
            self.time_since_last_down_sec.max(0.0)
        } else {
            0.0
        }
    }

    /// Computes the FFYL bleed-out duration in seconds that the next down would start with under
    /// the active diminishing-timer state (`base - penalized_downs * decay`, clamped to
    /// `min_ffyl_duration_sec`; **UNVERIFIED**).
    pub fn next_ffyl_duration_sec(&self) -> f32 {
        let penalized_downs = self.recent_downs.saturating_sub(self.config.ffyl_grace_downs);
        let decay = f64::from(penalized_downs) * f64::from(self.config.ffyl_decay_per_down_sec);
        (f64::from(self.config.base_ffyl_duration_sec) - decay)
            .max(f64::from(self.config.min_ffyl_duration_sec)) as f32
    }

    /// Read-only view of the alive [`CombatScreenFeedbackState`] tracked by this runtime.
    pub fn combat_feedback(&self) -> &CombatScreenFeedbackState {
        &self.combat_feedback
    }

    /// Mutable access to the alive [`CombatScreenFeedbackState`] (for elemental hit notifications,
    /// explicit shield-break triggers, or direct inspection).
    pub fn combat_feedback_mut(&mut self) -> &mut CombatScreenFeedbackState {
        &mut self.combat_feedback
    }

    /// Steps the alive [`CombatScreenFeedbackState`] by `dt` seconds using current player
    /// `hp_frac` and `shield_frac`, automatically suppressing alive alerts outside
    /// [`DownPhase::Alive`] (**UNVERIFIED**).
    ///
    /// Call once per simulation tick alongside [`Self::step`] (note: [`Self::step`] does not
    /// advance combat-feedback decay timers itself, avoiding double-decay).
    pub fn step_combat_feedback(
        &mut self,
        dt: f32,
        hp_frac: f32,
        shield_frac: f32,
    ) -> CombatVignetteOutput {
        let in_ffyl = self.phase != DownPhase::Alive;
        self.combat_feedback.step(dt, hp_frac, shield_frac, in_ffyl)
    }

    /// Steps [`CombatScreenFeedbackState`] alongside Maya's Phaselock active status and returns
    /// both [`CombatVignetteOutput`] and [`ElementalScreenFxState`], suppressing alive FX outside
    /// [`DownPhase::Alive`] (Wave 9B #5; **UNVERIFIED**).
    pub fn step_combat_feedback_with_phaselock(
        &mut self,
        dt: f32,
        hp_frac: f32,
        shield_frac: f32,
        phaselock_active: bool,
        phaselock_remaining_frac: Option<f32>,
    ) -> (CombatVignetteOutput, ElementalScreenFxState) {
        let in_ffyl = self.phase != DownPhase::Alive;
        self.combat_feedback.step_with_phaselock(
            dt,
            hp_frac,
            shield_frac,
            in_ffyl,
            phaselock_active,
            phaselock_remaining_frac,
        )
    }

    /// Returns the current alive [`ElementalScreenFxState`] snapshot (or an inactive `0.0`
    /// descriptor whenever `self.phase != DownPhase::Alive`; Wave 9B #5; **UNVERIFIED**).
    pub fn elemental_screen_fx_state(&self) -> ElementalScreenFxState {
        if self.phase == DownPhase::Alive {
            self.combat_feedback.screen_fx_state()
        } else {
            ElementalScreenFxState::inactive()
        }
    }

    /// Computes [`crate::postprocess::DownPostProcessParams`] combining [`Self::down_post_process_params`]
    /// with an alive [`CombatVignetteOutput`] (while leaving FFYL, Bleed-Out, and New-U tunnel
    /// passes completely untouched; **UNVERIFIED**).
    pub fn combined_post_process_params(
        &self,
        sim_time_sec: f32,
        combat_vignette: &CombatVignetteOutput,
    ) -> crate::postprocess::DownPostProcessParams {
        let base = self.down_post_process_params(sim_time_sec);
        if self.phase == DownPhase::Alive {
            combat_vignette.apply_to_post_process(base)
        } else {
            base
        }
    }

    /// Computes the GPU [`crate::postprocess::DownPostProcessParams`] for the current down/respawn
    /// phase and `sim_time_sec` (**UNVERIFIED** host visual curves; AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn down_post_process_params(&self, sim_time_sec: f32) -> crate::postprocess::DownPostProcessParams {
        use crate::postprocess::DownPostProcessParams;

        let t = if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 };
        let lerp = |a: f32, b: f32, f: f32| a + (b - a) * f.clamp(0.0, 1.0);
        let smoothstep01 = |x: f32| {
            let u = x.clamp(0.0, 1.0);
            u * u * (3.0 - 2.0 * u)
        };

        let raw = match self.phase {
            DownPhase::Alive => {
                // Crisp decaying cyan-white pulse active in the first 0.6s after Second Wind (UNVERIFIED).
                if self.second_wind_flash_sec > 0.0 {
                    let window = self.config.second_wind_flash_sec.min(0.6);
                    let elapsed = (self.config.second_wind_flash_sec - self.second_wind_flash_sec).max(0.0);
                    if window > 1e-4 && elapsed < window {
                        let decay = (1.0 - elapsed / window).clamp(0.0, 1.0);
                        let pulse = decay * decay;
                        DownPostProcessParams {
                            desaturation: 0.0,
                            world_gain: 1.0,
                            tunnel_vignette: 0.0,
                            blur_strength: 0.0,
                            edge_tint_rgb: [0.40, 0.90, 1.0],
                            edge_tint_strength: 0.45 * pulse,
                            flash_rgb: [0.78, 0.96, 1.0],
                            flash_alpha: 0.55 * pulse,
                            new_u_tunnel_alpha: 0.0,
                            new_u_tunnel_time: 0.0,
                            rerez_flash_alpha: 0.0,
                        }
                    } else {
                        DownPostProcessParams::default()
                    }
                } else if let RespawnStage::ReMaterializing { progress, .. } = self.respawn_stage {
                    // 3rd-person Player_ReRez at the Fast Travel station: full-color Sanctuary rotunda,
                    // tunnel off, localized electric-blue digistruct floor aura & rising voxel squares
                    // active across materialization (`14_real_rerez_at_station.png` & `14b`; UNVERIFIED).
                    let p = if progress.is_finite() {
                        progress.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let rerez_flash = (0.82 * (1.0 - 0.72 * p)).clamp(0.0, 0.85);
                    DownPostProcessParams {
                        new_u_tunnel_time: self.rerez_elapsed_sec,
                        rerez_flash_alpha: rerez_flash,
                        ..DownPostProcessParams::default()
                    }
                } else if self.respawn_flash_sec > 0.0 && self.config.rerez_duration_sec <= 0.0 {
                    // Fallback cyan-blue arrival bloom when ReMaterializing duration is explicitly configured to 0.0 (UNVERIFIED).
                    let decay = (self.respawn_flash_sec / HOST_PLAY_RESPAWN_FLASH_SEC).clamp(0.0, 1.0);
                    let pulse = decay * decay;
                    DownPostProcessParams {
                        rerez_flash_alpha: 0.55 * pulse,
                        ..DownPostProcessParams::default()
                    }
                } else {
                    DownPostProcessParams::default()
                }
            }
            DownPhase::Downed => {
                // Smooth 0..0.35s knock-down intro blend + progressive BL2 FFYL tunnel/greyscale/heartbeat (UNVERIFIED).
                let remaining = self.ffyl_remaining_ratio().unwrap_or(0.0).clamp(0.0, 1.0);
                let progress = 1.0 - remaining;
                let intro = smoothstep01(self.phase_elapsed_sec() / 0.35);

                let target_desat = lerp(0.65, 1.00, progress);
                let target_tunnel = lerp(0.38, 0.96, progress);
                let target_gain = lerp(0.86, 0.24, progress);
                let target_blur = lerp(0.08, 0.34, progress);

                let desaturation = target_desat * intro;
                let mut tunnel_vignette = target_tunnel * intro;
                let mut world_gain = lerp(1.0, target_gain, intro);
                let blur_strength = target_blur * intro;

                // Accelerating deep crimson heartbeat pulse when remaining < 0.35 (UNVERIFIED).
                // Phase is integrated monotonically in `step(dt)` so instantaneous frequency stays
                // strictly within 1.2..3.2 Hz regardless of total session `sim_time_sec`.
                let urgency = if remaining < 0.35 {
                    ((0.35 - remaining) / 0.35).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let wave = 0.5 + 0.5 * (ow_core::num::sin_f64(self.heartbeat_phase_rad) as f32);
                let heartbeat = wave * wave;
                let base_edge = lerp(0.16, 0.42, progress)
                    + urgency * 0.24 * heartbeat
                    + (1.0 - urgency) * 0.08 * wave;
                let edge_tint_strength = (base_edge * intro).clamp(0.0, 0.85);

                // Progressive darkening while holding Give Up (UNVERIFIED).
                let give_up = self.give_up_progress();
                if give_up > 0.0 {
                    world_gain *= 1.0 - 0.65 * give_up;
                    tunnel_vignette = lerp(tunnel_vignette, 0.98, give_up * 0.65);
                }
                let flash_alpha = (give_up * 0.55).clamp(0.0, 0.55);

                DownPostProcessParams {
                    desaturation,
                    world_gain,
                    tunnel_vignette,
                    blur_strength,
                    edge_tint_rgb: [0.55, 0.04, 0.04],
                    edge_tint_strength,
                    flash_rgb: [0.0, 0.0, 0.0],
                    flash_alpha,
                    new_u_tunnel_alpha: 0.0,
                    new_u_tunnel_time: 0.0,
                    rerez_flash_alpha: 0.0,
                }
            }
            DownPhase::BleedingOut => {
                // Full greyscale + progressive tunnel + world_gain 0.56 -> 0.22 over first 70%
                // so the 5.76s 3rd-person pull-back Death Camera over Sanctuary stays clearly
                // visible before fading smoothly to black over the final 30% (UNVERIFIED).
                let p = self.phase_progress();
                let fade_t = smoothstep01((p - 0.70) / 0.30);
                let early_p = (p / 0.70).clamp(0.0, 1.0);
                let world_gain = if p <= 0.70 {
                    lerp(0.56, 0.22, smoothstep01(early_p))
                } else {
                    lerp(0.22, 0.0, fade_t)
                };
                DownPostProcessParams {
                    desaturation: 1.0,
                    world_gain,
                    tunnel_vignette: lerp(0.50, 0.94, smoothstep01(p)),
                    blur_strength: lerp(0.14, 0.42, p),
                    edge_tint_rgb: [0.40, 0.02, 0.02],
                    edge_tint_strength: lerp(0.28, 0.0, p),
                    flash_rgb: [0.0, 0.0, 0.0],
                    flash_alpha: lerp(0.0, 0.94, fade_t),
                    new_u_tunnel_alpha: 0.0,
                    new_u_tunnel_time: 0.0,
                    rerez_flash_alpha: 0.0,
                }
            }
            DownPhase::Respawning => {
                // 3.0 s holding-cell electric cobalt-blue New-U hyperspace wormhole tunnel:
                // smoothly ramps in (0..0.25 s) to full 1.0 replacement, then transitions into
                // cyan holographic arrival bloom over the final 0.22 s (UNVERIFIED).
                let elapsed = self.phase_elapsed_sec();
                let hold = self.config.respawn_hold_sec.max(0.01);
                let fade_in_w = (hold * 0.25).min(0.25).max(0.01);
                let fade_out_w = (hold * 0.22).min(0.22).max(0.01);
                let fade_in = smoothstep01(elapsed / fade_in_w);
                let fade_out = 1.0 - smoothstep01((elapsed - (hold - fade_out_w)) / fade_out_w);
                let tunnel_alpha = (fade_in * fade_out).clamp(0.0, 1.0);
                let exit_bloom = smoothstep01((elapsed - (hold - fade_out_w)) / fade_out_w) * 0.55;
                let base_tunnel_time = if t > 0.0 { t } else { elapsed };
                let tunnel_time = base_tunnel_time * self.speed_mode.tunnel_visual_speed_scale();
                DownPostProcessParams {
                    desaturation: 1.0,
                    world_gain: 0.05,
                    tunnel_vignette: 0.90,
                    blur_strength: 0.0,
                    edge_tint_rgb: [0.04, 0.22, 1.0],
                    edge_tint_strength: 0.35 * (1.0 - tunnel_alpha),
                    flash_rgb: [0.22, 0.84, 1.0],
                    flash_alpha: 0.0,
                    new_u_tunnel_alpha: tunnel_alpha,
                    new_u_tunnel_time: tunnel_time,
                    rerez_flash_alpha: exit_bloom,
                }
            }
        };
        raw.sanitized()
    }

    /// Computes camera eye height, Dutch roll + breathing sway, and 3rd-person death camera pull-back
    /// offsets for the current phase and `sim_time_sec` (**UNVERIFIED** host visual curves;
    /// AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn camera_overlay(&self, sim_time_sec: f32) -> DownCameraOverlay {
        let t = if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 };
        let smoothstep01 = |x: f32| {
            let u = x.clamp(0.0, 1.0);
            u * u * (3.0 - 2.0 * u)
        };
        let ease_out_cubic = |x: f32| {
            let u = 1.0 - x.clamp(0.0, 1.0);
            1.0 - u * u * u
        };

        let standing = self.config.down_config.standing_eye_height;
        let ffyl = self.config.down_config.ffyl_eye_height;

        match self.phase {
            DownPhase::Alive | DownPhase::Respawning => DownCameraOverlay {
                eye_height_uu: standing,
                roll_radians: 0.0,
                pull_back_uu: 0.0,
                pull_up_uu: 0.0,
                orbit_yaw_radians: 0.0,
            },
            DownPhase::Downed => {
                // Smooth ease-out drop from standing_eye_height to ffyl_eye_height over 0.35s + subtle kneeling roll (UNVERIFIED).
                let drop_t = ease_out_cubic(self.phase_elapsed_sec() / 0.35);
                let eye_height_uu = standing + (ffyl - standing) * f64::from(drop_t);
                let breathing_sway = 0.012
                    * (ow_core::num::sin_f64(f64::from(t) * std::f64::consts::TAU * 0.45) as f32);
                let roll_radians = (0.065 + breathing_sway) * drop_t;
                DownCameraOverlay {
                    eye_height_uu,
                    roll_radians,
                    pull_back_uu: 0.0,
                    pull_up_uu: 0.0,
                    orbit_yaw_radians: 0.0,
                }
            }
            DownPhase::BleedingOut => {
                // Smooth ease-in-out 3rd-person death camera pull-back (UNVERIFIED).
                let ease = smoothstep01(self.phase_progress());
                DownCameraOverlay {
                    eye_height_uu: ffyl,
                    roll_radians: 0.065 * (1.0 - ease),
                    pull_back_uu: 210.0 * f64::from(ease),
                    pull_up_uu: 145.0 * f64::from(ease),
                    orbit_yaw_radians: 0.45 * ease,
                }
            }
        }
    }

    /// Applies incoming damage against `shield` first and spills any remainder into `health`.
    ///
    /// Ignores non-finite or `<= 0.0` damage amounts and ignores hits outside [`DownPhase::Alive`].
    /// When `health` reaches `<= 0.0`, clamps `health` to `0.0` and enters Fight For Your Life.
    pub fn apply_incoming_damage(
        &mut self,
        amount: f32,
        shield: &mut f32,
        health: &mut f32,
        max_health: f32,
    ) -> HostPlayDownEvent {
        if !amount.is_finite()
            || amount <= 0.0
            || self.phase != DownPhase::Alive
            || matches!(self.respawn_stage, RespawnStage::ReMaterializing { .. })
            || self.second_wind_invuln_sec > 0.0
        {
            return HostPlayDownEvent::default();
        }
        let cur_shield = if shield.is_finite() && *shield > 0.0 {
            *shield
        } else {
            0.0
        };
        let absorbed = amount.min(cur_shield);
        *shield = (cur_shield - absorbed).max(0.0);
        let shield_broke = cur_shield > 0.0 && *shield <= 0.0;
        let spill = (amount - absorbed).max(0.0);

        let cur_health = if health.is_finite() { *health } else { 0.0 };
        let mut next_health = cur_health - spill;
        if max_health.is_finite() && max_health > 0.0 {
            next_health = next_health.min(max_health);
        }
        if next_health <= 0.0 {
            *health = 0.0;
            self.enter_ffyl()
        } else {
            *health = next_health;
            if shield_broke {
                self.combat_feedback.notify_shield_break();
            }
            if cur_health > next_health && max_health.is_finite() && max_health > 0.0 {
                self.combat_feedback
                    .notify_player_hit((cur_health - next_health) / max_health, None);
            }
            HostPlayDownEvent::default()
        }
    }

    /// Snapshot of the Stage 15 health-gate protection timer.
    pub fn health_gate(&self) -> HealthGateTimer {
        self.health_gate
    }

    /// Remaining Stage 15 health-gate protection window in seconds (`0.0` when inactive).
    pub fn health_gate_remaining_sec(&self) -> f32 {
        self.health_gate.remaining_sec()
    }

    /// Applies incoming AI-instigated damage against `shield` first and runs any remaining health spill
    /// through Stage 15 health-gate protection ([`HealthGateTimer::apply_ai_health_damage`]) before
    /// updating `health` and entering FFYL on `<= 0.0`
    /// (`docs/verification/NATIVE_DAMAGE_DEATH.md:186-193`; **UNVERIFIED** live).
    pub fn apply_ai_incoming_damage(
        &mut self,
        amount: f32,
        shield: &mut f32,
        health: &mut f32,
        max_health: f32,
        is_vehicle_ai: bool,
    ) -> HostPlayDownEvent {
        if !amount.is_finite()
            || amount <= 0.0
            || self.phase != DownPhase::Alive
            || matches!(self.respawn_stage, RespawnStage::ReMaterializing { .. })
            || self.second_wind_invuln_sec > 0.0
        {
            return HostPlayDownEvent::default();
        }
        let cur_shield = if shield.is_finite() && *shield > 0.0 {
            *shield
        } else {
            0.0
        };
        let absorbed = amount.min(cur_shield);
        *shield = (cur_shield - absorbed).max(0.0);
        let shield_broke = cur_shield > 0.0 && *shield <= 0.0;
        let raw_spill = (amount - absorbed).max(0.0);

        let cur_health = if health.is_finite() { *health } else { 0.0 };
        let gated_spill =
            self.health_gate
                .apply_ai_health_damage(cur_health, max_health, raw_spill, is_vehicle_ai);
        let mut next_health = cur_health - gated_spill;
        if max_health.is_finite() && max_health > 0.0 {
            next_health = next_health.min(max_health);
        }
        if next_health <= 0.0 {
            *health = 0.0;
            self.enter_ffyl()
        } else {
            *health = next_health;
            if shield_broke {
                self.combat_feedback.notify_shield_break();
            }
            if cur_health > next_health && max_health.is_finite() && max_health > 0.0 {
                self.combat_feedback
                    .notify_player_hit((cur_health - next_health) / max_health, None);
            }
            HostPlayDownEvent::default()
        }
    }

    /// Applies self-inflicted damage scaled by [`SELF_INFLICTED_DAMAGE_MULT`] (`0.5`), bypassing
    /// Stage 15 AI health-gate protection (`WillowPlayerPawn.AdjustDamage`;
    /// `docs/verification/NATIVE_DAMAGE_DEATH.md:84`; **UNVERIFIED** live).
    pub fn apply_self_inflicted_damage(
        &mut self,
        amount: f32,
        shield: &mut f32,
        health: &mut f32,
        max_health: f32,
    ) -> HostPlayDownEvent {
        let scaled = scale_self_inflicted_damage(amount);
        self.apply_incoming_damage(scaled, shield, health, max_health)
    }

    /// Applies attenuated player self-splash explosion damage ([`scale_player_self_damage`])
    /// against `shield` first and runs remaining health spill through BL2 Health Gate
    /// ([`CombatScreenFeedbackState::apply_health_gated_damage`]), updating combat screen alerts
    /// and entering FFYL only if post-gate health reaches `<= 0.0` (**UNVERIFIED** host stand-in).
    pub fn apply_player_self_splash_damage(
        &mut self,
        raw_explosion_damage: f32,
        is_rocket_jump_or_grenade: bool,
        shield: &mut f32,
        health: &mut f32,
        max_health: f32,
    ) -> HostPlayDownEvent {
        if self.phase != DownPhase::Alive
            || matches!(self.respawn_stage, RespawnStage::ReMaterializing { .. })
            || self.second_wind_invuln_sec > 0.0
        {
            return HostPlayDownEvent::default();
        }
        let scaled = scale_player_self_damage(raw_explosion_damage, is_rocket_jump_or_grenade);
        if scaled <= 0.0 {
            return HostPlayDownEvent::default();
        }
        let cur_shield = if shield.is_finite() && *shield > 0.0 {
            *shield
        } else {
            0.0
        };
        let absorbed = scaled.min(cur_shield);
        *shield = (cur_shield - absorbed).max(0.0);
        let shield_broke = cur_shield > 0.0 && *shield <= 0.0;
        let spill = (scaled - absorbed).max(0.0);

        let cur_health = if health.is_finite() { *health } else { 0.0 };
        let next_health = self
            .combat_feedback
            .apply_health_gated_damage(cur_health, max_health, spill);
        if next_health <= 0.0 {
            *health = 0.0;
            self.enter_ffyl()
        } else {
            *health = next_health;
            if shield_broke {
                self.combat_feedback.notify_shield_break();
            }
            if cur_health > next_health && max_health.is_finite() && max_health > 0.0 {
                self.combat_feedback
                    .notify_player_hit((cur_health - next_health) / max_health, None);
            }
            HostPlayDownEvent::default()
        }
    }

    /// Remaining Second Wind post-recovery invulnerability grace frame in seconds (`0.0` when inactive;
    /// **UNVERIFIED** host feel stand-in).
    pub fn second_wind_invuln_remaining_sec(&self) -> f32 {
        if self.second_wind_invuln_sec.is_finite() {
            self.second_wind_invuln_sec.max(0.0)
        } else {
            0.0
        }
    }

    /// True while the brief post-Second-Wind invulnerability grace frame is active (**UNVERIFIED**).
    pub fn is_second_wind_invulnerable(&self) -> bool {
        self.second_wind_invuln_sec.is_finite() && self.second_wind_invuln_sec > 0.0
    }

    /// Triggers Second Wind recovery when currently in [`DownPhase::Downed`], restoring full shield
    /// (`max_shield`; **UNVERIFIED** host feel — `COMBAT_DOWN_RESPAWN.md` observed `0.90` on the
    /// immediate frame before shield recharge), partial HP (`SECOND_WIND_HEALTH_FRACTION * max_health`),
    /// and arming the brief [`HOST_PLAY_SECOND_WIND_INVULN_SEC`] invulnerability grace frame
    /// (AI-assisted (Antigravity / Gemini 4 Neon Medium)).
    pub fn apply_second_wind_recovery(
        &mut self,
        health: &mut f32,
        max_health: f32,
        shield: &mut f32,
        max_shield: f32,
    ) -> HostPlayDownEvent {
        let ev = self.notify_enemy_killed();
        if ev.second_wind.is_some() {
            if max_health.is_finite() && max_health > 0.0 {
                let floor_hp = 1.0_f32.min(max_health);
                *health = (max_health * SECOND_WIND_HEALTH_FRACTION).clamp(floor_hp, max_health);
            } else if !health.is_finite() || *health < 0.0 {
                *health = 0.0;
            }
            if max_shield.is_finite() && max_shield > 0.0 {
                *shield = max_shield;
            } else {
                *shield = 0.0;
            }
            self.second_wind_invuln_sec = HOST_PLAY_SECOND_WIND_INVULN_SEC;
        }
        ev
    }

    /// Triggers an immediate Second Wind recovery if currently in [`DownPhase::Downed`]; no-op otherwise.
    pub fn notify_enemy_killed(&mut self) -> HostPlayDownEvent {
        if self.phase != DownPhase::Downed {
            return HostPlayDownEvent::default();
        }
        self.phase = DownPhase::Alive;
        self.respawn_stage = RespawnStage::None;
        self.ffyl_remaining_sec = 0.0;
        self.ffyl_total_sec = 0.0;
        self.phase_elapsed_sec = 0.0;
        self.rerez_elapsed_sec = 0.0;
        self.cost_notice_remaining_sec = 0.0;
        self.give_up_hold_sec = 0.0;
        self.respawn_flash_sec = 0.0;
        self.heartbeat_phase_rad = 0.0;
        self.pending_cost_notice = None;
        self.health_gate.clear();
        self.combat_feedback.on_second_wind();
        self.second_wind_flash_sec = self.config.second_wind_flash_sec;
        HostPlayDownEvent {
            second_wind: Some((SECOND_WIND_HEALTH_FRACTION, SECOND_WIND_SHIELD_FRACTION)),
            ..HostPlayDownEvent::default()
        }
    }

    /// Real-time frame-hitch-safe wrapper around [`Self::step`] clamping `dt` to
    /// [`HOST_PLAY_MAX_TICK_DT_SEC`] (`0.25 s`) so a single render stall cannot blow through an
    /// entire FFYL bleed-out timer (**UNVERIFIED** host guard).
    pub fn step_clamped(&mut self, dt: f32) -> HostPlayDownEvent {
        if !dt.is_finite() || dt <= 0.0 {
            return HostPlayDownEvent::default();
        }
        self.step(dt.min(HOST_PLAY_MAX_TICK_DT_SEC))
    }

    /// Advances FFYL bleed-out, Second Wind flash decay, consecutive-down decay reset, and New-U respawn timers.
    ///
    /// Carries unused `dt` across phase boundaries (`Downed -> BleedingOut -> Respawning -> Alive`) in a
    /// bounded loop so large ticks, frame hitches, and zero-duration phases advance cleanly without losing time.
    /// Clamps extreme finite spikes to [`MAX_DOWN_TIMING_SEC`] to prevent `f32` overflow.
    pub fn step(&mut self, dt: f32) -> HostPlayDownEvent {
        if !dt.is_finite() || dt <= 0.0 {
            return HostPlayDownEvent::default();
        }
        let dt = dt.min(MAX_DOWN_TIMING_SEC);

        self.second_wind_flash_sec = (self.second_wind_flash_sec - dt).max(0.0);
        self.second_wind_invuln_sec = (self.second_wind_invuln_sec - dt).max(0.0);
        self.health_gate.step(dt);

        let mut event = HostPlayDownEvent::default();
        let mut remaining_dt = dt;
        // At most 6 transitions are possible in one step:
        // Downed -> BleedingOut -> Respawning (Tunnel) -> Alive (ReMaterializing -> PostArrivalCostNotice -> None).
        for _ in 0..8 {
            match self.phase {
                DownPhase::Alive => {
                    match self.respawn_stage {
                        RespawnStage::ReMaterializing { .. } => {
                            let dur = self.config.rerez_duration_sec.max(0.0);
                            let needed = (dur - self.rerez_elapsed_sec).max(0.0);
                            if remaining_dt >= needed {
                                self.respawn_flash_sec = (self.respawn_flash_sec - needed).max(0.0);
                                remaining_dt = (remaining_dt - needed).max(0.0);
                                self.rerez_elapsed_sec = dur;
                                self.enter_post_arrival_cost_notice();
                            } else {
                                self.respawn_flash_sec =
                                    (self.respawn_flash_sec - remaining_dt).max(0.0);
                                self.rerez_elapsed_sec += remaining_dt;
                                self.respawn_stage = self.compute_rerez_stage();
                                break;
                            }
                        }
                        RespawnStage::PostArrivalCostNotice => {
                            if remaining_dt >= self.cost_notice_remaining_sec {
                                let used = self.cost_notice_remaining_sec.max(0.0);
                                self.respawn_flash_sec = (self.respawn_flash_sec - used).max(0.0);
                                remaining_dt = (remaining_dt - used).max(0.0);
                                self.cost_notice_remaining_sec = 0.0;
                                self.respawn_stage = RespawnStage::None;
                            } else {
                                self.respawn_flash_sec =
                                    (self.respawn_flash_sec - remaining_dt).max(0.0);
                                self.cost_notice_remaining_sec =
                                    (self.cost_notice_remaining_sec - remaining_dt).max(0.0);
                                break;
                            }
                        }
                        RespawnStage::Tunnel => {
                            // Invariant guard: `Tunnel` only runs during `DownPhase::Respawning`.
                            self.respawn_stage = RespawnStage::None;
                        }
                        RespawnStage::None => {
                            if remaining_dt > 0.0 {
                                self.respawn_flash_sec =
                                    (self.respawn_flash_sec - remaining_dt).max(0.0);
                            }
                            if self.recent_downs > 0 && remaining_dt > 0.0 {
                                self.time_since_last_down_sec =
                                    (self.time_since_last_down_sec + remaining_dt)
                                        .min(self.config.ffyl_decay_reset_sec);
                                if self.time_since_last_down_sec >= self.config.ffyl_decay_reset_sec {
                                    self.recent_downs = 0;
                                    self.time_since_last_down_sec = 0.0;
                                }
                            }
                            break;
                        }
                    }
                }
                DownPhase::Downed => {
                    if remaining_dt >= self.ffyl_remaining_sec {
                        remaining_dt = (remaining_dt - self.ffyl_remaining_sec).max(0.0);
                        self.ffyl_remaining_sec = 0.0;
                        self.phase = DownPhase::BleedingOut;
                        self.phase_elapsed_sec = 0.0;
                        self.give_up_hold_sec = 0.0;
                        self.heartbeat_phase_rad = 0.0;
                        event.bled_out = true;
                    } else {
                        let remaining_ratio = self.ffyl_remaining_ratio().unwrap_or(0.0);
                        let urgency = if remaining_ratio < 0.35 {
                            ((0.35 - remaining_ratio) / 0.35).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let pulse_hz = 1.2 + urgency * 2.0;
                        self.heartbeat_phase_rad = (self.heartbeat_phase_rad
                            + f64::from(remaining_dt) * std::f64::consts::TAU * f64::from(pulse_hz))
                            .rem_euclid(std::f64::consts::TAU);
                        self.ffyl_remaining_sec = (self.ffyl_remaining_sec - remaining_dt).max(0.0);
                        self.phase_elapsed_sec += remaining_dt;
                        break;
                    }
                }
                DownPhase::BleedingOut => {
                    let needed = (self.config.bleed_out_anim_sec - self.phase_elapsed_sec).max(0.0);
                    if remaining_dt >= needed {
                        remaining_dt = (remaining_dt - needed).max(0.0);
                        self.phase = DownPhase::Respawning;
                        self.respawn_stage = RespawnStage::Tunnel;
                        self.phase_elapsed_sec = 0.0;
                    } else {
                        self.phase_elapsed_sec += remaining_dt;
                        break;
                    }
                }
                DownPhase::Respawning => {
                    self.respawn_stage = RespawnStage::Tunnel;
                    let needed = (self.config.respawn_hold_sec - self.phase_elapsed_sec).max(0.0);
                    if remaining_dt >= needed {
                        remaining_dt = (remaining_dt - needed).max(0.0);
                        self.phase = DownPhase::Alive;
                        self.phase_elapsed_sec = 0.0;
                        self.ffyl_remaining_sec = 0.0;
                        self.ffyl_total_sec = 0.0;
                        self.recent_downs = 0;
                        self.time_since_last_down_sec = 0.0;
                        self.give_up_hold_sec = 0.0;
                        self.second_wind_flash_sec = 0.0;
                        self.second_wind_invuln_sec = 0.0;
                        self.heartbeat_phase_rad = 0.0;
                        self.pending_cost_notice = None;
                        self.respawn_flash_sec = HOST_PLAY_RESPAWN_FLASH_SEC;
                        self.respawn_count = self.respawn_count.saturating_add(1);
                        self.rerez_elapsed_sec = 0.0;
                        self.health_gate.clear();
                        self.combat_feedback.reset();
                        if self.config.rerez_duration_sec > 0.0 {
                            self.respawn_stage = RespawnStage::ReMaterializing {
                                progress: 0.0,
                                camera_zoom_blend: 0.0,
                            };
                        } else {
                            self.enter_post_arrival_cost_notice();
                        }
                        event.respawn_handoff = self.build_respawn_handoff();
                        event.respawn_restore_fractions = Some((
                            self.config.down_config.respawn_health_fraction,
                            self.config.down_config.respawn_shield_fraction,
                        ));
                    } else {
                        self.phase_elapsed_sec += remaining_dt;
                        break;
                    }
                }
            }
        }
        event
    }

    /// Computes the final 3rd-person-to-1st-person zoom-in window for `rerez_duration_sec`:
    /// `min(HOST_PLAY_REREZ_ZOOM_SEC, rerez_duration_sec * 0.45)` (clamped to `>= 1e-4`), keeping
    /// the 3rd-person rotunda shot visible for the first >=55% even in [`RespawnSpeedMode::FastWarp`]
    /// (`0.90` s -> `0.405` s zoom window) while keeping the full `0.5` s window on `ClassicBl2`
    /// (**UNVERIFIED**).
    fn rerez_zoom_window(rerez_duration_sec: f32) -> f32 {
        let dur = rerez_duration_sec.max(1e-4);
        HOST_PLAY_REREZ_ZOOM_SEC.min(dur * 0.45).max(1e-4)
    }

    fn compute_rerez_stage(&self) -> RespawnStage {
        let dur = self.config.rerez_duration_sec.max(1e-4);
        let progress = (self.rerez_elapsed_sec / dur).clamp(0.0, 1.0);
        let zoom_window = Self::rerez_zoom_window(dur);
        let zoom_start = (dur - zoom_window).max(0.0);
        let raw_zoom = ((self.rerez_elapsed_sec - zoom_start) / zoom_window).clamp(0.0, 1.0);
        let camera_zoom_blend = raw_zoom * raw_zoom * (3.0 - 2.0 * raw_zoom);
        RespawnStage::ReMaterializing {
            progress,
            camera_zoom_blend,
        }
    }

    fn enter_post_arrival_cost_notice(&mut self) {
        self.respawn_stage = RespawnStage::PostArrivalCostNotice;
        self.cost_notice_remaining_sec = HOST_PLAY_COST_NOTICE_DURATION_SEC;
        let fee = compute_new_u_fee(self.respawn_cash_before_fee);
        let remaining_cash = self.respawn_cash_before_fee.saturating_sub(fee);
        let title = self.respawn_strings.title.clone();
        let body = self.respawn_strings.format_body(fee);
        self.pending_cost_notice = Some(RespawnCostNotice {
            fee,
            remaining_cash,
            title,
            body,
            duration_sec: HOST_PLAY_COST_NOTICE_DURATION_SEC,
        });
    }

    /// Deterministically forces the player into FFYL (`Alive -> Downed`) for testing and `--play-script`.
    pub fn force_down(&mut self, health: &mut f32) -> HostPlayDownEvent {
        if self.phase != DownPhase::Alive {
            return HostPlayDownEvent::default();
        }
        *health = 0.0;
        self.enter_ffyl()
    }

    fn enter_ffyl(&mut self) -> HostPlayDownEvent {
        let duration = self.next_ffyl_duration_sec();
        self.phase = DownPhase::Downed;
        self.respawn_stage = RespawnStage::None;
        self.ffyl_total_sec = duration;
        self.ffyl_remaining_sec = duration;
        self.recent_downs = self.recent_downs.saturating_add(1);
        self.time_since_last_down_sec = 0.0;
        self.phase_elapsed_sec = 0.0;
        self.rerez_elapsed_sec = 0.0;
        self.cost_notice_remaining_sec = 0.0;
        self.second_wind_flash_sec = 0.0;
        self.second_wind_invuln_sec = 0.0;
        self.give_up_hold_sec = 0.0;
        self.respawn_flash_sec = 0.0;
        self.heartbeat_phase_rad = 0.0;
        self.pending_cost_notice = None;
        self.health_gate.clear();
        self.combat_feedback.reset();
        HostPlayDownEvent {
            entered_ffyl: true,
            ..HostPlayDownEvent::default()
        }
    }

    fn build_respawn_handoff(&mut self) -> Option<RespawnHandoff> {
        let (exit_point_index, loc, rot) = if !self.respawn_exit_points.is_empty() {
            let len = self.respawn_exit_points.len();
            let idx = self.next_respawn_exit_index % len;
            let exit = self.respawn_exit_points[idx];
            self.last_respawn_exit_index = Some(idx);
            self.next_respawn_exit_index = (idx + 1) % len;
            (idx, exit.location, exit.rotation)
        } else {
            self.last_respawn_exit_index = Some(0);
            (
                0,
                self.config.respawn_station_location,
                self.config.respawn_station_rotation,
            )
        };
        let fee = compute_new_u_fee(self.respawn_cash_before_fee);
        self.last_respawn_fee = Some(fee);
        self.last_respawn_remaining_cash = Some(self.respawn_cash_before_fee.saturating_sub(fee));
        let station_ref = standalone_station_obj_ref()?;
        Some(RespawnHandoff {
            source: StationSelectionSource::ActiveStation,
            station_actor: None,
            teleport_dest: station_ref,
            exit_point: station_ref,
            exit_point_index,
            location: [loc[0] as f32, loc[1] as f32, loc[2] as f32],
            rotation: rot,
            restored_health: Some(self.config.down_config.respawn_health_fraction),
            max_health: Some(1.0),
            restored_shield: Some(self.config.down_config.respawn_shield_fraction),
            max_shield: Some(1.0),
            respawn_fee: Some(i64::from(fee)),
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Strict write-free, load-free preflight & reflected property helpers (ParityMode::Off only)
// ---------------------------------------------------------------------------------------------------------------

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

fn host_only(vm: &Vm, what: &str) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_read(
            format!("{what}: ParityMode::Reference has no host down/respawn layer"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn class_path(space: &ObjectSpace, o: ObjRef) -> String {
    ow_attr::eval::class_path(space, o)
}

fn is_a_readonly(space: &ObjectSpace, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let mut cursor = Some(space.heap.get(o)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = space.classes.get_layout(c) else {
            return Ok(false);
        };
        if l.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn check_resident_read_only(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let space = &vm.space;
    let obj = space.heap.get(o).map_err(|e| bad(what, format!("object is not live ({e})")))?;
    if vm.defs.is_unloaded(space, o) {
        return Err(NotYet::not_read(
            format!("{what}: {} is an unloaded handle (a load is a write)", class_path(space, o)),
            RECORD,
        )
        .into());
    }
    if vm.defs.is_failed(space, o) {
        return Err(NotYet::not_read(
            format!("{what}: {} failed to load", class_path(space, o)),
            RECORD,
        )
        .into());
    }
    let short = !matches!(obj.origin, Origin::Runtime)
        && space
            .classes
            .get_layout(obj.class)
            .is_none_or(|l| !l.is_defined() || obj.slots.len() < l.slot_count() as usize);
    if short {
        return Err(NotYet::not_read(
            format!("{what}: {} is a stand-in with no properties", class_path(space, o)),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn scalar_prop_opt(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    what: &str,
    want: &str,
    kind_ok: fn(&PropKind) -> bool,
) -> Result<Option<(PropId, Value)>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let cls = class_path(space, o);
    match space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && kind_ok(&d.kind) => {}
        Some(d) if d.array_dim != 1 => {
            return Err(bad(
                what,
                format!("{cls}.{name} is a static array of {} (expected scalar)", d.array_dim),
            ));
        }
        _ => {
            return Err(bad(what, format!("{cls}.{name} is not declared as {want}")));
        }
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {cls}.{name} was skipped when loading this object or its archetype"),
            RECORD,
        )
        .into());
    }
    let v = space.read(o, PropAddr::scalar(p))?.clone();
    Ok(Some((p, v)))
}

fn read_bool_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, bool)>, VmError> {
    let Some((p, v)) = scalar_prop_opt(vm, o, name, what, "a bool", |k| matches!(k, PropKind::Bool))? else {
        return Ok(None);
    };
    match v {
        Value::Bool(b) => Ok(Some((p, b))),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_bool_req(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    read_bool_opt(vm, o, name, what)?.ok_or_else(|| bad(what, format!("{} declares no {name}", class_path(&vm.space, o))))
}

fn read_byte_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, u8)>, VmError> {
    let Some((p, v)) = scalar_prop_opt(vm, o, name, what, "a byte", |k| matches!(k, PropKind::Byte { .. }))? else {
        return Ok(None);
    };
    match v {
        Value::Byte(b) => Ok(Some((p, b))),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn read_int_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, i32)>, VmError> {
    let Some((p, v)) = scalar_prop_opt(vm, o, name, what, "an int", |k| matches!(k, PropKind::Int))? else {
        return Ok(None);
    };
    match v {
        Value::Int(i) => Ok(Some((p, i))),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn read_numeric_count_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, PropKind, i32)>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let cls = class_path(space, o);
    let kind = match space.classes.decl(p) {
        Some(d)
            if d.array_dim == 1
                && matches!(
                    d.kind,
                    PropKind::Int
                        | PropKind::IntAttribute
                        | PropKind::Byte { .. }
                        | PropKind::ByteAttribute { .. }
                        | PropKind::Float
                        | PropKind::FloatAttribute
                ) =>
        {
            d.kind.clone()
        }
        Some(d) if d.array_dim != 1 => {
            return Err(bad(
                what,
                format!("{cls}.{name} is a static array of {} (expected scalar)", d.array_dim),
            ));
        }
        _ => {
            return Err(bad(
                what,
                format!("{cls}.{name} is not declared as an int, byte, or float"),
            ));
        }
    };
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {cls}.{name} was skipped when loading this object or its archetype"),
            RECORD,
        )
        .into());
    }
    let v = match space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) if matches!(kind, PropKind::Int | PropKind::IntAttribute) => *i,
        Value::Byte(b) if matches!(kind, PropKind::Byte { .. } | PropKind::ByteAttribute { .. }) => i32::from(*b),
        Value::Float(f) if matches!(kind, PropKind::Float | PropKind::FloatAttribute) => {
            if !f.is_finite() {
                return Err(bad(what, format!("{name} is not finite ({f})")));
            }
            let rounded = f64::from(*f).round();
            if rounded < f64::from(i32::MIN) || rounded > f64::from(i32::MAX) {
                return Err(bad(what, format!("{name} float value {f} is out of i32 range")));
            }
            rounded as i32
        }
        other => {
            return Err(bad(
                what,
                format!("{name} holds {}, not an int/byte/float", other.kind_name()),
            ));
        }
    };
    Ok(Some((p, kind, v)))
}

fn read_finite_float_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, f32)>, VmError> {
    let Some((p, v)) = scalar_prop_opt(vm, o, name, what, "a float", |k| {
        matches!(k, PropKind::Float | PropKind::FloatAttribute)
    })?
    else {
        return Ok(None);
    };
    match v {
        Value::Float(f) if f.is_finite() => Ok(Some((p, f))),
        Value::Float(f) => Err(bad(what, format!("{name} is not finite ({f})"))),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_object_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, Option<ObjRef>)>, VmError> {
    let Some((p, v)) = scalar_prop_opt(vm, o, name, what, "an object", |k| {
        matches!(k, PropKind::Object { .. } | PropKind::Interface { .. })
    })?
    else {
        return Ok(None);
    };
    match v {
        Value::Object(r) | Value::Interface(r) => Ok(Some((p, r))),
        Value::None => Ok(Some((p, None))),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn struct_scalar_field<'a>(
    space: &'a ObjectSpace,
    s: &'a StructValue,
    name: &str,
    what: &str,
    want: &str,
    kind_ok: fn(&PropKind) -> bool,
) -> Result<(usize, &'a Value), VmError> {
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("struct {:?} has no layout", s.ty)))?;
    let id = space
        .names
        .find(name)
        .ok_or_else(|| bad(what, format!("struct {} declares no {name}", layout.path())))?;
    let (idx, decl) = layout
        .field(id)
        .ok_or_else(|| bad(what, format!("struct {} declares no {name}", layout.path())))?;
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("{}.{name} is a static array of {} (expected scalar)", layout.path(), decl.array_dim),
        ));
    }
    if !kind_ok(&decl.kind) {
        return Err(bad(what, format!("{}.{name} is not declared as {want}", layout.path())));
    }
    let val = s
        .fields
        .get(idx as usize)
        .ok_or_else(|| bad(what, format!("{}.{name} field index out of bounds", layout.path())))?;
    Ok((idx as usize, val))
}

fn read_location(vm: &Vm, o: ObjRef, what: &str) -> Result<(PropId, StructId, [f32; 3]), VmError> {
    let (p, v) = scalar_prop_opt(vm, o, "Location", what, "a Vector struct", |k| matches!(k, PropKind::Struct(_)))?
        .ok_or_else(|| bad(what, format!("{} declares no Location", class_path(&vm.space, o))))?;
    let Value::Struct(ref s) = v else {
        return Err(bad(what, format!("Location holds {}, not a struct", v.kind_name())));
    };
    let mut loc = [0.0f32; 3];
    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
        let (_, fv) = struct_scalar_field(&vm.space, s, axis, what, "a float", |k| matches!(k, PropKind::Float))?;
        match fv {
            Value::Float(f) if f.is_finite() => loc[i] = *f,
            Value::Float(f) => return Err(bad(what, format!("Location.{axis} is not finite ({f})"))),
            other => return Err(bad(what, format!("Location.{axis} holds {}, not a float", other.kind_name()))),
        }
    }
    Ok((p, s.ty, loc))
}

fn read_rotation(vm: &Vm, o: ObjRef, what: &str) -> Result<(PropId, StructId, Rotator), VmError> {
    let (p, v) = scalar_prop_opt(vm, o, "Rotation", what, "a Rotator struct", |k| matches!(k, PropKind::Struct(_)))?
        .ok_or_else(|| bad(what, format!("{} declares no Rotation", class_path(&vm.space, o))))?;
    let Value::Struct(ref s) = v else {
        return Err(bad(what, format!("Rotation holds {}, not a struct", v.kind_name())));
    };
    let mut r = [0i32; 3];
    for (i, axis) in ["Pitch", "Yaw", "Roll"].iter().enumerate() {
        let (_, fv) = struct_scalar_field(&vm.space, s, axis, what, "an int", |k| matches!(k, PropKind::Int))?;
        match fv {
            Value::Int(n) => r[i] = *n,
            other => return Err(bad(what, format!("Rotation.{axis} holds {}, not an int", other.kind_name()))),
        }
    }
    Ok((p, s.ty, Rotator::new(r[0], r[1], r[2])))
}

fn make_vector_value(space: &ObjectSpace, ty: StructId, loc: [f32; 3], what: &str) -> Result<Value, VmError> {
    let layout = space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| bad(what, format!("Vector struct {ty:?} has no layout")))?;
    let mut fields = vec![Value::None; layout.slot_count() as usize];
    for (slot, decl) in layout.fields() {
        let name = space.names.text(decl.name);
        let val = if name.eq_ignore_ascii_case("X") {
            Value::Float(loc[0])
        } else if name.eq_ignore_ascii_case("Y") {
            Value::Float(loc[1])
        } else if name.eq_ignore_ascii_case("Z") {
            Value::Float(loc[2])
        } else {
            space.classes.zero_value(&decl.kind)
        };
        if let Some(target) = fields.get_mut(slot as usize) {
            *target = val;
        }
    }
    Ok(Value::structure(ty, fields))
}

fn make_rotator_value(space: &ObjectSpace, ty: StructId, rot: Rotator, what: &str) -> Result<Value, VmError> {
    let layout = space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| bad(what, format!("Rotator struct {ty:?} has no layout")))?;
    let mut fields = vec![Value::None; layout.slot_count() as usize];
    for (slot, decl) in layout.fields() {
        let name = space.names.text(decl.name);
        let val = if name.eq_ignore_ascii_case("Pitch") {
            Value::Int(rot.pitch)
        } else if name.eq_ignore_ascii_case("Yaw") {
            Value::Int(rot.yaw)
        } else if name.eq_ignore_ascii_case("Roll") {
            Value::Int(rot.roll)
        } else {
            space.classes.zero_value(&decl.kind)
        };
        if let Some(target) = fields.get_mut(slot as usize) {
            *target = val;
        }
    }
    Ok(Value::structure(ty, fields))
}

fn check_manager_pools_not_skipped(vm: &Vm, manager: ObjRef, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(manager)?.class;
    if let Some(p) = vm.space.prop(class, "ResourcePools")
        && vm.parity == ParityMode::Off
        && vm.defs.is_skipped_or_inherited(&vm.space, manager, p)
    {
        return Err(NotYet::not_read(
            format!(
                "{what}: {}.ResourcePools was skipped when loading this object or its archetype",
                class_path(&vm.space, manager)
            ),
            RECORD,
        )
        .into());
    }
    Ok(())
}

/// Strictly read-only, load-free resolution of a `ResourcePoolReference` property (`HealthPool` / `ShieldPool`)
/// into `(pool_obj, current, max)`.
fn read_pool_ref_values(
    vm: &Vm,
    owner: ObjRef,
    prop_name: &str,
    what: &str,
) -> Result<Option<(ObjRef, f32, f32)>, VmError> {
    let Some((_, val)) =
        scalar_prop_opt(vm, owner, prop_name, what, "a ResourcePoolReference struct", |k| matches!(k, PropKind::Struct(_)))?
    else {
        return Ok(None);
    };
    let r = ow_world::pools::read_ref(&vm.space, &val)?;
    if let Some(m) = r.manager {
        check_resident_read_only(vm, m, what)?;
        check_manager_pools_not_skipped(vm, m, what)?;
        if r.index < ow_world::pools::POOL_SLOTS
            && let Some(slot_obj) = ow_world::pools::slot(&vm.space, m, r.index)?
        {
            check_resident_read_only(vm, slot_obj, what)?;
        }
    }
    if let Some(d) = r.data {
        check_resident_read_only(vm, d, what)?;
    }
    let (_, pool_opt) = ow_world::pools::resolve(&vm.space, r)?;
    let Some(pool) = pool_opt else {
        return Ok(None);
    };
    read_pool_object_values(vm, pool, what).map(Some)
}

fn read_pool_object_values(vm: &Vm, pool: ObjRef, what: &str) -> Result<(ObjRef, f32, f32), VmError> {
    check_resident_read_only(vm, pool, what)?;
    let (_, current) = read_finite_float_opt(vm, pool, "CurrentValue", what)?
        .ok_or_else(|| bad(what, format!("{} declares no CurrentValue", class_path(&vm.space, pool))))?;
    let (_, max) = read_finite_float_opt(vm, pool, "MaxValue", what)?
        .ok_or_else(|| bad(what, format!("{} declares no MaxValue", class_path(&vm.space, pool))))?;
    Ok((pool, current, max))
}

/// Resolves the player's optional shield pool read-only and load-free: first `pawn.ShieldPool`, else the first
/// resident `WillowGame.ShieldResourcePool` slot inside `controller.ResourcePoolManager`.
fn find_shield_pool_readonly(
    vm: &Vm,
    pawn: ObjRef,
    controller: Option<ObjRef>,
    what: &str,
) -> Result<Option<(ObjRef, f32, f32)>, VmError> {
    if let Some(found) = read_pool_ref_values(vm, pawn, "ShieldPool", what)? {
        return Ok(Some(found));
    }
    let Some(ctrl) = controller else {
        return Ok(None);
    };
    check_resident_read_only(vm, ctrl, what)?;
    let Some((_, Some(manager))) = read_object_opt(vm, ctrl, "ResourcePoolManager", what)? else {
        return Ok(None);
    };
    check_resident_read_only(vm, manager, what)?;
    check_manager_pools_not_skipped(vm, manager, what)?;
    for (_, pool) in ow_world::pools::pools_of(&vm.space, manager)? {
        check_resident_read_only(vm, pool, what)?;
        if is_a_readonly(&vm.space, pool, SHIELD_POOL_CLASS)? {
            return read_pool_object_values(vm, pool, what).map(Some);
        }
    }
    Ok(None)
}

fn state_name_readonly(vm: &Vm, o: ObjRef) -> Result<String, VmError> {
    Ok(match vm.space.heap.get(o)?.state {
        Some(s) => vm.space.names.text(s).into_owned(),
        None => String::new(),
    })
}

fn is_in_injured_state(vm: &Vm, pawn: ObjRef) -> Result<bool, VmError> {
    Ok(state_name_readonly(vm, pawn)?.eq_ignore_ascii_case("injured"))
}

fn read_world_time(world: &World, what: &str) -> Result<f64, VmError> {
    let vm = &world.vm;
    let wi = {
        let actors_rc = world.actors();
        let actors = actors_rc.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?;
        actors.world_info()
    };
    if let Some(wi) = wi {
        check_resident_read_only(vm, wi, what)?;
        if let Some((_, t)) = read_finite_float_opt(vm, wi, "TimeSeconds", what)? {
            return Ok(f64::from(t));
        }
    }
    let secs = f64::from(vm.clock.time_seconds());
    if !secs.is_finite() {
        return Err(bad(what, format!("world clock time is not finite ({secs})")));
    }
    Ok(secs)
}

fn resolve_controller_readonly(
    vm: &Vm,
    pawn: ObjRef,
    controller: Option<ObjRef>,
    what: &str,
) -> Result<Option<ObjRef>, VmError> {
    if let Some(c) = controller {
        let obj = vm.space.heap.get(c)?;
        if obj.destroyed {
            return Err(bad(what, "controller is destroyed"));
        }
        check_resident_read_only(vm, c, what)?;
        return Ok(Some(c));
    }
    let Some((_, Some(c))) = read_object_opt(vm, pawn, "Controller", what)? else {
        return Ok(None);
    };
    let obj = vm.space.heap.get(c)?;
    if obj.destroyed {
        return Ok(None);
    }
    check_resident_read_only(vm, c, what)?;
    Ok(Some(c))
}

fn resolve_pri_readonly(
    vm: &Vm,
    pawn: ObjRef,
    controller: Option<ObjRef>,
    what: &str,
) -> Result<Option<ObjRef>, VmError> {
    if let Some(c) = controller
        && let Some((_, Some(pri))) = read_object_opt(vm, c, "PlayerReplicationInfo", what)?
        && !vm.space.heap.get(pri)?.destroyed
    {
        check_resident_read_only(vm, pri, what)?;
        return Ok(Some(pri));
    }
    if let Some((_, Some(pri))) = read_object_opt(vm, pawn, "PlayerReplicationInfo", what)?
        && !vm.space.heap.get(pri)?.destroyed
    {
        check_resident_read_only(vm, pri, what)?;
        return Ok(Some(pri));
    }
    Ok(None)
}

/// Checks whether a method on `pawn` is loaded without triggering a class code load.
/// Returns `Ok(Some(func))` if loaded and present, `Ok(None)` if loaded and absent, or `Err(NotYet::not_read)` if
/// the class's bytecode has not been loaded yet (a load is a write).
fn loaded_state_method(vm: &Vm, pawn: ObjRef, name: &str, what: &str) -> Result<Option<FuncId>, VmError> {
    let entry = vm.space.heap.get(pawn)?;
    match vm.find_loaded_method(entry.class, name, entry.state) {
        Some(opt) => Ok(opt),
        None => Err(NotYet::not_read(
            format!("{what}: class code for {}.{name} is not loaded (a load is a write)", class_path(&vm.space, pawn)),
            RECORD,
        )
        .into()),
    }
}

fn call_loaded_method(vm: &mut Vm, o: ObjRef, func: FuncId, mut args: Vec<Value>) -> Result<Value, VmError> {
    let params = vm.function(func).map(|d| d.params.clone()).unwrap_or_default();
    for p in params.iter().skip(args.len()) {
        args.push(vm.space.classes.zero_value(&p.kind));
    }
    Ok(vm.call(func, Some(o), args)?.ret)
}

fn resolve_world_info_readonly(world: &World, pawn: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    let vm = &world.vm;
    let wi_from_actors = {
        let actors_rc = world.actors();
        let actors = actors_rc.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?;
        actors.world_info()
    };
    let wi_opt = match wi_from_actors {
        Some(wi) => Some(wi),
        None => read_object_opt(vm, pawn, "WorldInfo", what)?.and_then(|(_, r)| r),
    };
    let Some(wi) = wi_opt else {
        return Ok(None);
    };
    if vm.space.heap.get(wi)?.destroyed {
        return Ok(None);
    }
    check_resident_read_only(vm, wi, what)?;
    Ok(Some(wi))
}

fn resolve_gri_readonly(world: &World, pawn: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    let Some(wi) = resolve_world_info_readonly(world, pawn, what)? else {
        return Ok(None);
    };
    let vm = &world.vm;
    let Some((_, Some(gri))) = read_object_opt(vm, wi, "GRI", what)? else {
        return Ok(None);
    };
    if vm.space.heap.get(gri)?.destroyed {
        return Ok(None);
    }
    check_resident_read_only(vm, gri, what)?;
    Ok(Some(gri))
}

fn timers_writes(vm: &Vm) -> Option<u64> {
    vm.service::<ow_world::timers::Timers>()
        .and_then(|t| t.try_borrow().ok().map(|g| g.writes()))
}

fn tag_partial_writes(vm: &Vm, before: Counters, timers_before: Option<u64>, e: VmError) -> VmError {
    let timers_changed = timers_before.is_some_and(|tb| timers_writes(vm).is_some_and(|now| now != tb));
    if timers_changed {
        ow_world::pools::after_partial_writes(e)
    } else {
        after_counted_writes(vm, before, e)
    }
}

/// Read-only, load-free check matching `ow_combat::run::Run::respawn_dialog_timer`: returns `(active, due)` for any
/// live, callable `ShowRespawnDialog` timer on `pawn` over `delta` seconds.
fn respawn_dialog_timer_state(vm: &Vm, pawn: ObjRef, delta: f32, what: &str) -> Result<(bool, bool), VmError> {
    let Some(respawn_name) = vm.space.names.find("ShowRespawnDialog") else {
        return Ok((false, false));
    };
    let Some(timers) = vm.service::<ow_world::timers::Timers>() else {
        return Ok((false, false));
    };
    let entries = {
        let borrowed = timers.try_borrow().map_err(|_| VmError::ServiceBorrowed("Timers"))?;
        borrowed.of(pawn).to_vec()
    };
    let mut active = false;
    let mut due = false;
    for entry in entries {
        if entry.func != respawn_name
            || entry.rate == 0.0
            || ow_world::actors::is_destroyed(&vm.space, entry.object)?
        {
            continue;
        }
        if loaded_state_method(vm, entry.object, "ShowRespawnDialog", what)?.is_none() {
            continue;
        }
        if entry.rate > 0.0 || (!entry.looping && entry.rate < 0.0) {
            active = true;
        }
        let count = if entry.paused {
            entry.count
        } else {
            entry.count + entry.dilation * delta
        };
        if ow_world::timers::off_firings(count, entry.rate, entry.looping) > 0 {
            due = true;
        }
    }
    Ok((active, due))
}

// ---------------------------------------------------------------------------------------------------------------
// Respawn station & exit-point resolution (read-only & load-free; ParityMode::Off only)
// ---------------------------------------------------------------------------------------------------------------

/// Reads `ExitPoints` on a `TeleporterDestination` and resolves the next round-robin exit point without writing
/// `ExitPointsCounter` (`NATIVE_DOWN_TIMERS.md`, `ow_mission::stations`; host stand-in omits unread
/// `Actor.CollidingActors` overlap check, UNVERIFIED).
fn resolve_exit_point_readonly(
    vm: &Vm,
    dest: ObjRef,
    source: StationSelectionSource,
    station_actor: Option<ObjRef>,
    what: &str,
) -> Result<ResolvedRespawnStation, VmError> {
    check_resident_read_only(vm, dest, what)?;
    if !is_a_readonly(&vm.space, dest, TELEPORTER_DEST_CLASS)?
        && !is_a_readonly(&vm.space, dest, STATION_DEST_CLASS)?
    {
        return Err(bad(
            what,
            format!("{} is not a TeleporterDestination", class_path(&vm.space, dest)),
        ));
    }

    let space = &vm.space;
    let class = space.heap.get(dest)?.class;
    let p_exits = space
        .prop(class, "ExitPoints")
        .ok_or_else(|| bad(what, format!("{} declares no ExitPoints", class_path(space, dest))))?;
    match space.classes.decl(p_exits) {
        Some(d) if d.array_dim == 1 => match &d.kind {
            PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }) => {}
            _ => {
                return Err(bad(
                    what,
                    format!("{}.ExitPoints is not declared as an array of objects", class_path(space, dest)),
                ));
            }
        },
        Some(d) => {
            return Err(bad(
                what,
                format!("{}.ExitPoints is a static array of {} (expected dynamic array)", class_path(space, dest), d.array_dim),
            ));
        }
        None => return Err(bad(what, "ExitPoints has no declaration")),
    }
    if vm.defs.is_skipped_or_inherited(space, dest, p_exits) {
        return Err(NotYet::not_read(
            format!("{what}: {}.ExitPoints was skipped when loading this object or its archetype", class_path(space, dest)),
            RECORD,
        )
        .into());
    }
    let exits = match space.read(dest, PropAddr::scalar(p_exits))? {
        Value::Array(items) => items.as_ref().clone(),
        other => return Err(bad(what, format!("ExitPoints holds {}, not an array", other.kind_name()))),
    };
    if exits.is_empty() {
        return Err(NotYet::not_read(EMPTY_EXIT_POINTS_REFUSAL, RECORD).into());
    }

    // Validate every element type and collect candidate exit actors.
    let mut exit_refs: Vec<Option<ObjRef>> = Vec::with_capacity(exits.len());
    for (i, item) in exits.iter().enumerate() {
        match item {
            Value::Object(r) => exit_refs.push(*r),
            Value::None => exit_refs.push(None),
            other => {
                return Err(bad(
                    what,
                    format!("ExitPoints[{i}] holds {}, not an object", other.kind_name()),
                ));
            }
        }
    }

    let counter = read_int_opt(vm, dest, "ExitPointsCounter", what)?.map_or(0, |(_, n)| n);
    let len = exit_refs.len();
    let start = counter.rem_euclid(len as i32) as usize;

    // Pass 1: non-vehicle exit points starting from `ExitPointsCounter` round-robin; pass 2: vehicle exit points.
    let mut chosen: Option<(usize, ObjRef)> = None;
    for pass_vehicle in [false, true] {
        for offset in 0..len {
            let idx = (start + offset) % len;
            let Some(actor) = exit_refs[idx] else {
                continue;
            };
            let entry = vm.space.heap.get(actor)?;
            if entry.destroyed {
                continue;
            }
            check_resident_read_only(vm, actor, what)?;
            if read_bool_opt(vm, actor, "bDeleteMe", what)?.is_some_and(|(_, b)| b) {
                continue;
            }
            let is_vehicle = read_bool_opt(vm, actor, "bVehicleExitPoint", what)?.is_some_and(|(_, b)| b);
            if is_vehicle == pass_vehicle {
                chosen = Some((idx, actor));
                break;
            }
        }
        if chosen.is_some() {
            break;
        }
    }

    let Some((exit_point_index, exit_point)) = chosen else {
        return Err(NotYet::not_read(EMPTY_EXIT_POINTS_REFUSAL, RECORD).into());
    };
    let (_, _, location) = read_location(vm, exit_point, what)?;
    let (_, _, rotation) = read_rotation(vm, exit_point, what)?;
    let next_exit_counter = ((exit_point_index + 1) % len) as i32;

    Ok(ResolvedRespawnStation {
        source,
        station_actor,
        teleport_dest: dest,
        exit_point,
        exit_point_index,
        next_exit_counter,
        location,
        rotation,
    })
}

/// Resolves the player's respawn station and exit-point transform in `world` (`ParityMode::Off`, strictly read-only
/// and load-free, matching `WillowPlayerPawn.GetBestPlayerPlacementPoint` and `TeleporterDestination.GetNextExitPoint`
/// in `ow_mission::stations`).
///
/// Selection order:
/// 1. `WorldInfo.GRI.ActiveRespawnCheckpointTeleportActor` (`WillowGameReplicationInfo`), when set;
/// 2. Else the first travel station in `world.actors()` order with `bIsCurrentlyActive == true` or
///    `bShouldBeActive == true`;
/// 3. Else the nearest travel station to `pawn.Location` that can resurrect (`ResurrectTravelStation`, or
///    `FastTravelStation` whose resident `TravelDefinition` / `StationDefinition` has `bInitiallyActive == true`);
/// 4. Else `Err(VmError::NotYet(NotRead))` ([`NO_STATION_REFUSAL`]) without inventing a fallback origin (rule R3).
pub fn resolve_respawn_station(
    world: &World,
    pawn: ObjRef,
    controller: Option<ObjRef>,
) -> Result<ResolvedRespawnStation, VmError> {
    const WHAT: &str = "resolve_respawn_station";
    let vm = &world.vm;
    host_only(vm, WHAT)?;

    let pawn_entry = vm.space.heap.get(pawn)?;
    if pawn_entry.destroyed {
        return Err(bad(WHAT, "player pawn is destroyed"));
    }
    check_resident_read_only(vm, pawn, WHAT)?;
    if !is_a_readonly(&vm.space, pawn, PAWN_CLASS)? {
        return Err(bad(WHAT, format!("{} is not an Engine.Pawn", class_path(&vm.space, pawn))));
    }
    let (_, _, pawn_loc) = read_location(vm, pawn, WHAT)?;
    let _ = resolve_controller_readonly(vm, pawn, controller, WHAT)?;

    // Tier 1: `WorldInfo.GRI.ActiveRespawnCheckpointTeleportActor` (`WillowGameReplicationInfo`).
    if let Some(gri) = resolve_gri_readonly(world, pawn, WHAT)?
        && let Some((_, Some(dest))) = read_object_opt(vm, gri, "ActiveRespawnCheckpointTeleportActor", WHAT)?
        && !vm.space.heap.get(dest)?.destroyed
    {
        return resolve_exit_point_readonly(vm, dest, StationSelectionSource::ActiveCheckpoint, None, WHAT);
    }

    // Tier 2 & Tier 3: walk placed/spawned world actors in deterministic actor order.
    let actor_list = {
        let actors_rc = world.actors();
        let actors = actors_rc.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?;
        actors.list().to_vec()
    };

    let mut first_active: Option<ObjRef> = None;
    let mut nearest_capable: Option<(ObjRef, f64)> = None;

    for actor in actor_list {
        let entry = vm.space.heap.get(actor)?;
        if entry.destroyed {
            continue;
        }
        let is_fast = is_a_readonly(&vm.space, actor, FAST_TRAVEL_STATION_CLASS)?;
        let is_resurrect = !is_fast && is_a_readonly(&vm.space, actor, RESURRECT_STATION_CLASS)?;
        if !is_fast && !is_resurrect {
            continue;
        }
        check_resident_read_only(vm, actor, WHAT)?;
        if read_bool_opt(vm, actor, "bDeleteMe", WHAT)?.is_some_and(|(_, b)| b) {
            continue;
        }
        let active = read_bool_opt(vm, actor, "bIsCurrentlyActive", WHAT)?.is_some_and(|(_, b)| b)
            || read_bool_opt(vm, actor, "bShouldBeActive", WHAT)?.is_some_and(|(_, b)| b);
        if active && first_active.is_none() {
            first_active = Some(actor);
        }

        let can_resurrect = if is_resurrect {
            true
        } else if active {
            true
        } else {
            // FastTravelStation.CanResurrectHere: checks TravelDefinition (else StationDefinition).bInitiallyActive.
            let def_opt = match read_object_opt(vm, actor, "TravelDefinition", WHAT)? {
                Some((_, Some(r))) => Some(r),
                _ => read_object_opt(vm, actor, "StationDefinition", WHAT)?.and_then(|(_, r)| r),
            };
            if let Some(def) = def_opt {
                check_resident_read_only(vm, def, WHAT)?;
                read_bool_opt(vm, def, "bInitiallyActive", WHAT)?.is_some_and(|(_, b)| b)
            } else {
                false
            }
        };

        if can_resurrect {
            let (_, _, sloc) = read_location(vm, actor, WHAT)?;
            let dx = f64::from(sloc[0]) - f64::from(pawn_loc[0]);
            let dy = f64::from(sloc[1]) - f64::from(pawn_loc[1]);
            let dz = f64::from(sloc[2]) - f64::from(pawn_loc[2]);
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if nearest_capable.is_none_or(|(_, best)| dist_sq < best) {
                nearest_capable = Some((actor, dist_sq));
            }
        }
    }

    let (source, station) = if let Some(s) = first_active {
        (StationSelectionSource::ActiveStation, s)
    } else if let Some((s, _)) = nearest_capable {
        (StationSelectionSource::NearestCapableStation, s)
    } else {
        return Err(NotYet::not_read(NO_STATION_REFUSAL, RECORD).into());
    };

    let Some((_, Some(dest))) = read_object_opt(vm, station, "TeleportDest", WHAT)? else {
        return Err(NotYet::not_read(MISSING_TELEPORT_DEST_REFUSAL, RECORD).into());
    };
    if vm.space.heap.get(dest)?.destroyed {
        return Err(NotYet::not_read(MISSING_TELEPORT_DEST_REFUSAL, RECORD).into());
    }
    resolve_exit_point_readonly(vm, dest, source, Some(station), WHAT)
}

// ---------------------------------------------------------------------------------------------------------------
// DownController: host down-state observation, gating, and respawn lifecycle facade
// ---------------------------------------------------------------------------------------------------------------

/// Stateful host down-state and respawn controller for `ow-host --play` in `ParityMode::Off`.
#[derive(Debug, Clone)]
pub struct DownController {
    config: DownConfig,
    state: HostDownState,
    down_at: Option<f64>,
    targeted_sent: bool,
    dead_at: Option<f64>,
    ragdoll_sent: bool,
    camera_ended: bool,
    respawn_started_at: Option<f64>,
    respawn_input_restored: bool,
    respawn_dialog_sent: bool,
}

impl Default for DownController {
    fn default() -> Self {
        Self {
            config: DownConfig::default(),
            state: HostDownState::default(),
            down_at: None,
            targeted_sent: false,
            dead_at: None,
            ragdoll_sent: false,
            camera_ended: false,
            respawn_started_at: None,
            respawn_input_restored: false,
            respawn_dialog_sent: false,
        }
    }
}

impl DownController {
    /// Creates a new controller with validated `config`.
    pub fn new(config: DownConfig) -> Result<Self, DownHostError> {
        config.validate()?;
        Ok(Self {
            config,
            state: HostDownState::default(),
            down_at: None,
            targeted_sent: false,
            dead_at: None,
            ragdoll_sent: false,
            camera_ended: false,
            respawn_started_at: None,
            respawn_input_restored: false,
            respawn_dialog_sent: false,
        })
    }

    /// Resets transient down, bleed-out, and respawn lifecycle state across map transitions
    /// while preserving `config`.
    pub fn reset(&mut self) {
        self.state = HostDownState::default();
        self.down_at = None;
        self.targeted_sent = false;
        self.dead_at = None;
        self.ragdoll_sent = false;
        self.camera_ended = false;
        self.respawn_started_at = None;
        self.respawn_input_restored = false;
        self.respawn_dialog_sent = false;
    }

    pub fn config(&self) -> &DownConfig {
        &self.config
    }

    pub fn state(&self) -> &HostDownState {
        &self.state
    }

    /// Current movement, camera, and input constraints for the active [`DownPhase`].
    pub fn constraints(&self) -> DownConstraints {
        let hidden = self.state.phase == DownPhase::Respawning && !self.respawn_input_restored;
        DownConstraints::for_phase(self.state.phase, &self.config, hidden)
    }

    /// Strictly read-only, load-free observation of `pawn`'s down/FFYL state from `world` (`ParityMode::Off` only).
    ///
    /// Performs zero heap writes, zero lazy loads, and zero RNG draws. Refuses `ParityMode::Reference` write-free.
    pub fn observe(&self, world: &World, pawn: ObjRef) -> Result<HostDownState, VmError> {
        self.observe_with_controller(world, pawn, None)
    }

    fn observe_with_controller(
        &self,
        world: &World,
        pawn: ObjRef,
        controller: Option<ObjRef>,
    ) -> Result<HostDownState, VmError> {
        const WHAT: &str = "DownController::observe";
        let vm = &world.vm;
        host_only(vm, WHAT)?;

        let entry = vm.space.heap.get(pawn)?;
        if entry.destroyed {
            return Err(bad(WHAT, "player pawn is destroyed"));
        }
        check_resident_read_only(vm, pawn, WHAT)?;
        if !is_a_readonly(&vm.space, pawn, PAWN_CLASS)? {
            return Err(bad(WHAT, format!("{} is not an Engine.Pawn", class_path(&vm.space, pawn))));
        }

        let (_, is_injured) = read_bool_req(vm, pawn, "bIsInjured", WHAT)?;
        let delete_me = read_bool_opt(vm, pawn, "bDeleteMe", WHAT)?.is_some_and(|(_, b)| b);
        let dead_flag = read_bool_opt(vm, pawn, "bIsDead", WHAT)?.is_some_and(|(_, b)| b);
        let is_dead = delete_me || dead_flag;

        let injured_state = read_byte_opt(vm, pawn, "InjuredState", WHAT)?.map_or(0, |(_, b)| b);
        let injured_dead_state = read_byte_opt(vm, pawn, "InjuredDeadState", WHAT)?.map_or(0, |(_, b)| b);
        let second_wind_reason = read_byte_opt(vm, pawn, "SecondWindReason", WHAT)?.map_or(0, |(_, b)| b);
        let bleedout_total = read_finite_float_opt(vm, pawn, "TotalBleedoutTime", WHAT)?.map_or(0.0, |(_, f)| f);
        let bleedout_elapsed =
            read_finite_float_opt(vm, pawn, "flInjuredTargetedTime", WHAT)?.map_or(0.0, |(_, f)| f);
        let num_successive_injuries =
            read_numeric_count_opt(vm, pawn, "NumSuccessiveInjuries", WHAT)?.map_or(0, |(_, _, n)| n);
        let dead_camera_active =
            read_bool_opt(vm, pawn, "bInjuredDeadCameraActive", WHAT)?.is_some_and(|(_, b)| b);

        let effective_ctrl = resolve_controller_readonly(vm, pawn, controller, WHAT)?;
        let revive_pct = match resolve_pri_readonly(vm, pawn, effective_ctrl, WHAT)? {
            Some(pri) => read_finite_float_opt(vm, pri, "RevivePct", WHAT)?.map(|(_, f)| f),
            None => None,
        };

        let (health, max_health) = match read_pool_ref_values(vm, pawn, "HealthPool", WHAT)? {
            Some((_, cur, max)) => (Some(cur), Some(max)),
            None => (None, None),
        };
        let (shield, max_shield) = match find_shield_pool_readonly(vm, pawn, effective_ctrl, WHAT)? {
            Some((_, cur, max)) => (Some(cur), Some(max)),
            None => (None, None),
        };

        let phase = if is_injured {
            if injured_dead_state != 0 {
                DownPhase::BleedingOut
            } else {
                DownPhase::Downed
            }
        } else if self.state.phase == DownPhase::Respawning && !self.respawn_input_restored {
            DownPhase::Respawning
        } else {
            DownPhase::Alive
        };

        Ok(HostDownState {
            phase,
            is_injured,
            is_dead,
            injured_state,
            injured_dead_state,
            second_wind_reason,
            bleedout_total,
            bleedout_elapsed,
            num_successive_injuries,
            dead_camera_active,
            revive_pct,
            health,
            max_health,
            shield,
            max_shield,
            down_count: self.state.down_count,
            second_wind_count: self.state.second_wind_count,
            respawn_count: self.state.respawn_count,
            active_respawn_handoff: self.state.active_respawn_handoff.clone(),
        })
    }

    /// Resolves the respawn station transform, validates every write in a strictly write-free and load-free preflight,
    /// commits the respawn state on `pawn` (and `ExitPointsCounter` on the station destination), restores health and
    /// shield pools, and returns the [`RespawnHandoff`] for the host mover and camera (`ParityMode::Off` only).
    ///
    /// If no active/capable station exists, if `ExitPoints` is empty, if any referenced object is unloaded, or if any
    /// pool hook refuses, this method returns `Err` with **zero** heap writes, **zero** lazy loads, and **zero** RNG
    /// draws. If a `NotYet` occurs after a write starts, it is tagged `"stopped after partial writes: "`.
    pub fn complete_station_respawn(
        &mut self,
        world: &mut World,
        pawn: ObjRef,
        controller: Option<ObjRef>,
    ) -> Result<RespawnHandoff, VmError> {
        const WHAT: &str = "DownController::complete_station_respawn";
        host_only(&world.vm, WHAT)?;
        let before = Counters::read(&world.vm);
        let plan = preflight_station_respawn(world, pawn, controller, &self.config, WHAT)?;
        let now = read_world_time(world, WHAT)?;

        let handoff = commit_station_respawn(&mut world.vm, pawn, &plan)
            .map_err(|e| after_counted_writes(&world.vm, before, e))?;

        self.down_at = None;
        self.targeted_sent = false;
        self.dead_at = None;
        self.ragdoll_sent = false;
        self.camera_ended = false;
        self.respawn_started_at = Some(now);
        self.respawn_input_restored = false;
        self.respawn_dialog_sent = false;
        self.state.respawn_count = self.state.respawn_count.saturating_add(1);
        self.state.phase = DownPhase::Respawning;
        self.state.is_injured = false;
        self.state.injured_state = 0;
        self.state.injured_dead_state = 0;
        self.state.second_wind_reason = 0;
        self.state.num_successive_injuries = 0;
        self.state.dead_camera_active = false;
        self.state.health = handoff.restored_health;
        self.state.max_health = handoff.max_health;
        self.state.shield = handoff.restored_shield;
        self.state.max_shield = handoff.max_shield;
        self.state.active_respawn_handoff = Some(handoff.clone());

        Ok(handoff)
    }

    /// Advances the host down-state and respawn lifecycle by `dt` seconds (`ParityMode::Off` only).
    ///
    /// - Strictly validates `ParityMode::Off`, `dt > 0.0 && dt.is_finite()`, pawn/controller residency, and scalar
    ///   field schemas before any write.
    /// - Observes `Alive -> Downed`, `Downed -> Alive` (Second Wind), and `Downed -> BleedingOut` transitions.
    /// - When `pawn` is in the UnrealScript `injured` state, drives `SwitchToSidearm`, `Tick(dt)`,
    ///   `InjuredDeathAnimDone`, `CalcInjuredDeadCamera(dt)`, and `ow_world::timers::update_pass` cleanly without
    ///   lazy class loads during preflight.
    /// - When bleed-out finishes (`InjuredDeadState != 0 && !bInjuredDeadCameraActive`, or script exited `injured`
    ///   after `CalcInjuredDeadCamera` ended), resolves the respawn station transform and emits
    ///   [`DownEvent::RespawnReady`] with a [`RespawnHandoff`].
    /// - During `DownPhase::Respawning`, tracks the holding-cell hidden window, input-return unlock, and optional
    ///   `ShowRespawnDialog` fee callback.
    /// - Any `NotYet` raised after an actual write/load/RNG draw carries `"stopped after partial writes: "`.
    pub fn step(
        &mut self,
        world: &mut World,
        pawn: ObjRef,
        controller: Option<ObjRef>,
        dt: f64,
    ) -> Result<DownStepReport, VmError> {
        const WHAT: &str = "DownController::step";
        host_only(&world.vm, WHAT)?;
        if !(dt.is_finite() && dt > 0.0 && (dt as f32).is_finite()) {
            return Err(bad(WHAT, format!("dt must be finite (in f32) and > 0, got {dt}")));
        }

        let before = Counters::read(&world.vm);
        let timers_before = timers_writes(&world.vm);
        let effective_ctrl = resolve_controller_readonly(&world.vm, pawn, controller, WHAT)?;
        let observed = self.observe_with_controller(world, pawn, effective_ctrl)?;
        let now = read_world_time(world, WHAT)?;
        let in_script_injured = is_in_injured_state(&world.vm, pawn)?;

        // Write-free, load-free preflight of any loaded script callbacks we may invoke on `pawn` this step.
        let (fn_switch, fn_tick, fn_ragdoll, fn_cam) = if in_script_injured {
            (
                loaded_state_method(&world.vm, pawn, "SwitchToSidearm", WHAT)?,
                loaded_state_method(&world.vm, pawn, "Tick", WHAT)?,
                loaded_state_method(&world.vm, pawn, "InjuredDeathAnimDone", WHAT)?,
                loaded_state_method(&world.vm, pawn, "CalcInjuredDeadCamera", WHAT)?,
            )
        } else {
            (None, None, None, None)
        };

        // Stage all lifecycle mutations on a local copy so any fallible refusal leaves `self` completely intact.
        let mut next = self.clone();
        let prev_phase = next.state.phase;
        let mut events = Vec::new();
        let mut handoff: Option<RespawnHandoff> = None;

        // 1. Detect Alive (or finished Respawning) -> Downed entry.
        if observed.is_injured && prev_phase != DownPhase::Downed && prev_phase != DownPhase::BleedingOut {
            next.down_at = Some(now);
            next.targeted_sent = observed.injured_state >= 2;
            next.dead_at = (observed.injured_dead_state != 0).then_some(now);
            next.ragdoll_sent = observed.injured_dead_state >= 4;
            next.camera_ended = false;
            next.respawn_started_at = None;
            next.respawn_input_restored = false;
            next.respawn_dialog_sent = false;
            next.state.active_respawn_handoff = None;
            next.state.down_count = next.state.down_count.saturating_add(1);
            events.push(DownEvent::EnteredDown {
                down_number: next.state.down_count,
                total_bleedout: observed.bleedout_total,
                successive_injuries: observed.num_successive_injuries,
            });
            if observed.injured_dead_state != 0 {
                events.push(DownEvent::BleedOutStarted {
                    injured_dead_state: observed.injured_dead_state,
                });
            }
        }

        // 2. Drive loaded UnrealScript `injured` state callbacks when present.
        if in_script_injured && observed.is_injured {
            let down_at = next.down_at.unwrap_or(now);
            if !next.targeted_sent && now - down_at >= next.config.special_move_end_delay - EPSILON {
                if let Some(f) = fn_switch {
                    call_loaded_method(&mut world.vm, pawn, f, Vec::new())
                        .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                }
                next.targeted_sent = true;
                events.push(DownEvent::TargetedStarted);
            }

            if let Some(f) = fn_tick {
                call_loaded_method(&mut world.vm, pawn, f, vec![Value::Float(dt as f32)])
                    .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
            }

            let mid_dead_state = read_byte_opt(&world.vm, pawn, "InjuredDeadState", WHAT)
                .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?
                .map_or(0, |(_, b)| b);
            if next.dead_at.is_none() && mid_dead_state != 0 {
                next.dead_at = Some(now);
                events.push(DownEvent::BleedOutStarted {
                    injured_dead_state: mid_dead_state,
                });
            }

            if let Some(dead_at) = next.dead_at
                && !next.ragdoll_sent
                && is_in_injured_state(&world.vm, pawn)?
                && now - dead_at >= next.config.ragdoll_delay - EPSILON
            {
                if let Some(f) = fn_ragdoll {
                    call_loaded_method(&mut world.vm, pawn, f, Vec::new())
                        .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                }
                next.ragdoll_sent = true;
                events.push(DownEvent::DeathRagdollStarted);
            }

            if next.dead_at.is_some()
                && !next.camera_ended
                && is_in_injured_state(&world.vm, pawn)?
                && read_bool_opt(&world.vm, pawn, "bInjuredDeadCameraActive", WHAT)
                    .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?
                    .is_some_and(|(_, b)| b)
            {
                if let Some(f) = fn_cam {
                    call_loaded_method(&mut world.vm, pawn, f, vec![Value::Float(dt as f32)])
                        .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                }
                let still_active = read_bool_opt(&world.vm, pawn, "bInjuredDeadCameraActive", WHAT)
                    .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?
                    .is_some_and(|(_, b)| b);
                if !still_active {
                    next.camera_ended = true;
                    events.push(DownEvent::DeathCameraEnded);
                }
            }
        }

        // Advance actor timers if the world installed the `Timers` service (only when pawn has timers).
        // Inspect due `ShowRespawnDialog` timers BEFORE `update_pass` removes them so the 11.8 s fallback never
        // double-fires or double-charges the respawn fee (matching `ow_combat::run::Run::update_bridge_timers`).
        let has_timers = world
            .vm
            .service::<ow_world::timers::Timers>()
            .map(|t| t.try_borrow().map_err(|_| VmError::ServiceBorrowed("Timers")).map(|g| !g.of(pawn).is_empty()))
            .transpose()?
            .unwrap_or(false);
        if has_timers {
            let delta_f32 = dt as f32;
            let (_, respawn_timer_due) = respawn_dialog_timer_state(&world.vm, pawn, delta_f32, WHAT)
                .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
            let timer_cash_before = if respawn_timer_due {
                let pri = resolve_pri_readonly(&world.vm, pawn, effective_ctrl, WHAT)
                    .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                match pri {
                    Some(info) => Some((
                        info,
                        ow_combat::down::currency_on_hand(&mut world.vm, info, 0)
                            .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?,
                    )),
                    None => None,
                }
            } else {
                None
            };
            ow_world::timers::update_pass(&mut world.vm, pawn, delta_f32)
                .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
            if respawn_timer_due {
                next.respawn_dialog_sent = true;
                if let Some((info, cash_b)) = timer_cash_before {
                    let cash_after = ow_combat::down::currency_on_hand(&mut world.vm, info, 0)
                        .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                    let charged = cash_b.saturating_sub(cash_after);
                    if let Some(h) = next.state.active_respawn_handoff.as_mut() {
                        h.respawn_fee = Some(charged);
                    }
                    events.push(DownEvent::RespawnFeeCharged {
                        before: cash_b,
                        charged,
                    });
                }
            }
        }

        // 3. Re-observe post-tick state and resolve transitions.
        let mut after = next
            .observe_with_controller(world, pawn, effective_ctrl)
            .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;

        let was_down_or_bleeding = matches!(prev_phase, DownPhase::Downed | DownPhase::BleedingOut)
            || observed.is_injured;

        if was_down_or_bleeding && !after.is_injured {
            if next.camera_ended || prev_phase == DownPhase::BleedingOut {
                // Script completed `InjuredRespawn` after death camera ended: resolve station transform for handoff.
                let resolved = resolve_respawn_station(world, pawn, effective_ctrl)
                    .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                let made = RespawnHandoff {
                    source: resolved.source,
                    station_actor: resolved.station_actor,
                    teleport_dest: resolved.teleport_dest,
                    exit_point: resolved.exit_point,
                    exit_point_index: resolved.exit_point_index,
                    location: resolved.location,
                    rotation: resolved.rotation,
                    restored_health: after.health,
                    max_health: after.max_health,
                    restored_shield: after.shield,
                    max_shield: after.max_shield,
                    respawn_fee: None,
                };
                next.down_at = None;
                next.targeted_sent = false;
                next.dead_at = None;
                next.ragdoll_sent = false;
                next.camera_ended = false;
                next.respawn_started_at = Some(now);
                next.respawn_input_restored = false;
                next.respawn_dialog_sent = false;
                next.state.respawn_count = next.state.respawn_count.saturating_add(1);
                after.phase = DownPhase::Respawning;
                after.respawn_count = next.state.respawn_count;
                after.active_respawn_handoff = Some(made.clone());
                events.push(DownEvent::RespawnReady(made.clone()));
                handoff = Some(made);
            } else {
                // Second Wind recovery back to healthy standing state.
                let reason = if after.second_wind_reason != 0 {
                    after.second_wind_reason
                } else {
                    observed.second_wind_reason
                };
                next.down_at = None;
                next.targeted_sent = false;
                next.dead_at = None;
                next.ragdoll_sent = false;
                next.camera_ended = false;
                next.state.second_wind_count = next.state.second_wind_count.saturating_add(1);
                after.phase = DownPhase::Alive;
                after.second_wind_count = next.state.second_wind_count;
                events.push(DownEvent::SecondWindRecovered {
                    reason,
                    restored_health: after.health,
                    restored_shield: after.shield,
                });
            }
        } else if after.is_injured && after.injured_dead_state != 0 {
            if next.dead_at.is_none() {
                next.dead_at = Some(now);
                events.push(DownEvent::BleedOutStarted {
                    injured_dead_state: after.injured_dead_state,
                });
            }
            if !after.dead_camera_active && fn_cam.is_none() {
                // Death camera finished (or synthetic pawn without `CalcInjuredDeadCamera` finished bleeding out):
                // run write-free preflight + station respawn commit.
                if prev_phase == DownPhase::BleedingOut || observed.dead_camera_active {
                    events.push(DownEvent::DeathCameraEnded);
                }
                let made = next
                    .complete_station_respawn(world, pawn, effective_ctrl)
                    .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                after = next
                    .observe_with_controller(world, pawn, effective_ctrl)
                    .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                after.phase = DownPhase::Respawning;
                after.respawn_count = next.state.respawn_count;
                after.active_respawn_handoff = Some(made.clone());
                events.push(DownEvent::RespawnReady(made.clone()));
                handoff = Some(made);
            }
        } else if next.state.phase == DownPhase::Respawning {
            // 4. Advance post-respawn hold / re-rez input lock.
            let started = next.respawn_started_at.unwrap_or(now);
            let elapsed = (now - started).max(0.0);
            if !next.respawn_input_restored
                && elapsed >= next.config.respawn_hold_duration + next.config.respawn_input_return_delay - EPSILON
            {
                next.respawn_input_restored = true;
                after.phase = DownPhase::Alive;
                events.push(DownEvent::RespawnInputRestored);
            }
        }

        // 5. Post-respawn `ShowRespawnDialog` fee callback (11.8 s after `ResurrectPlayer`, which falls 2.0 s AFTER
        //    input returns at 9.8 s in `COMBAT_DOWN_RESPAWN.md`, so it runs independently of `DownPhase::Respawning`).
        if let Some(started) = next.respawn_started_at
            && !next.respawn_dialog_sent
            && (now - started).max(0.0) >= next.config.respawn_dialog_delay - EPSILON
            && !respawn_dialog_timer_state(&world.vm, pawn, 0.0, WHAT)
                .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?
                .0
        {
            if let Some(f) = loaded_state_method(&world.vm, pawn, "ShowRespawnDialog", WHAT)
                .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?
            {
                let pri = resolve_pri_readonly(&world.vm, pawn, effective_ctrl, WHAT)
                    .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                let cash_before = match pri {
                    Some(info) => Some(
                        ow_combat::down::currency_on_hand(&mut world.vm, info, 0)
                            .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?,
                    ),
                    None => None,
                };
                call_loaded_method(&mut world.vm, pawn, f, Vec::new())
                    .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                next.respawn_dialog_sent = true;
                if let (Some(info), Some(cash_b)) = (pri, cash_before) {
                    let cash_after = ow_combat::down::currency_on_hand(&mut world.vm, info, 0)
                        .map_err(|e| tag_partial_writes(&world.vm, before, timers_before, e))?;
                    let charged = cash_b.saturating_sub(cash_after);
                    if let Some(h) = next.state.active_respawn_handoff.as_mut() {
                        h.respawn_fee = Some(charged);
                    }
                    after.active_respawn_handoff = next.state.active_respawn_handoff.clone();
                    events.push(DownEvent::RespawnFeeCharged {
                        before: cash_b,
                        charged,
                    });
                }
            } else {
                // Class code is loaded (or synthetic without script) and defines no `ShowRespawnDialog`.
                next.respawn_dialog_sent = true;
            }
        }

        next.state = after.clone();
        let pawn_hidden = if next.state.phase == DownPhase::Respawning {
            let started = next.respawn_started_at.unwrap_or(now);
            let elapsed = (now - started).max(0.0);
            elapsed < next.config.respawn_hold_duration + next.config.respawn_reveal_delay - EPSILON
        } else {
            false
        };
        let constraints = DownConstraints::for_phase(next.state.phase, &next.config, pawn_hidden);

        *self = next;

        Ok(DownStepReport {
            state: after,
            constraints,
            events,
            handoff,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Write-free preflight & commit plan for station respawn (complete_station_respawn)
// ---------------------------------------------------------------------------------------------------------------

struct StationRespawnPlan {
    resolved: ResolvedRespawnStation,
    p_location: PropId,
    val_location: Value,
    p_rotation: PropId,
    val_rotation: Value,
    p_is_injured: PropId,
    opt_injured_state: Option<PropId>,
    opt_injured_dead_state: Option<PropId>,
    opt_second_wind_reason: Option<PropId>,
    opt_successive: Option<(PropId, Value)>,
    opt_dead_cam: Option<PropId>,
    opt_exit_counter: Option<PropId>,
    health_pool: Option<(ObjRef, f32, f32)>,
    shield_pool: Option<(ObjRef, f32, f32)>,
}

/// Write-free, load-free preflight matching `ow_world::pools::set_current` so a malformed pool, unloaded
/// `Definition`/`Resource`, or missing `ShieldPostStampHookOff` refuses BEFORE any respawn write commits.
fn preflight_pool_set_current(vm: &Vm, pool: ObjRef, target: f32, what: &str) -> Result<(), VmError> {
    check_resident_read_only(vm, pool, what)?;
    let (_, authoritative) = read_bool_req(vm, pool, "bIsAuthoritative", what)?;
    if !authoritative {
        return Ok(());
    }
    let _ = read_finite_float_opt(vm, pool, "MinValue", what)?
        .ok_or_else(|| bad(what, format!("{} declares no MinValue", class_path(&vm.space, pool))))?;
    let _ = read_finite_float_opt(vm, pool, "MaxValue", what)?
        .ok_or_else(|| bad(what, format!("{} declares no MaxValue", class_path(&vm.space, pool))))?;
    let (_, def_opt) = read_object_opt(vm, pool, "Definition", what)?
        .ok_or_else(|| bad(what, format!("{} declares no Definition", class_path(&vm.space, pool))))?;
    if let Some(def) = def_opt {
        check_resident_read_only(vm, def, what)?;
        if let Some((_, Some(res))) = read_object_opt(vm, def, "Resource", what)? {
            check_resident_read_only(vm, res, what)?;
            let _ = read_bool_req(vm, res, "bIntegerOnlyUpdates", what)?;
        }
    }
    let (p_cur, _) = read_finite_float_opt(vm, pool, "CurrentValue", what)?
        .ok_or_else(|| bad(what, format!("{} declares no CurrentValue", class_path(&vm.space, pool))))?;
    let (p_idle, _) = read_finite_float_opt(vm, pool, "PoolIdleDelayStartTime", what)?
        .ok_or_else(|| bad(what, format!("{} declares no PoolIdleDelayStartTime", class_path(&vm.space, pool))))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pool, PropAddr::scalar(p_cur), &[], &Value::Float(target))
        .map_err(|e| bad(what, format!("pool CurrentValue write preflight failed: {e}")))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pool, PropAddr::scalar(p_idle), &[], &Value::Float(0.0))
        .map_err(|e| bad(what, format!("pool PoolIdleDelayStartTime write preflight failed: {e}")))?;
    ow_world::pools::current_hook_refusal_for(vm, pool, Some(target))?;
    Ok(())
}

fn preflight_station_respawn(
    world: &World,
    pawn: ObjRef,
    controller: Option<ObjRef>,
    config: &DownConfig,
    what: &str,
) -> Result<StationRespawnPlan, VmError> {
    let vm = &world.vm;
    let resolved = resolve_respawn_station(world, pawn, controller)?;
    let effective_ctrl = resolve_controller_readonly(vm, pawn, controller, what)?;

    let (p_location, loc_ty, _) = read_location(vm, pawn, what)?;
    let (p_rotation, rot_ty, _) = read_rotation(vm, pawn, what)?;
    let (p_is_injured, _) = read_bool_req(vm, pawn, "bIsInjured", what)?;

    let val_location = make_vector_value(&vm.space, loc_ty, resolved.location, what)?;
    let val_rotation = make_rotator_value(&vm.space, rot_ty, resolved.rotation, what)?;

    let opt_injured_state = read_byte_opt(vm, pawn, "InjuredState", what)?.map(|(p, _)| p);
    let opt_injured_dead_state = read_byte_opt(vm, pawn, "InjuredDeadState", what)?.map(|(p, _)| p);
    let opt_second_wind_reason = read_byte_opt(vm, pawn, "SecondWindReason", what)?.map(|(p, _)| p);
    let opt_successive = read_numeric_count_opt(vm, pawn, "NumSuccessiveInjuries", what)?.map(|(p, kind, _)| {
        let zero = match kind {
            PropKind::Byte { .. } | PropKind::ByteAttribute { .. } => Value::Byte(0),
            PropKind::Float | PropKind::FloatAttribute => Value::Float(0.0),
            _ => Value::Int(0),
        };
        (p, zero)
    });
    let opt_dead_cam = read_bool_opt(vm, pawn, "bInjuredDeadCameraActive", what)?.map(|(p, _)| p);
    let opt_exit_counter = read_int_opt(vm, resolved.teleport_dest, "ExitPointsCounter", what)?.map(|(p, _)| p);

    // Dry-run every pawn and station heap write BEFORE mutating a single slot.
    let check_write = |o: ObjRef, p: PropId, v: &Value, field_name: &str| -> Result<(), VmError> {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, o, PropAddr::scalar(p), &[], v)
            .map_err(|e| bad(what, format!("{field_name} write preflight failed: {e}")))
    };
    check_write(pawn, p_location, &val_location, "Location")?;
    check_write(pawn, p_rotation, &val_rotation, "Rotation")?;
    check_write(pawn, p_is_injured, &Value::Bool(false), "bIsInjured")?;
    if let Some(p) = opt_injured_state {
        check_write(pawn, p, &Value::Byte(0), "InjuredState")?;
    }
    if let Some(p) = opt_injured_dead_state {
        check_write(pawn, p, &Value::Byte(0), "InjuredDeadState")?;
    }
    if let Some(p) = opt_second_wind_reason {
        check_write(pawn, p, &Value::Byte(0), "SecondWindReason")?;
    }
    if let Some((p, ref z)) = opt_successive {
        check_write(pawn, p, z, "NumSuccessiveInjuries")?;
    }
    if let Some(p) = opt_dead_cam {
        check_write(pawn, p, &Value::Bool(false), "bInjuredDeadCameraActive")?;
    }
    if let Some(p) = opt_exit_counter {
        check_write(
            resolved.teleport_dest,
            p,
            &Value::Int(resolved.next_exit_counter),
            "ExitPointsCounter",
        )?;
    }

    // Preflight health & optional shield pool restorations (write-free & load-free).
    let health_pool = match read_pool_ref_values(vm, pawn, "HealthPool", what)? {
        Some((pool, _, max)) => {
            let target = (max * config.respawn_health_fraction).clamp(0.0, max.max(0.0));
            if !target.is_finite() {
                return Err(bad(what, format!("restored health is not finite ({target})")));
            }
            preflight_pool_set_current(vm, pool, target, what)?;
            Some((pool, target, max))
        }
        None => None,
    };

    let shield_pool = match find_shield_pool_readonly(vm, pawn, effective_ctrl, what)? {
        Some((pool, _, max)) => {
            let target = (max * config.respawn_shield_fraction).clamp(0.0, max.max(0.0));
            if !target.is_finite() {
                return Err(bad(what, format!("restored shield is not finite ({target})")));
            }
            preflight_pool_set_current(vm, pool, target, what)?;
            Some((pool, target, max))
        }
        None => None,
    };

    Ok(StationRespawnPlan {
        resolved,
        p_location,
        val_location,
        p_rotation,
        val_rotation,
        p_is_injured,
        opt_injured_state,
        opt_injured_dead_state,
        opt_second_wind_reason,
        opt_successive,
        opt_dead_cam,
        opt_exit_counter,
        health_pool,
        shield_pool,
    })
}

fn commit_station_respawn(
    vm: &mut Vm,
    pawn: ObjRef,
    plan: &StationRespawnPlan,
) -> Result<RespawnHandoff, VmError> {
    if let Some(p) = plan.opt_exit_counter {
        vm.space.write(
            plan.resolved.teleport_dest,
            PropAddr::scalar(p),
            Value::Int(plan.resolved.next_exit_counter),
        )?;
    }
    vm.space
        .write(pawn, PropAddr::scalar(plan.p_location), plan.val_location.clone())?;
    vm.space
        .write(pawn, PropAddr::scalar(plan.p_rotation), plan.val_rotation.clone())?;
    vm.space
        .write(pawn, PropAddr::scalar(plan.p_is_injured), Value::Bool(false))?;
    if let Some(p) = plan.opt_injured_state {
        vm.space.write(pawn, PropAddr::scalar(p), Value::Byte(0))?;
    }
    if let Some(p) = plan.opt_injured_dead_state {
        vm.space.write(pawn, PropAddr::scalar(p), Value::Byte(0))?;
    }
    if let Some(p) = plan.opt_second_wind_reason {
        vm.space.write(pawn, PropAddr::scalar(p), Value::Byte(0))?;
    }
    if let Some((p, ref z)) = plan.opt_successive {
        vm.space.write(pawn, PropAddr::scalar(p), z.clone())?;
    }
    if let Some(p) = plan.opt_dead_cam {
        vm.space.write(pawn, PropAddr::scalar(p), Value::Bool(false))?;
    }

    let (restored_health, max_health) = match plan.health_pool {
        Some((pool, target, max)) => {
            ow_world::pools::set_current(vm, pool, target)?;
            let actual = read_finite_float_opt(vm, pool, "CurrentValue", "commit_station_respawn")?
                .map_or(target, |(_, f)| f);
            (Some(actual), Some(max))
        }
        None => (None, None),
    };
    let (restored_shield, max_shield) = match plan.shield_pool {
        Some((pool, target, max)) => {
            ow_world::pools::set_current(vm, pool, target)?;
            let actual = read_finite_float_opt(vm, pool, "CurrentValue", "commit_station_respawn")?
                .map_or(target, |(_, f)| f);
            (Some(actual), Some(max))
        }
        None => (None, None),
    };

    Ok(RespawnHandoff {
        source: plan.resolved.source,
        station_actor: plan.resolved.station_actor,
        teleport_dest: plan.resolved.teleport_dest,
        exit_point: plan.resolved.exit_point,
        exit_point_index: plan.resolved.exit_point_index,
        location: plan.resolved.location,
        rotation: plan.resolved.rotation,
        restored_health,
        max_health,
        restored_shield,
        max_shield,
        respawn_fee: None,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 23 #1: FFYL diminishing-returns tracker, Second Wind recovery pulse, and co-op revive progress state
// AI-assisted (Antigravity / Gemini Helium). Host feel/recovery curves below are **UNVERIFIED** unless cited.
// ---------------------------------------------------------------------------------------------------------------

/// Default base FFYL bleedout duration in seconds for [`FfylDiminishingReturns`] (**UNVERIFIED**).
pub const FFYL_DIMINISHING_BASE_SEC: f32 = HOST_PLAY_BASE_FFYL_DURATION_SEC;
/// Default safe minimum FFYL bleedout duration floor in seconds (**UNVERIFIED**).
pub const FFYL_DIMINISHING_FLOOR_SEC: f32 = HOST_PLAY_MIN_FFYL_DURATION_SEC;
/// Default bleedout penalty added per consecutive down inside the recovery window (**UNVERIFIED**).
pub const FFYL_DIMINISHING_STEP_SEC: f32 = HOST_PLAY_FFYL_DECAY_PER_DOWN_SEC;
/// Default upright recovery duration in seconds to fully clear diminishing-returns penalty (**UNVERIFIED**).
pub const FFYL_DIMINISHING_RECOVERY_WINDOW_SEC: f32 = HOST_PLAY_FFYL_DECAY_RESET_SEC;

/// Default Second Wind burst invulnerability duration in seconds (**UNVERIFIED** host feel).
pub const SECOND_WIND_RECOVERY_INVULN_SEC: f32 = HOST_PLAY_SECOND_WIND_INVULN_SEC;
/// Default Second Wind full shield restore fraction descriptor (**UNVERIFIED** host feel;
/// `COMBAT_DOWN_RESPAWN.md` observed `0.90` on the immediate frame before shield recharge).
pub const SECOND_WIND_RECOVERY_SHIELD_FRAC: f32 = 1.0;
/// Default Second Wind health restore fraction (confirmed live `0.25` in `COMBAT_DOWN_RESPAWN.md`).
pub const SECOND_WIND_RECOVERY_HEALTH_FRAC: f32 = SECOND_WIND_HEALTH_FRACTION;
/// Default Second Wind visual recovery pulse duration in seconds (**UNVERIFIED** host feel).
pub const SECOND_WIND_RECOVERY_PULSE_SEC: f32 = 0.85;

/// Default ally/co-op revive hold duration in seconds (**UNVERIFIED** host feel).
pub const REVIVE_BASE_DURATION_SEC: f32 = 3.0;
/// Default revive progress decay rate per second when an ally releases interact (**UNVERIFIED** host feel).
pub const REVIVE_HOLD_DECAY_RATE: f32 = 0.55;
/// Default maximum interact distance in uu for ally/co-op revives (**UNVERIFIED** host feel).
pub const REVIVE_MAX_RANGE_UU: f32 = 250.0;

/// Standalone FFYL diminishing-returns tracker: consecutive downs within the recovery window
/// shorten bleedout duration down to a safe floor, and staying upright smoothly recovers the
/// penalty between fights (**UNVERIFIED** host feel curve;
/// AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FfylDiminishingReturns {
    base_duration_sec: f32,
    floor_duration_sec: f32,
    step_decay_sec: f32,
    recovery_window_sec: f32,
    grace_downs: u32,
    consecutive_downs: u32,
    active_penalty_sec: f32,
    recovery_elapsed_sec: f32,
}

impl Default for FfylDiminishingReturns {
    fn default() -> Self {
        Self::new()
    }
}

impl FfylDiminishingReturns {
    /// Creates a tracker using the host default `12.0 s -> 4.0 s` (`-2.5 s`/down, `45.0 s` smooth
    /// recovery, `0` grace downs) (**UNVERIFIED**).
    pub fn new() -> Self {
        Self::with_tuning(
            FFYL_DIMINISHING_BASE_SEC,
            FFYL_DIMINISHING_FLOOR_SEC,
            FFYL_DIMINISHING_STEP_SEC,
            FFYL_DIMINISHING_RECOVERY_WINDOW_SEC,
            0,
        )
    }

    /// Creates a tracker matching the live-observed BL2 `12/12/8` s bleedout cadence (`1` grace
    /// down, `-4.0 s`/subsequent down, `1.0 s` floor, `30.0 s` recovery window; **UNVERIFIED**
    /// floor & upright smooth recovery).
    pub fn bl2_classic() -> Self {
        Self::with_tuning(12.0, 1.0, 4.0, 30.0, 1)
    }

    /// Creates a tracker with sanitized positive finite tuning parameters (**UNVERIFIED**).
    pub fn with_tuning(
        base_duration_sec: f32,
        floor_duration_sec: f32,
        step_decay_sec: f32,
        recovery_window_sec: f32,
        grace_downs: u32,
    ) -> Self {
        let floor = if floor_duration_sec.is_finite() && floor_duration_sec > 0.0 {
            floor_duration_sec
        } else {
            FFYL_DIMINISHING_FLOOR_SEC
        };
        let base = if base_duration_sec.is_finite() && base_duration_sec > 0.0 {
            base_duration_sec.max(floor)
        } else {
            FFYL_DIMINISHING_BASE_SEC.max(floor)
        };
        let step = if step_decay_sec.is_finite() && step_decay_sec >= 0.0 {
            step_decay_sec
        } else {
            FFYL_DIMINISHING_STEP_SEC
        };
        let window = if recovery_window_sec.is_finite() && recovery_window_sec > 0.0 {
            recovery_window_sec
        } else {
            FFYL_DIMINISHING_RECOVERY_WINDOW_SEC
        };
        Self {
            base_duration_sec: base,
            floor_duration_sec: floor,
            step_decay_sec: step,
            recovery_window_sec: window,
            grace_downs,
            consecutive_downs: 0,
            active_penalty_sec: 0.0,
            recovery_elapsed_sec: 0.0,
        }
    }

    /// Number of consecutive downs currently tracked inside the recovery window.
    pub fn consecutive_downs(&self) -> u32 {
        self.consecutive_downs
    }

    /// Active bleedout duration penalty in seconds (in `0.0..=(base - floor)`).
    pub fn active_penalty_sec(&self) -> f32 {
        self.active_penalty_sec
    }

    /// Upright recovery time elapsed since the most recent down in seconds.
    pub fn recovery_elapsed_sec(&self) -> f32 {
        self.recovery_elapsed_sec
    }

    /// Bleedout duration in seconds that the next down will receive right now.
    pub fn current_bleedout_duration_sec(&self) -> f32 {
        let max_pen = (self.base_duration_sec - self.floor_duration_sec).max(0.0);
        let pen = if self.active_penalty_sec.is_finite() {
            self.active_penalty_sec.clamp(0.0, max_pen)
        } else {
            0.0
        };
        (self.base_duration_sec - pen).clamp(self.floor_duration_sec, self.base_duration_sec)
    }

    /// Records a new down, returning the bleedout duration granted to *this* down and updating the
    /// active penalty for subsequent rapid downs (**UNVERIFIED**).
    pub fn register_down(&mut self) -> f32 {
        let granted = self.current_bleedout_duration_sec();
        let max_pen = (self.base_duration_sec - self.floor_duration_sec).max(0.0);
        self.consecutive_downs = self.consecutive_downs.saturating_add(1);
        self.recovery_elapsed_sec = 0.0;
        let penalized = self.consecutive_downs.saturating_sub(self.grace_downs);
        let next_step_pen = (f64::from(penalized) * f64::from(self.step_decay_sec))
            .min(f64::from(max_pen)) as f32;
        self.active_penalty_sec = next_step_pen.clamp(0.0, max_pen);
        granted
    }

    /// Smoothly recovers bleedout penalty while the player remains upright between fights.
    /// Non-finite or non-positive `dt_sec` leaves state unchanged (**UNVERIFIED**).
    pub fn tick_upright(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let window = if self.recovery_window_sec.is_finite() && self.recovery_window_sec > 0.0 {
            self.recovery_window_sec
        } else {
            FFYL_DIMINISHING_RECOVERY_WINDOW_SEC
        };
        let max_pen = (self.base_duration_sec - self.floor_duration_sec).max(0.0);
        if !self.active_penalty_sec.is_finite() || self.active_penalty_sec < 0.0 {
            self.active_penalty_sec = 0.0;
        }
        if !self.recovery_elapsed_sec.is_finite() || self.recovery_elapsed_sec < 0.0 {
            self.recovery_elapsed_sec = 0.0;
        }

        if self.consecutive_downs == 0 && self.active_penalty_sec == 0.0 {
            return;
        }

        let dt = dt_sec.min(window);
        self.recovery_elapsed_sec = (self.recovery_elapsed_sec + dt).min(window);
        if max_pen > 0.0 {
            let rate = max_pen / window;
            self.active_penalty_sec = (self.active_penalty_sec - rate * dt).max(0.0);
        } else {
            self.active_penalty_sec = 0.0;
        }
        if self.active_penalty_sec <= 1e-4 {
            self.active_penalty_sec = 0.0;
        }
        if self.recovery_elapsed_sec >= window {
            self.active_penalty_sec = 0.0;
            self.consecutive_downs = 0;
            self.recovery_elapsed_sec = 0.0;
        }
    }

    /// Clears all down stacks and restores full base bleedout duration (e.g. after New-U respawn).
    pub fn reset(&mut self) {
        self.consecutive_downs = 0;
        self.active_penalty_sec = 0.0;
        self.recovery_elapsed_sec = 0.0;
    }
}

/// Second Wind burst invulnerability and full-shield restore descriptor
/// (**UNVERIFIED** host feel; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SecondWindRecoveryPulse {
    /// Health restore fraction of max HP (live-observed `0.25`).
    pub health_restore_frac: f32,
    /// Shield restore fraction of max shield (`1.0` full-shield restore descriptor; **UNVERIFIED**).
    pub shield_restore_frac: f32,
    /// Burst invulnerability duration in seconds (**UNVERIFIED**).
    pub invuln_duration_sec: f32,
    /// Visual/HUD recovery pulse duration in seconds (**UNVERIFIED**).
    pub pulse_duration_sec: f32,
    invuln_remaining_sec: f32,
    pulse_remaining_sec: f32,
}

impl Default for SecondWindRecoveryPulse {
    fn default() -> Self {
        Self::new()
    }
}

impl SecondWindRecoveryPulse {
    /// Creates an inactive recovery pulse descriptor with host defaults.
    pub fn new() -> Self {
        Self {
            health_restore_frac: SECOND_WIND_RECOVERY_HEALTH_FRAC,
            shield_restore_frac: SECOND_WIND_RECOVERY_SHIELD_FRAC,
            invuln_duration_sec: SECOND_WIND_RECOVERY_INVULN_SEC,
            pulse_duration_sec: SECOND_WIND_RECOVERY_PULSE_SEC,
            invuln_remaining_sec: 0.0,
            pulse_remaining_sec: 0.0,
        }
    }

    /// Arms burst invulnerability and the recovery pulse timer (**UNVERIFIED**).
    pub fn trigger(&mut self) {
        self.invuln_remaining_sec = if self.invuln_duration_sec.is_finite() && self.invuln_duration_sec > 0.0 {
            self.invuln_duration_sec
        } else {
            SECOND_WIND_RECOVERY_INVULN_SEC
        };
        self.pulse_remaining_sec = if self.pulse_duration_sec.is_finite() && self.pulse_duration_sec > 0.0 {
            self.pulse_duration_sec
        } else {
            SECOND_WIND_RECOVERY_PULSE_SEC
        };
    }

    /// Computes sanitized `(restored_health, restored_shield)` values for the given max pools.
    /// Non-finite or non-positive pool maxima yield `0.0` (**UNVERIFIED**).
    pub fn apply_restore(&self, max_health: f32, max_shield: f32) -> (f32, f32) {
        let hp_frac = if self.health_restore_frac.is_finite() {
            self.health_restore_frac.clamp(0.0, 1.0)
        } else {
            SECOND_WIND_RECOVERY_HEALTH_FRAC
        };
        let sh_frac = if self.shield_restore_frac.is_finite() {
            self.shield_restore_frac.clamp(0.0, 1.0)
        } else {
            SECOND_WIND_RECOVERY_SHIELD_FRAC
        };
        let restored_hp = if max_health.is_finite() && max_health > 0.0 {
            (max_health * hp_frac).clamp(0.0, max_health)
        } else {
            0.0
        };
        let restored_shield = if max_shield.is_finite() && max_shield > 0.0 {
            (max_shield * sh_frac).clamp(0.0, max_shield)
        } else {
            0.0
        };
        (restored_hp, restored_shield)
    }

    /// True while the brief Second Wind invulnerability burst is active.
    pub fn is_invulnerable(&self) -> bool {
        self.invuln_remaining_sec.is_finite() && self.invuln_remaining_sec > 0.0
    }

    /// True while the recovery pulse intensity is still positive.
    pub fn is_pulse_active(&self) -> bool {
        self.pulse_remaining_sec.is_finite() && self.pulse_remaining_sec > 0.0
    }

    /// Remaining burst invulnerability time in seconds.
    pub fn invuln_remaining_sec(&self) -> f32 {
        if self.invuln_remaining_sec.is_finite() {
            self.invuln_remaining_sec.max(0.0)
        } else {
            0.0
        }
    }

    /// Normalized recovery pulse intensity in `0.0..=1.0` with smooth quadratic ease-out.
    pub fn pulse_intensity(&self) -> f32 {
        if !self.pulse_duration_sec.is_finite() || self.pulse_duration_sec <= 0.0 {
            return 0.0;
        }
        if !self.pulse_remaining_sec.is_finite() || self.pulse_remaining_sec <= 0.0 {
            return 0.0;
        }
        let frac = (self.pulse_remaining_sec / self.pulse_duration_sec).clamp(0.0, 1.0);
        (frac * frac).clamp(0.0, 1.0)
    }

    /// Advances invulnerability and pulse timers by `dt_sec`. Non-finite or non-positive `dt_sec`
    /// leaves timers unchanged (**UNVERIFIED**).
    pub fn tick(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        if !self.invuln_remaining_sec.is_finite() {
            self.invuln_remaining_sec = 0.0;
        }
        if !self.pulse_remaining_sec.is_finite() {
            self.pulse_remaining_sec = 0.0;
        }
        let dt = dt_sec.min(10.0);
        self.invuln_remaining_sec = (self.invuln_remaining_sec - dt).max(0.0);
        self.pulse_remaining_sec = (self.pulse_remaining_sec - dt).max(0.0);
    }

    /// Immediately clears invulnerability and pulse timers.
    pub fn reset(&mut self) {
        self.invuln_remaining_sec = 0.0;
        self.pulse_remaining_sec = 0.0;
    }
}

/// Outcome returned by [`ReviveProgressState::tick`] (**UNVERIFIED** host feel).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReviveTickOutcome {
    /// Target is upright or no revive progress remains.
    Idle,
    /// An ally is actively reviving the downed target; payload is normalized progress `0.0..=1.0`.
    InProgress(f32),
    /// Revive was interrupted and partial progress is decaying; payload is remaining progress `0.0..=1.0`.
    Paused(f32),
    /// Revive reached `1.0` and completed.
    Completed,
}

/// Ally/co-op revive progress state machine tracking hold-to-revive advancement, range check,
/// smooth decay on release, and completion (**UNVERIFIED** host feel;
/// AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReviveProgressState {
    progress: f32,
    duration_sec: f32,
    decay_rate_per_sec: f32,
    max_range_uu: f32,
    is_being_revived: bool,
    completed: bool,
}

impl Default for ReviveProgressState {
    fn default() -> Self {
        Self::new()
    }
}

impl ReviveProgressState {
    /// Creates an idle revive tracker using host defaults (`3.0 s` hold, `0.55/s` decay, `250 uu` range).
    pub fn new() -> Self {
        Self::with_tuning(
            REVIVE_BASE_DURATION_SEC,
            REVIVE_HOLD_DECAY_RATE,
            REVIVE_MAX_RANGE_UU,
        )
    }

    /// Creates a revive tracker with sanitized positive finite parameters (**UNVERIFIED**).
    pub fn with_tuning(duration_sec: f32, decay_rate_per_sec: f32, max_range_uu: f32) -> Self {
        let dur = if duration_sec.is_finite() && duration_sec > 0.0 {
            duration_sec
        } else {
            REVIVE_BASE_DURATION_SEC
        };
        let decay = if decay_rate_per_sec.is_finite() && decay_rate_per_sec >= 0.0 {
            decay_rate_per_sec
        } else {
            REVIVE_HOLD_DECAY_RATE
        };
        let range = if max_range_uu.is_finite() && max_range_uu > 0.0 {
            max_range_uu
        } else {
            REVIVE_MAX_RANGE_UU
        };
        Self {
            progress: 0.0,
            duration_sec: dur,
            decay_rate_per_sec: decay,
            max_range_uu: range,
            is_being_revived: false,
            completed: false,
        }
    }

    /// Normalized revive progress in `0.0..=1.0`.
    pub fn progress(&self) -> f32 {
        if self.progress.is_finite() {
            self.progress.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// True while an ally is actively holding revive within range.
    pub fn is_being_revived(&self) -> bool {
        self.is_being_revived
    }

    /// True once revive progress has completed (`1.0`).
    pub fn is_completed(&self) -> bool {
        self.completed
    }

    /// Estimated seconds remaining to complete the revive at steady hold.
    pub fn remaining_sec(&self) -> f32 {
        if self.completed {
            return 0.0;
        }
        ((1.0 - self.progress()) * self.duration_sec).max(0.0)
    }

    /// Clears the active hold flag without discarding accumulated progress.
    pub fn cancel(&mut self) {
        self.is_being_revived = false;
    }

    /// Resets revive progress, hold state, and completion flag to idle.
    pub fn reset(&mut self) {
        self.progress = 0.0;
        self.is_being_revived = false;
        self.completed = false;
    }

    /// Steps ally/co-op revive progress by `dt_sec`. Non-finite or non-positive `dt_sec` leaves
    /// progress unchanged; out-of-range or non-finite `ally_distance_uu` pauses and decays progress
    /// cleanly (**UNVERIFIED**).
    pub fn tick(
        &mut self,
        ally_holding_revive: bool,
        ally_distance_uu: f32,
        target_is_downed: bool,
        dt_sec: f32,
    ) -> ReviveTickOutcome {
        if !target_is_downed {
            self.reset();
            return ReviveTickOutcome::Idle;
        }
        if self.completed {
            self.is_being_revived = false;
            return ReviveTickOutcome::Completed;
        }
        if !self.progress.is_finite() {
            self.progress = 0.0;
        }
        let in_range = ally_distance_uu.is_finite()
            && ally_distance_uu >= 0.0
            && ally_distance_uu <= self.max_range_uu;
        let active = ally_holding_revive && in_range;
        self.is_being_revived = active;

        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return if active {
                ReviveTickOutcome::InProgress(self.progress())
            } else if self.progress() > 0.0 {
                ReviveTickOutcome::Paused(self.progress())
            } else {
                ReviveTickOutcome::Idle
            };
        }

        let dt = dt_sec.min(10.0);
        if active {
            let step = dt / self.duration_sec;
            self.progress = (self.progress + step).clamp(0.0, 1.0);
            if self.progress >= 1.0 - 1e-6 {
                self.progress = 1.0;
                self.completed = true;
                self.is_being_revived = false;
                ReviveTickOutcome::Completed
            } else {
                ReviveTickOutcome::InProgress(self.progress)
            }
        } else {
            self.progress = (self.progress - self.decay_rate_per_sec * dt).max(0.0);
            if self.progress > 0.0 {
                ReviveTickOutcome::Paused(self.progress)
            } else {
                ReviveTickOutcome::Idle
            }
        }
    }
}

pub use crate::stats::ShieldArchetype;

/// Evaluates [`ShieldArchetype`] damage-edge effects (currently one-shot Nova detonation on depletion;
/// **UNVERIFIED** host stand-in).
pub fn shield_archetype_on_damage(
    archetype: &mut ShieldArchetype,
    prev_shield: f32,
    new_shield: f32,
) -> Option<(crate::stats::StatElement, f32, f32)> {
    archetype.try_trigger_nova(prev_shield, new_shield)
}

/// Notifies a [`ShieldArchetype`] after recharge so [`ShieldArchetype::Nova`] re-arms **only** upon full recharge
/// (**UNVERIFIED** host stand-in).
pub fn shield_archetype_on_recharge(
    archetype: &mut ShieldArchetype,
    current_shield: f32,
    max_shield: f32,
) -> bool {
    archetype.notify_shield_recharged(current_shield, max_shield)
}

#[cfg(test)]
mod health_gate_tests {
    use super::*;

    #[test]
    fn self_inflicted_damage_multiplier_halves_damage_and_bypasses_health_gate() {
        assert_eq!(SELF_INFLICTED_DAMAGE_MULT, 0.5);
        assert_eq!(scale_self_inflicted_damage(100.0), 50.0);
        assert_eq!(scale_self_inflicted_damage(0.0), 0.0);
        assert_eq!(scale_self_inflicted_damage(-25.0), 0.0);
        assert_eq!(scale_self_inflicted_damage(f32::NAN), 0.0);

        let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::default());
        let mut shield = 20.0_f32;
        let mut health = 100.0_f32;

        // 100 self-damage -> 50 effective: 20 absorbed by shield, 30 spills into health -> 70 HP.
        let ev1 = rt.apply_self_inflicted_damage(100.0, &mut shield, &mut health, 100.0);
        assert!(!ev1.entered_ffyl);
        assert_eq!(shield, 0.0);
        assert!((health - 70.0).abs() < 1e-5);
        assert!(!rt.health_gate().is_active());

        // 200 self-damage -> 100 effective: NOT AI-instigated, so it downs directly without health gate.
        let ev2 = rt.apply_self_inflicted_damage(200.0, &mut shield, &mut health, 100.0);
        assert!(ev2.entered_ffyl);
        assert_eq!(health, 0.0);
        assert_eq!(rt.phase(), DownPhase::Downed);
    }

    #[test]
    fn stage15_health_gate_clamps_lethal_ai_hit_holds_floor_for_2s_and_allows_down_after_expiry() {
        assert_eq!(HEALTH_GATE_THRESHOLD_FRAC, 0.5);
        assert_eq!(HEALTH_GATE_FLOOR_FRAC, 0.1);
        assert_eq!(HEALTH_GATE_DURATION_SEC, 2.0);

        let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::default());
        let mut shield = 50.0_f32;
        let mut health = 200.0_f32;
        let max_health = 200.0_f32;

        // Massive AI hit (1000 dmg) while health = 200 (>= 50% = 100):
        // Shield absorbs 50, remaining 950 crosses < 100 -> arms 2.0 s gate and clamps health to 10% (20 HP).
        let ev1 = rt.apply_ai_incoming_damage(1000.0, &mut shield, &mut health, max_health, false);
        assert!(!ev1.entered_ffyl);
        assert_eq!(rt.phase(), DownPhase::Alive);
        assert_eq!(shield, 0.0);
        assert!((health - 20.0).abs() < 1e-4, "health must clamp to 10% max (20.0), got {health}");
        assert!(rt.health_gate().is_active());
        assert!((rt.health_gate_remaining_sec() - 2.0).abs() < 1e-5);

        // Subsequent lethal AI hits at t = 0.5 s, 1.0 s, 1.5 s cannot drop health below 20 HP.
        for _ in 0..3 {
            rt.step(0.5);
            assert!(rt.health_gate().is_active());
            let ev = rt.apply_ai_incoming_damage(500.0, &mut shield, &mut health, max_health, false);
            assert!(!ev.entered_ffyl);
            assert_eq!(rt.phase(), DownPhase::Alive);
            assert!((health - 20.0).abs() < 1e-4);
        }

        // Advance past 2.0 s expiry (total 2.05 s): gate expires and health sits at 20 (< 50% cutoff).
        rt.step(0.55);
        assert!(!rt.health_gate().is_active());
        assert_eq!(rt.health_gate_remaining_sec(), 0.0);

        // Next AI hit must NOT re-arm the gate (pre-hit health 20 < 100) and downs player into FFYL.
        let ev_down = rt.apply_ai_incoming_damage(50.0, &mut shield, &mut health, max_health, false);
        assert!(ev_down.entered_ffyl);
        assert_eq!(health, 0.0);
        assert_eq!(rt.phase(), DownPhase::Downed);
    }

    #[test]
    fn stage15_health_gate_edge_cases_threshold_crossing_reheal_vehicle_and_low_max() {
        let mut gate = HealthGateTimer::new();

        // Hit that keeps health >= 50% (100 -> 60) does not arm the gate.
        let d1 = gate.apply_ai_health_damage(100.0, 100.0, 40.0, false);
        assert!((d1 - 40.0).abs() < 1e-5);
        assert!(!gate.is_active());

        // Non-lethal hit that crosses from >= 50% to < 50% (60 -> 45) arms the 2.0 s gate without clamping 15 dmg.
        let d2 = gate.apply_ai_health_damage(60.0, 100.0, 15.0, false);
        assert!((d2 - 15.0).abs() < 1e-5);
        assert!(gate.is_active());
        assert!((gate.remaining_sec() - 2.0).abs() < 1e-5);

        // Follow-up huge hit during window clamps 45 -> 10 (clamped damage = 35).
        let d3 = gate.apply_ai_health_damage(45.0, 100.0, 999.0, false);
        assert!((d3 - 35.0).abs() < 1e-5);

        // Expire timer, heal back to exact 50% threshold (50.0), and verify gate re-arms on lethal hit.
        gate.step(2.0);
        assert!(!gate.is_active());
        let d4 = gate.apply_ai_health_damage(50.0, 100.0, 200.0, false);
        assert!((d4 - 40.0).abs() < 1e-5, "50 HP - 10 HP floor = 40 clamped damage");
        assert!(gate.is_active());

        // Vehicle-mounted AI instigator bypasses Stage 15 completely even from full health.
        let mut vehicle_gate = HealthGateTimer::new();
        let dv = vehicle_gate.apply_ai_health_damage(100.0, 100.0, 250.0, true);
        assert!((dv - 250.0).abs() < 1e-5);
        assert!(!vehicle_gate.is_active());

        // cutoff_wide = 2.0 * 0.5 = 1.0 (NOT strictly > 1.0) must not arm Stage 15.
        let mut tiny_gate = HealthGateTimer::new();
        let dtiny = tiny_gate.apply_ai_health_damage(2.0, 2.0, 10.0, false);
        assert!((dtiny - 10.0).abs() < 1e-5);
        assert!(!tiny_gate.is_active());

        // Non-finite / non-positive inputs safely return 0.0 without arming.
        assert_eq!(tiny_gate.apply_ai_health_damage(100.0, 100.0, f32::NAN, false), 0.0);
        assert_eq!(tiny_gate.apply_ai_health_damage(100.0, 100.0, -5.0, false), 0.0);
        assert!(!tiny_gate.is_active());
    }

    #[test]
    fn host_play_down_round_robin_exits_start_at_exit_1_wrap_and_report_7pct_fee() {
        let exits = [
            RespawnExitPoint::new([100.0, 0.0, 50.0], Rotator::new(0, 0, 0)),
            RespawnExitPoint::new([200.0, 0.0, 50.0], Rotator::new(0, 16384, 0)),
            RespawnExitPoint::new([300.0, 0.0, 50.0], Rotator::new(0, 32768, 0)),
            RespawnExitPoint::new([400.0, 0.0, 50.0], Rotator::new(0, -16384, 0)),
        ];
        let mut cfg = HostPlayDownConfig::default();
        cfg.base_ffyl_duration_sec = 0.5;
        cfg.min_ffyl_duration_sec = 0.5;
        cfg.bleed_out_anim_sec = 0.25;
        cfg.respawn_hold_sec = 0.25;
        cfg.rerez_duration_sec = 0.0;

        // Include a non-finite exit to verify sanitization skips invalid entries cleanly.
        let mut with_bad = exits.to_vec();
        with_bad.push(RespawnExitPoint::new([f64::NAN, 0.0, 0.0], Rotator::default()));

        let mut rt = HostPlayDownRuntime::new(cfg).with_respawn_exit_points(with_bad);
        assert_eq!(rt.respawn_exit_points().len(), 4);
        // Per SLICE_GATE.md:123-127, initial spawn uses exit 0 so first respawn picks exit 1.
        assert_eq!(rt.next_respawn_exit_index(), 1);
        assert_eq!(rt.last_respawn_exit_index(), None);

        let expected_sequence = [1usize, 2, 3, 0, 1];
        let mut cash = 1000u32;
        for &expected_idx in &expected_sequence {
            rt.set_respawn_cash_before_fee(cash);
            let expected_fee = compute_new_u_fee(cash);
            let mut hp = 100.0_f32;
            assert!(rt.force_down(&mut hp).entered_ffyl);
            let ev = rt.step(1.5);
            let handoff = ev.respawn_handoff.expect("respawn handoff");
            assert_eq!(handoff.exit_point_index, expected_idx);
            assert_eq!(
                handoff.location,
                [
                    exits[expected_idx].location[0] as f32,
                    exits[expected_idx].location[1] as f32,
                    exits[expected_idx].location[2] as f32,
                ]
            );
            assert_eq!(handoff.rotation, exits[expected_idx].rotation);
            assert_eq!(handoff.respawn_fee, Some(i64::from(expected_fee)));
            assert_eq!(rt.last_respawn_exit_index(), Some(expected_idx));
            assert_eq!(rt.last_respawn_fee(), Some(expected_fee));
            assert_eq!(rt.last_respawn_remaining_cash(), Some(cash - expected_fee));

            let notice = rt.take_respawn_cost_notice().expect("cost notice");
            assert_eq!(notice.fee, expected_fee);
            assert_eq!(notice.remaining_cash, cash - expected_fee);
            cash = notice.remaining_cash;
        }

        // Single exit wraps cleanly at index 0.
        rt.set_respawn_exit_points([exits[0]]);
        assert_eq!(rt.next_respawn_exit_index(), 0);
        let mut hp = 100.0_f32;
        let _ = rt.force_down(&mut hp);
        let single_handoff = rt.step(1.5).respawn_handoff.expect("single exit handoff");
        assert_eq!(single_handoff.exit_point_index, 0);
        assert_eq!(single_handoff.location, [100.0, 0.0, 50.0]);

        // Clearing exit list reverts cleanly to fallback `set_respawn_station`.
        let fallback_loc = [999.0, -50.0, 25.0];
        rt.set_respawn_station(fallback_loc, Rotator::new(0, 8192, 0));
        rt.set_respawn_exit_points(std::iter::empty());
        let _ = rt.force_down(&mut hp);
        let fb_handoff = rt.step(1.5).respawn_handoff.expect("fallback handoff");
        assert_eq!(fb_handoff.exit_point_index, 0);
        assert_eq!(fb_handoff.location, [999.0, -50.0, 25.0]);
        assert_eq!(fb_handoff.rotation, Rotator::new(0, 8192, 0));
    }

    #[test]
    fn wave9_elemental_affliction_and_phaselock_screen_fx_descriptors_decay_and_sanitize() {
        let mut fb = CombatScreenFeedbackState::new();
        let initial = fb.screen_fx_state();
        assert!(!initial.is_active());
        assert_eq!(initial.time_sec, 0.0);
        for elem in ScreenFeedbackElement::ALL {
            assert_eq!(initial.channel(elem).intensity, 0.0);
            assert_eq!(initial.channel(elem).remaining_frac, 0.0);
        }
        assert!(!initial.phaselock.is_active());

        // Trigger all 4 elemental afflictions + Phaselock Siren pulse and verify active descriptors.
        for elem in ScreenFeedbackElement::ALL {
            fb.notify_elemental_affliction(elem, 0.85, None);
        }
        let (_v0, fx0) = fb.step_with_phaselock(0.05, 0.9, 0.8, false, true, Some(0.92));
        assert!(fx0.is_active());
        assert!(fx0.time_sec > 0.0 && fx0.time_sec.is_finite());
        for elem in ScreenFeedbackElement::ALL {
            let ch = fx0.channel(elem);
            assert!(ch.is_active(), "element {elem:?} must be active after notify");
            assert!(ch.intensity > 0.5 && ch.intensity <= 1.0);
            assert!(ch.remaining_frac > 0.8 && ch.remaining_frac <= 1.0);
        }
        assert!(fx0.phaselock.active);
        assert!(fx0.phaselock.is_active());
        assert!(fx0.phaselock.intensity >= PHASELOCK_ACTIVATION_FLOOR);
        assert!((fx0.phaselock.remaining_frac - 0.92).abs() < 1e-5);

        // Non-finite inputs must never poison timers or intensities.
        fb.notify_elemental_affliction(ScreenFeedbackElement::Fire, f32::NAN, Some(f32::INFINITY));
        fb.notify_elemental_affliction(ScreenFeedbackElement::Shock, -5.0, Some(-1.0));
        let (_vn, fxn) =
            fb.step_with_phaselock(f32::NAN, f32::NAN, f32::INFINITY, false, true, Some(f32::NAN));
        assert!(fxn.time_sec.is_finite());
        assert!(fxn.phaselock.intensity.is_finite());
        assert!(fxn.phaselock.pulse_wave.is_finite());

        // Deactivate Phaselock and step past all affliction + shimmer durations -> exact 0.0 decay.
        let (_v1, fx1) = fb.step_with_phaselock(0.10, 0.9, 0.8, false, false, None);
        assert!(!fx1.phaselock.active);
        assert!(fx1.phaselock.intensity < 1.0);
        let (_v2, fx_done) = fb.step_with_phaselock(4.0, 0.9, 0.8, false, false, None);
        assert!(!fx_done.is_active());
        for elem in ScreenFeedbackElement::ALL {
            assert_eq!(fx_done.channel(elem).intensity, 0.0);
            assert_eq!(fx_done.channel(elem).remaining_frac, 0.0);
            assert_eq!(fx_done.channel(elem).remaining_sec, 0.0);
        }
        assert_eq!(fx_done.phaselock, PhaselockEdgePulseState::inactive());

        // Entering FFYL suppresses active elemental + Phaselock descriptors immediately.
        fb.notify_elemental_affliction(ScreenFeedbackElement::Slag, 1.0, None);
        fb.set_phaselock_active(true, Some(0.5));
        assert!(fb.screen_fx_state().is_active());
        let (_v_ffyl, fx_ffyl) = fb.step_with_phaselock(0.016, 0.0, 0.0, true, true, Some(0.5));
        assert!(!fx_ffyl.is_active());
        assert_eq!(fx_ffyl, ElementalScreenFxState::inactive());
    }
}
