//! Owner: lane H4-MOVEMENT. The player mover: input to acceleration, the ground velocity step and braking, the
//! falling step, jump and landing, and a walking step with step-up, ramps, wall slides and a floor snap.
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-52-*`. Rules from
//! `docs/verification/NATIVE_PLAYER_MOVEMENT.md` (sections named on each item) and the live values of
//! `COLLISION_WALKING_VERIFICATION.md` (2026-10-21); nothing here was compared with a measured movement trace.
//!
//! **Where each rule comes from.**
//! - Read from native code or script (UNVERIFIED in the running game): the input direction (section 9), the ground
//!   velocity step and braking (section 4), the falling step's air control, start kick, sub-steps, fluid friction
//!   and terminal velocity (section 7), the jump (section 13), the landing test on `WalkableFloorZ` (section 7.5).
//! - **Host stand-ins**, because the game's walking step, floor finding and step-up were not read (section 20, "Not
//!   read yet"): how a walking move is split into moves along the floor, up a ramp (the move is turned along the
//!   ramp plane), over a step (up by `MaxStepHeight`, across, back down onto a walkable floor), and along a wall
//!   (the horizontal wall normal removed), and the floor snap after a walking move (down by up to `MaxStepHeight`
//!   onto a walkable floor, else falling). How the falling step integrates a sub-step's move (the new velocity times
//!   the sub-step) and that a landing drops the rest of the sub-step are stand-ins too. Each is our choice; none is
//!   claimed as the game's.
//! - Not here: sprint, crouch, the walk key, ladders, swimming, falling damage (the landing speed is reported, not
//!   applied), the eye-height easing and bob (section 15), moving bases, and pawn-to-pawn collision.
//!
//! **Determinism.** The state is `f64` and every step is a pure function of the state, the input, the time step and
//! the collision world: the same sequence gives the same bits (tests). Rotations are rotator units (`i32`).

use super::collide::{CollisionWorld, Hit, SKIN, Shape};
use super::geom::{V3, ZERO, add, along_plane, dot, horizontal, length, normalize, scale, sub};
use crate::placement::rotator_axes;
use ow_core::num::{atan_f64, sin_f64, tan_f64, trunc_i32_f64};
use ow_core::units::Rotator;

/// Crouched ground speed fraction (`CharacterClassDefinition.CrouchedPct`, `NATIVE_PLAYER_MOVEMENT.md`
/// sections 1, 3, 12; `220 uu/s` at `GroundSpeed = 440`; UNVERIFIED in the running game).
pub const CROUCHED_PCT: f64 = 0.5;
/// Crouched cylinder radius, uu (`Default__WillowPawn.CrouchRadius`, `NATIVE_PLAYER_MOVEMENT.md` sections 1, 12;
/// UNVERIFIED in the running game).
pub const CROUCH_RADIUS: f64 = 21.0;
/// Crouched cylinder half-height, uu (`Default__WillowPawn.CrouchHeight`, `NATIVE_PLAYER_MOVEMENT.md` sections 1, 12;
/// UNVERIFIED in the running game).
pub const CROUCH_HEIGHT: f64 = 50.0;
/// Crouched base eye height above cylinder centre, uu (`min(0.8 * CrouchHeight, CrouchHeight - 10) = 40`,
/// `NATIVE_PLAYER_MOVEMENT.md` section 12; standing Maya `BaseEyeHeight` is `70`; UNVERIFIED in the running game).
pub const CROUCH_BASE_EYE_HEIGHT: f64 = 40.0;
/// Linear eye-height easing rate per second (`min(1, dt * 10)`, `NATIVE_PLAYER_MOVEMENT.md` section 15;
/// UNVERIFIED in the running game).
pub const EYE_HEIGHT_EASE_RATE: f64 = 10.0;
/// Safe landing speed threshold, uu/s (`CharClass_Siren.MaxFallSpeed = 1500`, `NATIVE_PLAYER_MOVEMENT.md`
/// sections 1, 14; UNVERIFIED in the running game). Note: Borderlands 2 players take zero fall damage
/// (verified BL2 design rule); see [`LANDING_IMPACT_MIN_SPEED_UU_S`] for camera dip / SFX telemetry.
pub const MAX_FALL_SPEED_UU_S: f32 = 1500.0;
/// Minimum pre-landing downward speed (uu/s) that populates [`TickEvents::landing_impact_speed_uu_s`] and
/// [`Mover::landing_impact_speed_uu_s`] for camera landing dip and heavy footstep thud SFX.
/// Borderlands 2 has zero fall damage (verified BL2 design rule); threshold `120.0 uu/s` is `UNVERIFIED` host tuning.
pub const LANDING_IMPACT_MIN_SPEED_UU_S: f32 = 120.0;
/// Minimum surface normal Z treated as a non-walkable steep slope (`0.05 < n.z < walkable_floor_z`) for
/// downhill gravity sliding rather than a vertical wall or ceiling (host tuning, `UNVERIFIED`).
pub const STEEP_SLOPE_MIN_NORMAL_Z: f64 = 0.05;
/// Small vertical probe radius and half-height (uu) keeping [`Mover::smoothed_eye`] safely clear of
/// low ceilings and floors (host safety margin, `UNVERIFIED`).
pub const EYE_CLEARANCE_MARGIN_UU: f64 = 4.0;
/// Default camera walk-bob amplitude (`Default__WillowPawn.Bob = 0.005`, `NATIVE_PLAYER_MOVEMENT.md` sections 1, 15;
/// UNVERIFIED in the running game).
pub const WALK_BOB_AMPLITUDE: f32 = 0.005;
/// Horizontal ground speed threshold for active walk bob and footstep cadence, uu/s
/// (`NATIVE_PLAYER_MOVEMENT.md` section 15; UNVERIFIED in the running game).
pub const WALK_BOB_SPEED_THRESHOLD: f32 = 10.0;
/// Decay rate per second for `WalkBob` while airborne or slow (`1 - min(1, 8 * dt)`,
/// `NATIVE_PLAYER_MOVEMENT.md` section 15; UNVERIFIED in the running game).
pub const WALK_BOB_DECAY_RATE: f32 = 8.0;
/// Upward velocity cap for `WillowPawn.WeaponBob` vertical dip, uu/s (`NATIVE_PLAYER_MOVEMENT.md` section 16;
/// UNVERIFIED in the running game).
pub const WEAPON_BOB_RISE_CAP_UU_S: f32 = 300.0;

/// The pawn's movement numbers, uu and seconds.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementParams {
    /// The pawn's collision shape.
    pub shape: Shape,
    /// `MaxStepHeight`.
    pub max_step_height: f64,
    /// `WalkableFloorZ`: the least floor normal Z that is walkable.
    pub walkable_floor_z: f64,
    /// `GroundSpeed`.
    pub ground_speed: f64,
    /// `AccelRate`.
    pub accel_rate: f64,
    /// The pawn speed fraction (section 3): 1 for Maya running on the keyboard.
    pub speed_fraction: f64,
    /// The physics volume's `GroundFriction`.
    pub ground_friction: f64,
    /// Braking: friction factor 2, sub-steps of at most 0.03 s, stop below 10 uu/s (section 4).
    pub braking_friction_factor: f64,
    pub braking_substep: f64,
    pub stop_speed: f64,
    /// `JumpZ`.
    pub jump_z: f64,
    /// `AirControl` (the player's, `PlayerAirControl`).
    pub air_control: f64,
    /// `bLimitFallAccel`.
    pub limit_fall_accel: bool,
    /// The start kick's speed threshold, uu/s (section 7.1).
    pub air_kick_speed: f64,
    /// The pawn's gravity Z, uu/s squared.
    pub gravity_z: f64,
    /// The physics volume's `FluidFriction` and `TerminalVelocity`.
    pub fluid_friction: f64,
    pub terminal_velocity: f64,
    /// Falling sub-steps: at most this long, at most this many per tick (section 7.3).
    pub fall_substep: f64,
    pub max_fall_substeps: u32,
    /// `BaseEyeHeight`, above the shape's centre.
    pub base_eye_height: f64,
    /// `ViewPitchMin`, `ViewPitchMax` (rotator units).
    pub view_pitch_min: i32,
    pub view_pitch_max: i32,
}

impl MovementParams {
    /// Maya on the keyboard, running.
    ///
    /// Read in the running game (bl-sdk, 2026-10-21, one session, `COLLISION_WALKING_VERIFICATION.md`): cylinder
    /// radius 42 and half height 80, `MaxStepHeight` 35, `WalkableFloorZ` 0.70, `GroundSpeed` 440, `AccelRate` 2048,
    /// `AirControl` 0.11, `JumpZ` 630, gravity -500, `BaseEyeHeight` 70. These are live property reads, not measured
    /// motion.
    ///
    /// Cooked values or native constants, UNVERIFIED in the game (`NATIVE_PLAYER_MOVEMENT.md`): `GroundFriction` 8,
    /// `FluidFriction` 0.3, `TerminalVelocity` 4000 (section 1, `Default__PhysicsVolume`); braking factor 2, 0.03 s
    /// sub-steps, the 10 uu/s stop (section 4); the falling sub-steps of 0.05 s, at most 8, and the 10 uu/s kick
    /// (section 7); `bLimitFallAccel` true, `ViewPitchMin`/`Max` -16384/16383 and the speed fraction 1 (sections
    /// 1 and 3).
    pub fn maya() -> MovementParams {
        MovementParams {
            shape: Shape::Cylinder { radius: 42.0, half_height: 80.0 },
            max_step_height: 35.0,
            walkable_floor_z: 0.7,
            ground_speed: 440.0,
            accel_rate: 2048.0,
            speed_fraction: 1.0,
            ground_friction: 8.0,
            braking_friction_factor: 2.0,
            braking_substep: 0.03,
            stop_speed: 10.0,
            jump_z: 630.0,
            air_control: 0.11,
            limit_fall_accel: true,
            air_kick_speed: 10.0,
            gravity_z: -500.0,
            fluid_friction: 0.3,
            terminal_velocity: 4000.0,
            fall_substep: 0.05,
            max_fall_substeps: 8,
            base_eye_height: 70.0,
            view_pitch_min: -16384,
            view_pitch_max: 16383,
        }
    }
}

/// The physics mode.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Physics {
    Walking,
    Falling,
}

/// One tick's input.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MoveInput {
    /// Forward and strafe (right) input, each -1 to 1 (keyboard: -1, 0 or 1).
    pub forward: f64,
    pub strafe: f64,
    /// Jump pressed this tick.
    pub jump: bool,
    /// View turn this tick, rotator units.
    pub yaw: i32,
    pub pitch: i32,
}

impl MoveInput {
    pub fn new(forward: f64, strafe: f64, jump: bool, yaw: i32, pitch: i32) -> MoveInput {
        MoveInput { forward, strafe, jump, yaw, pitch }
    }
}

/// What happened in a tick, besides the new state.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TickEvents {
    /// The pawn landed this tick, at this Z velocity (negative: down).
    pub landed: Option<f64>,
    /// Pre-landing downward impact speed in uu/s (`(-prev_vel_z).max(0.0)` when `> LANDING_IMPACT_MIN_SPEED_UU_S`
    /// on the exact airborne-to-grounded transition, else `0.0`) for camera landing dip and footstep thud SFX.
    /// Zero health damage is applied (verified BL2 zero-fall-damage rule; threshold `120.0 uu/s` is `UNVERIFIED`).
    pub landing_impact_speed_uu_s: f32,
    /// The pawn left the ground this tick (a jump or a ledge).
    pub left_ground: bool,
    /// A walking step went up (uu climbed by step-ups this tick).
    pub stepped_up: f64,
    /// A trace started inside a brush this tick.
    pub start_solid: bool,
}

/// The pawn's movement state.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mover {
    pub params: MovementParams,
    /// The shape's centre, uu.
    pub location: V3,
    pub velocity: V3,
    pub physics: Physics,
    /// The view rotation (yaw drives the move; pitch only the view).
    pub view: Rotator,
    /// The floor's normal while walking.
    pub floor_normal: V3,
    /// The [`Brush::source`](super::collide::Brush::source) tag of the brush currently supporting the pawn while
    /// [`Physics::Walking`], or `None` when airborne (`Physics::Falling`) or when the floor hit carried no brush
    /// index. Enables per-surface footstep and decal classification in `PlayWorld` without guessing (`UNVERIFIED`).
    pub ground_source: Option<u32>,
    /// Pre-landing downward impact speed in uu/s recorded on the exact airborne-to-grounded landing tick when
    /// `(-prev_vel_z) > LANDING_IMPACT_MIN_SPEED_UU_S`, reset to `0.0` at the start of every step. Drives
    /// camera landing dip and heavy footstep thud SFX with zero fall damage (verified BL2 design rule;
    /// threshold `120.0 uu/s` is `UNVERIFIED`).
    pub landing_impact_speed_uu_s: f32,
    /// Whether the pawn is currently crouched (`21 x 50` cylinder, `0.5x` speed, `40 uu` base eye height).
    crouched: bool,
    /// Whether crouch is currently requested (held or toggled on).
    crouch_requested: bool,
    /// Smoothed eye height above the active shape's centre, uu (`NATIVE_PLAYER_MOVEMENT.md` section 15).
    eye_height: f64,
    /// Previous grounded centre Z (`OldLocationZ`) for stair eye-height smoothing (`NATIVE_PLAYER_MOVEMENT.md`
    /// section 15).
    old_location_z: Option<f64>,
    /// Active non-walkable steep-slope surface normal (`STEEP_SLOPE_MIN_NORMAL_Z < n.z < walkable_floor_z`)
    /// contacted while falling, for downhill gravity projection without uphill climb or jitter-sticking (`UNVERIFIED`).
    steep_slope_normal: Option<V3>,
}

/// How many moves one walking or falling move may be split into (hits handled), before the rest is dropped.
const MAX_MOVE_PARTS: u32 = 4;

/// How far [`Mover::lift_out_of_solid`] searches upward, uu: the pawn's full height.
pub const SPAWN_LIFT: f64 = 160.0;

impl Mover {
    /// A pawn at `location`, falling (it settles onto the floor below, if any), facing `view`.
    pub fn spawn(params: MovementParams, location: V3, view: Rotator) -> Mover {
        Mover {
            params,
            location,
            velocity: ZERO,
            physics: Physics::Falling,
            view,
            floor_normal: [0.0, 0.0, 1.0],
            ground_source: None,
            landing_impact_speed_uu_s: 0.0,
            crouched: false,
            crouch_requested: false,
            eye_height: params.base_eye_height,
            old_location_z: None,
            steep_slope_normal: None,
        }
    }

    /// Returns the [`Brush::source`](super::collide::Brush::source) of the grounded floor brush while walking,
    /// or `None` while airborne (`UNVERIFIED`).
    pub fn ground_source(&self) -> Option<u32> {
        (self.physics == Physics::Walking).then_some(self.ground_source).flatten()
    }

    /// Pre-landing downward impact speed in uu/s from the most recent step (`> LANDING_IMPACT_MIN_SPEED_UU_S`
    /// only on the exact airborne-to-grounded transition tick, else `0.0`). Zero fall damage is applied.
    pub fn landing_impact_speed_uu_s(&self) -> f32 {
        self.landing_impact_speed_uu_s
    }

    /// True while the pawn is airborne and sliding down a non-walkable steep slope
    /// (`STEEP_SLOPE_MIN_NORMAL_Z < n.z < walkable_floor_z`; `UNVERIFIED`).
    pub fn is_sliding_steep_slope(&self) -> bool {
        self.physics == Physics::Falling && self.steep_slope_normal.is_some()
    }

    /// The active non-walkable steep-slope normal while sliding downhill, if any (`UNVERIFIED`).
    pub fn steep_slope_normal(&self) -> Option<V3> {
        (self.physics == Physics::Falling).then_some(self.steep_slope_normal).flatten()
    }

    /// True while the pawn is crouched (`21 x 50` cylinder, `CROUCHED_PCT` ground speed, `CROUCH_BASE_EYE_HEIGHT`).
    pub fn is_crouched(&self) -> bool {
        self.crouched
    }

    /// True when crouch is currently requested.
    pub fn crouch_requested(&self) -> bool {
        self.crouch_requested
    }

    /// The collision shape active for the pawn's current stance (`21 x 50` crouched, `params.shape` standing).
    pub fn active_shape(&self) -> Shape {
        if self.crouched {
            Shape::Cylinder {
                radius: CROUCH_RADIUS,
                half_height: CROUCH_HEIGHT,
            }
        } else {
            self.params.shape
        }
    }

    /// Target base eye height above the active shape's centre (`40.0` crouched, `params.base_eye_height` standing).
    pub fn base_eye_height(&self) -> f64 {
        if self.crouched {
            CROUCH_BASE_EYE_HEIGHT
        } else {
            self.params.base_eye_height
        }
    }

    /// Current smoothed eye height above the active shape's centre, uu (`NATIVE_PLAYER_MOVEMENT.md` section 15).
    pub fn eye_height(&self) -> f32 {
        self.eye_height as f32
    }

    /// The view location with stance and stair eye-height smoothing applied (`location + (0, 0, eye_height)`).
    pub fn smoothed_eye(&self) -> V3 {
        add(self.location, [0.0, 0.0, self.eye_height])
    }

    /// Snaps the smoothed eye height back to [`Self::base_eye_height`] and clears `OldLocationZ` (for teleports
    /// and respawns so stair smoothing does not offset across a jump in location).
    pub fn reset_eye_height(&mut self) {
        self.eye_height = self.base_eye_height();
        self.old_location_z = None;
    }

    /// True if the standing collision shape (`42 x 80` cylinder for Maya) fits with the pawn's feet kept in place,
    /// sweeping upward against `world` so low ceilings and overhead pipes block uncrouching cleanly
    /// (`NATIVE_PLAYER_MOVEMENT.md` section 12; upward sweep safety check is `UNVERIFIED` in the running game).
    pub fn has_stand_clearance(&self, world: &CollisionWorld) -> bool {
        if !self.crouched {
            return true;
        }
        let delta_h = (self.params.shape.half_height() - CROUCH_HEIGHT).max(0.0);
        let stand_centre = add(self.location, [0.0, 0.0, delta_h]);
        if delta_h > 0.0 {
            let head_sweep_shape = match self.params.shape {
                Shape::Cylinder { radius, .. } => Shape::Cylinder {
                    radius,
                    half_height: CROUCH_HEIGHT,
                },
                Shape::Capsule { radius, .. } => Shape::Capsule {
                    radius,
                    half_height: CROUCH_HEIGHT,
                },
            };
            let sweep_end = add(self.location, [0.0, 0.0, 2.0 * delta_h]);
            let up = world.trace(&head_sweep_shape, self.location, sweep_end);
            if up.start_solid || up.blocked() {
                return false;
            }
        }
        !world.trace(&self.params.shape, stand_centre, stand_centre).start_solid
    }

    /// Updates crouch intent, entering crouch on the ground or standing up when `has_stand_clearance` allows
    /// (`NATIVE_PLAYER_MOVEMENT.md` section 12; UNVERIFIED in the running game).
    pub fn set_crouch_requested(&mut self, requested: bool, has_stand_clearance: bool) {
        self.crouch_requested = requested;
        if requested {
            if !self.crouched && self.physics == Physics::Walking {
                self.enter_crouch();
            }
        } else if self.crouched && has_stand_clearance {
            self.exit_crouch();
        }
    }

    fn enter_crouch(&mut self) {
        let delta_h = (self.params.shape.half_height() - CROUCH_HEIGHT).max(0.0);
        self.crouched = true;
        self.location[2] -= delta_h;
        // Keep the world eye height continuous across the centre drop; eased toward 40 uu on subsequent ticks.
        self.eye_height += delta_h;
        self.old_location_z = Some(self.location[2]);
    }

    fn exit_crouch(&mut self) {
        let delta_h = (self.params.shape.half_height() - CROUCH_HEIGHT).max(0.0);
        self.crouched = false;
        self.location[2] += delta_h;
        // Keep the world eye height continuous across the centre rise; eased toward 70 uu on subsequent ticks.
        self.eye_height -= delta_h;
        self.old_location_z = Some(self.location[2]);
    }

    /// Section 15: shifts `EyeHeight` by `-delta_z` across grounded vertical changes (`OldLocationZ` stair
    /// smoothing), eases linearly toward `BaseEyeHeight` at `min(1, dt * 10)`, clamps to
    /// `[-0.5 * half_height, half_height + MaxStepHeight]`, and probes `world` vertically so the smoothed
    /// eye never clips through a low ceiling or floor (`UNVERIFIED` in the running game).
    fn update_eye_height(&mut self, world: &CollisionWorld, dt: f64) {
        let target = self.base_eye_height();
        if self.physics == Physics::Walking {
            if let Some(prev_z) = self.old_location_z {
                let delta_z = self.location[2] - prev_z;
                self.eye_height -= delta_z;
            }
            self.old_location_z = Some(self.location[2]);
        } else {
            self.old_location_z = None;
        }
        let alpha = (dt * EYE_HEIGHT_EASE_RATE).min(1.0);
        self.eye_height += (target - self.eye_height) * alpha;
        let half_h = self.active_shape().half_height();
        let min_eye = -0.5 * half_h;
        let max_eye = half_h + self.params.max_step_height;
        self.eye_height = self.eye_height.clamp(min_eye, max_eye);

        // World-geometry ceiling/floor clearance clamp so crouch-under-pipe or stair transitions never
        // push the smoothed camera eye into a solid brush (`UNVERIFIED` host safety margin).
        let eye_probe = Shape::Cylinder {
            radius: EYE_CLEARANCE_MARGIN_UU,
            half_height: EYE_CLEARANCE_MARGIN_UU,
        };
        if self.eye_height > 0.0 {
            let hit = world.trace(
                &eye_probe,
                self.location,
                add(self.location, [0.0, 0.0, self.eye_height]),
            );
            if hit.blocked() && !hit.start_solid {
                self.eye_height = self.eye_height.min(hit.end[2] - self.location[2]);
            }
        } else if self.eye_height < 0.0 {
            let hit = world.trace(
                &eye_probe,
                self.location,
                add(self.location, [0.0, 0.0, self.eye_height]),
            );
            if hit.blocked() && !hit.start_solid {
                self.eye_height = self.eye_height.max(hit.end[2] - self.location[2]);
            }
        }
    }

    /// Lifts a pawn that starts inside a brush to the first free height up to [`SPAWN_LIFT`] uu above, in 1 uu steps,
    /// and returns how far it was lifted (`None`: no free height there, the pawn is left where it was). A **host
    /// stand-in**: how the game places a pawn at a player start (its spot search) was not read. Sanctuary's start is
    /// exactly half the cylinder's height above the floor under it, so the cylinder touches the floor, which the
    /// sweep counts as inside: the walk lifts it 1 uu.
    pub fn lift_out_of_solid(&mut self, world: &CollisionWorld) -> Option<f64> {
        let shape = self.active_shape();
        let mut lift = 0.0;
        while lift <= SPAWN_LIFT {
            let at = add(self.location, [0.0, 0.0, lift]);
            if !world.trace(&shape, at, at).start_solid {
                self.location = at;
                return Some(lift);
            }
            lift += 1.0;
        }
        None
    }

    /// The view location: the centre plus `BaseEyeHeight` (section 17 without bob and eye-height easing).
    pub fn eye(&self) -> V3 {
        add(self.location, [0.0, 0.0, self.params.base_eye_height])
    }

    /// Advances by `dt` seconds with crouch and sprint cancellation semantics (`NATIVE_PLAYER_MOVEMENT.md`
    /// sections 10, 12, 13, 15; UNVERIFIED in the running game):
    /// - Sprint cancels crouch when `42 x 80` standing clearance is available.
    /// - Pressing jump while crouched stands up first (when standing clearance allows) instead of launching.
    /// - Uncrouching waits until `42 x 80` standing clearance is available.
    pub fn step_with_crouch(
        &mut self,
        world: &CollisionWorld,
        input: &MoveInput,
        crouch_requested: bool,
        sprint_requested: bool,
        dt: f64,
    ) -> TickEvents {
        if !(dt > 0.0 && dt.is_finite()) {
            self.landing_impact_speed_uu_s = 0.0;
            return TickEvents::default();
        }
        let was_crouched = self.crouched;
        let jump_from_crouch = was_crouched && input.jump && self.physics == Physics::Walking;
        let effective_crouch = if sprint_requested || jump_from_crouch {
            false
        } else {
            crouch_requested
        };
        let clear = self.has_stand_clearance(world);
        self.set_crouch_requested(effective_crouch, clear);

        let mut step_input = *input;
        if was_crouched && input.jump {
            // Section 12-13: a jump press while crouched only stands up first (or stays blocked under a ceiling).
            step_input.jump = false;
        }
        self.tick(world, &step_input, dt)
    }

    /// Advances by `dt` seconds.
    pub fn tick(&mut self, world: &CollisionWorld, input: &MoveInput, dt: f64) -> TickEvents {
        let mut events = TickEvents::default();
        self.landing_impact_speed_uu_s = 0.0;
        if !(dt > 0.0 && dt.is_finite()) {
            return events;
        }
        self.look(input);
        let accel = self.acceleration(input);
        if input.jump && self.physics == Physics::Walking {
            if self.crouched {
                // Section 12-13: a jump press while crouched clears crouch and stands up if clear, without launching.
                self.crouch_requested = false;
                if self.has_stand_clearance(world) {
                    self.exit_crouch();
                }
            } else {
                // Section 13: walking, Z velocity becomes JumpZ and physics falling.
                self.velocity[2] = self.params.jump_z;
                self.physics = Physics::Falling;
                self.ground_source = None;
                self.steep_slope_normal = None;
                events.left_ground = true;
            }
        } else if self.crouched && !self.crouch_requested && self.has_stand_clearance(world) {
            // Stand up automatically once overhead clearance returns after crouch was released.
            self.exit_crouch();
        }
        match self.physics {
            Physics::Walking => {
                self.steep_slope_normal = None;
                self.walk(world, accel, dt, &mut events);
            }
            Physics::Falling => self.fall(world, accel, dt, &mut events),
        }
        self.update_eye_height(world, dt);
        events
    }

    fn look(&mut self, input: &MoveInput) {
        let yaw = self.view.yaw.wrapping_add(input.yaw);
        let pitch = self
            .view
            .pitch
            .saturating_add(input.pitch)
            .clamp(self.params.view_pitch_min, self.params.view_pitch_max);
        // Yaw wraps into one signed turn (`frame::normalize_axis`).
        self.view = Rotator::new(pitch, crate::placement::normalize_axis(yaw), self.view.roll);
    }

    /// Section 9: (forward input x the yaw-only forward vector) + (strafe input x its right vector), Z zeroed,
    /// normalised, times `AccelRate`.
    fn acceleration(&self, input: &MoveInput) -> V3 {
        let axes = rotator_axes(Rotator::new(0, self.view.yaw, 0));
        let dir = add(scale(axes[0], input.forward), scale(axes[1], input.strafe));
        match normalize(horizontal(dir)) {
            Some(d) => scale(d, self.params.accel_rate),
            None => ZERO,
        }
    }

    /// Section 4: the ground velocity step (with input) or braking (without).
    fn ground_velocity(&mut self, accel: V3, dt: f64) {
        let p = self.params;
        let f = if self.crouched {
            p.speed_fraction * CROUCHED_PCT
        } else {
            p.speed_fraction
        };
        let max_accel = p.accel_rate * f;
        let max_speed = p.ground_speed * f;
        let mut v = horizontal(self.velocity);
        match normalize(accel) {
            Some(dir) => {
                let a = scale(dir, max_accel);
                let speed = length(v);
                // V = V - (V - Dir |V|) dt Friction.
                v = sub(v, scale(sub(v, scale(dir, speed)), dt * p.ground_friction));
                v = add(v, scale(a, dt));
                let s = length(v);
                if s > max_speed {
                    v = scale(v, max_speed / s);
                }
            }
            None => {
                let start = v;
                let mut remaining = dt;
                let mut sum = ZERO;
                let mut forward_time = 0.0;
                while remaining > 0.0 {
                    let sub_dt = remaining.min(p.braking_substep);
                    v = sub(v, scale(v, p.braking_friction_factor * sub_dt * p.ground_friction));
                    if dot(v, start) > 0.0 {
                        sum = add(sum, scale(v, sub_dt));
                        forward_time += sub_dt;
                    }
                    remaining -= sub_dt;
                }
                v = if forward_time > 0.0 { scale(sum, 1.0 / forward_time) } else { ZERO };
                if dot(v, start) <= 0.0 || length(v) < p.stop_speed {
                    v = ZERO;
                }
            }
        }
        self.velocity = v;
    }

    fn walk(&mut self, world: &CollisionWorld, accel: V3, dt: f64, events: &mut TickEvents) {
        self.ground_velocity(accel, dt);
        let delta = scale(self.velocity, dt);
        let walls = self.move_along_floor(world, delta, events);
        // The velocity loses what pushed into the walls the move slid along (stand-in).
        for n in walls {
            let into = dot(self.velocity, n);
            if into < 0.0 {
                self.velocity = sub(self.velocity, scale(n, into));
            }
        }
        self.find_floor(world, events);
    }

    /// The walking move (stand-in, module documentation). Returns the horizontal wall normals it slid along.
    fn move_along_floor(&mut self, world: &CollisionWorld, delta: V3, events: &mut TickEvents) -> Vec<V3> {
        let p = self.params;
        let shape = self.active_shape();
        let mut remaining = delta;
        let mut walls: Vec<V3> = Vec::new();
        let mut stepped = false;
        let mut zero_progress_ramps = 0u32;
        for _ in 0..MAX_MOVE_PARTS {
            if length(remaining) < 1e-9 {
                break;
            }
            let hit = world.trace(&shape, self.location, add(self.location, remaining));
            events.start_solid |= hit.start_solid;
            self.location = hit.end;
            if !hit.blocked() {
                break;
            }
            let left = scale(remaining, 1.0 - hit.fraction);
            if hit.normal[2] >= p.walkable_floor_z {
                if hit.fraction > 1e-6 {
                    zero_progress_ramps = 0;
                } else {
                    zero_progress_ramps += 1;
                }
                // A walkable ramp ahead: redirect along its plane. If repeated zero-fraction hits
                // stall against a thin rug/carpet or terrain triangle crease, fall through to
                // `step_up` instead of exhausting `MAX_MOVE_PARTS` with zero horizontal progress.
                if zero_progress_ramps <= 1 {
                    let h = horizontal(left);
                    let rise = -(hit.normal[0] * h[0] + hit.normal[1] * h[1]) / hit.normal[2];
                    remaining = [h[0], h[1], rise];
                    continue;
                }
            }
            if !stepped {
                stepped = true;
                if let Some(climb) = self.step_up(world, horizontal(left), events) {
                    events.stepped_up += climb;
                    // The step took the whole horizontal rest of the move.
                    remaining = ZERO;
                    continue;
                }
            }
            // A wall: slide along it, horizontally.
            let Some(n) = normalize(horizontal(hit.normal)) else {
                break;
            };
            let mut slide = horizontal(along_plane(left, n));
            for w in &walls {
                // A slide back into an earlier wall: a corner, stop.
                if dot(slide, *w) < -1e-9 {
                    slide = ZERO;
                }
            }
            walls.push(n);
            remaining = slide;
        }
        walls
    }

    /// Up by `MaxStepHeight`, across by `across`, back down onto a walkable floor (stand-in). Returns how far up the
    /// pawn ended, or `None` (nothing moved) when the step does not land on a walkable floor or makes no progress. A
    /// down trace that finds no floor is no step: the pawn would otherwise be carried over the obstacle and off a
    /// ledge beyond it (review r1 of PR #349).
    pub(super) fn step_up(&mut self, world: &CollisionWorld, across: V3, events: &mut TickEvents) -> Option<f64> {
        let p = self.params;
        let shape = self.active_shape();
        let start = self.location;
        if let Some((pos, floor_n, floor_src, climb)) =
            Self::try_step_up_height(world, &shape, p, start, across, p.max_step_height, events)
        {
            self.location = pos;
            self.floor_normal = floor_n;
            self.ground_source = floor_src;
            return Some(climb);
        }
        None
    }

    fn hit_source(world: &CollisionWorld, hit: &Hit) -> Option<u32> {
        hit.brush
            .and_then(|idx| usize::try_from(idx).ok())
            .and_then(|idx| world.brushes().get(idx))
            .map(|b| b.source)
    }

    fn try_step_up_height(
        world: &CollisionWorld,
        shape: &Shape,
        p: MovementParams,
        start: V3,
        across: V3,
        step_height: f64,
        events: &mut TickEvents,
    ) -> Option<(V3, V3, Option<u32>, f64)> {
        let mut up = world.trace(shape, start, add(start, [0.0, 0.0, step_height]));
        events.start_solid |= up.start_solid;
        let mut lifted = up.end[2] - start[2];
        let mut backed_off = false;

        // A tilted floor panel / ramp lip (e.g. `Prop_Panels.HullPanel` tilted 4 deg) has a thin
        // front edge whose normal points slightly downward (`-0.5 < n.z < 0.0`). When flush
        // against that lip, tracing straight up immediately hits the bevel at `t = 0` (`lifted = 0`)
        // and blocks walking unless the player jumps. Back off a few uu along the bevel's horizontal
        // normal before lifting, then sweep forward past `start + across` (preserving wall/ceiling
        // refusal because real ceilings have `n.z <= -0.5` and walls still block `over`/`down`;
        // UNVERIFIED host tuning).
        if up.blocked() && up.normal[2] < 0.0 && up.normal[2] > -0.5 && lifted < step_height - SKIN {
            let horiz_vec = horizontal(up.normal);
            let horiz_len = length(horiz_vec);
            if let Some(horiz_n) = normalize(horiz_vec) {
                let backoff = (step_height * (-up.normal[2]) / horiz_len.max(1e-6) + 2.0 * SKIN)
                    .clamp(2.0 * SKIN, 12.0);
                let back = world.trace(shape, start, add(start, scale(horiz_n, backoff)));
                if !back.start_solid {
                    let up_back = world.trace(shape, back.end, add(back.end, [0.0, 0.0, step_height]));
                    let lifted_back = up_back.end[2] - start[2];
                    if !up_back.start_solid && lifted_back > lifted + SKIN {
                        up = up_back;
                        lifted = lifted_back;
                        backed_off = true;
                    }
                }
            }
        }

        if lifted <= SKIN {
            return None;
        }
        let over_target = [start[0] + across[0], start[1] + across[1], up.end[2]];
        let over = world.trace(shape, up.end, over_target);
        events.start_solid |= over.start_solid;
        let net_horiz = horizontal(sub(over.end, start));
        if length(net_horiz) < 0.5 * length(across).min(1.0)
            || (backed_off && dot(net_horiz, across) <= 0.0)
        {
            return None;
        }
        let down = world.trace(shape, over.end, sub(over.end, [0.0, 0.0, lifted + 2.0 * SKIN]));
        events.start_solid |= down.start_solid;
        if down.start_solid || !down.blocked() {
            return None;
        }
        if down.normal[2] < p.walkable_floor_z {
            // When accelerating from rest (`|across| < 8 uu`), a single 60 Hz sub-step (`~0.57 uu`)
            // can land on the thin beveled nosing/wrinkle of a step or rug (e.g. a 2-4 uu carpet
            // fold with `n.z < 0.70`) even though a flat walkable floor lies immediately past it,
            // zeroing velocity and trapping the pawn at `v = 0`. Probe up to `STEP_BEVEL_PROBE_UU`
            // ahead at the lifted height: accept the step only when a genuine walkable floor sits
            // immediately beyond the bevel (preserving ledge, wall, and steep-ramp refusal;
            // UNVERIFIED host tuning).
            const STEP_BEVEL_PROBE_UU: f64 = 8.0;
            let across_len = length(across);
            let Some(dir) = normalize(across) else {
                return None;
            };
            if across_len >= STEP_BEVEL_PROBE_UU {
                return None;
            }
            let probe_target = [
                start[0] + dir[0] * STEP_BEVEL_PROBE_UU,
                start[1] + dir[1] * STEP_BEVEL_PROBE_UU,
                up.end[2],
            ];
            let probe_over = world.trace(shape, up.end, probe_target);
            if probe_over.start_solid
                || length(horizontal(sub(probe_over.end, start))) < across_len + 1.0
            {
                return None;
            }
            let probe_down = world.trace(
                shape,
                probe_over.end,
                sub(probe_over.end, [0.0, 0.0, lifted + 2.0 * SKIN]),
            );
            if probe_down.start_solid
                || !probe_down.blocked()
                || probe_down.normal[2] < p.walkable_floor_z
            {
                return None;
            }
            let target_z = down.end[2].max(probe_down.end[2]);
            let stepped_pos = [over.end[0], over.end[1], target_z];
            if world.trace(shape, stepped_pos, stepped_pos).start_solid {
                return None;
            }
            return Some((stepped_pos, probe_down.normal, Self::hit_source(world, &probe_down), target_z - start[2]));
        }
        Some((down.end, down.normal, Self::hit_source(world, &down), down.end[2] - start[2]))
    }

    /// After a walking move: down by up to `MaxStepHeight` onto a walkable floor, else falling (stand-in).
    fn find_floor(&mut self, world: &CollisionWorld, events: &mut TickEvents) {
        let p = self.params;
        let shape = self.active_shape();
        let probe = p.max_step_height + 2.0 * SKIN;
        let down: Hit = world.trace(&shape, self.location, sub(self.location, [0.0, 0.0, probe]));
        events.start_solid |= down.start_solid;
        if down.blocked() && down.normal[2] >= p.walkable_floor_z {
            self.location = down.end;
            self.floor_normal = down.normal;
            self.ground_source = Self::hit_source(world, &down);
            self.velocity[2] = 0.0;
            self.steep_slope_normal = None;
        } else {
            self.physics = Physics::Falling;
            self.ground_source = None;
            self.velocity[2] = 0.0;
            self.steep_slope_normal = (down.blocked()
                && !down.start_solid
                && down.fraction * probe <= 4.0 * SKIN
                && is_steep_slope(down.normal, p.walkable_floor_z))
            .then_some(down.normal);
            events.left_ground = true;
        }
    }

    /// Section 7: the falling step. Steps 1 and 2 (the air-control limit with its start kick, and the low-air-control
    /// speed cap) are worked out once per tick, from the frame's `dt` and the horizontal speed at the tick's start, as
    /// the record orders them before the sub-steps of step 3.
    ///
    /// When contacting a non-walkable steep slope (`STEEP_SLOPE_MIN_NORMAL_Z < n.z < walkable_floor_z`), uphill
    /// air-control acceleration is stripped and gravity is projected smoothly along the downhill slope tangent
    /// `down - n * dot(down, n)` so the pawn slides downhill without jitter-sticking or climbing steep cliffs
    /// (`UNVERIFIED` host tuning).
    fn fall(&mut self, world: &CollisionWorld, accel: V3, dt: f64, events: &mut TickEvents) {
        let p = self.params;
        let mut a_horiz = horizontal(accel);
        let old_h = length(horizontal(self.velocity));
        if p.limit_fall_accel {
            let mut limit = p.accel_rate * p.air_control;
            if old_h < p.air_kick_speed && p.air_control > 0.0 {
                limit += (p.air_kick_speed - old_h) / dt;
            }
            let m = length(a_horiz);
            if m > limit {
                a_horiz = scale(a_horiz, limit / m);
            }
        }
        let cap_horizontal = p.air_control <= 0.05 && old_h >= p.ground_speed;
        let shape = self.active_shape();
        let mut remaining = dt;
        let mut steps = 0u32;
        while remaining > 0.0 && steps < p.max_fall_substeps {
            steps = steps.saturating_add(1);
            let sub_dt = remaining.min(p.fall_substep);
            remaining -= sub_dt;

            // Confirm live contact with any previously hit steep slope (handles curved slopes and drop-offs).
            if let Some(prev_n) = self.steep_slope_normal {
                let probe = world.trace(&shape, self.location, sub(self.location, scale(prev_n, 4.0 * SKIN)));
                if probe.blocked() && !probe.start_solid && is_steep_slope(probe.normal, p.walkable_floor_z) {
                    self.steep_slope_normal = Some(probe.normal);
                } else {
                    self.steep_slope_normal = None;
                }
            }

            let mut sub_a = a_horiz;
            if let Some(slope_n) = self.steep_slope_normal {
                // Suppress uphill horizontal air-control/air-kick acceleration pushing into the steep slope.
                if let Some(h_n) = normalize(horizontal(slope_n)) {
                    let into_h = dot(sub_a, h_n);
                    if into_h < 0.0 {
                        sub_a = sub(sub_a, scale(h_n, into_h));
                    }
                }
                // When resting or sliding along the steep slope (not separating away from it), project
                // gravity smoothly along the downhill tangent `down - n * dot(down, n)`.
                if dot(self.velocity, slope_n) <= 1e-3 && p.gravity_z < 0.0 {
                    let slide_dir = steep_slope_slide_dir(slope_n);
                    sub_a = add(sub_a, scale(slide_dir, -p.gravity_z));
                } else {
                    sub_a[2] += p.gravity_z;
                }
            } else {
                sub_a[2] += p.gravity_z;
            }

            self.velocity = add(scale(self.velocity, 1.0 - p.fluid_friction * sub_dt), scale(sub_a, sub_dt));
            if let Some(slope_n) = self.steep_slope_normal {
                self.velocity = project_steep_slope_vector(self.velocity, slope_n);
            }
            // Section 7.2: at low air control, horizontal speed already at GroundSpeed may not grow.
            if cap_horizontal {
                let h = horizontal(self.velocity);
                let s = length(h);
                if s > old_h {
                    let k = old_h / s;
                    self.velocity = [h[0] * k, h[1] * k, self.velocity[2]];
                }
            }
            let landed = self.fall_move(world, scale(self.velocity, sub_dt), events);
            let speed = length(self.velocity);
            if speed > p.terminal_velocity {
                self.velocity = scale(self.velocity, p.terminal_velocity / speed);
            }
            if landed {
                break;
            }
        }
    }

    /// One falling sub-step's move; true when it landed.
    fn fall_move(&mut self, world: &CollisionWorld, delta: V3, events: &mut TickEvents) -> bool {
        let p = self.params;
        let shape = self.active_shape();
        let mut remaining = delta;
        for _ in 0..MAX_MOVE_PARTS {
            if length(remaining) < 1e-9 {
                break;
            }
            let hit = world.trace(&shape, self.location, add(self.location, remaining));
            events.start_solid |= hit.start_solid;
            self.location = hit.end;
            if !hit.blocked() {
                break;
            }
            if hit.normal[2] >= p.walkable_floor_z {
                // Section 7.5: a walkable surface lands the pawn.
                // Borderlands 2 has zero fall damage (verified design rule); record pre-landing downward
                // impact speed above `LANDING_IMPACT_MIN_SPEED_UU_S` for camera dip + footstep thud SFX only.
                let prev_vel_z = self.velocity[2];
                events.landed = Some(prev_vel_z);
                if prev_vel_z.is_finite() {
                    let impact_speed = ((-prev_vel_z).max(0.0)) as f32;
                    if impact_speed > LANDING_IMPACT_MIN_SPEED_UU_S {
                        events.landing_impact_speed_uu_s = impact_speed;
                        self.landing_impact_speed_uu_s = impact_speed;
                    }
                }
                self.physics = Physics::Walking;
                self.floor_normal = hit.normal;
                self.ground_source = Self::hit_source(world, &hit);
                self.steep_slope_normal = None;
                self.velocity[2] = 0.0;
                return true;
            }
            let n = hit.normal;
            let left = scale(remaining, 1.0 - hit.fraction);
            if is_steep_slope(n, p.walkable_floor_z) {
                // Non-walkable steep slope (`0.05 < n.z < walkable_floor_z`): strip uphill climb component
                // and slide along the downhill slope plane instead of sticking or boosting upward (`UNVERIFIED`).
                self.steep_slope_normal = Some(n);
                remaining = project_steep_slope_vector(left, n);
                self.velocity = project_steep_slope_vector(self.velocity, n);
            } else {
                // Vertical wall or ceiling: slide along the surface and continue.
                remaining = along_plane(left, n);
                let into = dot(self.velocity, n);
                if into < 0.0 {
                    self.velocity = sub(self.velocity, scale(n, into));
                }
            }
        }
        false
    }
}

/// True when `normal` is a non-walkable steep slope (`STEEP_SLOPE_MIN_NORMAL_Z < n.z < walkable_floor_z`),
/// steeper than walkable ground (~45.6 deg for Maya) but not a vertical wall or ceiling.
fn is_steep_slope(normal: V3, walkable_floor_z: f64) -> bool {
    normal[2] > STEEP_SLOPE_MIN_NORMAL_Z && normal[2] < walkable_floor_z
}

/// Projects downward unit vector `(0, 0, -1)` onto the steep slope plane of unit `normal`:
/// `slide_dir = down - normal * dot(down, normal)`, pointing strictly downhill along the slope.
fn steep_slope_slide_dir(normal: V3) -> V3 {
    let down = [0.0, 0.0, -1.0];
    sub(down, scale(normal, dot(down, normal)))
}

/// Strips any horizontal component pushing uphill into a steep slope `normal`, then projects onto the
/// slope plane if still moving into it (prevents horizontal velocity from converting into upward cliff climb).
fn project_steep_slope_vector(v: V3, normal: V3) -> V3 {
    let mut out = v;
    if let Some(h_n) = normalize(horizontal(normal)) {
        let into_h = dot(horizontal(out), h_n);
        if into_h < 0.0 {
            out = sub(out, scale(h_n, into_h));
        }
    }
    let into = dot(out, normal);
    if into < 0.0 {
        out = sub(out, scale(normal, into));
    }
    out
}

/// Native falling damage formula (`Pawn.TakeFallingDamage` + `WillowPawn.GetFallingDamageScale`,
/// `NATIVE_PLAYER_MOVEMENT.md` section 14; UNVERIFIED in the running game).
///
/// **Important BL2 ground truth:** Borderlands 2 players take **zero fall damage** (verified BL2 design
/// feature). [`Mover`] never applies health damage on landing and instead emits
/// [`TickEvents::landing_impact_speed_uu_s`] / [`Mover::landing_impact_speed_uu_s`] for camera landing dip
/// and footstep thud SFX. This helper is retained only for historical UE3 formula reference/compatibility.
///
/// Returns `0.0` when `landing_vz_uu_s >= -MAX_FALL_SPEED_UU_S` (`-1500 uu/s`); otherwise returns
/// `-((landing_vz_uu_s + 1500.0) / 1500.0) * (max_health * 0.1)` (`10%` of `max_health` at `-3000 uu/s`,
/// `16.67%` at terminal velocity `-4000 uu/s`).
pub fn compute_fall_damage(landing_vz_uu_s: f32, max_health: f32) -> f32 {
    if !landing_vz_uu_s.is_finite() || !max_health.is_finite() || max_health <= 0.0 {
        return 0.0;
    }
    if landing_vz_uu_s >= -MAX_FALL_SPEED_UU_S {
        return 0.0;
    }
    -((landing_vz_uu_s + MAX_FALL_SPEED_UU_S) / MAX_FALL_SPEED_UU_S) * (max_health * 0.1)
}

/// Camera `WalkBob`, `BobTime` footstep cadence, and `WillowPawn.WeaponBob` state
/// (`NATIVE_PLAYER_MOVEMENT.md` sections 15-16; UNVERIFIED in the running game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalkBobState {
    pub bob_time: f32,
    pub last_step_bucket: i32,
    /// Local-space camera walk bob `[forward, right, up]` in uu (`[0]` forward = 0, `[1]` right = horiz,
    /// `[2]` up = vert).
    pub walk_bob_local: [f32; 3],
}

impl Default for WalkBobState {
    fn default() -> Self {
        Self::new()
    }
}

impl WalkBobState {
    /// Initial resting walk-bob state (`bob_time = 0.0`, `walk_bob_local = [0, 0, 0]`).
    pub fn new() -> Self {
        Self {
            bob_time: 0.0,
            last_step_bucket: Self::step_bucket(0.0),
            walk_bob_local: [0.0; 3],
        }
    }

    fn step_bucket(bob_time: f32) -> i32 {
        let phase =
            f64::from(bob_time) * 9.0 / std::f64::consts::PI + std::f64::consts::FRAC_PI_2;
        trunc_i32_f64(phase.floor())
    }

    /// Advances `bob_time` and `walk_bob_local` by `dt` seconds (`NATIVE_PLAYER_MOVEMENT.md` section 15).
    ///
    /// Returns `true` on the tick a footstep triggers (`floor(bob_time * 9 / pi + pi / 2)` changes while
    /// on the ground with `horiz_speed >= 10.0` and `!crouched`).
    pub fn step(
        &mut self,
        on_ground: bool,
        crouched: bool,
        horiz_speed: f32,
        ground_speed: f32,
        dt: f32,
    ) -> bool {
        if !(dt > 0.0 && dt.is_finite()) {
            return false;
        }
        let speed = if horiz_speed.is_finite() {
            horiz_speed.max(0.0)
        } else {
            0.0
        };
        if on_ground && speed >= WALK_BOB_SPEED_THRESHOLD {
            let gs = if ground_speed.is_finite() && ground_speed > 0.0 {
                ground_speed
            } else {
                440.0
            };
            self.bob_time += dt * (speed * 0.7 / gs + 0.3);
            let t = f64::from(self.bob_time);
            let horiz = WALK_BOB_AMPLITUDE * speed * (sin_f64(8.0 * t) as f32);
            let vert = WALK_BOB_AMPLITUDE * 0.75 * speed * (sin_f64(16.0 * t) as f32);
            self.walk_bob_local = [0.0, horiz, vert];
            let bucket = Self::step_bucket(self.bob_time);
            let stepped = bucket != self.last_step_bucket;
            self.last_step_bucket = bucket;
            stepped && !crouched
        } else {
            if !on_ground {
                self.bob_time = 0.0;
                self.last_step_bucket = Self::step_bucket(0.0);
            }
            let keep = 1.0 - (WALK_BOB_DECAY_RATE * dt).min(1.0);
            self.walk_bob_local = [
                self.walk_bob_local[0] * keep,
                self.walk_bob_local[1] * keep,
                self.walk_bob_local[2] * keep,
            ];
            false
        }
    }

    /// Computes first-person weapon/arms bob offset from the current `walk_bob_local`
    /// (`WillowPawn.WeaponBob`, `NATIVE_PLAYER_MOVEMENT.md` section 16; UNVERIFIED in the running game).
    pub fn weapon_bob(&self, horiz_speed: f32, vz: f32) -> [f32; 3] {
        let speed = if horiz_speed.is_finite() {
            horiz_speed.max(0.0)
        } else {
            0.0
        };
        let rise = if vz.is_finite() {
            vz.max(0.0).min(WEAPON_BOB_RISE_CAP_UU_S)
        } else {
            0.0
        };
        [
            speed * self.walk_bob_local[0],
            speed * self.walk_bob_local[1],
            (0.55 * speed + 0.45) * self.walk_bob_local[2] - rise * WALK_BOB_AMPLITUDE,
        ]
    }
}

/// Sprint horizontal FOV helper implementing `WillowPlayerController.CalculateFlexibleFOVModifier(0.35)`
/// (`NATIVE_PLAYER_MOVEMENT.md` sections 18-19; UNVERIFIED in the running game).
///
/// The sprint modifier `0.35` is defined on the 16:9 vertical default (`V = ToVFOV(70 deg) ≈ 43.0 deg`),
/// scaling half-angle tangents by `tan(1.35 * V / 2) / tan(V / 2)`. At `base_hfov_deg = 70.0`, `16:9`, and
/// `sprint_blend = 1.0`, this returns `~89.20 deg` horizontal, while higher base FOVs scale cleanly in tangent
/// space without exceeding valid projection angles.
pub fn sprint_fov_deg(base_hfov_deg: f32, aspect: f32, sprint_blend: f32) -> f32 {
    const DEFAULT_GLOBAL_HFOV_DEG: f64 = 70.0;
    const REF_INV_ASPECT_16_9: f64 = 0.5625;
    const SPRINT_FOV_MODIFIER: f64 = 0.35;

    let base_h = if base_hfov_deg.is_finite() {
        f64::from(base_hfov_deg).clamp(5.0, 175.0)
    } else {
        DEFAULT_GLOBAL_HFOV_DEG
    };
    let aspect_f = if aspect.is_finite() && aspect > 0.01 {
        f64::from(aspect)
    } else {
        16.0 / 9.0
    };
    let blend = if sprint_blend.is_finite() {
        f64::from(sprint_blend).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if blend == 0.0 {
        return base_h as f32;
    }

    let v_half =
        atan_f64(tan_f64((DEFAULT_GLOBAL_HFOV_DEG * 0.5).to_radians()) * REF_INV_ASPECT_16_9);
    let ratio = tan_f64((1.0 + SPRINT_FOV_MODIFIER) * v_half) / tan_f64(v_half);

    let tan_p_half = tan_f64((base_h * 0.5).to_radians()) / aspect_f;
    let p_base = 2.0 * atan_f64(tan_p_half);
    let p_sprint = 2.0 * atan_f64(tan_p_half * ratio);
    let p_cur = p_base + (p_sprint - p_base) * blend;
    let h_cur = 2.0 * atan_f64(tan_f64(p_cur * 0.5) * aspect_f);
    h_cur.to_degrees().clamp(5.0, 175.0) as f32
}

#[cfg(test)]
mod p3_movement_tests {
    use super::super::collide::Brush;
    use super::*;

    const DT: f64 = 1.0 / 60.0;
    const FLOOR_TOP: f64 = 0.0;
    const STAND_REST: f64 = FLOOR_TOP + 80.0 + SKIN;

    fn cuboid(lo: V3, hi: V3, source: u32) -> Brush {
        let mut points = Vec::new();
        for i in 0..8 {
            points.push([
                if i & 4 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 1 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&points, &[], source).expect("synthetic box")
    }

    fn flat_floor() -> Brush {
        cuboid([-5000.0, -5000.0, FLOOR_TOP - 100.0], [5000.0, 5000.0, FLOOR_TOP], 0)
    }

    fn settled_mover(world: &CollisionWorld, x: f64, y: f64) -> Mover {
        let mut m = Mover::spawn(MovementParams::maya(), [x, y, STAND_REST + 20.0], Rotator::default());
        for _ in 0..120 {
            m.tick(world, &MoveInput::default(), DT);
        }
        assert_eq!(m.physics, Physics::Walking);
        m
    }

    #[test]
    fn crouch_scales_ground_speed_and_eases_eye_height() {
        let world = CollisionWorld::new(vec![flat_floor()]);
        let mut m = settled_mover(&world, 0.0, 0.0);
        let stand_world_eye = m.smoothed_eye()[2];
        assert!((m.eye_height() - 70.0).abs() < 1e-4, "standing eye_height {}", m.eye_height());

        // Enter crouch: cylinder becomes 21 x 50 with feet kept in place and world eye height preserved.
        let fwd = MoveInput::new(1.0, 0.0, false, 0, 0);
        m.set_crouch_requested(true, true);
        assert!(m.is_crouched());
        assert_eq!(
            m.active_shape(),
            Shape::Cylinder { radius: CROUCH_RADIUS, half_height: CROUCH_HEIGHT }
        );
        assert!((m.location[2] - (FLOOR_TOP + CROUCH_HEIGHT + SKIN)).abs() < 1e-6);
        assert!(
            (m.smoothed_eye()[2] - stand_world_eye).abs() < 1e-6,
            "world eye Z must not pop at crouch entry"
        );

        // Run forward while crouched: speed caps at 220 uu/s (0.5 * 440) and eye height eases to 40 uu.
        for _ in 0..60 {
            m.step_with_crouch(&world, &fwd, true, false, DT);
        }
        assert!(
            (m.velocity[0] - 220.0).abs() < 1e-4,
            "crouched speed must be 220 uu/s, got {}",
            m.velocity[0]
        );
        assert!(
            (m.eye_height() - 40.0).abs() < 0.05,
            "crouched eye_height must ease to 40 uu, got {}",
            m.eye_height()
        );

        // Uncrouch in open space: eye height eases back up to 70 uu and speed returns to 440 uu/s.
        let crouch_world_eye = m.smoothed_eye()[2];
        m.set_crouch_requested(false, true);
        assert!(!m.is_crouched());
        assert!(
            (m.smoothed_eye()[2] - crouch_world_eye).abs() < 1e-6,
            "world eye Z must not pop at uncrouch"
        );
        for _ in 0..60 {
            m.step_with_crouch(&world, &fwd, false, false, DT);
        }
        assert!(
            (m.velocity[0] - 440.0).abs() < 1e-4,
            "standing speed must be 440 uu/s, got {}",
            m.velocity[0]
        );
        assert!(
            (m.eye_height() - 70.0).abs() < 0.05,
            "standing eye_height must ease back to 70 uu, got {}",
            m.eye_height()
        );
    }

    #[test]
    fn crouch_waits_for_standing_clearance_under_low_ceiling() {
        // Low ceiling at Z = 120..220 over x in [100, 400]: fits crouched 100 uu height, blocks standing 160 uu.
        let ceiling = cuboid([100.0, -500.0, 120.0], [400.0, 500.0, 220.0], 1);
        let world = CollisionWorld::new(vec![flat_floor(), ceiling]);
        let mut m = settled_mover(&world, 0.0, 0.0);

        // Manual clearance gate via set_crouch_requested.
        m.set_crouch_requested(true, true);
        assert!(m.is_crouched());
        m.set_crouch_requested(false, false);
        assert!(m.is_crouched(), "no stand clearance must keep pawn crouched");

        // Walk crouched underneath the low ceiling to x ~ 250.
        let fwd = MoveInput::new(1.0, 0.0, false, 0, 0);
        for _ in 0..90 {
            m.step_with_crouch(&world, &fwd, true, false, DT);
        }
        assert!(m.location[0] > 180.0 && m.location[0] < 350.0, "x {}", m.location[0]);
        assert!(!m.has_stand_clearance(&world), "ceiling must block 42x80 cylinder");

        // Releasing crouch, pressing sprint, or pressing jump under the ceiling must keep the pawn crouched.
        let ev = m.step_with_crouch(&world, &MoveInput::new(0.0, 0.0, true, 0, 0), false, true, DT);
        assert!(m.is_crouched(), "must stay crouched until 42x80 clearance exists");
        assert_eq!(m.physics, Physics::Walking);
        assert!(!ev.left_ground);

        // Continue moving out past x = 450 into open air with crouch released -> stands up automatically.
        for _ in 0..120 {
            m.step_with_crouch(&world, &fwd, false, false, DT);
        }
        assert!(m.location[0] > 450.0, "x {}", m.location[0]);
        assert!(!m.is_crouched(), "must stand up once clear of low ceiling");
        assert_eq!(m.active_shape(), MovementParams::maya().shape);
    }

    #[test]
    fn jump_while_crouched_stands_up_first_and_sprint_cancels_crouch() {
        let world = CollisionWorld::new(vec![flat_floor()]);
        let mut m = settled_mover(&world, 0.0, 0.0);
        let jump_in = MoveInput::new(0.0, 0.0, true, 0, 0);

        // Crouch, then press jump: stands up on this tick without launching into Falling.
        m.step_with_crouch(&world, &MoveInput::default(), true, false, DT);
        assert!(m.is_crouched());
        let stand_ev = m.step_with_crouch(&world, &jump_in, true, false, DT);
        assert!(!m.is_crouched(), "jump while crouched must stand up first");
        assert_eq!(m.physics, Physics::Walking, "jump while crouched must not launch immediately");
        assert!(!stand_ev.left_ground);
        assert_eq!(m.velocity[2], 0.0);

        // Pressing jump on the next tick (now standing) launches normally at JumpZ = 630.
        let launch_ev = m.step_with_crouch(&world, &jump_in, false, false, DT);
        assert_eq!(m.physics, Physics::Falling);
        assert!(launch_ev.left_ground);
        assert!(m.velocity[2] > 500.0, "expected JumpZ launch, got vz {}", m.velocity[2]);

        // While falling, crouch requests do not crouch in mid-air.
        m.step_with_crouch(&world, &MoveInput::default(), true, false, DT);
        assert!(!m.is_crouched(), "must not start crouch while falling");

        // Land back on the floor, crouch, then sprint cancels crouch when clear.
        for _ in 0..240 {
            m.step_with_crouch(&world, &MoveInput::default(), false, false, DT);
        }
        assert_eq!(m.physics, Physics::Walking);
        m.step_with_crouch(&world, &MoveInput::default(), true, false, DT);
        assert!(m.is_crouched());
        m.step_with_crouch(&world, &MoveInput::new(1.0, 0.0, false, 0, 0), true, true, DT);
        assert!(!m.is_crouched(), "sprint must cancel crouch when clear");
    }

    #[test]
    fn stair_step_smooths_eye_height_via_old_location_z() {
        let step = cuboid([160.0, -500.0, FLOOR_TOP], [1000.0, 500.0, FLOOR_TOP + 30.0], 1);
        let world = CollisionWorld::new(vec![flat_floor(), step]);
        let mut m = settled_mover(&world, 0.0, 0.0);
        let fwd = MoveInput::new(1.0, 0.0, false, 0, 0);

        let mut dipped_eye_height = None;
        let mut world_eye_rise_on_step = None;
        for _ in 0..90 {
            let prev_world_eye = m.smoothed_eye()[2];
            let ev = m.tick(&world, &fwd, DT);
            if ev.stepped_up > 20.0 {
                dipped_eye_height = Some(m.eye_height());
                world_eye_rise_on_step = Some(m.smoothed_eye()[2] - prev_world_eye);
                break;
            }
        }
        let dipped = dipped_eye_height.expect("pawn must climb the 30 uu synthetic step");
        let rise = world_eye_rise_on_step.expect("step rise recorded");
        // On a 30 uu climb at 60 Hz (alpha = 1/6), eye_height dips from 70 to 40 then eases to 45,
        // so world eye rises ~5 uu on that tick instead of snapping 30 uu.
        assert!(
            dipped > 42.0 && dipped < 50.0,
            "expected smoothed eye_height dip around 45 uu, got {}",
            dipped
        );
        assert!(
            rise > 2.0 && rise < 8.0,
            "expected smooth world eye rise around 5 uu instead of 30 uu snap, got {}",
            rise
        );

        // Continuing on the flat landing eases eye_height back to 70 uu.
        for _ in 0..45 {
            m.tick(&world, &fwd, DT);
        }
        assert!(
            (m.eye_height() - 70.0).abs() < 0.1,
            "eye_height must ease back to 70 uu after stair climb, got {}",
            m.eye_height()
        );
    }

    #[test]
    fn fall_damage_matches_native_formula() {
        assert_eq!(compute_fall_damage(0.0, 100.0), 0.0);
        assert_eq!(compute_fall_damage(-1499.0, 100.0), 0.0);
        assert_eq!(compute_fall_damage(-1500.0, 100.0), 0.0);
        assert!(
            (compute_fall_damage(-3000.0, 100.0) - 10.0).abs() < 1e-5,
            "-3000 uu/s must deal 10% of max health"
        );
        assert!(
            (compute_fall_damage(-3000.0, 250.0) - 25.0).abs() < 1e-5,
            "-3000 uu/s must deal 10% of 250 max health"
        );
        // Terminal velocity -4000 uu/s: (2500 / 1500) * 10% = 16.6667% of max health.
        assert!(
            (compute_fall_damage(-4000.0, 120.0) - 20.0).abs() < 1e-4,
            "terminal velocity fall damage mismatch"
        );
        assert_eq!(compute_fall_damage(f32::NAN, 100.0), 0.0);
        assert_eq!(compute_fall_damage(-3000.0, 0.0), 0.0);
        assert_eq!(compute_fall_damage(-3000.0, -50.0), 0.0);
    }

    #[test]
    fn walk_bob_footstep_cadence_decay_and_weapon_bob() {
        // 1. Run cadence at 440 uu/s: expected ~0.349 s between footsteps.
        let dt = 1.0_f32 / 120.0;
        let mut run_bob = WalkBobState::new();
        let mut run_times = Vec::new();
        let mut max_horiz = 0.0_f32;
        let mut max_vert = 0.0_f32;
        for tick in 1..=480 {
            if run_bob.step(true, false, 440.0, 440.0, dt) {
                run_times.push(tick as f32 * dt);
            }
            max_horiz = max_horiz.max(run_bob.walk_bob_local[1].abs());
            max_vert = max_vert.max(run_bob.walk_bob_local[2].abs());
        }
        assert!(run_times.len() >= 10, "expected >=10 run footsteps in 4 s, got {}", run_times.len());
        let run_avg = (run_times[run_times.len() - 1] - run_times[0]) / (run_times.len() - 1) as f32;
        assert!(
            (run_avg - 0.349).abs() < 0.015,
            "expected ~0.349 s run footstep cadence, got {}",
            run_avg
        );
        assert!(max_horiz > 2.0 && max_horiz <= 2.21, "run horiz bob {}", max_horiz);
        assert!(max_vert > 1.5 && max_vert <= 1.66, "run vert bob {}", max_vert);

        // 2. Sprint cadence at 594 uu/s (1.35x GroundSpeed): expected ~0.280 s between footsteps.
        let mut sprint_bob = WalkBobState::new();
        let mut sprint_times = Vec::new();
        for tick in 1..=480 {
            if sprint_bob.step(true, false, 594.0, 440.0, dt) {
                sprint_times.push(tick as f32 * dt);
            }
        }
        assert!(
            sprint_times.len() >= 12,
            "expected >=12 sprint footsteps in 4 s, got {}",
            sprint_times.len()
        );
        let sprint_avg =
            (sprint_times[sprint_times.len() - 1] - sprint_times[0]) / (sprint_times.len() - 1) as f32;
        assert!(
            (sprint_avg - 0.280).abs() < 0.015,
            "expected ~0.280 s sprint footstep cadence, got {}",
            sprint_avg
        );

        // 3. Crouched movement suppresses footsteps even when moving above 10 uu/s.
        let mut crouch_bob = WalkBobState::new();
        let mut crouch_steps = 0u32;
        for _ in 0..240 {
            if crouch_bob.step(true, true, 220.0, 440.0, dt) {
                crouch_steps += 1;
            }
        }
        assert_eq!(crouch_steps, 0, "crouched walking must not emit footsteps");

        // 4. WeaponBob formula with upward velocity dip capped at 300 uu/s.
        let sample = WalkBobState {
            bob_time: 1.0,
            last_step_bucket: 4,
            walk_bob_local: [0.5, 2.0, -1.0],
        };
        let wb_rise = sample.weapon_bob(100.0, 500.0);
        assert!((wb_rise[0] - 50.0).abs() < 1e-4);
        assert!((wb_rise[1] - 200.0).abs() < 1e-4);
        // (0.55 * 100 + 0.45) * (-1.0) - 300.0 * 0.005 = -55.45 - 1.5 = -56.95
        assert!((wb_rise[2] - (-56.95)).abs() < 1e-3, "weapon_bob z {}", wb_rise[2]);
        let wb_fall = sample.weapon_bob(100.0, -400.0);
        // Falling vz <= 0 contributes no upward dip.
        assert!((wb_fall[2] - (-55.45)).abs() < 1e-3, "weapon_bob fall z {}", wb_fall[2]);

        // 5. Airborne resets bob_time and decays walk_bob_local by 1 - min(1, 8 * dt).
        let mut air_bob = WalkBobState {
            bob_time: 2.5,
            last_step_bucket: 8,
            walk_bob_local: [0.0, 2.0, 1.0],
        };
        assert!(!air_bob.step(false, false, 440.0, 440.0, 0.05));
        assert_eq!(air_bob.bob_time, 0.0);
        // keep = 1.0 - 8.0 * 0.05 = 0.6
        assert!((air_bob.walk_bob_local[1] - 1.2).abs() < 1e-5);
        assert!((air_bob.walk_bob_local[2] - 0.6).abs() < 1e-5);
    }

    #[test]
    fn sprint_fov_scales_in_tangent_space() {
        let aspect_16_9 = 16.0_f32 / 9.0;
        assert_eq!(sprint_fov_deg(70.0, aspect_16_9, 0.0), 70.0);
        // Stock 70 deg at 16:9 sprints to ~89.20 deg horizontal (NATIVE_PLAYER_MOVEMENT.md section 19).
        let fov_70_sprint = sprint_fov_deg(70.0, aspect_16_9, 1.0);
        assert!(
            (fov_70_sprint - 89.20).abs() < 0.05,
            "expected ~89.20 deg at 70 base / 16:9, got {}",
            fov_70_sprint
        );

        // Verify exact tangent ratio K = tan(1.35 * V/2) / tan(V/2) at 90 deg base FOV.
        let v_half = atan_f64(tan_f64(35.0_f64.to_radians()) * 0.5625);
        let expected_ratio = tan_f64(1.35 * v_half) / tan_f64(v_half);
        let fov_90_sprint = sprint_fov_deg(90.0, aspect_16_9, 1.0);
        let got_ratio = tan_f64((f64::from(fov_90_sprint) * 0.5).to_radians())
            / tan_f64(45.0_f64.to_radians());
        assert!(
            (got_ratio - expected_ratio).abs() < 1e-4,
            "tangent ratio mismatch: got {} want {}",
            got_ratio,
            expected_ratio
        );

        // High base FOVs and non-16:9 aspects stay smooth, bounded, and monotonic in sprint_blend.
        for aspect in [4.0_f32 / 3.0, aspect_16_9, 21.0_f32 / 9.0] {
            let mut prev = sprint_fov_deg(110.0, aspect, 0.0);
            for blend in [0.25_f32, 0.5, 0.75, 1.0] {
                let cur = sprint_fov_deg(110.0, aspect, blend);
                assert!(cur > prev && cur < 140.0, "aspect {} blend {} fov {}", aspect, blend, cur);
                prev = cur;
            }
        }
    }

    fn steep_wedge(x0: f64, run: f64, rise: f64, source: u32) -> Brush {
        let points = [
            [x0, -1000.0, FLOOR_TOP],
            [x0, 1000.0, FLOOR_TOP],
            [x0 + run, -1000.0, FLOOR_TOP],
            [x0 + run, 1000.0, FLOOR_TOP],
            [x0 + run, -1000.0, FLOOR_TOP + rise],
            [x0 + run, 1000.0, FLOOR_TOP + rise],
        ];
        Brush::from_hull(&points, &[], source).expect("synthetic steep wedge")
    }

    #[test]
    fn crouch_overhead_pipe_blocks_uncrouch_and_clamps_eye_until_clear() {
        // Thin overhead pipe at Z = 120..130 spanning x in [120, 320]: fits crouched 100 uu height,
        // blocks standing 160 uu height via upward trace even though space above Z = 130 is open.
        let pipe = cuboid([120.0, -400.0, 120.0], [320.0, 400.0, 130.0], 1);
        let world = CollisionWorld::new(vec![flat_floor(), pipe]);
        let mut m = settled_mover(&world, 0.0, 0.0);
        let fwd = MoveInput::new(1.0, 0.0, false, 0, 0);

        // Crouch and walk under the pipe; verify smoothed eye never clips into the pipe ceiling.
        for _ in 0..80 {
            m.step_with_crouch(&world, &fwd, true, false, DT);
            if m.location[0] > 120.0 && m.location[0] < 320.0 {
                let eye_z = m.smoothed_eye()[2];
                assert!(
                    eye_z < 120.0,
                    "smoothed eye Z {eye_z:?} must stay below overhead pipe bottom 120.0"
                );
            }
        }
        assert!(m.is_crouched());
        assert!(
            m.location[0] > 160.0 && m.location[0] < 290.0,
            "expected pawn under pipe, got x={:?}",
            m.location[0]
        );
        assert!(!m.has_stand_clearance(&world), "overhead pipe must fail upward stand trace");

        // Release crouch while under pipe: stays crouched until clear, even when stepping via plain tick().
        m.step_with_crouch(&world, &MoveInput::default(), false, false, DT);
        assert!(m.is_crouched(), "pawn must stay crouched beneath pipe");
        assert!(!m.crouch_requested());
        m.tick(&world, &MoveInput::default(), DT);
        assert!(m.is_crouched(), "tick() must keep pawn crouched beneath pipe");

        // Walk out past x = 320 + 42 into open air with crouch released -> stands up cleanly.
        for _ in 0..100 {
            m.tick(&world, &fwd, DT);
        }
        assert!(m.location[0] > 380.0, "expected pawn clear of pipe, got x={:?}", m.location[0]);
        assert!(!m.is_crouched(), "pawn must uncrouch automatically once overhead pipe clears");
        assert_eq!(m.active_shape(), MovementParams::maya().shape);
        assert!(
            (m.eye_height() - 70.0).abs() < 0.2,
            "eye_height must smoothly ease back to 70 uu, got {:?}",
            m.eye_height()
        );
    }

    #[test]
    fn multi_step_staircase_interpolates_smoothed_eye_monotonically_without_snap() {
        // Three 24 uu stairs (each <= MaxStepHeight = 35 uu) climbing 72 uu total onto a long landing.
        let s1 = cuboid([140.0, -500.0, FLOOR_TOP], [2000.0, 500.0, FLOOR_TOP + 24.0], 1);
        let s2 = cuboid([280.0, -500.0, FLOOR_TOP], [2000.0, 500.0, FLOOR_TOP + 48.0], 2);
        let s3 = cuboid([420.0, -500.0, FLOOR_TOP], [2000.0, 500.0, FLOOR_TOP + 72.0], 3);
        let world = CollisionWorld::new(vec![flat_floor(), s1, s2, s3]);
        let mut m = settled_mover(&world, 0.0, 0.0);
        let fwd = MoveInput::new(1.0, 0.0, false, 0, 0);

        let start_eye_z = m.smoothed_eye()[2];
        let mut prev_eye_z = start_eye_z;
        let mut max_tick_eye_delta = 0.0_f64;
        let mut total_stepped = 0.0_f64;
        for _ in 0..150 {
            let ev = m.tick(&world, &fwd, DT);
            assert_eq!(m.physics, Physics::Walking, "pawn must stay grounded throughout stair climb");
            total_stepped += ev.stepped_up;
            let cur_eye_z = m.smoothed_eye()[2];
            let delta = cur_eye_z - prev_eye_z;
            assert!(
                delta >= -1e-9,
                "stair climb smoothed eye Z must be monotonic (prev={prev_eye_z:?}, cur={cur_eye_z:?})"
            );
            max_tick_eye_delta = max_tick_eye_delta.max(delta);
            // Eye must stay safely above feet.
            let feet_z = m.location[2] - m.active_shape().half_height();
            assert!(
                cur_eye_z > feet_z + 20.0,
                "eye Z {cur_eye_z:?} must never clip near floor feet_z={feet_z:?}"
            );
            prev_eye_z = cur_eye_z;
        }
        assert!(total_stepped > 70.0, "expected >= 70 uu climbed, got {total_stepped:?}");
        assert!(
            max_tick_eye_delta > 1.0 && max_tick_eye_delta < 10.0,
            "smoothed eye must ease per tick without a 24 uu snap, max_tick_eye_delta={max_tick_eye_delta:?}"
        );
        assert!(
            (m.smoothed_eye()[2] - (start_eye_z + 72.0)).abs() < 0.25,
            "smoothed eye must converge to top-of-stairs eye height, got {:?} vs {:?}",
            m.smoothed_eye()[2],
            start_eye_z + 72.0
        );
    }

    #[test]
    fn landing_impact_telemetry_fires_on_exact_landing_tick_only_with_zero_damage() {
        let world = CollisionWorld::new(vec![flat_floor()]);

        // 1. High drop (500 uu): landing speed well above 120 uu/s threshold.
        let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, STAND_REST + 500.0], Rotator::default());
        assert_eq!(m.landing_impact_speed_uu_s(), 0.0);

        let mut landing_tick = None;
        let mut landing_impact = 0.0_f32;
        let mut landing_vz = 0.0_f64;
        for tick_idx in 0..300 {
            let ev = m.tick(&world, &MoveInput::default(), DT);
            if let Some(vz) = ev.landed {
                landing_tick = Some(tick_idx);
                landing_impact = ev.landing_impact_speed_uu_s;
                landing_vz = vz;
                assert_eq!(
                    m.landing_impact_speed_uu_s(),
                    ev.landing_impact_speed_uu_s,
                    "mover field/getter must match TickEvents on exact landing tick"
                );
                assert_eq!(m.landing_impact_speed_uu_s, ev.landing_impact_speed_uu_s);
                break;
            } else {
                assert_eq!(
                    ev.landing_impact_speed_uu_s, 0.0,
                    "airborne tick {tick_idx} must not emit landing impact"
                );
                assert_eq!(m.landing_impact_speed_uu_s(), 0.0);
            }
        }
        assert!(landing_tick.is_some(), "pawn must land on flat brush");
        assert!(
            landing_impact > LANDING_IMPACT_MIN_SPEED_UU_S,
            "expected landing impact > 120 uu/s, got {landing_impact:?}"
        );
        let expected = (-landing_vz) as f32;
        assert!(
            (landing_impact - expected).abs() < 1e-3,
            "impact {landing_impact:?} must equal -prev_vel_z {expected:?}"
        );
        assert_eq!(m.physics, Physics::Walking);

        // Subsequent grounded ticks must reset landing_impact_speed_uu_s to 0.0 (no stuck event).
        for _ in 0..10 {
            let ev = m.tick(&world, &MoveInput::default(), DT);
            assert!(ev.landed.is_none());
            assert_eq!(ev.landing_impact_speed_uu_s, 0.0);
            assert_eq!(m.landing_impact_speed_uu_s(), 0.0);
        }

        // 2. Micro-drop (4 uu): lands cleanly below 120 uu/s threshold -> impact stays 0.0.
        let mut soft = Mover::spawn(MovementParams::maya(), [0.0, 0.0, STAND_REST + 4.0], Rotator::default());
        let mut soft_landed = false;
        for _ in 0..60 {
            let ev = soft.tick(&world, &MoveInput::default(), DT);
            if let Some(vz) = ev.landed {
                soft_landed = true;
                assert!(
                    (-vz) < f64::from(LANDING_IMPACT_MIN_SPEED_UU_S),
                    "expected soft drop vz < 120, got {vz:?}"
                );
                assert_eq!(ev.landing_impact_speed_uu_s, 0.0);
                assert_eq!(soft.landing_impact_speed_uu_s(), 0.0);
                break;
            }
        }
        assert!(soft_landed, "micro-drop must land on flat brush");
    }

    #[test]
    fn steep_slope_slides_player_smoothly_downhill_instead_of_sticking_or_climbing() {
        // Steep icy cliff rising in +X: run = 400, rise = 600 => normal = [-0.832, 0, 0.555] (n.z < 0.70).
        let cliff = steep_wedge(0.0, 400.0, 600.0, 1);
        let world = CollisionWorld::new(vec![flat_floor(), cliff]);

        // 1. Dropping onto the steep slope while holding forward (+X, trying to climb uphill) must slide
        //    smoothly downhill (-X, -Z) without sticking or climbing uphill, and land on the flat floor below.
        //    At x = 260, surface Z = 260 * 1.5 = 390; cylinder rim rests near Z ~ 390 + 80 + 42*1.5 = 533.
        let mut m = Mover::spawn(MovementParams::maya(), [260.0, 0.0, 560.0], Rotator::default());
        let uphill = MoveInput::new(1.0, 0.0, false, 0, 0);
        let mut saw_steep_slide = false;
        let mut max_x_after_contact = f64::NEG_INFINITY;
        let mut contact_x = None;
        for _ in 0..240 {
            let _ = m.tick(&world, &uphill, DT);
            if m.is_sliding_steep_slope() {
                saw_steep_slide = true;
                let n = m.steep_slope_normal().expect("steep slope normal present");
                assert!(
                    n[2] > STEEP_SLOPE_MIN_NORMAL_Z && n[2] < m.params.walkable_floor_z,
                    "unexpected steep normal {n:?}"
                );
                if contact_x.is_none() {
                    contact_x = Some(m.location[0]);
                }
            }
            if contact_x.is_some() && m.physics == Physics::Falling {
                max_x_after_contact = max_x_after_contact.max(m.location[0]);
            }
            if m.physics == Physics::Walking {
                break;
            }
        }
        assert!(saw_steep_slide, "pawn must enter steep-slope downhill slide");
        let start_contact_x = contact_x.expect("recorded steep contact x");
        assert!(
            max_x_after_contact <= start_contact_x + 1.0,
            "pawn must not climb uphill on steep cliff: contact_x={start_contact_x:?}, max_x={max_x_after_contact:?}"
        );
        assert_eq!(m.physics, Physics::Walking, "pawn must slide off steep cliff onto flat floor");
        assert!(!m.is_sliding_steep_slope());
        assert!(
            m.location[0] < 0.0,
            "pawn must slide downhill past cliff base x=0, ended at x={:?}",
            m.location[0]
        );
        assert!(
            (m.location[2] - STAND_REST).abs() < 1e-4,
            "pawn must rest on flat floor at bottom, z={:?}",
            m.location[2]
        );

        // 2. Just-below-walkable slope (~48.4 deg, run=400, rise=450, n.z=0.664 < 0.70): even where air-kick
        //    would previously overpower gravity and jitter-stick, holding uphill still slides cleanly downhill.
        let near_threshold = steep_wedge(0.0, 400.0, 450.0, 2);
        let world_48 = CollisionWorld::new(vec![flat_floor(), near_threshold]);
        let mut m48 = Mover::spawn(MovementParams::maya(), [240.0, 0.0, 420.0], Rotator::default());
        for _ in 0..300 {
            m48.tick(&world_48, &uphill, DT);
            if m48.physics == Physics::Walking {
                break;
            }
        }
        assert_eq!(m48.physics, Physics::Walking, "48-deg slope must slide off cleanly without sticking");
        assert!(
            m48.location[0] < 0.0 && (m48.location[2] - STAND_REST).abs() < 1e-4,
            "expected downhill slide onto flat floor, got loc={:?}",
            m48.location
        );

        // 3. Sprinting + jumping repeatedly into the 60-deg cliff must NOT skyrim-climb up it.
        let mut jumper = settled_mover(&world, -160.0, 0.0);
        let mut max_z = jumper.location[2];
        for tick_idx in 0..300 {
            let jump_now = tick_idx % 45 == 10;
            jumper.tick(&world, &MoveInput::new(1.0, 0.0, jump_now, 0, 0), DT);
            max_z = max_z.max(jumper.location[2]);
        }
        // Normal standing jump apex is ~318 uu above STAND_REST (~398 uu); climbing the 600 uu cliff would exceed 500 uu.
        assert!(
            max_z < STAND_REST + 340.0,
            "jumping into steep cliff must not skyrim-climb above normal jump apex, max_z={max_z:?}"
        );
    }

    #[test]
    fn mover_tracks_grounded_floor_brush_source_and_clears_when_airborne() {
        let make_slab = |lo: V3, hi: V3, source: u32| -> Brush {
            let pts = [
                [lo[0], lo[1], lo[2]],
                [hi[0], lo[1], lo[2]],
                [lo[0], hi[1], lo[2]],
                [hi[0], hi[1], lo[2]],
                [lo[0], lo[1], hi[2]],
                [hi[0], lo[1], hi[2]],
                [lo[0], hi[1], hi[2]],
                [hi[0], hi[1], hi[2]],
            ];
            Brush::from_hull(&pts, &[], source).unwrap()
        };
        let snow_slab = make_slab([-500.0, -500.0, -40.0], [100.0, 500.0, 0.0], 101);
        let metal_slab = make_slab([100.0, -500.0, -40.0], [1500.0, 500.0, 0.0], 202);
        let world = CollisionWorld::new(vec![snow_slab, metal_slab]);

        let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 200.0], Rotator::default());
        assert_eq!(m.ground_source(), None, "airborne at spawn");

        // Settle onto snow slab (source = 101).
        let idle = MoveInput::new(0.0, 0.0, false, 0, 0);
        for _ in 0..120 {
            m.tick(&world, &idle, DT);
            if m.physics == Physics::Walking {
                break;
            }
        }
        assert_eq!(m.physics, Physics::Walking);
        assert_eq!(m.ground_source(), Some(101));

        // Walk forward onto metal slab (source = 202).
        let walk_fwd = MoveInput::new(1.0, 0.0, false, 0, 0);
        for _ in 0..90 {
            m.tick(&world, &walk_fwd, DT);
        }
        assert_eq!(m.physics, Physics::Walking);
        assert!(m.location[0] > 160.0, "expected pawn on second slab, x={:?}", m.location[0]);
        assert_eq!(m.ground_source(), Some(202));

        // Jump: immediately clears ground_source while airborne, then restores on landing.
        let jump = MoveInput::new(0.0, 0.0, true, 0, 0);
        m.tick(&world, &jump, DT);
        assert_eq!(m.physics, Physics::Falling);
        assert_eq!(m.ground_source(), None);
        for _ in 0..180 {
            m.tick(&world, &idle, DT);
            if m.physics == Physics::Walking {
                break;
            }
        }
        assert_eq!(m.physics, Physics::Walking);
        assert_eq!(m.ground_source(), Some(202));
    }
}
