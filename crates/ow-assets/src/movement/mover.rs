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
/// sections 1, 14; UNVERIFIED in the running game).
pub const MAX_FALL_SPEED_UU_S: f32 = 1500.0;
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
    /// Whether the pawn is currently crouched (`21 x 50` cylinder, `0.5x` speed, `40 uu` base eye height).
    crouched: bool,
    /// Whether crouch is currently requested (held or toggled on).
    crouch_requested: bool,
    /// Smoothed eye height above the active shape's centre, uu (`NATIVE_PLAYER_MOVEMENT.md` section 15).
    eye_height: f64,
    /// Previous grounded centre Z (`OldLocationZ`) for stair eye-height smoothing (`NATIVE_PLAYER_MOVEMENT.md`
    /// section 15).
    old_location_z: Option<f64>,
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
            crouched: false,
            crouch_requested: false,
            eye_height: params.base_eye_height,
            old_location_z: None,
        }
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

    /// True if the standing collision cylinder (`42 x 80` for Maya) fits with the pawn's feet kept in place
    /// (`NATIVE_PLAYER_MOVEMENT.md` section 12; UNVERIFIED in the running game).
    pub fn has_stand_clearance(&self, world: &CollisionWorld) -> bool {
        if !self.crouched {
            return true;
        }
        let delta_h = (self.params.shape.half_height() - CROUCH_HEIGHT).max(0.0);
        let stand_centre = add(self.location, [0.0, 0.0, delta_h]);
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
    /// smoothing), eases linearly toward `BaseEyeHeight` at `min(1, dt * 10)`, and clamps to
    /// `[-0.5 * half_height, half_height + MaxStepHeight]` (UNVERIFIED in the running game).
    fn update_eye_height(&mut self, dt: f64) {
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
                events.left_ground = true;
            }
        }
        match self.physics {
            Physics::Walking => self.walk(world, accel, dt, &mut events),
            Physics::Falling => self.fall(world, accel, dt, &mut events),
        }
        self.update_eye_height(dt);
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
        let up = world.trace(&shape, start, add(start, [0.0, 0.0, p.max_step_height]));
        events.start_solid |= up.start_solid;
        let lifted = up.end[2] - start[2];
        if lifted <= SKIN {
            return None;
        }
        let over = world.trace(&shape, up.end, add(up.end, across));
        events.start_solid |= over.start_solid;
        if length(horizontal(sub(over.end, up.end))) < 0.5 * length(across).min(1.0) {
            return None;
        }
        let down = world.trace(&shape, over.end, sub(over.end, [0.0, 0.0, lifted + 2.0 * SKIN]));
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
            let probe_over = world.trace(&shape, up.end, add(up.end, scale(dir, STEP_BEVEL_PROBE_UU)));
            if probe_over.start_solid
                || length(horizontal(sub(probe_over.end, up.end))) < across_len + 1.0
            {
                return None;
            }
            let probe_down = world.trace(
                &shape,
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
            if world.trace(&shape, stepped_pos, stepped_pos).start_solid {
                return None;
            }
            self.location = stepped_pos;
            self.floor_normal = probe_down.normal;
            return Some(target_z - start[2]);
        }
        self.location = down.end;
        self.floor_normal = down.normal;
        Some(down.end[2] - start[2])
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
            self.velocity[2] = 0.0;
        } else {
            self.physics = Physics::Falling;
            self.velocity[2] = 0.0;
            events.left_ground = true;
        }
    }

    /// Section 7: the falling step. Steps 1 and 2 (the air-control limit with its start kick, and the low-air-control
    /// speed cap) are worked out once per tick, from the frame's `dt` and the horizontal speed at the tick's start, as
    /// the record orders them before the sub-steps of step 3.
    fn fall(&mut self, world: &CollisionWorld, accel: V3, dt: f64, events: &mut TickEvents) {
        let p = self.params;
        let mut a = horizontal(accel);
        let old_h = length(horizontal(self.velocity));
        if p.limit_fall_accel {
            let mut limit = p.accel_rate * p.air_control;
            if old_h < p.air_kick_speed && p.air_control > 0.0 {
                limit += (p.air_kick_speed - old_h) / dt;
            }
            let m = length(a);
            if m > limit {
                a = scale(a, limit / m);
            }
        }
        a[2] += p.gravity_z;
        let cap_horizontal = p.air_control <= 0.05 && old_h >= p.ground_speed;
        let mut remaining = dt;
        let mut steps = 0u32;
        while remaining > 0.0 && steps < p.max_fall_substeps {
            steps = steps.saturating_add(1);
            let sub_dt = remaining.min(p.fall_substep);
            remaining -= sub_dt;
            self.velocity = add(scale(self.velocity, 1.0 - p.fluid_friction * sub_dt), scale(a, sub_dt));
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
                events.landed = Some(self.velocity[2]);
                self.physics = Physics::Walking;
                self.floor_normal = hit.normal;
                self.velocity[2] = 0.0;
                return true;
            }
            // Otherwise it slides along the surface and goes on.
            let n = hit.normal;
            remaining = along_plane(scale(remaining, 1.0 - hit.fraction), n);
            let into = dot(self.velocity, n);
            if into < 0.0 {
                self.velocity = sub(self.velocity, scale(n, into));
            }
        }
        false
    }
}

/// Native falling damage formula (`Pawn.TakeFallingDamage` + `WillowPawn.GetFallingDamageScale`,
/// `NATIVE_PLAYER_MOVEMENT.md` section 14; UNVERIFIED in the running game).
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
}
