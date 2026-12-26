//! Owner: lane PHASE-C3 (Catch-A-Ride Vehicle Driving Physics, Mounted Turret & Station Kiosk)
//! and lane P5-18 (Wave 5B Catch-A-Ride Cooked `WillowVehicle` Ground-Truth Parity).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Clean-room host simulation for Borderlands 2 Catch-A-Ride vehicles:
//! - Vehicle archetypes ([`VehicleChassisKind`]: `LightRunner` Outrunner and `BanditTechnical`),
//!   mounted turrets ([`VehicleTurretKind`]: `MachineGun`, `RocketLauncher`, `SawbladeLauncher`,
//!   `BarrelCatapult`), and 4 clean-room paint presets ([`VehicleSkinTint`], [`VEHICLE_SKIN_PRESETS`]).
//! - Deterministic arcade driving physics ([`VehicleInstance`], [`VehicleControlInput`],
//!   [`VehicleStepReport`]) in UE3's left-handed Z-up coordinate frame (`+X` forward at yaw 0,
//!   `+Y` right, `+Z` up), including acceleration, braking, reverse, speed-scaled steering,
//!   handbrake powerslide drift, boost fuel drain/recharge, ground height snapping, smooth
//!   slope pitch/roll alignment, mounted turret cadence & normalized aim shots, seat switching
//!   ([`VehicleSeatRole`]), weapon clip/reload/overheat cadence ([`VehicleWeaponState`]),
//!   damage/burning/eject warning ([`VehicleDamageStage`], [`VehicleDeathOccupantPenalty`]),
//!   roadkill ram damage scaling, collision-validated safe dismount offsets
//!   ([`VehicleSafeExitResult`]), 3rd-person trailing chase camera pose, damage, and destruction.
//! - Catch-A-Ride station kiosk state & world manager ([`CatchARideStation`],
//!   [`CatchARideMenuState`], [`VehicleWorldManager`]) supporting up to 2 deployed vehicles per
//!   map ([`MAX_DEPLOYED_VEHICLES`]), oldest-vehicle eviction, vehicle-enabled vs vehicle-free
//!   map gating, enter/exit seat transitions, and procedural 3D draw proxies
//!   ([`VehicleRenderProxy`]).
//!
//! **Verification status (`AGENTS.md` rules 4 & 7):**
//! - **Cooked/script-read from installed `GD_Runner_Streaming_SF.upk`, `GD_BTech_Streaming_SF.upk`,
//!   and `WillowGame.upk` (still `UNVERIFIED` in the running game until confirmed by live `bl-sdk`):**
//!   - [`CookedVehicleProfile`] / [`VehicleChassisKind::cooked_profile`]: `HandlingDef_LightRunner`
//!     and `HandlingDef_BanditTechnical` (`TorqueVSpeedCurve` `0..2950 uu/s`, `MaxSteerAngleCurve`
//!     `45°..10°`, `SteerSpeed = 110`, `StopThreshold = 50`, `FrontalCollisionGripFactor = 0.18`),
//!     `Class_LightRunnerMG` / `Class_RocketRunner` (`AfterburnerSpeed = 3500`, `BoostTime = 4 s`,
//!     `ActivationSpeed = 1700`, `MinSpeed = 800`, `MaxFOV = 100°`, `PlayerHealthDamagePercentOnVehicleDeath = 0.4`,
//!     `PlayerShieldDamagePercentOnVehicleDeath = 1.0`, `ExplosionRadius = 512`),
//!     `Class_CatapultTechnical` / `Class_SawBladeTechnical` (`AfterburnerSpeed = 4400`,
//!     `BoostTime = 10 s`, `ActivationSpeed = 2000`, `MinSpeed = 1000`, `MaxFOV = 90°`,
//!     `SpeedVDamageCurve` `[(0,0),(200,0.3),(500,1.0),(1000,1.8)]`),
//!     `AfterburnerPool_*` (`BaseMaxValue = 100`, `BaseOnIdleRegenerationRate = 20`,
//!     `BaseOnIdleRegenerationDelay = 5 s`), `HealthPool_PlayerLightRunners` (`scale = 5`,
//!     `regen = 0.25`, `delay = 10 s`, `PercPulseResourceLow = 0.20`), `HealthPool_PlayerTechnical`
//!     (`scale = 6`, `regen = 0.10`, `delay = 16 s`, `PercPulseResourceLow = 0.20`),
//!     `Vehicle_LightRunnerMG` / `Vehicle_CatapultTechnical` (`CustomGravityZ = -2400`,
//!     `DamageSmokeThreshhold = 0.70`, `HeavyDamageSmokeThreshhold = 0.33`, `MaxSpeed = 4500 / 5000`),
//!     `WheelDef_*` (`WheelRadius = 52.5 / 60`, `LatSlipFactor = 3.5 / 2.3..2.7`,
//!     `SuspensionTravel = 45 / 120..150`), `WillowSkelControl_TurretConstrained` (`coax_mg` `±45°`,
//!     `LightVehicle_turret_pitch` `-10°..+30°`, `LagDegreesPerSecond = 1440`),
//!     `WeaponType_{FrontMachineGun,MachineGun,RocketLauncher,SawBlade,Catapult}`,
//!     `Init_VehicleDamage` (`8 * 1.13^level`, min `5`, impact `2.4x`, run-over `1.2x`, high-speed
//!     `DmgType_VehicleCollision` at `2500 uu/s`), and UnrealScript `WillowVehicle.SwitchSeats` /
//!     `GetAdjacentSeatIndex`, `WillowVehicle.ProcessOneEjectedPassenger`, and
//!     `WillowVehicleBase.FindAutoExitGearbox` / `ExitLocationIsSafeToUse` (`PerAttemptZAdjustment = 30`,
//!     up to 9 vertical attempts across 2 radial clearance rings).
//! - **Host stand-ins (`UNVERIFIED`):** Legacy default `VehicleInstance::new` arcade speeds/boost
//!   rates, paint tints, solid proxy proportions, station stand-in placement, and turret overheat
//!   cooling rates. No game-derived assets, coordinates, or payloads are embedded (`AGENTS.md`
//!   rule 1), and all unit tests use synthetic fixtures only (`AGENTS.md` rule 9).

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::path::{Path, PathBuf};

use ow_assets::movement::{CollisionWorld, Shape};
use ow_core::num::{atan2_f64, cos_f64, exp_f64, pow_f64, sin_f64, sqrt_f64};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};

/// Maximum number of Catch-A-Ride vehicles deployed simultaneously on one map (`UNVERIFIED`
/// stand-in matching BL2's 2-vehicle cap).
pub const MAX_DEPLOYED_VEHICLES: usize = 2;

/// Maximum per-step delta time (seconds) accepted by [`VehicleInstance::step`] so hitches or
/// stalls never cause physics tunneling or numeric blowups (`UNVERIFIED`).
pub const MAX_VEHICLE_DT_SEC: f32 = 0.25;

/// Minimum player level used for vehicle health/turret/ram scaling (`UNVERIFIED`).
pub const MIN_VEHICLE_LEVEL: u8 = 1;
/// Maximum player level used for vehicle health/turret/ram scaling (`UNVERIFIED`).
pub const MAX_VEHICLE_LEVEL: u8 = 80;

/// Exponential per-level scaling base matching the host's stand-in `1.13^(level - 1)` combat
/// curve (`UNVERIFIED` for vehicles).
const VEHICLE_LEVEL_SCALE_BASE: f64 = 1.13;

/// Gravity applied to airborne vehicles in UE3 uu/s^2 (`UNVERIFIED` host stand-in).
const VEHICLE_GRAVITY_UU: f64 = 1280.0;
/// Terminal vertical fall speed cap in uu/s (`UNVERIFIED`).
const VEHICLE_MAX_FALL_SPEED_UU: f64 = 3200.0;
/// Vertical snap tolerance (uu) for keeping tires seated on gentle slopes (`UNVERIFIED`).
const GROUND_SNAP_TOLERANCE_UU: f64 = 24.0;
/// Exponential alignment rate (1/s) for matching pitch/roll to the supplied ground normal (`UNVERIFIED`).
const SLOPE_ALIGN_RATE_PER_SEC: f64 = 10.0;
/// Maximum vehicle pitch/roll tilt (radians, ~48.7 deg) clamped on steep normals (`UNVERIFIED`).
const MAX_SLOPE_TILT_RAD: f64 = 0.85;

/// Speed (uu/s) at which full steering authority is reached (`UNVERIFIED`).
const STEER_FULL_SPEED_UU: f64 = 180.0;
/// Lateral grip multiplier while the handbrake is held, enabling powerslide drift (`UNVERIFIED`).
const HANDBRAKE_GRIP_MULTIPLIER: f64 = 0.26;
/// Longitudinal deceleration (uu/s^2) applied while the handbrake is held (`UNVERIFIED`).
const HANDBRAKE_DECEL_UU: f64 = 900.0;
/// Rate (uu/s^2) at which post-boost overspeed decays smoothly back toward top speed (`UNVERIFIED`).
const OVERSPEED_DECAY_UU: f64 = 1150.0;

/// Boost fuel drained per second while boosting (`0..=1` fuel scale; `UNVERIFIED`).
pub const BOOST_DRAIN_RATE_PER_SEC: f32 = 0.42;
/// Delay (seconds) after releasing boost before fuel begins recharging (`UNVERIFIED`).
pub const BOOST_RECHARGE_DELAY_SEC: f32 = 1.10;
/// Boost fuel recharged per second once the recharge delay elapses (`UNVERIFIED`).
pub const BOOST_RECHARGE_RATE_PER_SEC: f32 = 0.30;
/// Visual thruster glow ramp-up/down rate (1/s; `UNVERIFIED`).
const BOOST_GLOW_RATE_PER_SEC: f64 = 7.5;

/// Minimum planar speed (uu/s) required to deal roadkill ram damage (`UNVERIFIED`).
pub const RAM_DAMAGE_MIN_SPEED_UU: f32 = 420.0;
/// Stand-in base roadkill ram damage at level 1 and chassis top speed (`UNVERIFIED`).
pub const RAM_DAMAGE_BASE_AT_TOP_SPEED: f32 = 140.0;

/// Lateral clearance (uu) beyond vehicle half-width when computing safe driver dismount pose (`UNVERIFIED`).
const DISMOUNT_SIDE_CLEARANCE_UU: f64 = 68.0;
/// Small vertical lift (uu) added to dismount coordinates to keep player feet above ground (`UNVERIFIED`).
const DISMOUNT_Z_LIFT_UU: f64 = 18.0;

/// Minimum mounted turret elevation pitch (radians; `UNVERIFIED`).
const TURRET_MIN_PITCH_RAD: f64 = -0.35;
/// Maximum mounted turret elevation pitch (radians; `UNVERIFIED`).
const TURRET_MAX_PITCH_RAD: f64 = 0.85;

/// Default trailing 3rd-person chase camera distance behind the vehicle anchor (uu; `UNVERIFIED`).
const CHASE_CAM_DISTANCE_UU: f64 = 420.0;
/// Additional chase camera pullback at full boost glow for sense of speed (uu; `UNVERIFIED`).
const CHASE_CAM_BOOST_PULLBACK_UU: f64 = 55.0;
/// Vertical chase camera anchor height above vehicle roof half-extent (uu; `UNVERIFIED`).
const CHASE_CAM_HEIGHT_UU: f64 = 105.0;
/// Minimum chase camera Z clearance above vehicle ground position (uu; `UNVERIFIED`).
const CHASE_CAM_MIN_Z_CLEARANCE_UU: f64 = 36.0;
/// Minimum chase camera pitch angle (radians; `UNVERIFIED`).
const CHASE_CAM_MIN_PITCH_RAD: f64 = -0.75;
/// Maximum chase camera pitch angle (radians; `UNVERIFIED`).
const CHASE_CAM_MAX_PITCH_RAD: f64 = 0.65;

/// Default interaction radius (uu) for Catch-A-Ride stations (`UNVERIFIED`).
pub const DEFAULT_STATION_INTERACT_RADIUS_UU: f64 = 350.0;
/// Default vehicle entry radius (uu) around a deployed vehicle (`UNVERIFIED`).
pub const DEFAULT_VEHICLE_ENTER_RADIUS_UU: f64 = 320.0;
/// Time (seconds) a destroyed vehicle wreck lingers before respawn timer finishes (`UNVERIFIED`).
pub const VEHICLE_DESTROYED_LINGER_SEC: f32 = 4.0;
/// Duration (seconds) of the Catch-A-Ride digistruct spawn materialization animation (`UNVERIFIED`).
pub const VEHICLE_DIGISTRUCT_DURATION_SEC: f32 = 1.15;

/// Minimum surface normal Z treated as driveable terrain/ramp instead of a blocking wall (`~56.6` deg; `UNVERIFIED`).
pub const VEHICLE_WALKABLE_FLOOR_Z: f64 = 0.55;
/// Maximum front-wheel visual steering deflection in radians (`~32.1` deg; `UNVERIFIED`).
pub const MAX_FRONT_WHEEL_STEER_RAD: f64 = 0.56;
/// Wall standoff distance (uu) maintained by [`VehicleInstance::compute_chase_camera_with_collision`] (`UNVERIFIED`).
pub const CHASE_CAM_WALL_STANDOFF_UU: f64 = 18.0;
/// Minimum planar speed (uu/s) required for [`VehicleInstance::evaluate_ramming_impacts`] to deal
/// ramming damage & knockback (`UNVERIFIED` host stand-in).
pub const RAM_IMPACT_MIN_SPEED_UU: f32 = 260.0;
/// Per-target ramming impact cooldown (seconds) so a single pass does not hit every tick (`UNVERIFIED`).
pub const RAM_TARGET_COOLDOWN_SEC: f32 = 0.65;

/// Exponential visual steering convergence rate (1/s) for front wheels (`UNVERIFIED`).
const STEER_VISUAL_RATE_PER_SEC: f64 = 12.0;
/// Maximum wall-slide collision sweep iterations per physics tick (`UNVERIFIED`).
const MAX_WALL_SLIDE_ITERS: usize = 4;
/// Maximum single-tick upward ramp step climb in uu during hull collision sweeps (`UNVERIFIED`).
const VEHICLE_MAX_STEP_UP_UU: f64 = 56.0;
/// Upward ground probe start height above vehicle ground contact in uu (`UNVERIFIED`).
const WHEEL_PROBE_UP_UU: f64 = 112.0;
/// Fallback upward probe height when a low ceiling causes `start_solid` at [`WHEEL_PROBE_UP_UU`] (`UNVERIFIED`).
const WHEEL_PROBE_FALLBACK_UP_UU: f64 = 48.0;
/// Downward ground probe reach below vehicle ground contact in uu (`UNVERIFIED`).
const WHEEL_PROBE_DOWN_UU: f64 = 640.0;
/// Elastic bounce restitution applied along the wall normal on high-speed wall hits (`UNVERIFIED`).
const WALL_BOUNCE_RESTITUTION: f64 = 0.12;
/// Minimum inward wall impact speed (uu/s) needed to trigger elastic rebound (`UNVERIFIED`).
const WALL_REBOUND_MIN_SPEED_UU: f64 = 120.0;
/// Upper cap on elastic rebound speed (uu/s) after a wall impact (`UNVERIFIED`).
const WALL_MAX_REBOUND_SPEED_UU: f64 = 220.0;
/// Tangential wall-scrape drag rate (1/s) applied proportionally to impact obliquity (`UNVERIFIED`).
const WALL_SCRAPE_DRAG_PER_SEC: f64 = 1.4;
/// One-time tangential velocity fraction lost on hard high-speed wall slams (`UNVERIFIED`).
const WALL_IMPACT_TANGENTIAL_LOSS: f64 = 0.18;
/// Gentle front-bumper yaw deflection rate (rad/s) guiding glancing wall hits along the wall
/// tangent so vehicles glide along barriers instead of wedging nose-first (`UNVERIFIED`).
const WALL_SLIDE_YAW_DEFLECT_RAD_PER_SEC: f64 = 2.8;
/// Minimum tangential alignment `|dot(fwd, wall_tangent)|` required for glancing yaw deflection
/// (below this threshold a head-on slam stops cleanly without twisting; `UNVERIFIED`).
const WALL_SLIDE_YAW_MIN_TANGENT_DOT: f64 = 0.20;
/// Half-height (uu) for zero-radius vertical ground probe cylinders so both convex hulls and
/// zero-thickness [`ow_assets::movement::Brush::from_triangle`] terrain meshes resolve exact
/// surface height (`z_surface = hit.end[2] - WHEEL_PROBE_HALF_HEIGHT_UU`; `UNVERIFIED`).
const WHEEL_PROBE_HALF_HEIGHT_UU: f64 = 2.0;
/// Roof pivot offset above chassis half-height used as chase-camera occlusion trace origin (`UNVERIFIED`).
const CHASE_CAM_PIVOT_ABOVE_ROOF_UU: f64 = 42.0;
/// Extra horizontal padding (uu) around the vehicle hull OBB for ramming impact detection (`UNVERIFIED`).
const RAM_HULL_PADDING_UU: f64 = 16.0;
/// Base horizontal knockback impulse (uu/s) imparted by high-speed vehicle ramming (`UNVERIFIED`).
const RAM_KNOCKBACK_BASE_UU_S: f64 = 520.0;
/// Base upward knockback lift (uu/s) imparted by high-speed vehicle ramming (`UNVERIFIED`).
const RAM_KNOCKBACK_UP_UU_S: f64 = 240.0;
/// Maximum queued shots retained for [`VehicleInstance::take_turret_shots`] if never drained (`UNVERIFIED`).
const MAX_PENDING_TURRET_SHOTS: usize = 32;
/// Huge angle wrap threshold so cumulative `wheel_spin_rad` grows monotonically over normal sessions
/// without losing `f32` precision over multi-hour drives (`UNVERIFIED`).
const MAX_CUMULATIVE_WHEEL_SPIN_RAD: f64 = 1_000_000.0;

/// Stand-in Catch-A-Ride station position for vehicle-enabled maps (`UNVERIFIED` clean-room placeholder).
const DEFAULT_STANDIN_STATION_POS: [f64; 3] = [320.0, 0.0, 0.0];
/// Stand-in Catch-A-Ride digistruct spawn pad position for vehicle-enabled maps (`UNVERIFIED`).
const DEFAULT_STANDIN_SPAWN_PAD: [f64; 3] = [760.0, 0.0, 0.0];

// ------------------------------------------------------------------------------------------------
// Wave 5B (lane P5-18): Cooked `WillowVehicle` Ground-Truth Calibration Constants
// Read from installed `GD_Runner_Streaming_SF.upk`, `GD_BTech_Streaming_SF.upk`, and
// `WillowGame.upk` (still `UNVERIFIED` in the running game per `AGENTS.md` rule 7).
// ------------------------------------------------------------------------------------------------

/// Cooked `AfterburnerPool_{LightRunner,BanditTechnical}.BaseMaxValue` (`100.0`; `UNVERIFIED` live).
pub const COOKED_AFTERBURNER_POOL_MAX: f32 = 100.0;
/// Cooked `AfterburnerPool_{LightRunner,BanditTechnical}.BaseOnIdleRegenerationRate` (`20.0/s`,
/// i.e. `0.20/s` normalized; `UNVERIFIED` live).
pub const COOKED_AFTERBURNER_REGEN_RATE_PER_SEC: f32 = 20.0;
/// Cooked `AfterburnerPool_{LightRunner,BanditTechnical}.BaseOnIdleRegenerationDelay` (`5.0 s`;
/// `UNVERIFIED` live).
pub const COOKED_AFTERBURNER_REGEN_DELAY_SEC: f32 = 5.0;
/// Cooked `Class_LightRunnerMG.AfterburnerBoostTime` (`4.0 s`; `UNVERIFIED` live).
pub const COOKED_RUNNER_BOOST_TIME_SEC: f32 = 4.0;
/// Cooked `Class_CatapultTechnical.AfterburnerBoostTime` (`10.0 s`; `UNVERIFIED` live).
pub const COOKED_TECHNICAL_BOOST_TIME_SEC: f32 = 10.0;
/// Cooked `Vehicle_LightRunnerMG` / `Vehicle_CatapultTechnical.DamageSmokeThreshhold` (`0.70`;
/// `UNVERIFIED` live).
pub const COOKED_DAMAGE_SMOKE_THRESHOLD: f32 = 0.70;
/// Cooked `Vehicle_LightRunnerMG` / `Vehicle_CatapultTechnical.HeavyDamageSmokeThreshhold` (`0.33`;
/// `UNVERIFIED` live).
pub const COOKED_HEAVY_DAMAGE_SMOKE_THRESHOLD: f32 = 0.33;
/// Cooked `HealthPool_Player{LightRunners,Technical}.PercPulseResourceLow` (`0.20` — critical
/// burning / eject warning threshold; `UNVERIFIED` live).
pub const COOKED_LOW_HEALTH_PULSE_THRESHOLD: f32 = 0.20;
/// Cooked `VehicleClassDefinition.PlayerHealthDamagePercentOnVehicleDeath` (`0.40` — strips 40%
/// of occupant HP on vehicle destruction in `WillowVehicle.ProcessOneEjectedPassenger`; `UNVERIFIED` live).
pub const COOKED_PLAYER_HEALTH_DAMAGE_PCT_ON_VEHICLE_DEATH: f32 = 0.40;
/// Cooked `VehicleClassDefinition.PlayerShieldDamagePercentOnVehicleDeath` (`1.00` — strips 100%
/// of occupant shield on vehicle destruction in `WillowVehicle.ProcessOneEjectedPassenger`; `UNVERIFIED` live).
pub const COOKED_PLAYER_SHIELD_DAMAGE_PCT_ON_VEHICLE_DEATH: f32 = 1.00;
/// Cooked `Vehicle_LightRunnerMG.ExplosionRadius` (`512.0 uu`; `UNVERIFIED` live).
pub const COOKED_VEHICLE_EXPLOSION_RADIUS_UU: f32 = 512.0;
/// Cooked `Vehicle_LightRunnerMG` / `Vehicle_CatapultTechnical.CustomGravityZ` (`-2400.0 uu/s^2`;
/// `UNVERIFIED` live).
pub const COOKED_VEHICLE_GRAVITY_Z_UU: f64 = -2400.0;
/// Cooked `Init_VehicleDamage` base multiplier (`8.0 * 1.13^level`, min `5.0`; `UNVERIFIED` live).
pub const COOKED_VEHICLE_COLLISION_DAMAGE_BASE: f32 = 8.0;
/// Cooked `Init_VehicleDamage` range-restriction minimum (`5.0`; `UNVERIFIED` live).
pub const COOKED_VEHICLE_COLLISION_DAMAGE_MIN: f32 = 5.0;
/// Cooked `Class_LightRunnerMG.VehicleImpactDamage.Formula.BaseValueScaleConstant` (`2.4`;
/// `UNVERIFIED` live).
pub const COOKED_VEHICLE_IMPACT_DAMAGE_SCALE: f32 = 2.4;
/// Cooked `Class_LightRunnerMG.VehicleRunOverDamage.Formula.BaseValueScaleConstant` (`1.2`;
/// `UNVERIFIED` live).
pub const COOKED_VEHICLE_RUNOVER_DAMAGE_SCALE: f32 = 1.2;
/// Cooked high-speed `DmgType_VehicleCollision` cutover (`VehicleImpactDamage.DamageTypes[1].Speed = 2500.0`;
/// `UNVERIFIED` live).
pub const COOKED_VEHICLE_COLLISION_HIGH_SPEED_THRESHOLD_UU: f32 = 2500.0;
/// Cooked `WillowVehicleBase.ExitLocationIsSafeToUse.PerAttemptZAdjustment.Z` (`30.0 uu`;
/// `UNVERIFIED` live).
pub const COOKED_EXIT_Z_STEP_UU: f64 = 30.0;
/// Cooked `WillowVehicleBase.ExitLocationIsSafeToUse` recursion ceiling (`9` vertical probes;
/// `UNVERIFIED` live).
pub const COOKED_EXIT_MAX_Z_ATTEMPTS: usize = 9;
/// Cooked `coax_mg` driver turret yaw & pitch half-cone (`45 deg = PI/4` on both Runner & Technical
/// `WillowSkelControl_TurretConstrained`; `UNVERIFIED` live).
pub const COOKED_COAX_AIM_LIMIT_RAD: f64 = PI / 4.0;
/// Cooked `LightVehicle_turret_pitch` minimum elevation (`-10 deg`; `UNVERIFIED` live).
pub const COOKED_RUNNER_TURRET_MIN_PITCH_RAD: f64 = -10.0 * PI / 180.0;
/// Cooked `LightVehicle_turret_pitch` maximum elevation (`+30 deg`; `UNVERIFIED` live).
pub const COOKED_RUNNER_TURRET_MAX_PITCH_RAD: f64 = 30.0 * PI / 180.0;
/// Cooked `WillowSkelControl_TurretConstrained.LagDegreesPerSecond*` (`1440 deg/s`; `UNVERIFIED` live).
pub const COOKED_TURRET_SLEW_RATE_DEG_PER_SEC: f64 = 1440.0;
/// Additional FOV kick (degrees) when a vehicle lacks a higher cooked `AfterburnerMaxFOV`
/// (`UNVERIFIED` host stand-in).
pub const DEFAULT_BOOST_FOV_KICK_DEG: f32 = 12.0;
/// Base explosion damage dealt on vehicle destruction at level 1 (`UNVERIFIED` host stand-in).
pub const VEHICLE_DETONATION_BASE_DAMAGE: f32 = 200.0;
/// Frequency (Hz) of the critical burning / eject-warning HUD pulse (`UNVERIFIED` host stand-in).
pub const VEHICLE_EJECT_WARNING_PULSE_HZ: f64 = 2.5;
/// Maximum queued [`VehicleDamageStageTransition`] events retained per vehicle (`UNVERIFIED`).
const MAX_PENDING_STAGE_TRANSITIONS: usize = 32;
/// Maximum queued [`VehicleDetonationEvent`] events retained per vehicle (`UNVERIFIED`).
const MAX_PENDING_DETONATION_EVENTS: usize = 4;
/// Conversion factor from UE3 uu/s (`1 uu ~ 1 cm`) to km/h for HUD display (`UNVERIFIED`).
const UU_PER_SEC_TO_KMH: f32 = 0.036;

/// Maximum downward floor-grounding probe reach (uu) used when validating safe vehicle dismount
/// coordinates on sloped terrain (`UNVERIFIED` host stand-in).
const EXIT_GROUND_PROBE_DOWN_UU: f64 = 180.0;
/// Maximum drop (uu) below vehicle ground contact accepted by the safe dismount floor probe
/// (`UNVERIFIED` host stand-in).
const EXIT_MAX_DROP_BELOW_VEHICLE_UU: f64 = 120.0;
/// Player standing capsule radius used by safe vehicle exit collision validation (`UNVERIFIED`).

const PLAYER_EXIT_CAPSULE_RADIUS_UU: f64 = 34.0;
/// Player standing capsule half-height used by safe vehicle exit collision validation (`UNVERIFIED`).
const PLAYER_EXIT_CAPSULE_HALF_HEIGHT_UU: f64 = 82.0;

/// Cooked `WillowVehicle` chassis, handling, boost, health, and ramming calibration snapshot read
/// from `GD_Runner_Streaming_SF.upk` / `GD_BTech_Streaming_SF.upk` (`UNVERIFIED` in live game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CookedVehicleProfile {
    pub class_def_path: &'static str,
    pub handling_def_path: &'static str,
    pub afterburner_pool_path: &'static str,
    pub health_pool_path: &'static str,
    pub max_speed_cap_uu: f32,
    pub torque_top_speed_uu: f32,
    pub reverse_torque_cutoff_uu: f32,
    pub afterburner_speed_uu: f32,
    pub afterburner_boost_time_sec: f32,
    pub afterburner_activation_speed_uu: f32,
    pub afterburner_min_speed_uu: f32,
    pub afterburner_max_fov_deg: f32,
    pub afterburner_pool_max: f32,
    pub afterburner_regen_rate: f32,
    pub afterburner_regen_delay_sec: f32,
    pub steer_speed_deg_per_sec: f32,
    pub wheel_radius_uu: f32,
    pub wheel_lat_slip_factor: f32,
    pub suspension_travel_uu: f32,
    pub suspension_stiffness: f32,
    pub suspension_damping: f32,
    pub health_pool_scale_constant: f32,
    pub health_idle_regen_rate: f32,
    pub health_idle_regen_delay_sec: f32,
    pub damage_smoke_threshold: f32,
    pub heavy_damage_smoke_threshold: f32,
    pub low_health_pulse_threshold: f32,
    pub seat_count: usize,
}

/// Cooked vehicle weapon parameters read from `WeaponType_{FrontMachineGun,MachineGun,RocketLauncher,SawBlade,Catapult}`
/// and their `ProjectileDefinition` / `FiringModeDefinition` exports (`UNVERIFIED` in live game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CookedTurretWeaponSpec {
    pub weapon_type_path: &'static str,
    pub fire_rate_sec: f32,
    pub clip_size: u32,
    pub reload_time_sec: f32,
    pub ammo_regen_rate_per_sec: f32,
    pub spread_deg: f32,
    pub projectile_speed_uu: f32,
    pub damage_radius_uu: f32,
    pub projectiles_per_shot: u8,
    pub zoomed_end_fov_deg: f32,
    pub heat_per_shot: f32,
}

/// Vehicle seat role modeled from `WillowVehicle.Seats` / `WillowVehicleSeatDefinition`
/// (`GD_Runner_Streaming_SF.upk` 2 seats; `GD_BTech_Streaming_SF.upk` 4 seats; `UNVERIFIED` live).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VehicleSeatRole {
    /// Seat 0: Driver steering, throttle, afterburner, and coax nose MG (`coax_mg`, `±45°`).
    #[default]
    Driver,
    /// Seat 1: Roof turret gunner (`360°` yaw, primary turret weapon).
    Gunner,
    /// Seat 2 (`BanditTechnical` only): Left truck-bed attached rider (`PreferredExitSide = 3`).
    RearPassengerLeft,
    /// Seat 3 (`BanditTechnical` only): Right truck-bed attached rider (`PreferredExitSide = 3`).
    RearPassengerRight,
}

impl VehicleSeatRole {
    /// Zero-based UE3 seat index inside `VehicleClassDefinition.Seats`.
    pub const fn seat_index(self) -> usize {
        match self {
            Self::Driver => 0,
            Self::Gunner => 1,
            Self::RearPassengerLeft => 2,
            Self::RearPassengerRight => 3,
        }
    }

    /// Cooked `WillowVehicleSeatDefinition.PreferredExitSide` (`0` = Left, `1` = Right, `3` = Rear;
    /// `UNVERIFIED` live).
    pub const fn preferred_exit_side(self) -> u8 {
        match self {
            Self::Driver => 0,
            Self::Gunner => 1,
            Self::RearPassengerLeft | Self::RearPassengerRight => 3,
        }
    }
}

/// Visual/audio damage & critical burning state derived from cooked `DamageSmokeThreshhold` (`0.70`),
/// `HeavyDamageSmokeThreshhold` (`0.33`), and `PercPulseResourceLow` (`0.20`) (`UNVERIFIED` live).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VehicleDamageStage {
    Healthy,
    LightSmoke,
    HeavySmokeBurning,
    CriticalEjectWarning,
    Destroyed,
}

/// Occupant health & shield penalty applied when a vehicle explodes around seated players,
/// mirroring `WillowVehicle.ProcessOneEjectedPassenger` (`PlayerShieldDamagePercentOnVehicleDeath = 1.0`,
/// `PlayerHealthDamagePercentOnVehicleDeath = 0.4`; `UNVERIFIED` live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleDeathOccupantPenalty {
    pub remaining_health: f32,
    pub remaining_shield: f32,
    pub health_damage_taken: f32,
    pub shield_damage_taken: f32,
}

/// Live-ready vehicle damage, burning, eject-warning, boost-FOV, and speed telemetry snapshot
/// for `play/` HUD, audio, and VFX integration (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleDamageTelemetry {
    pub stage: VehicleDamageStage,
    pub health_fraction: f32,
    pub eject_warning_active: bool,
    pub eject_warning_pulse_01: f32,
    pub smoke_intensity_01: f32,
    pub fire_intensity_01: f32,
    pub boost_fov_kick_deg: f32,
    pub speed_kmh_display: f32,
}

/// Rising-edge [`VehicleDamageStage`] transition emitted when a vehicle crosses between
/// `Healthy`, `LightSmoke`, `HeavySmokeBurning`, `CriticalEjectWarning`, and `Destroyed` so
/// audio/VFX cues fire once per crossing instead of every frame (`UNVERIFIED` live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleDamageStageTransition {
    pub from: VehicleDamageStage,
    pub to: VehicleDamageStage,
    pub health_fraction: f32,
    pub position: [f64; 3],
}

/// One-shot detonation event emitted once when a vehicle is destroyed, carrying cooked
/// `512 uu` explosion radius and occupant eject penalty (`40%` HP / `100%` shield;
/// `UNVERIFIED` live / host placement).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleDetonationEvent {
    pub position: [f64; 3],
    pub explosion_radius_uu: f32,
    pub explosion_damage: f32,
    pub occupant_hp_fraction_penalty: f32,
    pub occupant_shield_depleted: bool,
    pub safe_eject_pos: [f64; 3],
}

/// Deterministic clip, reload, and overheat cadence state for one mounted vehicle weapon
/// (`WeaponType_*` `ClipSize`, `ReloadTime`, `AmmoRegenerationRate` cooked; overheat curve
/// `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleWeaponState {
    pub clip_size: u32,
    pub ammo_in_clip: u32,
    pub reload_time_sec: f32,
    pub reload_remaining_sec: f32,
    pub ammo_regen_rate_per_sec: f32,
    pub ammo_regen_accum: f32,
    /// Normalized weapon barrel heat in `0.0..=1.0` (`UNVERIFIED` host stand-in).
    pub heat: f32,
    pub heat_per_shot: f32,
    pub cool_rate_per_sec: f32,
    pub overheated: bool,
}

impl VehicleWeaponState {
    /// Constructs weapon cadence state from a [`CookedTurretWeaponSpec`].
    pub const fn from_cooked_spec(spec: CookedTurretWeaponSpec) -> Self {
        let clip = if spec.clip_size == 0 { 1 } else { spec.clip_size };
        Self {
            clip_size: clip,
            ammo_in_clip: clip,
            reload_time_sec: spec.reload_time_sec,
            reload_remaining_sec: 0.0,
            ammo_regen_rate_per_sec: spec.ammo_regen_rate_per_sec,
            ammo_regen_accum: 0.0,
            heat: 0.0,
            heat_per_shot: spec.heat_per_shot,
            cool_rate_per_sec: 0.26,
            overheated: false,
        }
    }

    /// True while reloading or cooling down from an overheat lockout.
    pub const fn is_reloading(&self) -> bool {
        self.reload_remaining_sec > 0.0
    }

    /// True when the weapon can emit a shot right now (not reloading, not overheated, ammo > 0).
    pub const fn can_fire(&self) -> bool {
        !self.overheated && self.reload_remaining_sec <= 0.0 && self.ammo_in_clip > 0
    }

    /// Consumes one shot from the magazine, triggers automatic reload on empty clip, and adds
    /// barrel heat (locking out at `heat >= 1.0` until cooled below `0.25`; `UNVERIFIED`).
    pub fn consume_shot(&mut self) -> bool {
        if self.clip_size == 0 {
            self.clip_size = 1;
        }
        if self.ammo_in_clip > self.clip_size {
            self.ammo_in_clip = self.clip_size;
        }
        if !self.heat.is_finite() {
            self.heat = 0.0;
            self.overheated = false;
        }
        if !self.reload_remaining_sec.is_finite() {
            self.reload_remaining_sec = 0.0;
        }
        if !self.can_fire() {
            return false;
        }
        self.ammo_in_clip = self.ammo_in_clip.saturating_sub(1);
        if self.heat_per_shot.is_finite() && self.heat_per_shot > 0.0 {
            self.heat = (self.heat + self.heat_per_shot).clamp(0.0, 1.0);
            if self.heat >= 1.0 {
                self.overheated = true;
            }
        }
        let regen = if self.ammo_regen_rate_per_sec.is_finite() {
            self.ammo_regen_rate_per_sec
        } else {
            0.0
        };
        let reload_time = if self.reload_time_sec.is_finite() {
            self.reload_time_sec
        } else {
            0.0
        };
        if self.ammo_in_clip == 0 && regen <= 0.0 && reload_time > 0.0 {
            self.reload_remaining_sec = reload_time;
        }
        true
    }

    /// Manually initiates a reload if the clip is below capacity and not already reloading.
    pub fn trigger_reload(&mut self) -> bool {
        if !self.reload_remaining_sec.is_finite() {
            self.reload_remaining_sec = 0.0;
        }
        let reload_time = if self.reload_time_sec.is_finite() {
            self.reload_time_sec
        } else {
            0.0
        };
        if self.is_reloading() || self.ammo_in_clip >= self.clip_size || reload_time <= 0.0 {
            return false;
        }
        self.reload_remaining_sec = reload_time;
        true
    }

    /// Advances reload timer, passive rocket-pod ammo regen, and barrel cooling by `dt_sec`.
    pub fn step(&mut self, dt_sec: f32) {
        if self.clip_size == 0 {
            self.clip_size = 1;
        }
        if self.ammo_in_clip > self.clip_size {
            self.ammo_in_clip = self.clip_size;
        }
        if !self.reload_remaining_sec.is_finite() || self.reload_remaining_sec < 0.0 {
            self.reload_remaining_sec = 0.0;
        }
        if !self.ammo_regen_accum.is_finite() || self.ammo_regen_accum < 0.0 {
            self.ammo_regen_accum = 0.0;
        }
        if !self.heat.is_finite() || self.heat < 0.0 {
            self.heat = 0.0;
            self.overheated = false;
        } else if self.heat > 1.0 {
            self.heat = 1.0;
        }
        let dt = sanitize_dt(dt_sec) as f32;
        if dt <= 0.0 {
            return;
        }
        if self.reload_remaining_sec > 0.0 {
            self.reload_remaining_sec = (self.reload_remaining_sec - dt).max(0.0);
            if self.reload_remaining_sec <= 0.0 {
                self.ammo_in_clip = self.clip_size;
            }
        } else if self.ammo_regen_rate_per_sec.is_finite()
            && self.ammo_regen_rate_per_sec > 0.0
            && self.ammo_in_clip < self.clip_size
        {
            let next_accum = self.ammo_regen_accum + self.ammo_regen_rate_per_sec * dt;
            self.ammo_regen_accum = if next_accum.is_finite() { next_accum } else { 0.0 };
            if self.ammo_regen_accum >= 1.0 {
                let gained_f = self.ammo_regen_accum.floor();
                let gained = if gained_f >= u32::MAX as f32 {
                    self.clip_size
                } else {
                    gained_f as u32
                };
                self.ammo_regen_accum = (self.ammo_regen_accum - gained_f).max(0.0);
                self.ammo_in_clip = (self.ammo_in_clip.saturating_add(gained)).min(self.clip_size);
            }
        }
        if self.heat > 0.0 {
            let cool = if self.cool_rate_per_sec.is_finite() && self.cool_rate_per_sec > 0.0 {
                self.cool_rate_per_sec
            } else { 0.26 };
            self.heat = (self.heat - cool * dt).clamp(0.0, 1.0);
            if self.overheated && self.heat <= 0.25 {
                self.overheated = false;
            }
        }
    }
}

/// Which exit candidate direction succeeded in [`VehicleInstance::exit_driver_with_collision`]
/// (`WillowVehicleBase.FindAutoExitGearbox` + `GetDefaultExitLocation`; `UNVERIFIED` live).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VehicleExitSide {
    Left,
    Right,
    Rear,
    Front,
    RoofFallback,
}

/// Result of a vehicle destruction event resolved with collision-validated emergency eject and
/// occupant FFYL safety hook data (`UNVERIFIED` in live game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleEmergencyEjectOutcome {
    /// Whether the vehicle transitioned to `destroyed` on this hit.
    pub destroyed: bool,
    /// Whether an occupant was seated when the vehicle detonated.
    pub occupant_ejected: bool,
    /// Collision-validated safe eject position and exit candidate diagnostics.
    pub safe_exit: VehicleSafeExitResult,
    /// Occupant health & shield penalty (`40%` HP / `100%` shield cooked defaults; `None` if empty).
    pub occupant_penalty: Option<VehicleDeathOccupantPenalty>,
    /// `true` when the ejected occupant should enter Fight For Your Life (HP depleted to `<= 0.0`).
    pub triggers_ffyl: bool,
}

/// Collision-validated safe dismount result returned by [`VehicleInstance::exit_driver_with_collision`]
/// (`WillowVehicleBase.FindAutoExitGearbox` + `ExitLocationIsSafeToUse`; `UNVERIFIED` live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleSafeExitResult {
    pub position: [f64; 3],
    pub side: VehicleExitSide,
    pub radial_ring: u8,
    pub z_adjust_steps: u8,
    pub used_roof_fallback: bool,
}

/// Catch-A-Ride vehicle chassis archetype (`UNVERIFIED` host stand-in physics tuning).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VehicleChassisKind {
    /// Outrunner archetype: nimble, high top speed (`1450.0` uu/s), turbo boost (`2150.0` uu/s),
    /// machine gun or rocket launcher turret, `600.0` base HP (`UNVERIFIED`).
    #[default]
    LightRunner,
    /// Bandit Technical: heavier, durable (`900.0` base HP), top speed (`1220.0` uu/s), turbo
    /// boost (`1850.0` uu/s), sawblade/catapult or heavy MG turret (`UNVERIFIED`).
    BanditTechnical,
}

impl VehicleChassisKind {
    /// All supported chassis archetypes in deterministic display order.
    pub const fn all() -> &'static [VehicleChassisKind] {
        &[
            VehicleChassisKind::LightRunner,
            VehicleChassisKind::BanditTechnical,
        ]
    }

    /// Cycles to the next chassis archetype for kiosk selection.
    pub const fn next(self) -> Self {
        match self {
            Self::LightRunner => Self::BanditTechnical,
            Self::BanditTechnical => Self::LightRunner,
        }
    }

    /// Human-readable display label (`UNVERIFIED` host stand-in).
    pub const fn label(self) -> &'static str {
        match self {
            Self::LightRunner => "Light Runner",
            Self::BanditTechnical => "Bandit Technical",
        }
    }

    /// Base hit points at level 1 (`UNVERIFIED` host stand-in).
    pub const fn base_health(self) -> f32 {
        match self {
            Self::LightRunner => 600.0,
            Self::BanditTechnical => 900.0,
        }
    }

    /// Level-scaled maximum hit points (`UNVERIFIED` host stand-in).
    pub fn health_at_level(self, player_level: u8) -> f32 {
        self.base_health() * level_scale(player_level)
    }

    /// Normal full-throttle top speed in uu/s (`UNVERIFIED` host stand-in).
    pub const fn top_speed_uu(self) -> f32 {
        match self {
            Self::LightRunner => 1450.0,
            Self::BanditTechnical => 1220.0,
        }
    }

    /// Afterburner turbo boost top speed in uu/s (`UNVERIFIED` host stand-in).
    pub const fn boost_speed_uu(self) -> f32 {
        match self {
            Self::LightRunner => 2150.0,
            Self::BanditTechnical => 1850.0,
        }
    }

    /// Maximum reverse speed in uu/s (`UNVERIFIED` host stand-in).
    pub const fn reverse_speed_uu(self) -> f32 {
        match self {
            Self::LightRunner => 520.0,
            Self::BanditTechnical => 440.0,
        }
    }

    /// Forward acceleration in uu/s^2 (`UNVERIFIED` host stand-in).
    pub const fn accel_uu(self) -> f32 {
        match self {
            Self::LightRunner => 1350.0,
            Self::BanditTechnical => 980.0,
        }
    }

    /// Turbo boost forward acceleration in uu/s^2 (`UNVERIFIED` host stand-in).
    pub const fn boost_accel_uu(self) -> f32 {
        match self {
            Self::LightRunner => 2200.0,
            Self::BanditTechnical => 1750.0,
        }
    }

    /// Active braking deceleration in uu/s^2 (`UNVERIFIED` host stand-in).
    pub const fn brake_decel_uu(self) -> f32 {
        match self {
            Self::LightRunner => 2100.0,
            Self::BanditTechnical => 1700.0,
        }
    }

    /// Rolling coast drag deceleration in uu/s^2 (`UNVERIFIED` host stand-in).
    pub const fn coast_drag_uu(self) -> f32 {
        match self {
            Self::LightRunner => 420.0,
            Self::BanditTechnical => 360.0,
        }
    }

    /// Base steering angular velocity in rad/s at full steering speed (`UNVERIFIED` host stand-in).
    pub const fn turn_rate_rad(self) -> f64 {
        match self {
            Self::LightRunner => 2.15,
            Self::BanditTechnical => 1.70,
        }
    }

    /// Turn-rate multiplier while the handbrake is held (`UNVERIFIED` host stand-in).
    pub const fn handbrake_turn_mult(self) -> f64 {
        match self {
            Self::LightRunner => 1.55,
            Self::BanditTechnical => 1.45,
        }
    }

    /// Normal tire lateral grip damping rate (1/s; `UNVERIFIED` host stand-in).
    pub const fn lateral_grip(self) -> f64 {
        match self {
            Self::LightRunner => 6.5,
            Self::BanditTechnical => 5.2,
        }
    }

    /// Approximate hull half-extents `[half_length_x, half_width_y, half_height_z]` in uu
    /// for 3D proxy rendering and dismount clearance (`UNVERIFIED` host stand-in).
    pub const fn half_extents_uu(self) -> [f32; 3] {
        match self {
            Self::LightRunner => [135.0, 82.0, 58.0],
            Self::BanditTechnical => [168.0, 98.0, 74.0],
        }
    }

    /// Approximate wheel radius in uu for visual wheel rotation (`UNVERIFIED` host stand-in).
    pub const fn wheel_radius_uu(self) -> f32 {
        match self {
            Self::LightRunner => 34.0,
            Self::BanditTechnical => 42.0,
        }
    }

    /// Approximate wheel tread half-width in uu for 3D solid tire rendering (`UNVERIFIED` host stand-in).
    pub const fn wheel_half_width_uu(self) -> f32 {
        match self {
            Self::LightRunner => 14.0,
            Self::BanditTechnical => 18.0,
        }
    }

    /// Local wheel hub offsets `[FL, FR, RL, RR]` in UE3 vehicle space (`+X` forward, `+Y` right,
    /// `+Z` up from ground contact; `UNVERIFIED` host stand-in).
    pub const fn wheel_offsets_local_uu(self) -> [[f64; 3]; 4] {
        let (fx, rx, ty, az) = match self {
            Self::LightRunner => (88.0, -92.0, 74.0, 34.0),
            Self::BanditTechnical => (112.0, -114.0, 88.0, 42.0),
        };
        [[fx, -ty, az], [fx, ty, az], [rx, -ty, az], [rx, ty, az]]
    }

    /// Optional cooked UE3 skeletal/static mesh lookup hints for this chassis (cooked streaming
    /// package names `GD_Runner_Streaming_SF` / `GD_BTech_Streaming_SF`; `UNVERIFIED` in live game;
    /// no game assets or export indices are embedded).
    pub const fn cooked_asset_hint(self) -> VehicleCookedAssetHint {
        match self {
            Self::LightRunner => VehicleCookedAssetHint {
                archetype_key: "Veh_LightRunner",
                candidate_packages: &["GD_Runner_Streaming_SF", "GD_Runner_SF", "Startup"],
                mesh_name_hints: &["Veh_LightRunner", "Runner_Body", "LightRunner"],
                wheel_bone_hints: &["B_Wheel_L_F", "B_Wheel_R_F", "B_Wheel_L_R", "B_Wheel_R_R"],
                turret_bone_hint: "B_Turret",
            },
            Self::BanditTechnical => VehicleCookedAssetHint {
                archetype_key: "BanditTechnical",
                candidate_packages: &["GD_BTech_Streaming_SF", "GD_BanditTechnical_SF", "Startup"],
                mesh_name_hints: &["BanditTechnical", "Veh_BanditTechnical", "Technical_Body"],
                wheel_bone_hints: &["F_L_Wheel", "F_R_Wheel", "R_L_Wheel", "R_R_Wheel"],
                turret_bone_hint: "Turret",
            },
        }
    }

    /// Cooked `WillowVehicle` parameters decoded from `GD_Runner_Streaming_SF.upk` and
    /// `GD_BTech_Streaming_SF.upk` (`UNVERIFIED` in live game per `AGENTS.md` rule 7).
    pub const fn cooked_profile(self) -> CookedVehicleProfile {
        match self {
            Self::LightRunner => CookedVehicleProfile {
                class_def_path: "GD_Runner_Streaming.Archetype.Class_LightRunnerMG",
                handling_def_path: "GD_Runner_Streaming.Handling.HandlingDef_LightRunner",
                afterburner_pool_path: "GD_Runner_Streaming.ResourcePools.AfterburnerPool_LightRunner",
                health_pool_path: "GD_Runner_Streaming.ResourcePools.HealthPool_PlayerLightRunners",
                max_speed_cap_uu: 4500.0,
                torque_top_speed_uu: 2950.0,
                reverse_torque_cutoff_uu: 1800.0,
                afterburner_speed_uu: 3500.0,
                afterburner_boost_time_sec: COOKED_RUNNER_BOOST_TIME_SEC,
                afterburner_activation_speed_uu: 1700.0,
                afterburner_min_speed_uu: 800.0,
                afterburner_max_fov_deg: 100.0,
                afterburner_pool_max: COOKED_AFTERBURNER_POOL_MAX,
                afterburner_regen_rate: COOKED_AFTERBURNER_REGEN_RATE_PER_SEC,
                afterburner_regen_delay_sec: COOKED_AFTERBURNER_REGEN_DELAY_SEC,
                steer_speed_deg_per_sec: 110.0,
                wheel_radius_uu: 52.5,
                wheel_lat_slip_factor: 3.5,
                suspension_travel_uu: 45.0,
                suspension_stiffness: 125.0,
                suspension_damping: 1.75,
                health_pool_scale_constant: 5.0,
                health_idle_regen_rate: 0.25,
                health_idle_regen_delay_sec: 10.0,
                damage_smoke_threshold: COOKED_DAMAGE_SMOKE_THRESHOLD,
                heavy_damage_smoke_threshold: COOKED_HEAVY_DAMAGE_SMOKE_THRESHOLD,
                low_health_pulse_threshold: COOKED_LOW_HEALTH_PULSE_THRESHOLD,
                seat_count: 2,
            },
            Self::BanditTechnical => CookedVehicleProfile {
                class_def_path: "GD_BTech_Streaming.ClassDefinition.Class_SawBladeTechnical",
                handling_def_path: "GD_BanditTechnical.Handling.HandlingDef_BanditTechnical",
                afterburner_pool_path: "GD_BanditTechnical.ResourcePools.AfterburnerPool_BanditTechnical",
                health_pool_path: "GD_BanditTechnical.ResourcePools.HealthPool_PlayerTechnical",
                max_speed_cap_uu: 5000.0,
                torque_top_speed_uu: 2950.0,
                reverse_torque_cutoff_uu: 1800.0,
                afterburner_speed_uu: 4400.0,
                afterburner_boost_time_sec: COOKED_TECHNICAL_BOOST_TIME_SEC,
                afterburner_activation_speed_uu: 2000.0,
                afterburner_min_speed_uu: 1000.0,
                afterburner_max_fov_deg: 90.0,
                afterburner_pool_max: COOKED_AFTERBURNER_POOL_MAX,
                afterburner_regen_rate: COOKED_AFTERBURNER_REGEN_RATE_PER_SEC,
                afterburner_regen_delay_sec: COOKED_AFTERBURNER_REGEN_DELAY_SEC,
                steer_speed_deg_per_sec: 110.0,
                wheel_radius_uu: 60.0,
                wheel_lat_slip_factor: 2.5,
                suspension_travel_uu: 120.0,
                suspension_stiffness: 260.0,
                suspension_damping: 7.0,
                health_pool_scale_constant: 6.0,
                health_idle_regen_rate: 0.10,
                health_idle_regen_delay_sec: 16.0,
                damage_smoke_threshold: COOKED_DAMAGE_SMOKE_THRESHOLD,
                heavy_damage_smoke_threshold: COOKED_HEAVY_DAMAGE_SMOKE_THRESHOLD,
                low_health_pulse_threshold: COOKED_LOW_HEALTH_PULSE_THRESHOLD,
                seat_count: 4,
            },
        }
    }

    /// Evaluates the cooked `HandlingDef_{LightRunner,BanditTechnical}.MaxSteerAngleCurve`
    /// piecewise-linear curve (`[(0, 45°), (1500, 40°), (2000, 35°), (2900, 25°), (4400, 10°)]`)
    /// returning maximum wheel steering angle in radians (`UNVERIFIED` in live game).
    pub fn cooked_max_steer_angle_rad(self, planar_speed_uu: f64) -> f64 {
        let s = if planar_speed_uu.is_finite() { planar_speed_uu.abs() } else { 0.0 };
        const KNOTS: [(f64, f64); 5] =
            [(0.0, 45.0), (1500.0, 40.0), (2000.0, 35.0), (2900.0, 25.0), (4400.0, 10.0)];
        let deg = eval_piecewise_linear(&KNOTS, s);
        deg * PI / 180.0
    }

    /// Evaluates the cooked `Class_{Catapult,SawBlade}Technical.SpeedVDamageCurve`
    /// (`[(0, 0.0), (200, 0.3), (500, 1.0), (1000, 1.8)]`, clamped above `1000 uu/s`; `UNVERIFIED`
    /// in live game).
    pub fn cooked_speed_damage_multiplier(planar_speed_uu: f64) -> f32 {
        let s = if planar_speed_uu.is_finite() && planar_speed_uu > 0.0 { planar_speed_uu } else { 0.0 };
        const KNOTS: [(f64, f64); 4] = [(0.0, 0.0), (200.0, 0.3), (500.0, 1.0), (1000.0, 1.8)];
        eval_piecewise_linear(&KNOTS, s) as f32
    }

    /// Evaluates cooked vehicle collision/run-over damage from `Init_VehicleDamage`
    /// (`max(5.0, 8.0 * 1.13^level)`), `VehicleImpactDamage` (`2.4x`) / `VehicleRunOverDamage`
    /// (`1.2x`), and `SpeedVDamageCurve` (`UNVERIFIED` in live game).
    pub fn cooked_ram_damage(self, vehicle_level: u8, planar_speed_uu: f64, is_run_over: bool) -> f32 {
        let speed_mult = Self::cooked_speed_damage_multiplier(planar_speed_uu);
        if speed_mult <= 0.0 {
            return 0.0;
        }
        let clamped_lvl = vehicle_level.clamp(MIN_VEHICLE_LEVEL, MAX_VEHICLE_LEVEL);
        let init_val = (COOKED_VEHICLE_COLLISION_DAMAGE_BASE
            * (pow_f64(VEHICLE_LEVEL_SCALE_BASE, f64::from(clamped_lvl)) as f32))
            .max(COOKED_VEHICLE_COLLISION_DAMAGE_MIN);
        let formula_scale = if is_run_over {
            COOKED_VEHICLE_RUNOVER_DAMAGE_SCALE
        } else {
            COOKED_VEHICLE_IMPACT_DAMAGE_SCALE
        };
        init_val * formula_scale * speed_mult * self.ram_damage_mult()
    }

    /// Available seats on this chassis in deterministic order (`LightRunner`: 2 seats;
    /// `BanditTechnical`: 4 seats; cooked `VehicleClassDefinition.Seats`, `UNVERIFIED` live).
    pub const fn seats(self) -> &'static [VehicleSeatRole] {
        match self {
            Self::LightRunner => &[VehicleSeatRole::Driver, VehicleSeatRole::Gunner],
            Self::BanditTechnical => &[
                VehicleSeatRole::Driver,
                VehicleSeatRole::Gunner,
                VehicleSeatRole::RearPassengerLeft,
                VehicleSeatRole::RearPassengerRight,
            ],
        }
    }

    /// Local turret muzzle mount offset `[x, y, z]` in uu (`UNVERIFIED` host stand-in).
    pub const fn turret_mount_offset_uu(self) -> [f64; 3] {
        match self {
            Self::LightRunner => [-18.0, 0.0, 92.0],
            Self::BanditTechnical => [-35.0, 0.0, 118.0],
        }
    }

    /// Chassis mass multiplier applied to roadkill ram damage (`UNVERIFIED` host stand-in).
    pub const fn ram_damage_mult(self) -> f32 {
        match self {
            Self::LightRunner => 1.0,
            Self::BanditTechnical => 1.35,
        }
    }

    /// Turret variants selectable for this chassis in the Catch-A-Ride kiosk (`UNVERIFIED`).
    pub const fn supported_turrets(self) -> &'static [VehicleTurretKind] {
        match self {
            Self::LightRunner => &[
                VehicleTurretKind::MachineGun,
                VehicleTurretKind::RocketLauncher,
            ],
            Self::BanditTechnical => &[
                VehicleTurretKind::SawbladeLauncher,
                VehicleTurretKind::MachineGun,
                VehicleTurretKind::BarrelCatapult,
            ],
        }
    }

    /// Default turret variant for this chassis (`UNVERIFIED`).
    pub const fn default_turret(self) -> VehicleTurretKind {
        match self {
            Self::LightRunner => VehicleTurretKind::MachineGun,
            Self::BanditTechnical => VehicleTurretKind::SawbladeLauncher,
        }
    }
}

/// Mounted vehicle weapon archetype (`UNVERIFIED` host stand-in combat tuning; cooked specs
/// exposed via [`VehicleTurretKind::cooked_weapon_spec`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VehicleTurretKind {
    /// Rapid-fire ballistic turret (`WeaponType_MachineGun` / `WeaponType_FrontMachineGun`).
    #[default]
    MachineGun,
    /// High-explosive rocket pod (`WeaponType_RocketLauncher`).
    RocketLauncher,
    /// Heavy bandit sawblade launcher (`WeaponType_SawBlade`, 3-blade fan pattern).
    SawbladeLauncher,
    /// Bandit Technical explosive barrel catapult (`WeaponType_Catapult`, `GD_BTech_Streaming_SF.upk`).
    BarrelCatapult,
}

impl VehicleTurretKind {
    /// All turret archetypes in deterministic order.
    pub const fn all() -> &'static [VehicleTurretKind] {
        &[
            VehicleTurretKind::MachineGun,
            VehicleTurretKind::RocketLauncher,
            VehicleTurretKind::SawbladeLauncher,
            VehicleTurretKind::BarrelCatapult,
        ]
    }

    /// Human-readable display label (`UNVERIFIED` host stand-in).
    pub const fn label(self) -> &'static str {
        match self {
            Self::MachineGun => "Machine Gun",
            Self::RocketLauncher => "Rocket Launcher",
            Self::SawbladeLauncher => "Sawblade Launcher",
            Self::BarrelCatapult => "Barrel Catapult",
        }
    }

    /// Seconds between consecutive shots (`UNVERIFIED` host stand-in; see
    /// [`Self::cooked_weapon_spec`] for cooked `WeaponType_*.FireRate`).
    pub const fn fire_interval_sec(self) -> f32 {
        match self {
            Self::MachineGun => 0.11,
            Self::RocketLauncher => 1.15,
            Self::SawbladeLauncher => 0.85,
            Self::BarrelCatapult => 1.25,
        }
    }

    /// Base damage per shot at level 1 (`UNVERIFIED` host stand-in).
    pub const fn base_damage(self) -> f32 {
        match self {
            Self::MachineGun => 28.0,
            Self::RocketLauncher => 165.0,
            Self::SawbladeLauncher => 140.0,
            Self::BarrelCatapult => 210.0,
        }
    }

    /// Level-scaled damage per shot (`UNVERIFIED` host stand-in).
    pub fn damage_at_level(self, player_level: u8) -> f32 {
        self.base_damage() * level_scale(player_level)
    }

    /// Projectile muzzle velocity in uu/s (`UNVERIFIED` host stand-in; see
    /// [`Self::cooked_weapon_spec`] for cooked `Projectile_*.SpeedFormula`).
    pub const fn projectile_speed_uu(self) -> f32 {
        match self {
            Self::MachineGun => 5200.0,
            Self::RocketLauncher => 2400.0,
            Self::SawbladeLauncher => 2900.0,
            Self::BarrelCatapult => 5200.0,
        }
    }

    /// Half-angle firing spread cone in radians (`UNVERIFIED` host stand-in).
    pub const fn spread_rad(self) -> f32 {
        match self {
            Self::MachineGun => 0.022,
            Self::RocketLauncher => 0.008,
            Self::SawbladeLauncher => 0.012,
            Self::BarrelCatapult => 0.015,
        }
    }

    /// Splash explosion radius in uu (`0.0` for ballistic rounds; `1024.0` for `BarrelCatapult`
    /// from cooked `Projectile_Catapult_ExplosiveBarrel.DamageRadius`; `UNVERIFIED` live).
    pub const fn explosive_radius_uu(self) -> f32 {
        match self {
            Self::MachineGun => 0.0,
            Self::RocketLauncher => 260.0,
            Self::SawbladeLauncher => 180.0,
            Self::BarrelCatapult => 1024.0,
        }
    }

    /// Barrel length from turret pivot to muzzle tip in uu (`UNVERIFIED` host stand-in).
    pub const fn barrel_length_uu(self) -> f64 {
        match self {
            Self::MachineGun => 58.0,
            Self::RocketLauncher => 44.0,
            Self::SawbladeLauncher => 50.0,
            Self::BarrelCatapult => 46.0,
        }
    }

    /// Cooked driver coax nose machine gun weapon specification (`WeaponType_FrontMachineGun` in
    /// `GD_Runner_Streaming_SF.upk` and `GD_BTech_Streaming_SF.upk`; `UNVERIFIED` in live game).
    pub const fn cooked_driver_coax_spec() -> CookedTurretWeaponSpec {
        CookedTurretWeaponSpec {
            weapon_type_path: "GD_Runner_Streaming.Weapon.WeaponTypes.WeaponType_FrontMachineGun",
            fire_rate_sec: 0.075,
            clip_size: 100,
            reload_time_sec: 3.0,
            ammo_regen_rate_per_sec: 0.0,
            spread_deg: 8.0,
            projectile_speed_uu: 5200.0,
            damage_radius_uu: 0.0,
            projectiles_per_shot: 1,
            zoomed_end_fov_deg: 60.0,
            heat_per_shot: 0.042,
        }
    }

    /// Cooked weapon parameters decoded from `GD_Runner_Streaming_SF.upk` and
    /// `GD_BTech_Streaming_SF.upk` (`UNVERIFIED` in live game).
    pub const fn cooked_weapon_spec(self) -> CookedTurretWeaponSpec {
        match self {
            Self::MachineGun => CookedTurretWeaponSpec {
                weapon_type_path: "GD_Runner_Streaming.Weapon.WeaponTypes.WeaponType_MachineGun",
                fire_rate_sec: 0.15,
                clip_size: 100,
                reload_time_sec: 3.0,
                ammo_regen_rate_per_sec: 0.0,
                spread_deg: 4.0,
                projectile_speed_uu: 5200.0,
                damage_radius_uu: 0.0,
                projectiles_per_shot: 1,
                zoomed_end_fov_deg: 30.0,
                heat_per_shot: 0.075,
            },
            Self::RocketLauncher => CookedTurretWeaponSpec {
                weapon_type_path:
                    "GD_Runner_Streaming.Weapon.WeaponTypes.WeaponType_RocketLauncher",
                fire_rate_sec: 1.0,
                clip_size: 3,
                reload_time_sec: 1.0,
                ammo_regen_rate_per_sec: 1.0,
                spread_deg: 0.0,
                projectile_speed_uu: 8000.0,
                damage_radius_uu: 250.0,
                projectiles_per_shot: 1,
                zoomed_end_fov_deg: 40.0,
                heat_per_shot: 0.0,
            },
            Self::SawbladeLauncher => CookedTurretWeaponSpec {
                weapon_type_path: "GD_BTech_Streaming.Weapon.WeaponTypes.WeaponType_SawBlade",
                fire_rate_sec: 0.23,
                clip_size: 1,
                reload_time_sec: 2.0,
                ammo_regen_rate_per_sec: 0.0,
                spread_deg: 5.0,
                projectile_speed_uu: 13000.0,
                damage_radius_uu: 0.0,
                projectiles_per_shot: 3,
                zoomed_end_fov_deg: 60.0,
                heat_per_shot: 0.0,
            },
            Self::BarrelCatapult => CookedTurretWeaponSpec {
                weapon_type_path: "GD_BTech_Streaming.Weapon.WeaponTypes.WeaponType_Catapult",
                fire_rate_sec: 1.25,
                clip_size: 3,
                reload_time_sec: 1.0,
                ammo_regen_rate_per_sec: 0.0,
                spread_deg: 2.0,
                projectile_speed_uu: 5200.0,
                damage_radius_uu: 1024.0,
                projectiles_per_shot: 1,
                zoomed_end_fov_deg: 60.0,
                heat_per_shot: 0.0,
            },
        }
    }
}

/// Three-zone linear RGB vehicle paint tint preset (`UNVERIFIED` clean-room host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleSkinTint {
    pub primary: [f32; 3],
    pub secondary: [f32; 3],
    pub accent: [f32; 3],
    pub label: &'static str,
}

/// Four clean-room host stand-in Catch-A-Ride paint presets (`UNVERIFIED`).
pub const VEHICLE_SKIN_PRESETS: [VehicleSkinTint; 4] = [
    VehicleSkinTint {
        primary: [0.68, 0.27, 0.11],
        secondary: [0.22, 0.20, 0.19],
        accent: [0.92, 0.72, 0.22],
        label: "Default Rust",
    },
    VehicleSkinTint {
        primary: [0.12, 0.34, 0.78],
        secondary: [0.18, 0.22, 0.28],
        accent: [0.24, 0.86, 0.96],
        label: "Cobalt Digi",
    },
    VehicleSkinTint {
        primary: [0.74, 0.11, 0.14],
        secondary: [0.14, 0.14, 0.16],
        accent: [0.95, 0.94, 0.92],
        label: "Crimson Stripe",
    },
    VehicleSkinTint {
        primary: [0.28, 0.48, 0.14],
        secondary: [0.16, 0.20, 0.13],
        accent: [0.74, 0.96, 0.18],
        label: "Acid Camo",
    },
];

/// Returns the paint preset for `index`, wrapping cleanly modulo [`VEHICLE_SKIN_PRESETS`].
pub const fn skin_preset(index: usize) -> VehicleSkinTint {
    VEHICLE_SKIN_PRESETS[index % VEHICLE_SKIN_PRESETS.len()]
}

/// Per-tick driver and turret control input for [`VehicleInstance::step`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleControlInput {
    /// Forward/reverse throttle in `-1.0..=1.0` (sanitized and clamped inside `step`).
    pub throttle: f32,
    /// Left/right steering in `-1.0..=1.0` (`+1.0` steers right in UE3 `+Y`; sanitized/clamped).
    pub steer: f32,
    /// Handbrake held for sharper yaw turn-in and reduced lateral tire grip (powerslide drift).
    pub handbrake: bool,
    /// Afterburner turbo boost held.
    pub boost: bool,
    /// Mounted turret trigger held.
    pub fire_turret: bool,
    /// World-space turret aim yaw in radians (`0` = `+X`, `+pi/2` = `+Y`).
    pub turret_yaw_rad: f32,
    /// World-space turret aim pitch in radians (positive aims upward toward `+Z`).
    pub turret_pitch_rad: f32,
}

/// One projectile emitted by a vehicle's mounted turret during [`VehicleInstance::step`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleTurretShot {
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    pub speed_uu: f32,
    pub damage: f32,
    pub explosive_radius_uu: f32,
    pub turret: VehicleTurretKind,
}

/// Outcome summary produced by one simulation step of [`VehicleInstance::step`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VehicleStepReport {
    pub shots_fired: Vec<VehicleTurretShot>,
    pub ram_impulse_speed_uu: f32,
    pub boost_active: bool,
    pub destroyed_this_tick: bool,
}

/// Procedural low-poly 3D mesh/capsule draw proxy descriptor for rendering deployed vehicles in
/// `ow-host` (`UNVERIFIED` host visual stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleRenderProxy {
    pub position: [f64; 3],
    pub yaw_rad: f64,
    pub pitch_rad: f64,
    pub roll_rad: f64,
    pub half_extents: [f32; 3],
    pub primary_rgb: [f32; 3],
    pub secondary_rgb: [f32; 3],
    pub accent_rgb: [f32; 3],
    pub wheel_spin_rad: f32,
    pub boost_glow: f32,
}

/// Live simulation state of one deployed Catch-A-Ride vehicle (`UNVERIFIED` host stand-in physics).
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleInstance {
    pub chassis: VehicleChassisKind,
    pub turret: VehicleTurretKind,
    pub skin_index: usize,
    pub level: u8,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw_rad: f64,
    pub pitch_rad: f64,
    pub roll_rad: f64,
    /// Non-negative horizontal speed magnitude in uu/s.
    pub speed_uu: f32,
    /// Turbo boost fuel fraction in `0.0..=1.0`.
    pub boost_fuel: f32,
    /// Remaining delay (seconds) before boost fuel starts recharging.
    pub boost_recharge_delay_sec: f32,
    /// Whether turbo boost was actively burning on the latest tick.
    pub boost_active: bool,
    /// Smoothed visual thruster glow intensity in `0.0..=1.0`.
    pub boost_glow: f32,
    pub health: f32,
    pub max_health: f32,
    pub driver_seated: bool,
    pub turret_cooldown_sec: f32,
    pub turret_yaw_rad: f64,
    pub turret_pitch_rad: f64,
    /// Cumulative wheel roll angle in radians for 3D wheel animation.
    pub wheel_spin_rad: f32,
    /// Live smoothed front-wheel steering deflection in radians (`+` steers right in UE3 `+Y`;
    /// `UNVERIFIED` host stand-in).
    pub steer_angle_rad: f32,
    /// Whether the vehicle's tires were seated on a ground surface on the latest step (`UNVERIFIED`).
    pub grounded: bool,
    /// Latest 4-wheel collision ground probe heights `[FL, FR, RL, RR]` in world Z (`UNVERIFIED`).
    pub wheel_ground_z: [Option<f64>; 4],
    /// Horizontal wall surface normal from the latest hull collision impact, if any (`UNVERIFIED`).
    pub last_wall_impact_normal: Option<[f64; 3]>,
    /// Inward impact speed (uu/s) recorded against a wall on the latest tick (`0.0` if no wall hit;
    /// `UNVERIFIED`).
    pub last_wall_impact_speed_uu: f32,
    pub destroyed: bool,
    /// Remaining wreck linger/respawn countdown (seconds) after destruction.
    pub respawn_timer_sec: f32,
    /// Deterministic shot counter for repeatable micro-spread patterns.
    shot_sequence: u32,
    /// One-shot flag so destruction triggered via [`Self::apply_damage`] is also reported on the
    /// next [`Self::step`] tick.
    pending_destroyed_report: bool,
    /// Bounded queue of fired turret shots drained by [`Self::take_turret_shots`].
    pending_turret_shots: Vec<VehicleTurretShot>,
    /// Deterministic per-target remaining ramming cooldowns (seconds) keyed by enemy entity ID.
    ram_target_cooldowns: BTreeMap<u64, f32>,
    /// Active seat occupied when `driver_seated == true` (`WillowVehicle.Seats`; `UNVERIFIED` live).
    active_seat: Option<VehicleSeatRole>,
    /// Mirrors `WillowVehicle.bDisableSeatSwap` (`UNVERIFIED` live).
    seat_swap_disabled: bool,
    /// Seat 0 driver coax nose machine-gun clip/reload/overheat cadence state (`UNVERIFIED`).
    driver_coax_weapon: VehicleWeaponState,
    /// Seat 1 mounted turret clip/reload/overheat cadence state (`UNVERIFIED`).
    gunner_turret_weapon: VehicleWeaponState,
    /// Optional vehicle shield pool (`0.0` on stock Runner/Technical; `WillowVehicle.GetShieldStrength`).
    shield: f32,
    max_shield: f32,
    shield_recharge_delay_sec: f32,
    shield_recharge_rate_per_sec: f32,
    /// Seconds elapsed since last damage received (gates cooked idle health/shield regen).
    time_since_last_damage_sec: f32,
    /// When `true` (constructed via [`Self::new_cooked_calibrated`]), applies cooked `AfterburnerPool_*`,
    /// `HandlingDef_*`, `CustomGravityZ = -2400`, seat turret aim limits, and weapon clip/reload cadence.
    use_cooked_handling_profile: bool,
    /// Catch-A-Ride digistruct spawn materialization progress in `0.0..=1.0` (`1.0` = solid; `UNVERIFIED`).
    digistruct_progress: f32,
    /// Live 4-wheel spring-damper suspension compression state (`UNVERIFIED` host stand-in).
    suspension: VehicleSuspensionState,
    /// Last observed [`VehicleDamageStage`] used to emit rising-edge transitions (`UNVERIFIED`).
    last_damage_stage: VehicleDamageStage,
    /// Phase accumulator (radians) driving the critical eject-warning pulse (`UNVERIFIED`).
    eject_warning_phase_rad: f64,
    /// One-shot latch ensuring [`VehicleDetonationEvent`] emits at most once per vehicle.
    detonation_emitted: bool,
    /// Bounded queue of stage-crossing transitions drained by `play/` audio/VFX.
    pending_stage_transitions: Vec<VehicleDamageStageTransition>,
    /// Bounded queue of destruction detonation events drained by `play/` combat/VFX.
    pending_detonation_events: Vec<VehicleDetonationEvent>,
}

impl VehicleInstance {
    /// Creates a new intact vehicle at `position` facing `yaw_rad` with full health and boost
    /// fuel. Non-finite inputs are sanitized to safe finite defaults.
    pub fn new(
        chassis: VehicleChassisKind,
        turret: VehicleTurretKind,
        skin_index: usize,
        player_level: u8,
        position: [f64; 3],
        yaw_rad: f64,
    ) -> Self {
        let clamped_level = player_level.clamp(MIN_VEHICLE_LEVEL, MAX_VEHICLE_LEVEL);
        let max_health = chassis.health_at_level(clamped_level);
        let safe_pos = sanitize_vec3_f64(position, [0.0, 0.0, 0.0]);
        let safe_yaw = sanitize_angle_rad(yaw_rad, 0.0);
        Self {
            chassis,
            turret,
            skin_index: skin_index % VEHICLE_SKIN_PRESETS.len(),
            level: clamped_level,
            position: safe_pos,
            velocity: [0.0, 0.0, 0.0],
            yaw_rad: safe_yaw,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            speed_uu: 0.0,
            boost_fuel: 1.0,
            boost_recharge_delay_sec: 0.0,
            boost_active: false,
            boost_glow: 0.0,
            health: max_health,
            max_health,
            driver_seated: false,
            turret_cooldown_sec: 0.0,
            turret_yaw_rad: safe_yaw,
            turret_pitch_rad: 0.0,
            wheel_spin_rad: 0.0,
            steer_angle_rad: 0.0,
            grounded: false,
            wheel_ground_z: [None; 4],
            last_wall_impact_normal: None,
            last_wall_impact_speed_uu: 0.0,
            destroyed: false,
            respawn_timer_sec: 0.0,
            shot_sequence: 0,
            pending_destroyed_report: false,
            pending_turret_shots: Vec::new(),
            ram_target_cooldowns: BTreeMap::new(),
            active_seat: None,
            seat_swap_disabled: false,
            driver_coax_weapon: VehicleWeaponState::from_cooked_spec(
                VehicleTurretKind::cooked_driver_coax_spec(),
            ),
            gunner_turret_weapon: VehicleWeaponState::from_cooked_spec(turret.cooked_weapon_spec()),
            shield: 0.0,
            max_shield: 0.0,
            shield_recharge_delay_sec: 5.0,
            shield_recharge_rate_per_sec: 0.0,
            time_since_last_damage_sec: 0.0,
            use_cooked_handling_profile: false,
            digistruct_progress: 1.0,
            suspension: VehicleSuspensionState::new(),
            last_damage_stage: VehicleDamageStage::Healthy,
            eject_warning_phase_rad: 0.0,
            detonation_emitted: false,
            pending_stage_transitions: Vec::new(),
            pending_detonation_events: Vec::new(),
        }
    }

    /// Creates a vehicle instance calibrated directly to cooked `GD_Runner_Streaming_SF.upk` /
    /// `GD_BTech_Streaming_SF.upk` `HandlingDef_*`, `AfterburnerPool_*`, `CustomGravityZ = -2400`,
    /// `WillowSkelControl_TurretConstrained` aim limits, and `WeaponType_*` clip/reload/cadence
    /// (`UNVERIFIED` in live game per `AGENTS.md` rule 7).
    pub fn new_cooked_calibrated(
        chassis: VehicleChassisKind,
        turret: VehicleTurretKind,
        skin_index: usize,
        player_level: u8,
        position: [f64; 3],
        yaw_rad: f64,
    ) -> Self {
        let mut inst = Self::new(chassis, turret, skin_index, player_level, position, yaw_rad);
        inst.use_cooked_handling_profile = true;
        inst
    }

    /// True when this vehicle steps with cooked `WillowVehicle` handling/boost/turret calibration.
    pub const fn uses_cooked_handling_profile(&self) -> bool {
        self.use_cooked_handling_profile
    }

    /// Starts the Catch-A-Ride digistruct materialization animation from `0.0` (`UNVERIFIED`).
    pub fn begin_digistruct(&mut self) {
        self.digistruct_progress = 0.0;
    }

    /// Current Catch-A-Ride digistruct materialization progress in `0.0..=1.0` (`1.0` = fully
    /// materialized; `UNVERIFIED`).
    pub fn digistruct_progress(&self) -> f32 {
        if self.digistruct_progress.is_finite() {
            self.digistruct_progress.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// True while the Catch-A-Ride digistruct spawn animation is still materializing (`UNVERIFIED`).
    pub fn is_digistructing(&self) -> bool {
        !self.destroyed && self.digistruct_progress() < 1.0
    }

    /// Smooth digistruct cyan wireframe emissive pulse in `0.0..=1.0` (peaks at mid-materialization,
    /// `0.0` once solid; `UNVERIFIED`).
    pub fn digistruct_emissive_pulse(&self) -> f32 {
        let p = self.digistruct_progress();
        if self.destroyed || p >= 1.0 {
            0.0
        } else {
            (4.0 * p * (1.0 - p)).clamp(0.0, 1.0)
        }
    }

    /// Snapshot of the live 4-wheel spring-damper suspension state (`UNVERIFIED`).
    pub const fn suspension_state(&self) -> VehicleSuspensionState {
        self.suspension
    }

    /// Live per-wheel suspension compression offsets `[FL, FR, RL, RR]` in uu (`UNVERIFIED`).
    pub const fn wheel_compression_uu(&self) -> [f64; 4] {
        self.suspension.compression_uu
    }

    /// Returns the cooked `WillowVehicle` calibration profile for this vehicle's chassis.
    pub const fn cooked_profile(&self) -> CookedVehicleProfile {
        self.chassis.cooked_profile()
    }

    /// Currently occupied seat role (`Driver`, `Gunner`, or `RearPassenger*`), or `None` if empty.
    pub const fn active_seat(&self) -> Option<VehicleSeatRole> {
        if self.driver_seated && !self.destroyed {
            match self.active_seat {
                Some(seat) => Some(seat),
                None => Some(VehicleSeatRole::Driver),
            }
        } else {
            None
        }
    }

    /// Sets `WillowVehicle.bDisableSeatSwap` (`UNVERIFIED` live).
    pub fn set_seat_swap_disabled(&mut self, disabled: bool) {
        self.seat_swap_disabled = disabled;
    }

    /// Cycles to the next available seat on this chassis (`C` key swap; `LightRunner`:
    /// `Driver <-> Gunner`; `BanditTechnical`: `Driver -> Gunner -> RearPassengerLeft ->
    /// RearPassengerRight -> Driver`; mirrors `WillowVehicle.SwitchSeats` / `GetAdjacentSeatIndex`;
    /// `UNVERIFIED` live).
    pub fn swap_seat(&mut self) -> Option<VehicleSeatRole> {
        if self.destroyed || !self.driver_seated || self.seat_swap_disabled {
            return None;
        }
        let seats = self.chassis.seats();
        if seats.len() < 2 {
            return None;
        }
        let current = self.active_seat.unwrap_or(VehicleSeatRole::Driver);
        let cur_idx = seats.iter().position(|&s| s == current).unwrap_or(0);
        let next_seat = seats[(cur_idx + 1) % seats.len()];
        self.active_seat = Some(next_seat);
        if next_seat != VehicleSeatRole::Driver {
            self.boost_active = false;
        }
        Some(next_seat)
    }

    /// Swaps directly between `Driver` (Seat 0) and `Gunner` (Seat 1), matching cooked
    /// `SeatDef_Driver.NextSeatIndex = 1` / `SeatDef_Gunner.NextSeatIndex = 0` (`UNVERIFIED` live).
    pub fn swap_driver_gunner(&mut self) -> Option<VehicleSeatRole> {
        if self.destroyed || !self.driver_seated || self.seat_swap_disabled {
            return None;
        }
        let next = match self.active_seat.unwrap_or(VehicleSeatRole::Driver) {
            VehicleSeatRole::Driver => VehicleSeatRole::Gunner,
            _ => VehicleSeatRole::Driver,
        };
        self.active_seat = Some(next);
        if next != VehicleSeatRole::Driver {
            self.boost_active = false;
        }
        Some(next)
    }

    /// Switches directly to `target_seat` if supported by this chassis (`UNVERIFIED` live).
    pub fn swap_seat_to(&mut self, target_seat: VehicleSeatRole) -> bool {
        if self.destroyed || !self.driver_seated || self.seat_swap_disabled {
            return false;
        }
        if !self.chassis.seats().contains(&target_seat) {
            return false;
        }
        self.active_seat = Some(target_seat);
        if target_seat != VehicleSeatRole::Driver {
            self.boost_active = false;
        }
        true
    }

    /// Clamps `(desired_yaw_rad, desired_pitch_rad)` according to the cooked
    /// `WillowSkelControl_TurretConstrained` limits for `seat`:
    /// - `Driver` (`coax_mg` on Runner & Technical): `±45°` yaw relative to chassis heading,
    ///   `±45°` pitch.
    /// - `Gunner` on `LightRunner` (`LightVehicle_turret_yaw`/`pitch`): full `360°` yaw,
    ///   `-10°..=+30°` pitch.
    /// - `Gunner` on `BanditTechnical` (`TurretController`/`turretPitch`): full `360°` yaw,
    ///   clamped to `TURRET_MIN_PITCH_RAD..=TURRET_MAX_PITCH_RAD`.
    /// (`UNVERIFIED` in live game).
    pub fn clamp_turret_aim_for_seat(
        &self,
        seat: VehicleSeatRole,
        desired_yaw_rad: f64,
        desired_pitch_rad: f64,
    ) -> (f64, f64) {
        let base_yaw = sanitize_angle_rad(self.yaw_rad, 0.0);
        let raw_yaw = sanitize_angle_rad(desired_yaw_rad, base_yaw);
        let raw_pitch = if desired_pitch_rad.is_finite() { desired_pitch_rad } else { 0.0 };
        match seat {
            VehicleSeatRole::Driver => {
                let rel_yaw = wrap_angle_rad(raw_yaw - base_yaw)
                    .clamp(-COOKED_COAX_AIM_LIMIT_RAD, COOKED_COAX_AIM_LIMIT_RAD);
                let pitch = raw_pitch.clamp(-COOKED_COAX_AIM_LIMIT_RAD, COOKED_COAX_AIM_LIMIT_RAD);
                (wrap_angle_rad(base_yaw + rel_yaw), pitch)
            }
            VehicleSeatRole::Gunner => match self.chassis {
                VehicleChassisKind::LightRunner => (
                    raw_yaw,
                    raw_pitch.clamp(
                        COOKED_RUNNER_TURRET_MIN_PITCH_RAD,
                        COOKED_RUNNER_TURRET_MAX_PITCH_RAD,
                    ),
                ),
                VehicleChassisKind::BanditTechnical => (
                    raw_yaw,
                    raw_pitch.clamp(TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD),
                ),
            },
            VehicleSeatRole::RearPassengerLeft | VehicleSeatRole::RearPassengerRight => (
                raw_yaw,
                raw_pitch.clamp(TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD),
            ),
        }
    }

    /// Smoothly slews the turret aim `(turret_yaw_rad, turret_pitch_rad)` toward the seat-clamped
    /// target angle at [`COOKED_TURRET_SLEW_RATE_DEG_PER_SEC`] (`1440 deg/s`; `UNVERIFIED` live).
    pub fn slew_turret_aim_toward(
        &mut self,
        seat: VehicleSeatRole,
        desired_yaw_rad: f64,
        desired_pitch_rad: f64,
        dt_sec: f32,
    ) -> (f64, f64) {
        let (target_yaw, target_pitch) =
            self.clamp_turret_aim_for_seat(seat, desired_yaw_rad, desired_pitch_rad);
        let dt = sanitize_dt(dt_sec);
        let max_step = (COOKED_TURRET_SLEW_RATE_DEG_PER_SEC * PI / 180.0) * dt;
        let cur_yaw = sanitize_angle_rad(self.turret_yaw_rad, self.yaw_rad);
        let cur_pitch = if self.turret_pitch_rad.is_finite() {
            self.turret_pitch_rad
        } else {
            0.0
        };
        let next_yaw = if max_step > 0.0 {
            let dyaw = wrap_angle_rad(target_yaw - cur_yaw).clamp(-max_step, max_step);
            wrap_angle_rad(cur_yaw + dyaw)
        } else {
            cur_yaw
        };
        let next_pitch = if max_step > 0.0 {
            let dpitch = (target_pitch - cur_pitch).clamp(-max_step, max_step);
            cur_pitch + dpitch
        } else {
            cur_pitch
        };
        let clamped = self.clamp_turret_aim_for_seat(seat, next_yaw, next_pitch);
        self.turret_yaw_rad = clamped.0;
        self.turret_pitch_rad = clamped.1;
        clamped
    }

    /// Configures an optional vehicle shield pool (stock Runner/Technical default to `0.0` shield;
    /// mirrors `WillowVehicle.GetShieldStrength` / `SetShieldStrength`; `UNVERIFIED` live).
    pub fn configure_shield(
        &mut self,
        max_shield: f32,
        recharge_delay_sec: f32,
        recharge_rate_per_sec: f32,
    ) {
        let cap = if max_shield.is_finite() && max_shield > 0.0 { max_shield } else { 0.0 };
        self.max_shield = cap;
        self.shield = cap;
        self.shield_recharge_delay_sec =
            if recharge_delay_sec.is_finite() && recharge_delay_sec >= 0.0 { recharge_delay_sec } else { 5.0 };
        self.shield_recharge_rate_per_sec =
            if recharge_rate_per_sec.is_finite() && recharge_rate_per_sec >= 0.0 { recharge_rate_per_sec } else { 0.0 };
    }

    /// Current vehicle shield pool value (`0.0` when unshielded).
    pub const fn shield(&self) -> f32 {
        self.shield
    }

    /// Maximum vehicle shield pool capacity (`0.0` when unshielded).
    pub const fn max_shield(&self) -> f32 {
        self.max_shield
    }

    /// Current damage / burning / eject-warning stage from cooked thresholds (`0.70`, `0.33`,
    /// `0.20`; `UNVERIFIED` live).
    pub fn damage_stage(&self) -> VehicleDamageStage {
        if self.destroyed || !self.health.is_finite() || self.health <= 0.0 {
            return VehicleDamageStage::Destroyed;
        }
        let max_hp = if self.max_health.is_finite() && self.max_health > 0.0 { self.max_health } else { 1.0 };
        let frac = (self.health / max_hp).clamp(0.0, 1.0);
        if frac <= COOKED_LOW_HEALTH_PULSE_THRESHOLD {
            VehicleDamageStage::CriticalEjectWarning
        } else if frac <= COOKED_HEAVY_DAMAGE_SMOKE_THRESHOLD {
            VehicleDamageStage::HeavySmokeBurning
        } else if frac <= COOKED_DAMAGE_SMOKE_THRESHOLD {
            VehicleDamageStage::LightSmoke
        } else {
            VehicleDamageStage::Healthy
        }
    }

    /// True once vehicle health falls to or below `HeavyDamageSmokeThreshhold` (`33%`; `UNVERIFIED`).
    pub fn is_burning(&self) -> bool {
        matches!(
            self.damage_stage(),
            VehicleDamageStage::HeavySmokeBurning | VehicleDamageStage::CriticalEjectWarning
        )
    }

    /// True once vehicle health falls into the critical eject-warning band (`<= 20%`, cooked
    /// `PercPulseResourceLow = 0.20`; `UNVERIFIED` live).
    pub fn eject_warning_active(&self) -> bool {
        self.damage_stage() == VehicleDamageStage::CriticalEjectWarning
    }

    /// Clamped normalized vehicle health fraction in `0.0..=1.0` (`0.0` when destroyed or invalid).
    pub fn health_fraction(&self) -> f32 {
        if self.destroyed || !self.health.is_finite() || self.health <= 0.0 {
            return 0.0;
        }
        let max_hp = if self.max_health.is_finite() && self.max_health > 0.0 {
            self.max_health
        } else {
            return 0.0;
        };
        (self.health / max_hp).clamp(0.0, 1.0)
    }

    /// Live-ready damage, burning, eject-warning pulse, smoke/fire intensity, boost FOV kick
    /// (`0.0..=12.0 deg`), and km/h speed telemetry snapshot for `play/` (`UNVERIFIED`).
    pub fn damage_telemetry(&self) -> VehicleDamageTelemetry {
        let stage = self.damage_stage();
        let health_fraction = self.health_fraction();
        let eject_warning_active = stage == VehicleDamageStage::CriticalEjectWarning;
        let eject_warning_pulse_01 = if eject_warning_active && self.eject_warning_phase_rad.is_finite()
        {
            (0.5 + 0.5 * sin_f64(self.eject_warning_phase_rad)).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let smoke_intensity_01 = match stage {
            VehicleDamageStage::Healthy => 0.0,
            VehicleDamageStage::LightSmoke => {
                let span = (COOKED_DAMAGE_SMOKE_THRESHOLD - COOKED_HEAVY_DAMAGE_SMOKE_THRESHOLD)
                    .max(0.01);
                let t = ((COOKED_DAMAGE_SMOKE_THRESHOLD - health_fraction) / span).clamp(0.0, 1.0);
                0.15 + 0.40 * t
            }
            VehicleDamageStage::HeavySmokeBurning => {
                let span = (COOKED_HEAVY_DAMAGE_SMOKE_THRESHOLD - COOKED_LOW_HEALTH_PULSE_THRESHOLD)
                    .max(0.01);
                let t = ((COOKED_HEAVY_DAMAGE_SMOKE_THRESHOLD - health_fraction) / span)
                    .clamp(0.0, 1.0);
                0.55 + 0.30 * t
            }
            VehicleDamageStage::CriticalEjectWarning => {
                let span = COOKED_LOW_HEALTH_PULSE_THRESHOLD.max(0.01);
                let t = ((COOKED_LOW_HEALTH_PULSE_THRESHOLD - health_fraction) / span).clamp(0.0, 1.0);
                0.85 + 0.15 * t
            }
            VehicleDamageStage::Destroyed => 1.0,
        };
        let fire_intensity_01 = match stage {
            VehicleDamageStage::Healthy | VehicleDamageStage::LightSmoke => 0.0,
            VehicleDamageStage::HeavySmokeBurning => {
                let span = (COOKED_HEAVY_DAMAGE_SMOKE_THRESHOLD - COOKED_LOW_HEALTH_PULSE_THRESHOLD)
                    .max(0.01);
                let t = ((COOKED_HEAVY_DAMAGE_SMOKE_THRESHOLD - health_fraction) / span)
                    .clamp(0.0, 1.0);
                0.25 + 0.45 * t
            }
            VehicleDamageStage::CriticalEjectWarning => {
                let span = COOKED_LOW_HEALTH_PULSE_THRESHOLD.max(0.01);
                let t = ((COOKED_LOW_HEALTH_PULSE_THRESHOLD - health_fraction) / span).clamp(0.0, 1.0);
                0.70 + 0.30 * t
            }
            VehicleDamageStage::Destroyed => 0.55,
        };
        let boost_fov_kick_deg = if self.destroyed || !self.boost_glow.is_finite() {
            0.0
        } else {
            DEFAULT_BOOST_FOV_KICK_DEG * self.boost_glow.clamp(0.0, 1.0)
        };
        let speed_kmh_display = if self.destroyed || !self.speed_uu.is_finite() || self.speed_uu <= 0.0
        {
            0.0
        } else {
            self.speed_uu * UU_PER_SEC_TO_KMH
        };
        VehicleDamageTelemetry {
            stage,
            health_fraction,
            eject_warning_active,
            eject_warning_pulse_01,
            smoke_intensity_01,
            fire_intensity_01,
            boost_fov_kick_deg,
            speed_kmh_display,
        }
    }

    /// Drains queued rising-edge [`VehicleDamageStageTransition`] events since the last call.
    pub fn drain_damage_stage_transitions(&mut self) -> Vec<VehicleDamageStageTransition> {
        std::mem::take(&mut self.pending_stage_transitions)
    }

    /// Drains queued one-shot [`VehicleDetonationEvent`] events since the last call.
    pub fn drain_detonation_events(&mut self) -> Vec<VehicleDetonationEvent> {
        std::mem::take(&mut self.pending_detonation_events)
    }

    /// Computes occupant health & shield damage taken on vehicle explosion from cooked
    /// `PlayerHealthDamagePercentOnVehicleDeath = 0.40` and
    /// `PlayerShieldDamagePercentOnVehicleDeath = 1.00` (`WillowVehicle.ProcessOneEjectedPassenger`;
    /// `UNVERIFIED` live).
    pub fn death_occupant_penalty(
        &self,
        current_health: f32,
        current_shield: f32,
    ) -> VehicleDeathOccupantPenalty {
        let hp = if current_health.is_finite() && current_health > 0.0 { current_health } else { 0.0 };
        let sh = if current_shield.is_finite() && current_shield > 0.0 { current_shield } else { 0.0 };
        let remaining_health =
            (hp * (1.0 - COOKED_PLAYER_HEALTH_DAMAGE_PCT_ON_VEHICLE_DEATH)).max(0.0);
        let remaining_shield =
            (sh * (1.0 - COOKED_PLAYER_SHIELD_DAMAGE_PCT_ON_VEHICLE_DEATH)).max(0.0);
        VehicleDeathOccupantPenalty {
            remaining_health,
            remaining_shield,
            health_damage_taken: (hp - remaining_health).max(0.0),
            shield_damage_taken: (sh - remaining_shield).max(0.0),
        }
    }

    /// Read-only access to Seat 0 driver coax machine-gun clip/reload/overheat state.
    pub const fn driver_coax_weapon(&self) -> &VehicleWeaponState {
        &self.driver_coax_weapon
    }

    /// Read-only access to Seat 1 gunner roof turret clip/reload/overheat state.
    pub const fn gunner_turret_weapon(&self) -> &VehicleWeaponState {
        &self.gunner_turret_weapon
    }

    /// Read-only access to the weapon cadence state for the currently active seat.
    pub const fn active_weapon_state(&self) -> &VehicleWeaponState {
        match self.active_seat {
            Some(VehicleSeatRole::Gunner) => &self.gunner_turret_weapon,
            _ => &self.driver_coax_weapon,
        }
    }

    /// Triggers a manual reload on the currently occupied seat's weapon (`UNVERIFIED`).
    pub fn trigger_weapon_reload(&mut self) -> bool {
        if self.destroyed || !self.driver_seated {
            return false;
        }
        match self.active_seat.unwrap_or(VehicleSeatRole::Driver) {
            VehicleSeatRole::Driver => self.driver_coax_weapon.trigger_reload(),
            VehicleSeatRole::Gunner => self.gunner_turret_weapon.trigger_reload(),
            VehicleSeatRole::RearPassengerLeft | VehicleSeatRole::RearPassengerRight => false,
        }
    }

    /// Evaluates cooked roadkill/ramming damage (`Init_VehicleDamage` + `SpeedVDamageCurve`) at
    /// this vehicle's current planar speed (`UNVERIFIED` in live game).
    pub fn cooked_ram_damage_at_current_speed(&self, is_run_over: bool) -> f32 {
        if self.destroyed || !self.speed_uu.is_finite() || self.speed_uu <= 0.0 {
            return 0.0;
        }
        self.chassis
            .cooked_ram_damage(self.level, f64::from(self.speed_uu), is_run_over)
    }

    /// Seats the driver in this vehicle. Returns `false` if already occupied or destroyed.
    pub fn enter_driver(&mut self) -> bool {
        if self.destroyed || self.driver_seated {
            return false;
        }
        self.driver_seated = true;
        self.active_seat = Some(VehicleSeatRole::Driver);
        true
    }

    /// Exits the driver seat and returns a safe side dismount world position perpendicular to the
    /// vehicle's current yaw (driver-side left, strictly outside the chassis hull; `UNVERIFIED`).
    pub fn exit_driver(&mut self) -> [f64; 3] {
        self.driver_seated = false;
        self.active_seat = None;
        self.boost_active = false;
        self.safe_eject_position()
    }

    fn safe_eject_position(&self) -> [f64; 3] {
        let safe_pos = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
        let safe_yaw = sanitize_angle_rad(self.yaw_rad, 0.0);
        // UE3 frame: forward = (cos yaw, sin yaw), right = (-sin yaw, cos yaw),
        // so driver-side left = (sin yaw, -cos yaw).
        let left_x = sin_f64(safe_yaw);
        let left_y = -cos_f64(safe_yaw);
        let side_dist = f64::from(self.chassis.half_extents_uu()[1]) + DISMOUNT_SIDE_CLEARANCE_UU;
        [
            safe_pos[0] + left_x * side_dist,
            safe_pos[1] + left_y * side_dist,
            safe_pos[2] + DISMOUNT_Z_LIFT_UU,
        ]
    }

    /// Exits the vehicle and resolves a collision-validated safe dismount position against
    /// `collision`, mirroring UnrealScript `WillowVehicleBase.FindAutoExitGearbox` and
    /// `ExitLocationIsSafeToUse` (`PreferredExitSide` order, 2 radial clearance rings `1x`/`2x`,
    /// `+30 uu` vertical Z adjustments up to 9 probes, and roof-top `GetDefaultExitLocation`
    /// fallback; `UNVERIFIED` in live game).
    pub fn exit_driver_with_collision(
        &mut self,
        collision: Option<&CollisionWorld>,
    ) -> VehicleSafeExitResult {
        let exiting_seat = self.active_seat.unwrap_or(VehicleSeatRole::Driver);
        let fallback_left = self.exit_driver();
        let Some(world) = collision.filter(|w| !w.brushes().is_empty()) else {
            return VehicleSafeExitResult {
                position: fallback_left,
                side: VehicleExitSide::Left,
                radial_ring: 0,
                z_adjust_steps: 0,
                used_roof_fallback: false,
            };
        };

        let safe_pos = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
        let safe_yaw = sanitize_angle_rad(self.yaw_rad, 0.0);
        let fwd = [cos_f64(safe_yaw), sin_f64(safe_yaw)];
        let right = [-sin_f64(safe_yaw), cos_f64(safe_yaw)];
        let left = [-right[0], -right[1]];
        let rear = [-fwd[0], -fwd[1]];

        let [hx_f, hy_f, hz_f] = self.chassis.half_extents_uu();
        let side_base = f64::from(hy_f) + DISMOUNT_SIDE_CLEARANCE_UU;
        let end_base = f64::from(hx_f) + DISMOUNT_SIDE_CLEARANCE_UU;
        let hz = f64::from(hz_f);

        // Mirrors `FindAutoExitGearbox` `switch (TheSeatDef.PreferredExitSide)`:
        // 0 (Driver) -> Left, Right, Rear, Front
        // 1 (Gunner) -> Right, Left, Rear, Front
        // 3 (AttachedRider) -> Rear, Left, Right, Front
        let order: [(VehicleExitSide, [f64; 2], f64); 4] = match exiting_seat.preferred_exit_side() {
            1 => [
                (VehicleExitSide::Right, right, side_base),
                (VehicleExitSide::Left, left, side_base),
                (VehicleExitSide::Rear, rear, end_base),
                (VehicleExitSide::Front, fwd, end_base),
            ],
            3 => [
                (VehicleExitSide::Rear, rear, end_base),
                (VehicleExitSide::Left, left, side_base),
                (VehicleExitSide::Right, right, side_base),
                (VehicleExitSide::Front, fwd, end_base),
            ],
            _ => [
                (VehicleExitSide::Left, left, side_base),
                (VehicleExitSide::Right, right, side_base),
                (VehicleExitSide::Rear, rear, end_base),
                (VehicleExitSide::Front, fwd, end_base),
            ],
        };

        let player_shape = Shape::Capsule {
            radius: PLAYER_EXIT_CAPSULE_RADIUS_UU,
            half_height: PLAYER_EXIT_CAPSULE_HALF_HEIGHT_UU,
        };
        let trace_origin = [
            safe_pos[0],
            safe_pos[1],
            safe_pos[2] + hz + PLAYER_EXIT_CAPSULE_HALF_HEIGHT_UU + 8.0,
        ];
        // Check whether the vehicle itself rests over walkable floor geometry in `world`.
        // When grounded, avoid dropping the player off a cliff edge onto missing void ground;
        // when ungrounded (airborne or synthetic wall-only collision fixture), accept the first
        // wall-free candidate if no grounded candidate exists.
        let vehicle_has_ground = probe_ground_ray(world, safe_pos[0], safe_pos[1], safe_pos[2])
            .is_some();
        let foot_probe = Shape::Cylinder {
            radius: 2.0,
            half_height: 2.0,
        };
        let mut first_ungrounded_clear: Option<VehicleSafeExitResult> = None;

        for ring in 0u8..2u8 {
            let ring_scale = if ring == 0 { 1.0 } else { 2.0 };
            for &(side, dir, base_dist) in &order {
                let cx = safe_pos[0] + dir[0] * (base_dist * ring_scale);
                let cy = safe_pos[1] + dir[1] * (base_dist * ring_scale);
                for z_step in 0..COOKED_EXIT_MAX_Z_ATTEMPTS {
                    let mut feet_z =
                        safe_pos[2] + DISMOUNT_Z_LIFT_UU + (z_step as f64) * COOKED_EXIT_Z_STEP_UU;
                    let center = [cx, cy, feet_z + PLAYER_EXIT_CAPSULE_HALF_HEIGHT_UU];
                    // 1. Check destination volume is not embedded inside solid geometry.
                    let occ = world.trace(&player_shape, center, [center[0], center[1], center[2] + 0.5]);
                    if occ.start_solid {
                        continue;
                    }
                    // 2. Verify line of egress from vehicle roof to candidate isn't blocked by a wall.
                    let egress = world.trace(&player_shape, trace_origin, center);
                    if egress.blocked() && !egress.start_solid {
                        continue;
                    }
                    // 3. Snap gently onto sloped terrain underneath the exit spot when grounded
                    //    surface exists so dismounting on hills never leaves the player floating,
                    //    clipping into rising ground, or stepping off a cliff drop (`UNVERIFIED`).
                    let probe_start = [cx, cy, feet_z + 40.0];
                    let probe_end = [cx, cy, feet_z - EXIT_GROUND_PROBE_DOWN_UU];
                    let ground_hit = world.trace(&foot_probe, probe_start, probe_end);
                    if ground_hit.start_solid {
                        continue;
                    }
                    if ground_hit.blocked() {
                        if !is_finite_vec3(ground_hit.end)
                            || !is_finite_vec3(ground_hit.normal)
                            || ground_hit.normal[2] < VEHICLE_WALKABLE_FLOOR_Z
                        {
                            // Unwalkable steep slope or cliff face underneath candidate.
                            continue;
                        }
                        let surface_z = ground_hit.end[2] - 2.0;
                        let min_allowed_z = safe_pos[2] - EXIT_MAX_DROP_BELOW_VEHICLE_UU;
                        if surface_z < min_allowed_z {
                            // Cliff drop exceeding maximum safe dismount drop.
                            continue;
                        }
                        if surface_z <= feet_z + 32.0 {
                            feet_z = (surface_z + 2.0).max(min_allowed_z);
                            let grounded_center = [cx, cy, feet_z + PLAYER_EXIT_CAPSULE_HALF_HEIGHT_UU];
                            let re_occ = world.trace(
                                &player_shape,
                                grounded_center,
                                [grounded_center[0], grounded_center[1], grounded_center[2] + 0.5],
                            );
                            if re_occ.start_solid {
                                continue;
                            }
                        }
                        return VehicleSafeExitResult {
                            position: [cx, cy, feet_z],
                            side,
                            radial_ring: ring,
                            z_adjust_steps: z_step as u8,
                            used_roof_fallback: false,
                        };
                    }
                    if !vehicle_has_ground && first_ungrounded_clear.is_none() {
                        first_ungrounded_clear = Some(VehicleSafeExitResult {
                            position: [cx, cy, feet_z],
                            side,
                            radial_ring: ring,
                            z_adjust_steps: z_step as u8,
                            used_roof_fallback: false,
                        });
                    }
                }
            }
        }

        if let Some(ungrounded) = first_ungrounded_clear {
            return ungrounded;
        }

        // Mirrors `WillowVehicleBase.GetDefaultExitLocation`: roof-top placement above chassis,
        // scanning upward slightly if a low overhang overlaps the default roof spot.
        let mut roof_z = safe_pos[2] + hz * 2.0 + DISMOUNT_Z_LIFT_UU;
        let mut roof_steps: u8 = 0;
        for step in 0..COOKED_EXIT_MAX_Z_ATTEMPTS {
            let cand_z = safe_pos[2] + hz * 2.0 + DISMOUNT_Z_LIFT_UU + (step as f64) * COOKED_EXIT_Z_STEP_UU;
            let center = [safe_pos[0], safe_pos[1], cand_z + PLAYER_EXIT_CAPSULE_HALF_HEIGHT_UU];
            let occ = world.trace(&player_shape, center, [center[0], center[1], center[2] + 0.5]);
            if !occ.start_solid {
                roof_z = cand_z;
                roof_steps = step as u8;
                break;
            }
        }
        VehicleSafeExitResult {
            position: [safe_pos[0], safe_pos[1], roof_z],
            side: VehicleExitSide::RoofFallback,
            radial_ring: 2,
            z_adjust_steps: roof_steps,
            used_roof_fallback: true,
        }
    }

    /// Applies positive finite damage and, when the hit destroys the vehicle, performs a
    /// collision-validated safe emergency eject and returns the occupant penalty plus FFYL safety
    /// hook flag (`UNVERIFIED` in live game; additive API leaving [`Self::apply_damage`] unchanged).
    pub fn apply_damage_with_collision(
        &mut self,
        amount: f32,
        occupant_health: f32,
        occupant_shield: f32,
        collision: Option<&CollisionWorld>,
    ) -> Option<VehicleEmergencyEjectOutcome> {
        let was_occupied = self.driver_seated && !self.destroyed;
        let saved_seat = self.active_seat;
        let destroyed_now = self.apply_damage(amount);
        if !destroyed_now {
            return None;
        }
        // Temporarily restore seat metadata so `exit_driver_with_collision` honors `PreferredExitSide`,
        // then clear seating again once the safe eject position is resolved.
        self.driver_seated = was_occupied;
        self.active_seat = saved_seat;
        let safe_exit = self.exit_driver_with_collision(collision);
        if let Some(last_ev) = self.pending_detonation_events.last_mut()
            && is_finite_vec3(safe_exit.position)
        {
            last_ev.safe_eject_pos = safe_exit.position;
        }
        let occupant_penalty = if was_occupied {
            Some(self.death_occupant_penalty(occupant_health, occupant_shield))
        } else {
            None
        };
        let triggers_ffyl = occupant_penalty.is_some_and(|p| p.remaining_health <= 0.0)
            || (was_occupied && !occupant_health.is_finite());
        Some(VehicleEmergencyEjectOutcome {
            destroyed: true,
            occupant_ejected: was_occupied,
            safe_exit,
            occupant_penalty,
            triggers_ffyl,
        })
    }

    /// Applies positive finite damage to the vehicle (absorbing into any active vehicle shield
    /// first, then into hull HP). Returns `true` on the hit that transitions the vehicle into the
    /// destroyed state.
    pub fn apply_damage(&mut self, amount: f32) -> bool {
        if self.destroyed || !amount.is_finite() || amount <= 0.0 {
            return false;
        }
        self.time_since_last_damage_sec = 0.0;
        let mut remaining = amount;
        if self.max_shield.is_finite() && self.max_shield >= 0.0 && self.shield.is_finite() {
            self.shield = self.shield.clamp(0.0, self.max_shield);
        } else if !self.shield.is_finite() {
            self.shield = 0.0;
        }
        if self.shield > 0.0 {
            let absorbed = self.shield.min(remaining);
            self.shield = (self.shield - absorbed).max(0.0);
            remaining -= absorbed;
        }
        if remaining <= 0.0 {
            return false;
        }
        if !self.max_health.is_finite() || self.max_health <= 0.0 {
            self.max_health = self.chassis.health_at_level(self.level);
        }
        if !self.health.is_finite() {
            self.health = self.max_health;
        }
        self.health = (self.health - remaining).max(0.0);
        if self.health <= 0.0 {
            self.mark_destroyed();
            return true;
        }
        self.record_stage_transition_if_changed();
        false
    }

    /// Returns proportional roadkill ram damage for the vehicle's current planar speed (`0.0`
    /// below [`RAM_DAMAGE_MIN_SPEED_UU`] or while destroyed; `UNVERIFIED` host stand-in).
    pub fn ram_damage_at_current_speed(&self) -> f32 {
        if self.destroyed || !self.speed_uu.is_finite() || self.speed_uu < RAM_DAMAGE_MIN_SPEED_UU {
            return 0.0;
        }
        let capped_speed = self.speed_uu.min(MAX_VEHICLE_PLANAR_SPEED_UU as f32);
        let excess = (capped_speed - RAM_DAMAGE_MIN_SPEED_UU).max(0.0);
        let ref_span = (self.chassis.top_speed_uu() - RAM_DAMAGE_MIN_SPEED_UU).max(1.0);
        let ratio = excess / ref_span;
        let scaled_base = RAM_DAMAGE_BASE_AT_TOP_SPEED
            * self.chassis.ram_damage_mult()
            * level_scale(self.level);
        let dmg = scaled_base * ratio;
        if dmg.is_finite() { dmg.max(0.0) } else { 0.0 }
    }

    /// Computes a 3rd-person trailing chase camera pose `(position, yaw_rad, pitch_rad)` orbiting
    /// behind the vehicle using `aim_yaw_rad` and `aim_pitch_rad` (`UNVERIFIED` host stand-in).
    pub fn chase_camera_pose(&self, aim_yaw_rad: f64, aim_pitch_rad: f64) -> ([f64; 3], f64, f64) {
        self.compute_chase_camera_with_collision(aim_yaw_rad, aim_pitch_rad, None)
    }

    /// Dynamic turbo-boost camera FOV kick in degrees derived from `self.boost_glow` and the
    /// chassis's cooked `AfterburnerMaxFOV` (`100°` Light Runner, `90°` Bandit Technical; falls
    /// back to `0.0` when destroyed or when `base_fov_deg` is invalid; `UNVERIFIED` live).
    pub fn boost_fov_kick_deg(&self, base_fov_deg: f32) -> f32 {
        if self.destroyed || !base_fov_deg.is_finite() || base_fov_deg <= 0.0 {
            return 0.0;
        }
        let glow = if self.boost_glow.is_finite() {
            self.boost_glow.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if glow <= 0.0 {
            return 0.0;
        }
        let cooked_max = self.chassis.cooked_profile().afterburner_max_fov_deg;
        let max_kick = if cooked_max > base_fov_deg {
            (cooked_max - base_fov_deg).min(30.0)
        } else {
            DEFAULT_BOOST_FOV_KICK_DEG
        };
        max_kick * glow
    }

    /// Effective 3rd-person chase camera vertical/horizontal FOV (degrees) combining
    /// `base_fov_deg` with [`Self::boost_fov_kick_deg`] (`UNVERIFIED` live).
    pub fn chase_fov_deg(&self, base_fov_deg: f32) -> f32 {
        let base = if base_fov_deg.is_finite() && base_fov_deg > 0.0 {
            base_fov_deg.clamp(30.0, 120.0)
        } else {
            70.0
        };
        (base + self.boost_fov_kick_deg(base)).clamp(30.0, 130.0)
    }

    /// Normalized turbo boost fuel bar fill in `0.0..=1.0`.
    pub fn boost_fraction(&self) -> f32 {
        if self.boost_fuel.is_finite() {
            self.boost_fuel.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Computes a 3rd-person trailing chase camera pose `(position, yaw_rad, pitch_rad)` behind
    /// and above the vehicle, tracing from the vehicle roof pivot to the desired camera eye
    /// against `collision` and pulling the camera forward with [`CHASE_CAM_WALL_STANDOFF_UU`]
    /// (`18 uu`) clearance whenever a wall or cliff lies behind the vehicle (`UNVERIFIED`).
    pub fn compute_chase_camera_with_collision(
        &self,
        aim_yaw_rad: f64,
        aim_pitch_rad: f64,
        collision: Option<&CollisionWorld>,
    ) -> ([f64; 3], f64, f64) {
        let safe_pos = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
        let cam_yaw = sanitize_angle_rad(aim_yaw_rad, self.yaw_rad);
        let cam_pitch = if aim_pitch_rad.is_finite() {
            aim_pitch_rad.clamp(CHASE_CAM_MIN_PITCH_RAD, CHASE_CAM_MAX_PITCH_RAD)
        } else {
            -0.12
        };
        let cp = cos_f64(cam_pitch);
        let sp = sin_f64(cam_pitch);
        let cy = cos_f64(cam_yaw);
        let sy = sin_f64(cam_yaw);
        let look = [cp * cy, cp * sy, sp];

        let glow = if self.boost_glow.is_finite() {
            f64::from(self.boost_glow.clamp(0.0, 1.0))
        } else {
            0.0
        };
        let dist = CHASE_CAM_DISTANCE_UU + glow * CHASE_CAM_BOOST_PULLBACK_UU;
        let hz = f64::from(self.chassis.half_extents_uu()[2]);
        let anchor_z = safe_pos[2] + hz + CHASE_CAM_HEIGHT_UU;

        let cam_x = safe_pos[0] - look[0] * dist;
        let cam_y = safe_pos[1] - look[1] * dist;
        let min_z = safe_pos[2] + CHASE_CAM_MIN_Z_CLEARANCE_UU;
        let cam_z = (anchor_z - look[2] * dist).max(min_z);
        let desired_eye = [cam_x, cam_y, cam_z];

        let Some(world) = collision.filter(|w| !w.brushes().is_empty()) else {
            return (desired_eye, cam_yaw, cam_pitch);
        };

        // Roof pivot sits safely above the cabin roof along the vehicle's center line.
        let pivot = [
            safe_pos[0],
            safe_pos[1],
            safe_pos[2] + hz + CHASE_CAM_PIVOT_ABOVE_ROOF_UU,
        ];
        // A capsule with radius == half_height is a sphere of radius CHASE_CAM_WALL_STANDOFF_UU,
        // shifting every brush plane outward by 18 uu along its surface normal so the chase camera
        // maintains clean wall standoff even at grazing angles (`UNVERIFIED`).
        let cam_sphere = Shape::Capsule {
            radius: CHASE_CAM_WALL_STANDOFF_UU,
            half_height: CHASE_CAM_WALL_STANDOFF_UU,
        };
        let sphere_hit = world.trace(&cam_sphere, pivot, desired_eye);
        if !sphere_hit.start_solid {
            if sphere_hit.blocked() && is_finite_vec3(sphere_hit.end) {
                return (sphere_hit.end, cam_yaw, cam_pitch);
            }
            return (desired_eye, cam_yaw, cam_pitch);
        }

        // Fallback when the roof pivot itself lies within 18 uu of a low tunnel ceiling or wall:
        // trace a 1 uu capsule probe (works on both hulls and zero-thickness triangle meshes) and
        // pull back along the ray toward the pivot by the wall standoff distance.
        const TIGHT_PROBE: Shape = Shape::Capsule {
            radius: 1.0,
            half_height: 1.0,
        };
        let ray_hit = world.trace(&TIGHT_PROBE, pivot, desired_eye);
        if ray_hit.start_solid {
            return (pivot, cam_yaw, cam_pitch);
        }
        if ray_hit.blocked() && is_finite_vec3(ray_hit.end) {
            let rx = desired_eye[0] - pivot[0];
            let ry = desired_eye[1] - pivot[1];
            let rz = desired_eye[2] - pivot[2];
            let ray_len = sqrt_f64(rx * rx + ry * ry + rz * rz);
            if ray_len.is_finite() && ray_len > 1e-6 {
                let hit_dist = (ray_hit.fraction * ray_len - CHASE_CAM_WALL_STANDOFF_UU).max(0.0);
                let frac = (hit_dist / ray_len).clamp(0.0, 1.0);
                let pulled = [
                    pivot[0] + rx * frac,
                    pivot[1] + ry * frac,
                    pivot[2] + rz * frac,
                ];
                if is_finite_vec3(pulled) {
                    return (pulled, cam_yaw, cam_pitch);
                }
            }
            return (ray_hit.end, cam_yaw, cam_pitch);
        }
        (desired_eye, cam_yaw, cam_pitch)
    }

    /// Builds a 3D render proxy snapshot for `play/drawer.rs` (`UNVERIFIED` host stand-in).
    pub fn render_proxy(&self) -> VehicleRenderProxy {
        let skin = skin_preset(self.skin_index);
        VehicleRenderProxy {
            position: sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]),
            yaw_rad: sanitize_angle_rad(self.yaw_rad, 0.0),
            pitch_rad: sanitize_clamped_f64(self.pitch_rad, -MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD),
            roll_rad: sanitize_clamped_f64(self.roll_rad, -MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD),
            half_extents: self.chassis.half_extents_uu(),
            primary_rgb: skin.primary,
            secondary_rgb: skin.secondary,
            accent_rgb: skin.accent,
            wheel_spin_rad: if self.wheel_spin_rad.is_finite() {
                self.wheel_spin_rad
            } else {
                0.0
            },
            boost_glow: if self.boost_glow.is_finite() { self.boost_glow.clamp(0.0, 1.0) } else { 0.0 },
        }
    }

    /// Signed forward velocity along the vehicle's current horizontal heading in uu/s.
    pub fn forward_speed_uu(&self) -> f32 {
        let cy = cos_f64(sanitize_angle_rad(self.yaw_rad, 0.0));
        let sy = sin_f64(sanitize_angle_rad(self.yaw_rad, 0.0));
        let v = sanitize_vec3_f64(self.velocity, [0.0, 0.0, 0.0]);
        (v[0] * cy + v[1] * sy) as f32
    }

    /// Advances vehicle driving physics, boost fuel, ground snapping, slope alignment, and mounted
    /// turret firing by `dt_sec`.
    ///
    /// Hardened against NaN, `±inf`, negative `dt`, and oversized `dt` (`dt` is clamped to
    /// `0.0..=MAX_VEHICLE_DT_SEC`): never panics and never emits non-finite coordinates.
    pub fn step(
        &mut self,
        input: VehicleControlInput,
        ground_z: Option<f64>,
        ground_normal: Option<[f64; 3]>,
        dt_sec: f32,
    ) -> VehicleStepReport {
        self.step_with_collision(input, ground_z, ground_normal, dt_sec, None)
    }

    /// Advances vehicle driving physics with optional [`CollisionWorld`] multi-point hull
    /// wall-slide collision and 4-wheel slope ground probing (`UNVERIFIED` host stand-in).
    ///
    /// - When `collision` is `Some(world)` with non-empty brushes, sweeps a 3-point longitudinal
    ///   chassis hull (front bumper, center cabin, rear bumper) against walls/cliffs with elastic
    ///   wall-slide deflection and impact speed clamping, climbs driveable ramps, and probes all 4
    ///   wheel contact points + center onto terrain/brushes for height and pitch/roll grounding.
    /// - When `collision` is `None` (or probes miss terrain), falls back cleanly to caller-supplied
    ///   `ground_z` and `ground_normal` so existing callers keep full compatibility.
    pub fn step_with_collision(
        &mut self,
        input: VehicleControlInput,
        ground_z: Option<f64>,
        ground_normal: Option<[f64; 3]>,
        dt_sec: f32,
        collision: Option<&CollisionWorld>,
    ) -> VehicleStepReport {
        self.sanitize_internal_state();
        self.last_wall_impact_normal = None;
        self.last_wall_impact_speed_uu = 0.0;

        let mut report = VehicleStepReport::default();

        // Catch health externally reduced to <= 0 or pending destruction from `apply_damage`.
        if !self.destroyed && self.health <= 0.0 {
            self.mark_destroyed();
        } else {
            self.record_stage_transition_if_changed();
        }
        if self.pending_destroyed_report {
            report.destroyed_this_tick = true;
            self.pending_destroyed_report = false;
        }

        let dt = sanitize_dt(dt_sec);
        if dt <= 0.0 {
            report.boost_active = self.boost_active;
            report.ram_impulse_speed_uu = self.ram_impulse_speed();
            return report;
        }
        let dt_f32 = dt as f32;

        // Tick destruction wreck timer, digistruct spawn animation, turret cooldown, weapon reload/cooling, idle regen, and ram cooldowns.
        if self.destroyed {
            self.respawn_timer_sec = (self.respawn_timer_sec - dt_f32).max(0.0);
        } else {
            if self.digistruct_progress < 1.0 {
                let step = dt_f32 / VEHICLE_DIGISTRUCT_DURATION_SEC.max(0.05);
                self.digistruct_progress = (self.digistruct_progress + step).min(1.0);
            }
            self.time_since_last_damage_sec =
                (self.time_since_last_damage_sec + dt_f32).min(3600.0);
            if self.max_shield > 0.0
                && self.shield < self.max_shield
                && self.shield_recharge_rate_per_sec > 0.0
                && self.time_since_last_damage_sec >= self.shield_recharge_delay_sec
            {
                self.shield = (self.shield + self.shield_recharge_rate_per_sec * dt_f32)
                    .min(self.max_shield);
            }
            let cooked = self.chassis.cooked_profile();
            if self.use_cooked_handling_profile
                && self.health < self.max_health
                && !self.eject_warning_active()
                && self.time_since_last_damage_sec >= cooked.health_idle_regen_delay_sec
            {
                self.health = (self.health + cooked.health_idle_regen_rate * dt_f32)
                    .min(self.max_health);
                self.record_stage_transition_if_changed();
            }
            if self.eject_warning_active() {
                self.eject_warning_phase_rad =
                    (self.eject_warning_phase_rad + TAU * VEHICLE_EJECT_WARNING_PULSE_HZ * dt)
                        .rem_euclid(TAU);
            } else {
                self.eject_warning_phase_rad = 0.0;
            }
        }
        self.turret_cooldown_sec = (self.turret_cooldown_sec - dt_f32).max(0.0);
        self.driver_coax_weapon.step(dt_f32);
        self.gunner_turret_weapon.step(dt_f32);
        self.tick_ram_cooldowns(dt_f32);

        // Sanitize control inputs (only Seat 0 Driver steers/throttles/boosts; Gunner aims/fires turret).
        let occupied = self.driver_seated && !self.destroyed;
        let current_seat = self.active_seat.unwrap_or(VehicleSeatRole::Driver);
        let active_driver = occupied && current_seat == VehicleSeatRole::Driver;
        let can_fire_turret =
            occupied && matches!(current_seat, VehicleSeatRole::Driver | VehicleSeatRole::Gunner);
        let raw_throttle = if active_driver {
            sanitize_unit_f32(input.throttle)
        } else {
            0.0
        };
        let steer = if active_driver {
            sanitize_unit_f32(input.steer)
        } else {
            0.0
        };
        let handbrake = active_driver && input.handbrake;

        // Smooth front-wheel visual steering deflection regardless of ground speed.
        let cooked_prof = self.chassis.cooked_profile();
        let max_steer_visual = if self.use_cooked_handling_profile {
            self.chassis.cooked_max_steer_angle_rad(f64::from(self.speed_uu))
        } else {
            MAX_FRONT_WHEEL_STEER_RAD
        };
        let target_steer_rad = steer * max_steer_visual;
        let steer_alpha = 1.0 - exp_f64(-STEER_VISUAL_RATE_PER_SEC * dt);
        self.steer_angle_rad = (f64::from(self.steer_angle_rad)
            + (target_steer_rad - f64::from(self.steer_angle_rad)) * steer_alpha)
            .clamp(-max_steer_visual, max_steer_visual)
            as f32;

        // Boost fuel drain & delayed smooth recharge.
        let (boost_drain, boost_delay, boost_recharge) = if self.use_cooked_handling_profile {
            let drain = (1.0 / cooked_prof.afterburner_boost_time_sec.max(0.1)).min(1.0);
            let regen = cooked_prof.afterburner_regen_rate / cooked_prof.afterburner_pool_max.max(1.0);
            (drain, cooked_prof.afterburner_regen_delay_sec, regen)
        } else {
            (
                BOOST_DRAIN_RATE_PER_SEC,
                BOOST_RECHARGE_DELAY_SEC,
                BOOST_RECHARGE_RATE_PER_SEC,
            )
        };
        let wants_boost = active_driver && input.boost && self.boost_fuel > 0.0;
        if wants_boost {
            self.boost_active = true;
            self.boost_fuel = (self.boost_fuel - boost_drain * dt_f32).max(0.0);
            self.boost_recharge_delay_sec = boost_delay;
        } else {
            self.boost_active = false;
            if self.boost_recharge_delay_sec > 0.0 {
                self.boost_recharge_delay_sec =
                    (self.boost_recharge_delay_sec - dt_f32).max(0.0);
            } else if !self.destroyed {
                self.boost_fuel = (self.boost_fuel + boost_recharge * dt_f32).min(1.0);
            }
        }

        // Smooth visual boost glow.
        let target_glow = if self.boost_active { 1.0 } else { 0.0 };
        let glow_alpha = 1.0 - exp_f64(-BOOST_GLOW_RATE_PER_SEC * dt);
        self.boost_glow =
            (f64::from(self.boost_glow) + (target_glow - f64::from(self.boost_glow)) * glow_alpha)
                .clamp(0.0, 1.0) as f32;

        // Current horizontal speed & heading decomposition before steering update.
        let pre_cy = cos_f64(self.yaw_rad);
        let pre_sy = sin_f64(self.yaw_rad);
        let pre_v_fwd = self.velocity[0] * pre_cy + self.velocity[1] * pre_sy;
        let pre_planar_speed =
            sqrt_f64(self.velocity[0] * self.velocity[0] + self.velocity[1] * self.velocity[1]);

        // Steering yaw rate scales smoothly with planar speed and reverses while backing up.
        let steer_speed_scale = (pre_planar_speed / STEER_FULL_SPEED_UU).clamp(0.0, 1.0);
        let dir_sign = if pre_v_fwd < -15.0 { -1.0 } else { 1.0 };
        let turn_mult = if handbrake {
            self.chassis.handbrake_turn_mult()
        } else {
            1.0
        };
        let yaw_delta = steer
            * self.chassis.turn_rate_rad()
            * turn_mult
            * steer_speed_scale
            * dir_sign
            * dt;
        self.yaw_rad = wrap_angle_rad(self.yaw_rad + yaw_delta);

        // Re-project existing horizontal velocity onto the updated heading so turning creates
        // realistic lateral slip that tire grip (or handbrake drift) then damps.
        let cy = cos_f64(self.yaw_rad);
        let sy = sin_f64(self.yaw_rad);
        let fwd_x = cy;
        let fwd_y = sy;
        let right_x = -sy;
        let right_y = cy;

        let mut v_fwd = self.velocity[0] * fwd_x + self.velocity[1] * fwd_y;
        let mut v_lat = self.velocity[0] * right_x + self.velocity[1] * right_y;

        // Longitudinal acceleration / braking / boost / coasting.
        let eff_throttle = if self.boost_active {
            raw_throttle.max(1.0)
        } else {
            raw_throttle
        };
        let top_speed = f64::from(if self.use_cooked_handling_profile {
            if self.boost_active {
                cooked_prof.afterburner_speed_uu
            } else {
                cooked_prof.torque_top_speed_uu
            }
        } else if self.boost_active {
            self.chassis.boost_speed_uu()
        } else {
            self.chassis.top_speed_uu()
        });
        let accel = f64::from(if self.use_cooked_handling_profile {
            if self.boost_active {
                self.chassis.boost_accel_uu() * 1.45
            } else {
                self.chassis.accel_uu() * 1.35
            }
        } else if self.boost_active {
            self.chassis.boost_accel_uu()
        } else {
            self.chassis.accel_uu()
        });
        let reverse_speed = f64::from(if self.use_cooked_handling_profile {
            cooked_prof.reverse_torque_cutoff_uu
        } else {
            self.chassis.reverse_speed_uu()
        });
        let brake_decel = f64::from(self.chassis.brake_decel_uu());
        let coast_drag = f64::from(self.chassis.coast_drag_uu());

        if handbrake {
            v_fwd = approach_zero(v_fwd, HANDBRAKE_DECEL_UU * dt);
        } else if eff_throttle > 0.01 {
            if v_fwd < -10.0 {
                v_fwd = (v_fwd + brake_decel * dt).min(0.0);
            } else if v_fwd > top_speed {
                v_fwd = (v_fwd - OVERSPEED_DECAY_UU * dt).max(top_speed);
            } else {
                v_fwd = (v_fwd + eff_throttle * accel * dt).min(top_speed);
            }
        } else if eff_throttle < -0.01 {
            if v_fwd > 10.0 {
                v_fwd = (v_fwd - brake_decel * dt).max(0.0);
            } else {
                v_fwd = (v_fwd + eff_throttle * accel * dt).max(-reverse_speed);
            }
        } else {
            let drag = if !active_driver {
                coast_drag * 2.2
            } else {
                coast_drag
            };
            v_fwd = approach_zero(v_fwd, drag * dt);
        }

        // Exponential lateral grip damping (greatly reduced under handbrake to allow drifting).
        let eff_grip = if handbrake {
            self.chassis.lateral_grip() * HANDBRAKE_GRIP_MULTIPLIER
        } else {
            self.chassis.lateral_grip()
        };
        let lateral_keep = exp_f64(-eff_grip * dt);
        v_lat *= lateral_keep;

        self.velocity[0] = fwd_x * v_fwd + right_x * v_lat;
        self.velocity[1] = fwd_y * v_fwd + right_y * v_lat;

        let active_world = collision.filter(|w| !w.brushes().is_empty());
        let pos_before = self.position;
        let desired_dx = self.velocity[0] * dt;
        let desired_dy = self.velocity[1] * dt;

        // Horizontal integration: multi-point hull sweep with wall-slide when a CollisionWorld is
        // supplied; direct integration otherwise.
        if let Some(world) = active_world {
            self.sweep_hull_with_slide(world, [desired_dx, desired_dy], dt);
        } else {
            self.position[0] += desired_dx;
            self.position[1] += desired_dy;
        }

        // 4-wheel (+ center) terrain ground probe onto CollisionWorld brushes when available,
        // falling back cleanly to caller-supplied `ground_z` / `ground_normal`.
        let (probed_z, probed_normal) = if let Some(world) = active_world {
            self.probe_four_wheel_ground(world)
        } else {
            self.wheel_ground_z = [None; 4];
            (None, None)
        };
        let resolved_ground_z = probed_z.or_else(|| ground_z.filter(|z| z.is_finite()));
        let resolved_ground_normal = probed_normal.or(ground_normal);

        // Vertical ground snapping & airborne gravity.
        let horiz_step = sqrt_f64(
            (self.position[0] - pos_before[0]) * (self.position[0] - pos_before[0])
                + (self.position[1] - pos_before[1]) * (self.position[1] - pos_before[1]),
        );
        let snap_tol = if self.grounded {
            GROUND_SNAP_TOLERANCE_UU.max(horiz_step * 0.85)
        } else {
            GROUND_SNAP_TOLERANCE_UU
        };
        match resolved_ground_z {
            Some(gz) => {
                // Prevent teleporting onto a high overpass above the hull when probing collision.
                let capped_gz = if probed_z.is_some() && gz > self.position[2] + VEHICLE_MAX_STEP_UP_UU {
                    self.position[2] + VEHICLE_MAX_STEP_UP_UU
                } else {
                    gz
                };
                if self.position[2] <= capped_gz + snap_tol && self.velocity[2] <= 50.0 {
                    self.position[2] = capped_gz;
                    self.velocity[2] = 0.0;
                    self.grounded = true;
                } else {
                    let gravity = if self.use_cooked_handling_profile {
                        -COOKED_VEHICLE_GRAVITY_Z_UU
                    } else {
                        VEHICLE_GRAVITY_UU
                    };
                    self.velocity[2] =
                        (self.velocity[2] - gravity * dt).max(-VEHICLE_MAX_FALL_SPEED_UU);
                    self.position[2] += self.velocity[2] * dt;
                    if self.position[2] <= capped_gz {
                        self.position[2] = capped_gz;
                        self.velocity[2] = 0.0;
                        self.grounded = true;
                    } else {
                        self.grounded = false;
                    }
                }
            }
            None => {
                // No floor surface supplied: damp vertical drift smoothly instead of falling into void.
                self.velocity[2] *= exp_f64(-6.0 * dt);
                self.position[2] += self.velocity[2] * dt;
                self.grounded = false;
            }
        }

        // Smooth pitch/roll alignment to resolved ground normal (UE3 left-handed Z-up axes).
        let (target_pitch, target_roll) = target_slope_angles(self.yaw_rad, resolved_ground_normal);
        let align_alpha = 1.0 - exp_f64(-SLOPE_ALIGN_RATE_PER_SEC * dt);
        self.pitch_rad = (self.pitch_rad + (target_pitch - self.pitch_rad) * align_alpha)
            .clamp(-MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
        self.roll_rad = (self.roll_rad + (target_roll - self.roll_rad) * align_alpha)
            .clamp(-MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);

        // Update 4-wheel spring-damper suspension compression from probed wheel heights (`UNVERIFIED`).
        let mut target_wheel_offsets = [0.0f64; 4];
        for (i, wz) in self.wheel_ground_z.iter().enumerate() {
            if let Some(z) = wz
                && z.is_finite()
            {
                target_wheel_offsets[i] =
                    (z - self.position[2]).clamp(-MAX_SUSPENSION_TRAVEL_UU, MAX_SUSPENSION_TRAVEL_UU);
            }
        }
        let _ = self.suspension.step(target_wheel_offsets, dt_f32);

        // Update planar speed and cumulative monotonic wheel rotation proportional to rolled distance.
        let planar_speed =
            sqrt_f64(self.velocity[0] * self.velocity[0] + self.velocity[1] * self.velocity[1]);
        self.speed_uu = planar_speed as f32;
        let wheel_radius = f64::from(self.chassis.wheel_radius_uu()).max(1.0);
        let rolled_dist = if active_world.is_some() {
            let post_cy = cos_f64(self.yaw_rad);
            let post_sy = sin_f64(self.yaw_rad);
            let horiz_fwd = (self.position[0] - pos_before[0]) * post_cy
                + (self.position[1] - pos_before[1]) * post_sy;
            let slope_cos = cos_f64(self.pitch_rad).max(0.5);
            horiz_fwd / slope_cos
        } else {
            v_fwd * dt
        };
        let next_spin = f64::from(self.wheel_spin_rad) + rolled_dist / wheel_radius;
        self.wheel_spin_rad = if !next_spin.is_finite() {
            0.0
        } else if next_spin.abs() > MAX_CUMULATIVE_WHEEL_SPIN_RAD {
            next_spin.rem_euclid(TAU) as f32
        } else {
            next_spin as f32
        };

        // Mounted turret aim tracking & firing cadence.
        if can_fire_turret {
            if self.use_cooked_handling_profile {
                let desired_yaw = if input.turret_yaw_rad.is_finite() {
                    f64::from(input.turret_yaw_rad)
                } else {
                    self.turret_yaw_rad
                };
                let desired_pitch = if input.turret_pitch_rad.is_finite() {
                    f64::from(input.turret_pitch_rad)
                } else {
                    self.turret_pitch_rad
                };
                let (clamped_yaw, clamped_pitch) =
                    self.clamp_turret_aim_for_seat(current_seat, desired_yaw, desired_pitch);
                self.turret_yaw_rad = clamped_yaw;
                self.turret_pitch_rad = clamped_pitch;

                if input.fire_turret && self.turret_cooldown_sec <= 0.0 {
                    let can_consume = match current_seat {
                        VehicleSeatRole::Driver => self.driver_coax_weapon.consume_shot(),
                        VehicleSeatRole::Gunner => self.gunner_turret_weapon.consume_shot(),
                        _ => false,
                    };
                    if can_consume {
                        let shot = self.emit_turret_shot();
                        report.shots_fired.push(shot);
                        if self.pending_turret_shots.len() >= MAX_PENDING_TURRET_SHOTS {
                            self.pending_turret_shots.remove(0);
                        }
                        self.pending_turret_shots.push(shot);
                        self.turret_cooldown_sec = match current_seat {
                            VehicleSeatRole::Driver => {
                                VehicleTurretKind::cooked_driver_coax_spec().fire_rate_sec
                            }
                            _ => self.turret.cooked_weapon_spec().fire_rate_sec,
                        };
                        self.shot_sequence = self.shot_sequence.wrapping_add(1);
                    }
                }
            } else {
                if input.turret_yaw_rad.is_finite() {
                    self.turret_yaw_rad = wrap_angle_rad(f64::from(input.turret_yaw_rad));
                }
                if input.turret_pitch_rad.is_finite() {
                    self.turret_pitch_rad = f64::from(input.turret_pitch_rad)
                        .clamp(TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD);
                }
                if input.fire_turret && self.turret_cooldown_sec <= 0.0 {
                    let shot = self.emit_turret_shot();
                    report.shots_fired.push(shot);
                    if self.pending_turret_shots.len() >= MAX_PENDING_TURRET_SHOTS {
                        self.pending_turret_shots.remove(0);
                    }
                    self.pending_turret_shots.push(shot);
                    self.turret_cooldown_sec = self.turret.fire_interval_sec();
                    self.shot_sequence = self.shot_sequence.wrapping_add(1);
                }
            }
        }

        self.sanitize_internal_state();
        report.boost_active = self.boost_active;
        report.ram_impulse_speed_uu = self.ram_impulse_speed();
        report
    }

    /// Multi-point 3-cylinder chassis sweep (front bumper, center cabin, rear bumper) against
    /// `world` with driveable ramp climbing and elastic/sliding wall deflection (`UNVERIFIED`).
    fn sweep_hull_with_slide(&mut self, world: &CollisionWorld, desired_xy: [f64; 2], dt: f64) {
        if desired_xy[0] * desired_xy[0] + desired_xy[1] * desired_xy[1] <= 1e-12 {
            return;
        }
        let [hx_f, hy_f, hz_f] = self.chassis.half_extents_uu();
        let hx = f64::from(hx_f).max(24.0);
        let hy = f64::from(hy_f).max(20.0);
        let hz = f64::from(hz_f).max(24.0);

        let radius = hy;
        // Bottom of wall-collision hull clears driveable ramps up to ~28 deg while still catching
        // walls, cliffs, buildings, and knee-high barriers (`UNVERIFIED` host stand-in).
        let step_clear = (f64::from(self.chassis.wheel_radius_uu()) * 1.35).clamp(36.0, 60.0);
        let half_height = (hz * 0.60).clamp(24.0, 56.0);
        let hull_z_offset = step_clear + half_height;
        let shape = Shape::Cylinder {
            radius,
            half_height,
        };

        let end_off = (hx - radius).max(0.0);
        let probe_offsets = [end_off, 0.0, -end_off];
        let fwd_x = cos_f64(self.yaw_rad);
        let fwd_y = sin_f64(self.yaw_rad);
        let pitch_sin = sin_f64(self.pitch_rad);

        let init_fwd_step = desired_xy[0] * fwd_x + desired_xy[1] * fwd_y;
        let init_dz = (init_fwd_step * pitch_sin).clamp(0.0, VEHICLE_MAX_STEP_UP_UU);
        let mut rem = [desired_xy[0], desired_xy[1], init_dz];

        for _ in 0..MAX_WALL_SLIDE_ITERS {
            let rem_xy_sq = rem[0] * rem[0] + rem[1] * rem[1];
            if !rem_xy_sq.is_finite() || rem_xy_sq <= 1e-10 {
                break;
            }

            let mut earliest: Option<(usize, ow_assets::movement::Hit)> = None;
            for (probe_idx, &off) in probe_offsets.iter().enumerate() {
                let start = [
                    self.position[0] + fwd_x * off,
                    self.position[1] + fwd_y * off,
                    self.position[2] + hull_z_offset + off * pitch_sin,
                ];
                let end = [start[0] + rem[0], start[1] + rem[1], start[2] + rem[2]];
                let hit = world.trace(&shape, start, end);
                if hit.blocked() && hit.fraction.is_finite() && is_finite_vec3(hit.normal) {
                    let is_earlier = match earliest {
                        None => true,
                        Some((_, prev)) => hit.fraction < prev.fraction,
                    };
                    if is_earlier {
                        earliest = Some((probe_idx, hit));
                    }
                }
            }

            let Some((probe_idx, hit)) = earliest else {
                self.position[0] += rem[0];
                self.position[1] += rem[1];
                self.position[2] += rem[2];
                break;
            };

            // Driveable ramp/slope contact: advance to contact and tilt remaining travel along ramp.
            if !hit.start_solid && hit.normal[2] >= VEHICLE_WALKABLE_FLOOR_Z {
                let safe_f = (hit.fraction - 1e-4).max(0.0);
                self.position[0] += rem[0] * safe_f;
                self.position[1] += rem[1] * safe_f;
                self.position[2] += rem[2] * safe_f;

                let left = (1.0 - safe_f).max(0.0);
                let rem_x = rem[0] * left;
                let rem_y = rem[1] * left;
                let denom = hit.normal[2].max(VEHICLE_WALKABLE_FLOOR_Z);
                let raw_ramp_dz = -(rem_x * hit.normal[0] + rem_y * hit.normal[1]) / denom;
                let ramp_dz = if raw_ramp_dz.is_finite() {
                    raw_ramp_dz.clamp(0.0, VEHICLE_MAX_STEP_UP_UU)
                } else { 0.0 };
                rem = [rem_x, rem_y, ramp_dz + 0.25];
                continue;
            }

            // Solid wall/cliff/barrier contact: stop cleanly before penetration, deflect velocity,
            // clamp severe head-on impacts, and slide remaining travel along the wall tangent.
            let safe_f = if hit.start_solid { 0.0 } else { (hit.fraction - 1e-4).max(0.0) };
            if safe_f > 0.0 {
                self.position[0] += rem[0] * safe_f;
                self.position[1] += rem[1] * safe_f;
            }

            let wall_normal = if !hit.start_solid {
                normalize_vec3_f64([hit.normal[0], hit.normal[1], 0.0])
            } else if probe_idx != 1 {
                // Probe started solid at front/rear bumper: trace outward from center to find wall.
                let off = probe_offsets[probe_idx];
                let center_p = [
                    self.position[0],
                    self.position[1],
                    self.position[2] + hull_z_offset,
                ];
                let end_p = [
                    center_p[0] + fwd_x * off,
                    center_p[1] + fwd_y * off,
                    center_p[2] + off * pitch_sin,
                ];
                let probe_hit = world.trace(&shape, center_p, end_p);
                if probe_hit.blocked() && !probe_hit.start_solid {
                    normalize_vec3_f64([probe_hit.normal[0], probe_hit.normal[1], 0.0])
                } else {
                    None
                }
            } else {
                None
            };
            let wn = wall_normal
                .or_else(|| normalize_vec3_f64([-rem[0], -rem[1], 0.0]))
                .unwrap_or([-1.0, 0.0, 0.0]);

            let v_n = self.velocity[0] * wn[0] + self.velocity[1] * wn[1];
            if v_n < 0.0 {
                let impact_speed = -v_n;
                self.last_wall_impact_normal = Some(wn);
                self.last_wall_impact_speed_uu =
                    self.last_wall_impact_speed_uu.max(impact_speed as f32);

                let pre_spd = sqrt_f64(
                    self.velocity[0] * self.velocity[0] + self.velocity[1] * self.velocity[1],
                )
                .max(1.0);
                let obliquity = (impact_speed / pre_spd).clamp(0.0, 1.0);
                let vt_x = self.velocity[0] - v_n * wn[0];
                let vt_y = self.velocity[1] - v_n * wn[1];
                let scrape_keep = exp_f64(-WALL_SCRAPE_DRAG_PER_SEC * obliquity * dt);
                let impact_keep = if impact_speed > WALL_REBOUND_MIN_SPEED_UU {
                    1.0 - WALL_IMPACT_TANGENTIAL_LOSS * obliquity
                } else { 1.0 };
                let tang_keep = (scrape_keep * impact_keep).clamp(0.35, 1.0);
                let rebound = if impact_speed > WALL_REBOUND_MIN_SPEED_UU {
                    (impact_speed * WALL_BOUNCE_RESTITUTION).min(WALL_MAX_REBOUND_SPEED_UU)
                } else { 0.0 };
                self.velocity[0] = vt_x * tang_keep + wn[0] * rebound;
                self.velocity[1] = vt_y * tang_keep + wn[1] * rebound;

                // Impact speed clamp on heavy head-on crashes so high-speed slams lose momentum.
                if obliquity > 0.70 && impact_speed > 500.0 {
                    let post_sq =
                        self.velocity[0] * self.velocity[0] + self.velocity[1] * self.velocity[1];
                    let max_post =
                        (pre_spd * (1.0 - 0.55 * obliquity)).max(WALL_MAX_REBOUND_SPEED_UU);
                    if post_sq > max_post * max_post {
                        let scale = max_post / sqrt_f64(post_sq);
                        self.velocity[0] *= scale;
                        self.velocity[1] *= scale;
                    }
                }

                // Gentle glancing-hit bumper yaw alignment along the wall tangent so oblique wall
                // scrapes glide smoothly rather than wedging nose-first into the barrier.
                if probe_idx == 0 {
                    let tang = {
                        let t1 = [-wn[1], wn[0]];
                        if fwd_x * t1[0] + fwd_y * t1[1] >= 0.0 {
                            t1
                        } else {
                            [wn[1], -wn[0]]
                        }
                    };
                    let tang_dot = fwd_x * tang[0] + fwd_y * tang[1];
                    if tang_dot > WALL_SLIDE_YAW_MIN_TANGENT_DOT {
                        let target_yaw = atan2_f64(tang[1], tang[0]);
                        let yaw_err = wrap_angle_rad(target_yaw - self.yaw_rad);
                        let max_turn = WALL_SLIDE_YAW_DEFLECT_RAD_PER_SEC * dt;
                        let step_turn = yaw_err.clamp(-max_turn, max_turn);
                        self.yaw_rad = wrap_angle_rad(self.yaw_rad + step_turn);
                    }
                }
            }

            if hit.start_solid {
                break;
            }
            let left = (1.0 - safe_f).max(0.0);
            let rem_x = rem[0] * left;
            let rem_y = rem[1] * left;
            let into = rem_x * wn[0] + rem_y * wn[1];
            if into < 0.0 {
                rem = [rem_x - into * wn[0], rem_y - into * wn[1], 0.0];
            } else {
                break;
            }
        }
    }

    /// Probes all 4 wheel ground contact points `[FL, FR, RL, RR]` plus chassis center downward
    /// against `world` to resolve terrain elevation and fitted slope normal (`UNVERIFIED`).
    fn probe_four_wheel_ground(
        &mut self,
        world: &CollisionWorld,
    ) -> (Option<f64>, Option<[f64; 3]>) {
        let cy = cos_f64(self.yaw_rad);
        let sy = sin_f64(self.yaw_rad);
        let fwd_x = cy;
        let fwd_y = sy;
        let right_x = -sy;
        let right_y = cy;
        let base_z = self.position[2];

        let wheel_locals = self.chassis.wheel_offsets_local_uu();
        let mut wheel_zs = [None; 4];
        let mut normal_sum = [0.0; 3];
        let mut normal_hits = 0usize;
        let mut wheel_z_sum = 0.0;
        let mut wheel_hits = 0usize;

        for (i, local) in wheel_locals.iter().enumerate() {
            let wx = self.position[0] + fwd_x * local[0] + right_x * local[1];
            let wy = self.position[1] + fwd_y * local[0] + right_y * local[1];
            if let Some((gz, n)) = probe_ground_ray(world, wx, wy, base_z) {
                wheel_zs[i] = Some(gz);
                wheel_z_sum += gz;
                wheel_hits += 1;
                normal_sum[0] += n[0];
                normal_sum[1] += n[1];
                normal_sum[2] += n[2];
                normal_hits += 1;
            }
        }
        self.wheel_ground_z = wheel_zs;

        let center_hit = probe_ground_ray(world, self.position[0], self.position[1], base_z);
        if let Some((_, cn)) = center_hit {
            normal_sum[0] += cn[0];
            normal_sum[1] += cn[1];
            normal_sum[2] += cn[2];
            normal_hits += 1;
        }

        let resolved_z = if wheel_hits > 0 {
            let avg_wheel_z = wheel_z_sum / (wheel_hits as f64);
            match center_hit {
                Some((cz, _)) if cz > avg_wheel_z => avg_wheel_z.max(cz - 8.0),
                _ => avg_wheel_z,
            }
            .into()
        } else {
            center_hit.map(|(cz, _)| cz)
        };

        // Fit plane normal directly from front/rear and left/right wheel heights when >= 3 wheels
        // contact terrain so pitch/roll tracks uneven snow hills and crests smoothly.
        let fitted_normal = if wheel_hits >= 3 {
            let front_z = average_pair(wheel_zs[0], wheel_zs[1]);
            let rear_z = average_pair(wheel_zs[2], wheel_zs[3]);
            let left_z = average_pair(wheel_zs[0], wheel_zs[2]);
            let right_z = average_pair(wheel_zs[1], wheel_zs[3]);
            let wheelbase = (wheel_locals[0][0] - wheel_locals[2][0]).abs().max(1.0);
            let track = (wheel_locals[1][1] - wheel_locals[0][1]).abs().max(1.0);
            match (front_z, rear_z, left_z, right_z) {
                (Some(fz), Some(rz), Some(lz), Some(riz)) => {
                    let s_fwd = (fz - rz) / wheelbase;
                    let s_right = (riz - lz) / track;
                    // cross([fwd_x, fwd_y, s_fwd], [right_x, right_y, s_right]) points upward (+Z).
                    let nx = fwd_y * s_right - s_fwd * right_y;
                    let ny = s_fwd * right_x - fwd_x * s_right;
                    let nz = fwd_x * right_y - fwd_y * right_x;
                    normalize_vec3_f64([nx, ny, nz])
                }
                _ => None,
            }
        } else {
            None
        };

        let resolved_normal = fitted_normal.or_else(|| {
            if normal_hits > 0 {
                normalize_vec3_f64(normal_sum)
            } else {
                None
            }
        });
        (resolved_z, resolved_normal)
    }

    /// Computes the world-space roof turret pivot, barrel tip muzzle position, and unit aim
    /// direction for firing machine guns / rockets / sawblades (`UNVERIFIED` host stand-in).
    pub fn turret_muzzle_pose(&self) -> VehicleTurretMuzzle {
        let safe_pos = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
        let safe_yaw = sanitize_angle_rad(self.yaw_rad, 0.0);
        let safe_pitch = sanitize_clamped_f64(self.pitch_rad, -MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
        let safe_roll = sanitize_clamped_f64(self.roll_rad, -MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
        let [fwd, right, up] = vehicle_axes(safe_yaw, safe_pitch, safe_roll);
        let mount = self.chassis.turret_mount_offset_uu();
        let pivot_pos = [
            safe_pos[0] + fwd[0] * mount[0] + right[0] * mount[1] + up[0] * mount[2],
            safe_pos[1] + fwd[1] * mount[0] + right[1] * mount[1] + up[1] * mount[2],
            safe_pos[2] + fwd[2] * mount[0] + right[2] * mount[1] + up[2] * mount[2],
        ];
        let aim_yaw = sanitize_angle_rad(self.turret_yaw_rad, safe_yaw);
        let (min_pitch, max_pitch) = if self.use_cooked_handling_profile {
            match self.active_seat.unwrap_or(VehicleSeatRole::Driver) {
                VehicleSeatRole::Driver => (-COOKED_COAX_AIM_LIMIT_RAD, COOKED_COAX_AIM_LIMIT_RAD),
                VehicleSeatRole::Gunner => match self.chassis {
                    VehicleChassisKind::LightRunner => (
                        COOKED_RUNNER_TURRET_MIN_PITCH_RAD,
                        COOKED_RUNNER_TURRET_MAX_PITCH_RAD,
                    ),
                    VehicleChassisKind::BanditTechnical => {
                        (TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD)
                    }
                },
                VehicleSeatRole::RearPassengerLeft | VehicleSeatRole::RearPassengerRight => {
                    (TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD)
                }
            }
        } else {
            (TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD)
        };
        let aim_pitch = sanitize_clamped_f64(self.turret_pitch_rad, min_pitch, max_pitch);
        let cp = cos_f64(aim_pitch);
        let sp = sin_f64(aim_pitch);
        let cy = cos_f64(aim_yaw);
        let sy = sin_f64(aim_yaw);
        let aim_dir = normalize_vec3_f64([cp * cy, cp * sy, sp]).unwrap_or([1.0, 0.0, 0.0]);
        let barrel_length_uu = self.turret.barrel_length_uu();
        let muzzle_pos = [
            pivot_pos[0] + aim_dir[0] * barrel_length_uu,
            pivot_pos[1] + aim_dir[1] * barrel_length_uu,
            pivot_pos[2] + aim_dir[2] * barrel_length_uu,
        ];
        VehicleTurretMuzzle {
            pivot_pos,
            muzzle_pos,
            aim_dir,
            yaw_rad: aim_yaw,
            pitch_rad: aim_pitch,
            barrel_length_uu,
        }
    }

    /// Drains and returns all queued mounted-turret projectile shots emitted since the previous
    /// call (`UNVERIFIED` host stand-in).
    pub fn take_turret_shots(&mut self) -> Vec<VehicleTurretShot> {
        std::mem::take(&mut self.pending_turret_shots)
    }

    /// Decrements per-target ramming hit cooldowns by `dt_sec` and prunes expired entries.
    pub fn tick_ram_cooldowns(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 || self.ram_target_cooldowns.is_empty() {
            return;
        }
        let dt = dt_sec.min(60.0);
        self.ram_target_cooldowns.retain(|_, remaining| {
            *remaining -= dt;
            remaining.is_finite() && *remaining > 0.0
        });
    }

    /// Evaluates high-speed vehicle ramming collisions against nearby enemy `targets`
    /// (`speed > RAM_IMPACT_MIN_SPEED_UU`, i.e. `> 260 uu/s`), returning speed- and mass-scaled
    /// damage + knockback impulses while enforcing [`RAM_TARGET_COOLDOWN_SEC`] per target ID so a
    /// single pass does not hit 60 times/sec (`UNVERIFIED` host stand-in).
    pub fn evaluate_ramming_impacts(
        &mut self,
        targets: &[VehicleRamTarget],
    ) -> Vec<VehicleRamImpact> {
        if self.destroyed || targets.is_empty() {
            return Vec::new();
        }
        let safe_pos = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
        let safe_vel = sanitize_vec3_f64(self.velocity, [0.0, 0.0, 0.0]);
        let safe_yaw = sanitize_angle_rad(self.yaw_rad, 0.0);
        let vel_planar = sqrt_f64(safe_vel[0] * safe_vel[0] + safe_vel[1] * safe_vel[1]);
        let state_spd = if self.speed_uu.is_finite() && self.speed_uu > 0.0 { f64::from(self.speed_uu) } else { 0.0 };
        let eff_speed = vel_planar.max(state_spd).min(MAX_VEHICLE_PLANAR_SPEED_UU) as f32;
        if !eff_speed.is_finite() || eff_speed <= RAM_IMPACT_MIN_SPEED_UU {
            return Vec::new();
        }

        let cy = cos_f64(safe_yaw);
        let sy = sin_f64(safe_yaw);
        let fwd_x = cy;
        let fwd_y = sy;
        let right_x = -sy;
        let right_y = cy;

        let motion_dir = if vel_planar > 1e-3 {
            [safe_vel[0] / vel_planar, safe_vel[1] / vel_planar]
        } else {
            [fwd_x, fwd_y]
        };

        let [hx_f, hy_f, hz_f] = self.chassis.half_extents_uu();
        let hx = f64::from(hx_f);
        let hy = f64::from(hy_f);
        let hz = f64::from(hz_f);

        let excess = eff_speed - RAM_IMPACT_MIN_SPEED_UU;
        let ref_span = (self.chassis.top_speed_uu() - RAM_IMPACT_MIN_SPEED_UU).max(1.0);
        let speed_ratio = (excess / ref_span).max(0.08);
        let mass_mult = self.chassis.ram_damage_mult();
        let base_damage = RAM_DAMAGE_BASE_AT_TOP_SPEED * speed_ratio * mass_mult * level_scale(self.level);
        let kb_horiz =
            f64::from(RAM_KNOCKBACK_BASE_UU_S) * (0.45 + 0.85 * f64::from(speed_ratio)) * f64::from(mass_mult);
        let kb_up = f64::from(RAM_KNOCKBACK_UP_UU_S) * (0.50 + 0.50 * f64::from(speed_ratio).min(1.5));

        let safe_damage = if base_damage.is_finite() { base_damage.max(0.0) } else { 0.0 };
        let safe_kb_horiz = if kb_horiz.is_finite() { kb_horiz.max(0.0) } else { 0.0 };
        let safe_kb_up = if kb_up.is_finite() { kb_up.max(0.0) } else { 0.0 };
        let safe_eff_speed = if eff_speed.is_finite() { eff_speed.max(0.0) } else { 0.0 };

        let mut impacts = Vec::new();
        for target in targets {
            if !is_finite_vec3(target.position)
                || !target.radius_uu.is_finite()
                || target.radius_uu < 0.0
            {
                continue;
            }
            if self
                .ram_target_cooldowns
                .get(&target.target_id)
                .is_some_and(|&rem| rem > 0.0)
            {
                continue;
            }

            let rel_x = target.position[0] - safe_pos[0];
            let rel_y = target.position[1] - safe_pos[1];
            let rel_z = target.position[2] - safe_pos[2];
            if rel_z < -64.0 || rel_z > hz * 2.0 + 84.0 {
                continue;
            }

            // Oriented 2D box-vs-circle overlap against the vehicle chassis footprint.
            let local_x = rel_x * fwd_x + rel_y * fwd_y;
            let local_y = rel_x * right_x + rel_y * right_y;
            let dx = (local_x.abs() - hx).max(0.0);
            let dy = (local_y.abs() - hy).max(0.0);
            let reach = target.radius_uu + RAM_HULL_PADDING_UU;
            let reach_sq = reach * reach;
            let dist_sq = dx * dx + dy * dy;
            if !reach.is_finite() || !reach_sq.is_finite() || !dist_sq.is_finite() || dist_sq > reach_sq {
                continue;
            }

            // Blend vehicle travel direction (70%) with radial push-out (30%) for crisp toss arcs.
            let rel_horiz_len = sqrt_f64(rel_x * rel_x + rel_y * rel_y);
            let radial = if rel_horiz_len > 1e-3 {
                [rel_x / rel_horiz_len, rel_y / rel_horiz_len]
            } else {
                motion_dir
            };
            let blend_x = motion_dir[0] * 0.70 + radial[0] * 0.30;
            let blend_y = motion_dir[1] * 0.70 + radial[1] * 0.30;
            let blend_len = sqrt_f64(blend_x * blend_x + blend_y * blend_y);
            let kb_dir = if blend_len > 1e-6 {
                [blend_x / blend_len, blend_y / blend_len]
            } else {
                motion_dir
            };

            const MAX_RAM_TRACKED_TARGETS: usize = 256;
            if self.ram_target_cooldowns.len() < MAX_RAM_TRACKED_TARGETS
                || self.ram_target_cooldowns.contains_key(&target.target_id)
            {
                self.ram_target_cooldowns
                    .insert(target.target_id, RAM_TARGET_COOLDOWN_SEC);
            }
            let impulse = sanitize_vec3_f64(
                [kb_dir[0] * safe_kb_horiz, kb_dir[1] * safe_kb_horiz, safe_kb_up],
                [0.0, 0.0, 0.0],
            );
            impacts.push(VehicleRamImpact {
                target_id: target.target_id,
                impact_point: target.position,
                damage: safe_damage,
                knockback_impulse_uu: impulse,
                impact_speed_uu: safe_eff_speed,
            });
        }
        impacts
    }

    /// Builds a complete multi-part solid 3D vehicle render descriptor list (chassis, hood,
    /// rollcage/cab, bumpers, bed/spoiler, 4 independently steered & spinning wheels + hubs,
    /// roof-mounted swivel turret + barrel, headlights, and boost thruster nozzles/flames) in
    /// world space (`UNVERIFIED` host stand-in geometry).
    pub fn build_vehicle_render_parts(&self) -> Vec<VehicleRenderPart> {
        let safe_pos = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
        let safe_yaw = sanitize_angle_rad(self.yaw_rad, 0.0);
        let safe_pitch = sanitize_clamped_f64(self.pitch_rad, -MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
        let safe_roll = sanitize_clamped_f64(self.roll_rad, -MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
        let [fwd, right, up] = vehicle_axes(safe_yaw, safe_pitch, safe_roll);

        let to_world = |lx: f64, ly: f64, lz: f64| -> [f64; 3] {
            [
                safe_pos[0] + fwd[0] * lx + right[0] * ly + up[0] * lz,
                safe_pos[1] + fwd[1] * lx + right[1] * ly + up[1] * lz,
                safe_pos[2] + fwd[2] * lx + right[2] * ly + up[2] * lz,
            ]
        };

        let skin = skin_preset(self.skin_index);
        let char_scale = if self.destroyed { 0.25 } else { 1.0 };
        let tint = |rgb: [f32; 3]| -> [f32; 3] {
            [rgb[0] * char_scale, rgb[1] * char_scale, rgb[2] * char_scale]
        };
        let primary = tint(skin.primary);
        let secondary = tint(skin.secondary);
        let accent = tint(skin.accent);
        let armor_dark = tint([0.16, 0.16, 0.18]);
        let rubber = [0.08, 0.08, 0.09];
        let gunmetal = tint([0.24, 0.25, 0.27]);
        let headlight_rgb = if self.destroyed { [0.12, 0.12, 0.12] } else { [1.0, 0.94, 0.78] };
        let headlight_emissive = if self.destroyed { 0.0 } else { 1.85 };

        let mut parts = Vec::with_capacity(22);
        let body_axes = [fwd, right, up];

        match self.chassis {
            VehicleChassisKind::LightRunner => {
                // Sleek BL2 Outrunner dune-buggy silhouette (`UNVERIFIED` stand-in proportions).
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::ChassisLower,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(-4.0, 0.0, 42.0),
                    axes: body_axes,
                    half_extents: [118.0, 56.0, 20.0],
                    color_rgb: primary,
                    metallic: 0.42,
                    emissive: 0.0,
                });
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::ChassisHood,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(76.0, 0.0, 54.0),
                    axes: body_axes,
                    half_extents: [48.0, 44.0, 14.0],
                    color_rgb: primary,
                    metallic: 0.48,
                    emissive: 0.0,
                });
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::CabinRollcage,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(-16.0, 0.0, 74.0),
                    axes: body_axes,
                    half_extents: [46.0, 46.0, 18.0],
                    color_rgb: secondary,
                    metallic: 0.62,
                    emissive: 0.0,
                });
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::FrontBumper,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(132.0, 0.0, 38.0),
                    axes: body_axes,
                    half_extents: [12.0, 62.0, 13.0],
                    color_rgb: armor_dark,
                    metallic: 0.72,
                    emissive: 0.0,
                });
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::RearBedOrSpoiler,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(-114.0, 0.0, 78.0),
                    axes: body_axes,
                    half_extents: [22.0, 58.0, 8.0],
                    color_rgb: accent,
                    metallic: 0.55,
                    emissive: 0.0,
                });
            }
            VehicleChassisKind::BanditTechnical => {
                // Heavy armored BL2 Bandit Technical pickup war-rig (`UNVERIFIED` stand-in).
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::ChassisLower,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(-2.0, 0.0, 52.0),
                    axes: body_axes,
                    half_extents: [152.0, 72.0, 24.0],
                    color_rgb: primary,
                    metallic: 0.36,
                    emissive: 0.0,
                });
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::ChassisHood,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(96.0, 0.0, 72.0),
                    axes: body_axes,
                    half_extents: [54.0, 60.0, 18.0],
                    color_rgb: primary,
                    metallic: 0.40,
                    emissive: 0.0,
                });
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::CabinRollcage,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(14.0, 0.0, 102.0),
                    axes: body_axes,
                    half_extents: [44.0, 62.0, 26.0],
                    color_rgb: secondary,
                    metallic: 0.50,
                    emissive: 0.0,
                });
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::FrontBumper,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(162.0, 0.0, 48.0),
                    axes: body_axes,
                    half_extents: [16.0, 78.0, 22.0],
                    color_rgb: armor_dark,
                    metallic: 0.78,
                    emissive: 0.0,
                });
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::RearBedOrSpoiler,
                    shape: VehiclePartShape::OrientedBox,
                    center: to_world(-94.0, 0.0, 82.0),
                    axes: body_axes,
                    half_extents: [66.0, 70.0, 18.0],
                    color_rgb: accent,
                    metallic: 0.44,
                    emissive: 0.0,
                });
            }
        }

        // Four independently steered (front) and spinning (all 4) off-road wheels + metallic hubs.
        let wheel_roles = [
            VehiclePartRole::WheelFrontLeft,
            VehiclePartRole::WheelFrontRight,
            VehiclePartRole::WheelRearLeft,
            VehiclePartRole::WheelRearRight,
        ];
        let wheel_offsets = self.chassis.wheel_offsets_local_uu();
        let wheel_r = self.chassis.wheel_radius_uu();
        let wheel_hw = self.chassis.wheel_half_width_uu();
        let steer_rad = sanitize_clamped_f64(
            f64::from(self.steer_angle_rad),
            -MAX_FRONT_WHEEL_STEER_RAD,
            MAX_FRONT_WHEEL_STEER_RAD,
        );
        let spin_rad = if self.wheel_spin_rad.is_finite() { f64::from(self.wheel_spin_rad) } else { 0.0 };
        let s_spin = sin_f64(spin_rad);
        let c_spin = cos_f64(spin_rad);

        for (i, offset) in wheel_offsets.iter().enumerate() {
            let delta = if i < 2 { steer_rad } else { 0.0 };
            let c_st = cos_f64(delta);
            let s_st = sin_f64(delta);
            // Steered wheel forward & axle basis in world space (revolving around `w_axle`).
            let w_fwd = [
                fwd[0] * c_st + right[0] * s_st,
                fwd[1] * c_st + right[1] * s_st,
                fwd[2] * c_st + right[2] * s_st,
            ];
            let w_axle = [
                -fwd[0] * s_st + right[0] * c_st,
                -fwd[1] * s_st + right[1] * c_st,
                -fwd[2] * s_st + right[2] * c_st,
            ];
            let w_axis_x = [
                up[0] * c_spin + w_fwd[0] * s_spin,
                up[1] * c_spin + w_fwd[1] * s_spin,
                up[2] * c_spin + w_fwd[2] * s_spin,
            ];
            let w_axis_y = [
                -up[0] * s_spin + w_fwd[0] * c_spin,
                -up[1] * s_spin + w_fwd[1] * c_spin,
                -up[2] * s_spin + w_fwd[2] * c_spin,
            ];
            let wheel_center = to_world(offset[0], offset[1], offset[2]);
            let wheel_axes = [w_axis_x, w_axis_y, w_axle];

            parts.push(VehicleRenderPart {
                role: wheel_roles[i],
                shape: VehiclePartShape::Cylinder,
                center: wheel_center,
                axes: wheel_axes,
                half_extents: [wheel_r, wheel_r, wheel_hw],
                color_rgb: rubber,
                metallic: 0.08,
                emissive: 0.0,
            });
            parts.push(VehicleRenderPart {
                role: VehiclePartRole::WheelHub,
                shape: VehiclePartShape::Cylinder,
                center: wheel_center,
                axes: wheel_axes,
                half_extents: [wheel_r * 0.52, wheel_r * 0.52, wheel_hw + 1.5],
                color_rgb: accent,
                metallic: 0.78,
                emissive: 0.0,
            });
        }

        // Roof-mounted swivel turret oriented independently to `turret_yaw_rad` / `turret_pitch_rad`.
        let muzzle = self.turret_muzzle_pose();
        let ty = muzzle.yaw_rad;
        let tp = muzzle.pitch_rad;
        let aim_dir = muzzle.aim_dir;
        let aim_right = [-sin_f64(ty), cos_f64(ty), 0.0];
        let aim_up = [
            -sin_f64(tp) * cos_f64(ty),
            -sin_f64(tp) * sin_f64(ty),
            cos_f64(tp),
        ];

        let horiz_aim = [cos_f64(ty), sin_f64(ty), 0.0];
        let h_dot_u = horiz_aim[0] * up[0] + horiz_aim[1] * up[1] + horiz_aim[2] * up[2];
        let base_x = normalize_vec3_f64([
            horiz_aim[0] - up[0] * h_dot_u,
            horiz_aim[1] - up[1] * h_dot_u,
            horiz_aim[2] - up[2] * h_dot_u,
        ])
        .unwrap_or(fwd);
        let base_y = normalize_vec3_f64(cross_vec3_f64(up, base_x)).unwrap_or(right);

        parts.push(VehicleRenderPart {
            role: VehiclePartRole::TurretBase,
            shape: VehiclePartShape::Cylinder,
            center: muzzle.pivot_pos,
            axes: [base_x, base_y, up],
            half_extents: [18.0, 18.0, 12.0],
            color_rgb: gunmetal,
            metallic: 0.75,
            emissive: 0.0,
        });

        let barrel_half_len = (muzzle.barrel_length_uu * 0.5) as f32;
        let barrel_radius = match self.turret {
            VehicleTurretKind::MachineGun => 5.5,
            VehicleTurretKind::RocketLauncher => 13.5,
            VehicleTurretKind::SawbladeLauncher => 15.0,
            VehicleTurretKind::BarrelCatapult => 18.0,
        };
        let barrel_center = [
            muzzle.pivot_pos[0] + aim_dir[0] * (muzzle.barrel_length_uu * 0.5),
            muzzle.pivot_pos[1] + aim_dir[1] * (muzzle.barrel_length_uu * 0.5),
            muzzle.pivot_pos[2] + aim_dir[2] * (muzzle.barrel_length_uu * 0.5),
        ];
        parts.push(VehicleRenderPart {
            role: VehiclePartRole::TurretBarrel,
            shape: VehiclePartShape::Cylinder,
            center: barrel_center,
            axes: [aim_right, aim_up, aim_dir],
            half_extents: [barrel_radius, barrel_radius, barrel_half_len],
            color_rgb: armor_dark,
            metallic: 0.82,
            emissive: 0.0,
        });

        // Twin headlights on front fascia.
        let [hx_f, hy_f, hz_f] = self.chassis.half_extents_uu();
        let hl_x = f64::from(hx_f) - 4.0;
        let hl_y = f64::from(hy_f) * 0.52;
        let hl_z = f64::from(hz_f) * 0.92;
        parts.push(VehicleRenderPart {
            role: VehiclePartRole::HeadlightLeft,
            shape: VehiclePartShape::OrientedBox,
            center: to_world(hl_x, -hl_y, hl_z),
            axes: body_axes,
            half_extents: [6.0, 11.0, 7.0],
            color_rgb: headlight_rgb,
            metallic: 0.25,
            emissive: headlight_emissive,
        });
        parts.push(VehicleRenderPart {
            role: VehiclePartRole::HeadlightRight,
            shape: VehiclePartShape::OrientedBox,
            center: to_world(hl_x, hl_y, hl_z),
            axes: body_axes,
            half_extents: [6.0, 11.0, 7.0],
            color_rgb: headlight_rgb,
            metallic: 0.25,
            emissive: headlight_emissive,
        });

        // Rear twin afterburner boost thruster nozzles + emissive boost flames when active.
        let rear_axis = [-fwd[0], -fwd[1], -fwd[2]];
        let thruster_axes = [right, up, rear_axis];
        let thr_x = -f64::from(hx_f) + 6.0;
        let thr_y = f64::from(hy_f) * 0.44;
        let thr_z = f64::from(hz_f) * 0.82;
        let glow = if self.destroyed || !self.boost_glow.is_finite() { 0.0 } else { self.boost_glow.clamp(0.0, 1.0) };
        for side in [-1.0, 1.0] {
            parts.push(VehicleRenderPart {
                role: VehiclePartRole::ThrusterNozzle,
                shape: VehiclePartShape::Cylinder,
                center: to_world(thr_x, side * thr_y, thr_z),
                axes: thruster_axes,
                half_extents: [11.0, 11.0, 14.0],
                color_rgb: gunmetal,
                metallic: 0.85,
                emissive: glow * 0.65,
            });
            if glow > 0.05 {
                let flame_half_len = 28.0 + glow * 64.0;
                let flame_r = 8.5 + glow * 5.0;
                parts.push(VehicleRenderPart {
                    role: VehiclePartRole::BoostFlame,
                    shape: VehiclePartShape::Cylinder,
                    center: to_world(
                        thr_x - 14.0 - f64::from(flame_half_len),
                        side * thr_y,
                        thr_z,
                    ),
                    axes: thruster_axes,
                    half_extents: [flame_r, flame_r, flame_half_len],
                    color_rgb: [0.30, 0.82, 1.0],
                    metallic: 0.0,
                    emissive: 1.5 + glow * 2.5,
                });
            }
        }

        parts
    }

    /// Alias for [`Self::build_vehicle_render_parts`] matching the Wave C WC-1 integration surface
    /// (`UNVERIFIED` host stand-in).
    pub fn build_vehicle_solid_parts(&self) -> Vec<VehicleRenderPart> {
        self.build_vehicle_render_parts()
    }

    /// Builds a complete solid 3D render descriptor bundling optional cooked asset hints,
    /// multi-part solid geometry, and live turret muzzle pose (`UNVERIFIED` host stand-in).
    pub fn solid_descriptor(&self) -> VehicleSolidDescriptor {
        VehicleSolidDescriptor {
            chassis: self.chassis,
            turret: self.turret,
            cooked_asset_hint: self.chassis.cooked_asset_hint(),
            parts: self.build_vehicle_render_parts(),
            turret_muzzle: self.turret_muzzle_pose(),
            destroyed: self.destroyed,
            boost_glow: if self.boost_glow.is_finite() { self.boost_glow.clamp(0.0, 1.0) } else { 0.0 },
        }
    }

    fn ram_impulse_speed(&self) -> f32 {
        if !self.destroyed && self.speed_uu.is_finite() && self.speed_uu >= RAM_DAMAGE_MIN_SPEED_UU
        {
            self.speed_uu
        } else {
            0.0
        }
    }

    fn record_stage_transition_if_changed(&mut self) {
        let current = self.damage_stage();
        if current == self.last_damage_stage {
            return;
        }
        let transition = VehicleDamageStageTransition {
            from: self.last_damage_stage,
            to: current,
            health_fraction: self.health_fraction(),
            position: sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]),
        };
        if self.pending_stage_transitions.len() >= MAX_PENDING_STAGE_TRANSITIONS {
            self.pending_stage_transitions.remove(0);
        }
        self.pending_stage_transitions.push(transition);
        self.last_damage_stage = current;
    }

    fn mark_destroyed(&mut self) {
        let safe_pos = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
        let safe_eject_pos = self.safe_eject_position();
        self.destroyed = true;
        self.health = 0.0;
        self.shield = 0.0;
        self.driver_seated = false;
        self.active_seat = None;
        self.boost_active = false;
        self.boost_glow = 0.0;
        self.eject_warning_phase_rad = 0.0;
        self.respawn_timer_sec = VEHICLE_DESTROYED_LINGER_SEC;
        self.pending_destroyed_report = true;
        self.record_stage_transition_if_changed();
        if !self.detonation_emitted {
            self.detonation_emitted = true;
            if self.pending_detonation_events.len() >= MAX_PENDING_DETONATION_EVENTS {
                self.pending_detonation_events.remove(0);
            }
            self.pending_detonation_events.push(VehicleDetonationEvent {
                position: safe_pos,
                explosion_radius_uu: COOKED_VEHICLE_EXPLOSION_RADIUS_UU,
                explosion_damage: VEHICLE_DETONATION_BASE_DAMAGE * level_scale(self.level),
                occupant_hp_fraction_penalty: COOKED_PLAYER_HEALTH_DAMAGE_PCT_ON_VEHICLE_DEATH,
                occupant_shield_depleted: true,
                safe_eject_pos,
            });
        }
    }

    fn emit_turret_shot(&self) -> VehicleTurretShot {
        let muzzle = self.turret_muzzle_pose();
        let origin = [
            muzzle.muzzle_pos[0] as f32,
            muzzle.muzzle_pos[1] as f32,
            muzzle.muzzle_pos[2] as f32,
        ];

        // In cooked-calibrated mode, Seat 0 (`Driver`) fires the coax nose MG (`WeaponType_FrontMachineGun`)
        // while Seat 1 (`Gunner`) fires the roof-mounted `self.turret` (e.g. Rocket Launcher).
        let active_turret = if self.use_cooked_handling_profile
            && self.active_seat == Some(VehicleSeatRole::Driver)
        {
            VehicleTurretKind::MachineGun
        } else {
            self.turret
        };

        // Deterministic micro-spread inside the turret's cone (zero RNG, fully reproducible).
        let spread = f64::from(active_turret.spread_rad());
        let phase = f64::from(self.shot_sequence % 16) * (TAU / 16.0);
        let ring = if self.shot_sequence == 0 { 0.0 } else { 0.5 };
        let aim_yaw = wrap_angle_rad(muzzle.yaw_rad + cos_f64(phase) * spread * ring);
        let aim_pitch = (muzzle.pitch_rad + sin_f64(phase) * spread * ring)
            .clamp(-FRAC_PI_2 + 0.02, FRAC_PI_2 - 0.02);

        let cp = cos_f64(aim_pitch);
        let sp = sin_f64(aim_pitch);
        let cy = cos_f64(aim_yaw);
        let sy = sin_f64(aim_yaw);
        let raw_dir = [cp * cy, cp * sy, sp];
        let dir = normalize_vec3_f64(raw_dir).unwrap_or([1.0, 0.0, 0.0]);

        VehicleTurretShot {
            origin,
            direction: [dir[0] as f32, dir[1] as f32, dir[2] as f32],
            speed_uu: active_turret.projectile_speed_uu(),
            damage: active_turret.damage_at_level(self.level),
            explosive_radius_uu: active_turret.explosive_radius_uu(),
            turret: active_turret,
        }
    }

    fn sanitize_internal_state(&mut self) {
        self.position = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
        self.velocity = sanitize_vec3_f64(self.velocity, [0.0, 0.0, 0.0]);
        let planar_sq = self.velocity[0] * self.velocity[0] + self.velocity[1] * self.velocity[1];
        if !planar_sq.is_finite() {
            self.velocity[0] = 0.0;
            self.velocity[1] = 0.0;
        } else if planar_sq > MAX_VEHICLE_PLANAR_SPEED_UU * MAX_VEHICLE_PLANAR_SPEED_UU {
            let scale = MAX_VEHICLE_PLANAR_SPEED_UU / sqrt_f64(planar_sq);
            self.velocity[0] *= scale;
            self.velocity[1] *= scale;
        }
        self.velocity[2] = self.velocity[2]
            .clamp(-MAX_VEHICLE_VERTICAL_SPEED_UU, MAX_VEHICLE_VERTICAL_SPEED_UU);
        self.yaw_rad = sanitize_angle_rad(self.yaw_rad, 0.0);
        self.pitch_rad = sanitize_clamped_f64(self.pitch_rad, -MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
        self.roll_rad = sanitize_clamped_f64(self.roll_rad, -MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
        self.turret_yaw_rad = sanitize_angle_rad(self.turret_yaw_rad, self.yaw_rad);
        let (pitch_min, pitch_max) = if self.use_cooked_handling_profile {
            (
                (-COOKED_COAX_AIM_LIMIT_RAD).min(TURRET_MIN_PITCH_RAD),
                COOKED_COAX_AIM_LIMIT_RAD.max(TURRET_MAX_PITCH_RAD),
            )
        } else {
            (TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD)
        };
        self.turret_pitch_rad = sanitize_clamped_f64(self.turret_pitch_rad, pitch_min, pitch_max);
        self.speed_uu = if self.speed_uu.is_finite() && self.speed_uu >= 0.0 {
            self.speed_uu
        } else {
            0.0
        };
        self.boost_fuel = if self.boost_fuel.is_finite() {
            self.boost_fuel.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.boost_recharge_delay_sec =
            if self.boost_recharge_delay_sec.is_finite() && self.boost_recharge_delay_sec >= 0.0 {
                self.boost_recharge_delay_sec
            } else {
                0.0
            };
        self.boost_glow = if self.boost_glow.is_finite() {
            self.boost_glow.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if !self.max_health.is_finite() || self.max_health <= 0.0 {
            self.max_health = self.chassis.health_at_level(self.level);
        }
        self.health = if self.health.is_finite() {
            self.health.clamp(0.0, self.max_health)
        } else {
            0.0
        };
        self.turret_cooldown_sec =
            if self.turret_cooldown_sec.is_finite() && self.turret_cooldown_sec >= 0.0 {
                self.turret_cooldown_sec
            } else {
                0.0
            };
        self.wheel_spin_rad = if self.wheel_spin_rad.is_finite() {
            self.wheel_spin_rad
        } else {
            0.0
        };
        self.steer_angle_rad = if self.steer_angle_rad.is_finite() {
            let max_steer = if self.use_cooked_handling_profile {
                (45.0 * PI / 180.0) as f32
            } else {
                MAX_FRONT_WHEEL_STEER_RAD as f32
            };
            self.steer_angle_rad.clamp(-max_steer, max_steer)
        } else { 0.0 };
        if !self.max_shield.is_finite() || self.max_shield < 0.0 {
            self.max_shield = 0.0;
        }
        self.shield = if self.shield.is_finite() { self.shield.clamp(0.0, self.max_shield) } else { 0.0 };
        if !self.shield_recharge_rate_per_sec.is_finite() || self.shield_recharge_rate_per_sec < 0.0 {
            self.shield_recharge_rate_per_sec = 0.0;
        }
        if !self.shield_recharge_delay_sec.is_finite() || self.shield_recharge_delay_sec < 0.0 {
            self.shield_recharge_delay_sec = 0.0;
        }
        if !self.time_since_last_damage_sec.is_finite() || self.time_since_last_damage_sec < 0.0 {
            self.time_since_last_damage_sec = 0.0;
        }
        if !self.last_wall_impact_speed_uu.is_finite() || self.last_wall_impact_speed_uu < 0.0 {
            self.last_wall_impact_speed_uu = 0.0;
        }
        if let Some(n) = self.last_wall_impact_normal
            && !is_finite_vec3(n)
        {
            self.last_wall_impact_normal = None;
        }
        for wz in &mut self.wheel_ground_z {
            if wz.is_some_and(|z| !z.is_finite()) {
                *wz = None;
            }
        }
        self.respawn_timer_sec =
            if self.respawn_timer_sec.is_finite() && self.respawn_timer_sec >= 0.0 {
                self.respawn_timer_sec
            } else {
                0.0
            };
        self.digistruct_progress = if self.digistruct_progress.is_finite() {
            self.digistruct_progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if !self.eject_warning_phase_rad.is_finite() {
            self.eject_warning_phase_rad = 0.0;
        }
        let _ = self.suspension.sanitize();
        self.skin_index %= VEHICLE_SKIN_PRESETS.len();
    }
}

/// Lock state gating a [`CatchARideStation`] kiosk before story milestones such as socketing
/// the Reiss Power Core in Three Horns - Divide (`Ice_P`) (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CatchARideStationLock {
    /// Station is powered and ready to digistruct vehicles.
    #[default]
    Unlocked,
    /// Station lacks power until the player inserts the Reiss Power Core.
    LockedRequiresPowerCore { reason: String },
    /// Station is locked by another story/mission trigger.
    LockedByStory { reason: String },
}

impl CatchARideStationLock {
    pub fn is_locked(&self) -> bool {
        !matches!(self, Self::Unlocked)
    }

    pub fn requires_power_core(&self) -> bool {
        matches!(self, Self::LockedRequiresPowerCore { .. })
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Unlocked => None,
            Self::LockedRequiresPowerCore { reason } | Self::LockedByStory { reason } => {
                let trimmed = reason.trim();
                if trimmed.is_empty() {
                    Some("Power Core Required")
                } else {
                    Some(trimmed)
                }
            }
        }
    }
}

/// One cooked Catch-A-Ride digistruct vehicle spawn platform (`VehicleSpawnStationPlatform`)
/// linked to a [`CatchARideStation`] terminal (`UNVERIFIED` host clearance/exit-offset tuning).
#[derive(Debug, Clone, PartialEq)]
pub struct CatchARideSpawnPlatform {
    /// Package-qualified object path (empty for synthetic stand-in pads).
    pub object_path: String,
    /// World-space platform center `[x, y, z]` in UE3 uu.
    pub position: [f64; 3],
    /// Facing yaw in radians (wrapped into `[-PI, PI]`).
    pub yaw_rad: f64,
}

impl CatchARideSpawnPlatform {
    /// Creates a spawn platform entry preserving raw values so callers can validate finiteness.
    pub fn new(object_path: impl Into<String>, position: [f64; 3], yaw_rad: f64) -> Self {
        Self {
            object_path: object_path.into(),
            position,
            yaw_rad,
        }
    }

    /// Returns `true` when position and yaw are strictly finite.
    pub fn has_finite_pose(&self) -> bool {
        is_finite_vec3(self.position) && self.yaw_rad.is_finite()
    }
}

/// Interactive Catch-A-Ride station kiosk placement on a map (`UNVERIFIED` host stand-in
/// interaction radius, clearance margins, and exit offsets).
#[derive(Debug, Clone, PartialEq)]
pub struct CatchARideStation {
    pub position: [f64; 3],
    pub spawn_pad: [f64; 3],
    pub spawn_yaw_rad: f64,
    pub map_name: String,
    pub interact_radius_uu: f64,
    pub lock_state: CatchARideStationLock,
    /// Cooked terminal object identifier (e.g. `Ice_Dynamic.TheWorld.PersistentLevel.VehicleSpawnStationTerminal_0`),
    /// or empty for synthetic stand-in stations.
    pub station_id: String,
    /// Facing yaw of the terminal kiosk itself in radians (`[-PI, PI]`).
    pub terminal_yaw_rad: f64,
    /// All digistruct spawn platforms linked to this terminal (preserving cooked `SpawnPlatforms` order).
    pub spawn_platforms: Vec<CatchARideSpawnPlatform>,
}

impl CatchARideStation {
    /// Creates a Catch-A-Ride station with sanitized finite coordinates and positive radius.
    pub fn new(
        position: [f64; 3],
        spawn_pad: [f64; 3],
        spawn_yaw_rad: f64,
        map_name: impl Into<String>,
        interact_radius_uu: f64,
    ) -> Self {
        let safe_radius = if interact_radius_uu.is_finite() && interact_radius_uu > 0.0 {
            interact_radius_uu
        } else {
            DEFAULT_STATION_INTERACT_RADIUS_UU
        };
        let safe_pos = sanitize_vec3_f64(position, [0.0, 0.0, 0.0]);
        let safe_pad = sanitize_vec3_f64(spawn_pad, [0.0, 0.0, 0.0]);
        let safe_yaw = sanitize_angle_rad(spawn_yaw_rad, 0.0);
        Self {
            position: safe_pos,
            spawn_pad: safe_pad,
            spawn_yaw_rad: safe_yaw,
            map_name: map_name.into(),
            interact_radius_uu: safe_radius,
            lock_state: CatchARideStationLock::Unlocked,
            station_id: String::new(),
            terminal_yaw_rad: 0.0,
            spawn_platforms: vec![CatchARideSpawnPlatform::new("", safe_pad, safe_yaw)],
        }
    }

    /// Builder setting the cooked terminal identifier string.
    pub fn with_station_id(mut self, station_id: impl Into<String>) -> Self {
        self.station_id = station_id.into();
        self
    }

    /// Builder setting the terminal kiosk's facing yaw (radians, sanitized).
    pub fn with_terminal_yaw_rad(mut self, yaw_rad: f64) -> Self {
        self.terminal_yaw_rad = sanitize_angle_rad(yaw_rad, 0.0);
        self
    }

    /// Builder replacing the linked spawn platforms (filtering non-finite entries and syncing
    /// primary `spawn_pad` / `spawn_yaw_rad` to the first valid platform when non-empty).
    pub fn with_spawn_platforms(mut self, platforms: Vec<CatchARideSpawnPlatform>) -> Self {
        let valid: Vec<CatchARideSpawnPlatform> = platforms
            .into_iter()
            .filter(CatchARideSpawnPlatform::has_finite_pose)
            .collect();
        if let Some(first) = valid.first() {
            self.spawn_pad = first.position;
            self.spawn_yaw_rad = wrap_angle_rad(first.yaw_rad);
            self.spawn_platforms = valid;
        }
        self
    }

    /// Number of linked digistruct spawn platforms (at least 1 when using the primary `spawn_pad`).
    pub fn platform_count(&self) -> usize {
        if self.spawn_platforms.is_empty() {
            1
        } else {
            self.spawn_platforms.len()
        }
    }

    /// Returns the spawn platform at `idx` (falling back to the primary `spawn_pad` for `idx == 0`
    /// when `spawn_platforms` is empty).
    pub fn platform(&self, idx: usize) -> Option<CatchARideSpawnPlatform> {
        if !self.spawn_platforms.is_empty() {
            self.spawn_platforms.get(idx).cloned()
        } else if idx == 0 {
            Some(CatchARideSpawnPlatform::new("", self.spawn_pad, self.spawn_yaw_rad))
        } else {
            None
        }
    }

    /// Builder setting the station's initial lock state (e.g. locked until Power Core is socketed).
    pub fn with_lock_state(mut self, lock_state: CatchARideStationLock) -> Self {
        self.lock_state = lock_state;
        self
    }

    /// True while this station refuses vehicle deployment.
    pub fn is_locked(&self) -> bool {
        self.lock_state.is_locked()
    }

    /// True when this station specifically awaits the Reiss Power Core.
    pub fn requires_power_core(&self) -> bool {
        self.lock_state.requires_power_core()
    }

    /// Unlocks this station for Catch-A-Ride vehicle deployment.
    pub fn unlock(&mut self) {
        self.lock_state = CatchARideStationLock::Unlocked;
    }

    /// Locks this station with `lock_state`.
    pub fn lock(&mut self, lock_state: CatchARideStationLock) {
        self.lock_state = lock_state;
    }

    /// Interaction prompt displayed when the player approaches this station.
    pub fn prompt_text(&self) -> String {
        match &self.lock_state {
            CatchARideStationLock::Unlocked => "[E] Catch-A-Ride".to_string(),
            CatchARideStationLock::LockedRequiresPowerCore { reason } => {
                let text = reason.trim();
                if text.is_empty() {
                    "[LOCKED] Power Core Required".to_string()
                } else {
                    format!("[LOCKED] {text}")
                }
            }
            CatchARideStationLock::LockedByStory { reason } => {
                let text = reason.trim();
                if text.is_empty() {
                    "[LOCKED] Offline".to_string()
                } else {
                    format!("[LOCKED] {text}")
                }
            }
        }
    }
}

/// Catch-A-Ride kiosk menu UI selection state (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatchARideMenuState {
    pub open: bool,
    pub active_station_idx: Option<usize>,
    pub selected_chassis: VehicleChassisKind,
    pub selected_turret: VehicleTurretKind,
    pub selected_skin_idx: usize,
    pub selected_vehicle_slot: usize,
}

impl Default for CatchARideMenuState {
    fn default() -> Self {
        let chassis = VehicleChassisKind::LightRunner;
        Self {
            open: false,
            active_station_idx: None,
            selected_chassis: chassis,
            selected_turret: chassis.default_turret(),
            selected_skin_idx: 0,
            selected_vehicle_slot: 0,
        }
    }
}

impl CatchARideMenuState {
    /// Opens the kiosk menu bound to `station_idx`.
    pub fn open_at(&mut self, station_idx: usize) {
        self.open = true;
        self.active_station_idx = Some(station_idx);
    }

    /// Closes the kiosk menu while retaining the player's last chassis/turret/skin selection.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Cycles the selected chassis archetype and resets the selected turret to that chassis's
    /// default turret.
    pub fn cycle_chassis(&mut self) {
        self.selected_chassis = self.selected_chassis.next();
        self.selected_turret = self.selected_chassis.default_turret();
    }

    /// Cycles the selected turret among the active chassis's supported turrets.
    pub fn cycle_turret(&mut self) {
        let supported = self.selected_chassis.supported_turrets();
        if supported.is_empty() {
            return;
        }
        let next_idx = supported
            .iter()
            .position(|&t| t == self.selected_turret)
            .map_or(0, |i| (i + 1) % supported.len());
        self.selected_turret = supported[next_idx];
    }

    /// Cycles the selected skin tint preset.
    pub fn cycle_skin(&mut self) {
        self.selected_skin_idx = (self.selected_skin_idx + 1) % VEHICLE_SKIN_PRESETS.len();
    }

    /// Returns the currently highlighted skin tint preset.
    pub const fn selected_skin(&self) -> VehicleSkinTint {
        skin_preset(self.selected_skin_idx)
    }
}

/// High-level action dispatched from the Catch-A-Ride kiosk menu (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatchARideAction {
    DeploySelected,
    TeleportToVehicle(usize),
    Close,
}

/// Result of pressing the enter/exit vehicle interact binding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VehicleSeatTransition {
    /// Player entered the deployed vehicle at this index in [`VehicleWorldManager::vehicles`].
    Entered(usize),
    /// Player exited the active vehicle and should be placed at this safe world dismount position.
    Exited([f64; 3]),
}

/// Per-map Catch-A-Ride station & deployed vehicle coordinator (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleWorldManager {
    pub stations: Vec<CatchARideStation>,
    pub vehicles: Vec<VehicleInstance>,
    pub active_vehicle_idx: Option<usize>,
    pub menu: CatchARideMenuState,
    pub map_name: String,
    pub supports_vehicles: bool,
}

impl VehicleWorldManager {
    /// Initializes the vehicle manager for `map_name`.
    ///
    /// When `supports_vehicles` is `true`, seeds one clean-room stand-in Catch-A-Ride station
    /// near origin/pad (`UNVERIFIED`); when `false` (e.g. Sanctuary), creates zero stations so
    /// no vehicles can be deployed on vehicle-free hubs.
    ///
    /// For real cooked `Ice_P` / `Ice_Dynamic` Catch-A-Ride terminal and platform extraction,
    /// call [`Self::for_map_with_cooked_dir`] or [`Self::for_map_with_stations`].
    pub fn for_map(map_name: &str, supports_vehicles: bool) -> Self {
        let stations = if supports_vehicles {
            vec![Self::standin_station(map_name)]
        } else {
            Vec::new()
        };
        Self {
            stations,
            vehicles: Vec::new(),
            active_vehicle_idx: None,
            menu: CatchARideMenuState::default(),
            map_name: map_name.to_string(),
            supports_vehicles,
        }
    }

    /// Initializes the vehicle manager for `map_name` by extracting cooked Catch-A-Ride terminals
    /// and digistruct spawn platforms from `cooked_dir` (`<map>_Dynamic.upk` and `<map>.upk`).
    ///
    /// Gracefully falls back to the single clean-room stand-in station (`UNVERIFIED`) when
    /// `cooked_dir` is `None`, missing, or contains no valid Catch-A-Ride terminals. When
    /// `supports_vehicles` is `false`, always returns zero stations.
    pub fn for_map_with_cooked_dir(
        map_name: &str,
        supports_vehicles: bool,
        cooked_dir: Option<&Path>,
    ) -> Self {
        if !supports_vehicles {
            return Self::for_map(map_name, false);
        }
        let extracted = cooked_dir
            .map(|dir| extract_catcharide_stations_from_cooked_dir(dir, map_name))
            .unwrap_or_default();
        Self::for_map_with_stations(map_name, true, extracted)
    }

    /// Initializes the vehicle manager from an explicit list of candidate Catch-A-Ride stations,
    /// rejecting any with non-finite pose/yaw/radius and falling back to the stand-in station
    /// when `supports_vehicles` is `true` and no valid stations remain (`UNVERIFIED`).
    pub fn for_map_with_stations(
        map_name: &str,
        supports_vehicles: bool,
        stations: Vec<CatchARideStation>,
    ) -> Self {
        let final_stations = if !supports_vehicles {
            Vec::new()
        } else {
            let valid: Vec<CatchARideStation> = stations
                .into_iter()
                .filter(CatchARideStation::has_finite_pose)
                .collect();
            if valid.is_empty() {
                vec![Self::standin_station(map_name)]
            } else {
                valid
            }
        };
        Self {
            stations: final_stations,
            vehicles: Vec::new(),
            active_vehicle_idx: None,
            menu: CatchARideMenuState::default(),
            map_name: map_name.to_string(),
            supports_vehicles,
        }
    }

    fn standin_station(map_name: &str) -> CatchARideStation {
        CatchARideStation::new(
            DEFAULT_STANDIN_STATION_POS,
            DEFAULT_STANDIN_SPAWN_PAD,
            0.0,
            map_name,
            DEFAULT_STATION_INTERACT_RADIUS_UU,
        )
    }

    /// Registers an additional Catch-A-Ride station, rejecting non-finite poses/yaws/radii.
    /// Returns `true` when accepted and appended.
    pub fn add_station(&mut self, station: CatchARideStation) -> bool {
        if !self.supports_vehicles || !station.has_finite_pose() {
            return false;
        }
        self.stations.push(station);
        true
    }

    /// Returns the nearest finite Catch-A-Ride station `(index, distance_uu)` regardless of
    /// interaction radius, or `None` when no finite station exists or `player_pos` is non-finite.
    pub fn nearest_station(&self, player_pos: [f64; 3]) -> Option<(usize, f64)> {
        if !is_finite_vec3(player_pos) {
            return None;
        }
        let mut best: Option<(usize, f64)> = None;
        for (idx, station) in self.stations.iter().enumerate() {
            if !station.has_finite_pose() {
                continue;
            }
            let Some(dist) = distance_3d(player_pos, station.position) else {
                continue;
            };
            if best.is_none_or(|(_, best_dist)| dist < best_dist) {
                best = Some((idx, dist));
            }
        }
        best
    }

    /// Returns the index of the nearest Catch-A-Ride station within its interaction radius of
    /// `player_pos`, or `None` if out of range or `player_pos` contains non-finite values.
    pub fn nearest_station_in_range(&self, player_pos: [f64; 3]) -> Option<usize> {
        if !is_finite_vec3(player_pos) {
            return None;
        }
        let mut best: Option<(usize, f64)> = None;
        for (idx, station) in self.stations.iter().enumerate() {
            let Some(dist) = distance_3d(player_pos, station.position) else {
                continue;
            };
            if dist <= station.interact_radius_uu
                && best.is_none_or(|(_, best_dist)| dist < best_dist)
            {
                best = Some((idx, dist));
            }
        }
        best.map(|(idx, _)| idx)
    }

    /// Returns the index of the nearest intact, unoccupied deployed vehicle within `max_dist_uu`
    /// of `player_pos`.
    pub fn nearest_enterable_vehicle(
        &self,
        player_pos: [f64; 3],
        max_dist_uu: f64,
    ) -> Option<usize> {
        if !is_finite_vec3(player_pos) || !max_dist_uu.is_finite() || max_dist_uu <= 0.0 {
            return None;
        }
        let mut best: Option<(usize, f64)> = None;
        for (idx, vehicle) in self.vehicles.iter().enumerate() {
            if vehicle.destroyed || vehicle.driver_seated {
                continue;
            }
            let Some(dist) = distance_3d(player_pos, vehicle.position) else {
                continue;
            };
            if dist <= max_dist_uu && best.is_none_or(|(_, best_dist)| dist < best_dist) {
                best = Some((idx, dist));
            }
        }
        best.map(|(idx, _)| idx)
    }

    /// Digistruct-deploys a vehicle onto `station_idx`'s spawn pad.
    ///
    /// Returns `None` when the station does not exist or is currently locked (for example waiting
    /// on the Reiss Power Core in `Ice_P`). Enforces [`MAX_DEPLOYED_VEHICLES`] by evicting the
    /// oldest deployed vehicle (index `0`) before inserting the new one, updating
    /// [`Self::active_vehicle_idx`] if needed.
    pub fn deploy_vehicle(
        &mut self,
        station_idx: usize,
        chassis: VehicleChassisKind,
        turret: VehicleTurretKind,
        skin_idx: usize,
        player_level: u8,
    ) -> Option<usize> {
        let station = self.stations.get(station_idx)?.clone();
        if station.is_locked() {
            return None;
        }
        while self.vehicles.len() >= MAX_DEPLOYED_VEHICLES {
            let mut evicted = self.vehicles.remove(0);
            evicted.driver_seated = false;
            evicted.active_seat = None;
            self.active_vehicle_idx = match self.active_vehicle_idx {
                Some(0) | None => None,
                Some(idx) => idx.checked_sub(1),
            };
        }
        let mut vehicle = VehicleInstance::new(
            chassis,
            turret,
            skin_idx,
            player_level,
            station.spawn_pad,
            station.spawn_yaw_rad,
        );
        vehicle.begin_digistruct();
        self.vehicles.push(vehicle);
        let new_idx = self.vehicles.len() - 1;
        if self.active_vehicle_idx.is_some_and(|i| i >= self.vehicles.len()) {
            self.active_vehicle_idx = None;
        }
        self.menu.selected_vehicle_slot = new_idx;
        Some(new_idx)
    }

    /// Locks all Catch-A-Ride stations until the Reiss Power Core is socketed (`Ice_P` flow;
    /// `UNVERIFIED` live).
    pub fn lock_stations_for_power_core(&mut self, reason: impl Into<String>) {
        let msg = reason.into();
        for station in &mut self.stations {
            station.lock(CatchARideStationLock::LockedRequiresPowerCore {
                reason: msg.clone(),
            });
        }
    }

    /// Inserts the Reiss Power Core, unlocking every station awaiting it and returning the number
    /// of stations unlocked (`Ice_P` flow; `UNVERIFIED` live).
    pub fn socket_power_core(&mut self) -> usize {
        let mut unlocked = 0usize;
        for station in &mut self.stations {
            if station.requires_power_core() {
                station.unlock();
                unlocked += 1;
            }
        }
        unlocked
    }

    /// Unlocks a specific Catch-A-Ride station by index, returning `true` if it transitioned from
    /// locked to unlocked.
    pub fn unlock_station(&mut self, station_idx: usize) -> bool {
        let Some(station) = self.stations.get_mut(station_idx) else {
            return false;
        };
        if station.is_locked() {
            station.unlock();
            true
        } else {
            false
        }
    }

    /// Returns `true` if `station_idx` exists and is currently locked.
    pub fn is_station_locked(&self, station_idx: usize) -> bool {
        self.stations
            .get(station_idx)
            .is_some_and(CatchARideStation::is_locked)
    }

    /// Returns the interaction prompt string for `station_idx`, if present.
    pub fn station_prompt(&self, station_idx: usize) -> Option<String> {
        self.stations.get(station_idx).map(CatchARideStation::prompt_text)
    }

    /// Digistruct-spawns a vehicle at `station_idx` and teleports the player straight into its
    /// driver seat (`None` if the station is missing or still locked).
    pub fn spawn_and_enter_at_station(
        &mut self,
        station_idx: usize,
        chassis: VehicleChassisKind,
        turret: VehicleTurretKind,
        skin_idx: usize,
        player_level: u8,
    ) -> Option<VehicleSeatTransition> {
        let deployed = self.deploy_vehicle(station_idx, chassis, turret, skin_idx, player_level)?;
        self.menu.close();
        self.enter_vehicle_index(deployed)
    }

    /// Executes a high-level [`CatchARideAction`] from the kiosk UI.
    pub fn apply_menu_action(
        &mut self,
        action: CatchARideAction,
        player_level: u8,
    ) -> Option<VehicleSeatTransition> {
        match action {
            CatchARideAction::Close => {
                self.menu.close();
                None
            }
            CatchARideAction::DeploySelected => {
                let station_idx = self.menu.active_station_idx.unwrap_or(0);
                let deployed = self.deploy_vehicle(
                    station_idx,
                    self.menu.selected_chassis,
                    self.menu.selected_turret,
                    self.menu.selected_skin_idx,
                    player_level,
                )?;
                self.menu.close();
                self.enter_vehicle_index(deployed)
            }
            CatchARideAction::TeleportToVehicle(vehicle_idx) => {
                let transition = self.enter_vehicle_index(vehicle_idx)?;
                self.menu.close();
                Some(transition)
            }
        }
    }

    /// Toggles driving state: if seated in a vehicle, exits to a safe side dismount position;
    /// otherwise enters the nearest enterable vehicle within [`DEFAULT_VEHICLE_ENTER_RADIUS_UU`].
    pub fn toggle_enter_exit(&mut self, player_pos: [f64; 3]) -> Option<VehicleSeatTransition> {
        if let Some(idx) = self.active_vehicle_idx {
            self.active_vehicle_idx = None;
            if let Some(vehicle) = self.vehicles.get_mut(idx) {
                let dismount = vehicle.exit_driver();
                return Some(VehicleSeatTransition::Exited(dismount));
            }
        }
        let nearest = self.nearest_enterable_vehicle(player_pos, DEFAULT_VEHICLE_ENTER_RADIUS_UU)?;
        self.enter_vehicle_index(nearest)
    }

    /// Returns `true` when the player is currently driving an intact vehicle.
    pub fn is_driving(&self) -> bool {
        self.active_vehicle().is_some()
    }

    /// Returns a reference to the actively driven intact vehicle, if any.
    pub fn active_vehicle(&self) -> Option<&VehicleInstance> {
        let idx = self.active_vehicle_idx?;
        let vehicle = self.vehicles.get(idx)?;
        if vehicle.driver_seated && !vehicle.destroyed {
            Some(vehicle)
        } else {
            None
        }
    }

    /// Returns a mutable reference to the actively driven intact vehicle, if any.
    pub fn active_vehicle_mut(&mut self) -> Option<&mut VehicleInstance> {
        let idx = self.active_vehicle_idx?;
        let vehicle = self.vehicles.get_mut(idx)?;
        if vehicle.driver_seated && !vehicle.destroyed {
            Some(vehicle)
        } else {
            None
        }
    }

    /// Advances the actively driven vehicle by one physics tick, clearing [`Self::active_vehicle_idx`]
    /// if the vehicle becomes destroyed. Returns `None` when not driving.
    pub fn step_active(
        &mut self,
        input: VehicleControlInput,
        ground_z: Option<f64>,
        ground_normal: Option<[f64; 3]>,
        dt_sec: f32,
    ) -> Option<VehicleStepReport> {
        self.step_active_with_collision(input, ground_z, ground_normal, dt_sec, None)
    }

    /// Advances the actively driven vehicle by one physics tick with optional [`CollisionWorld`]
    /// hull wall-slide and 4-wheel slope grounding (`UNVERIFIED` host stand-in).
    pub fn step_active_with_collision(
        &mut self,
        input: VehicleControlInput,
        ground_z: Option<f64>,
        ground_normal: Option<[f64; 3]>,
        dt_sec: f32,
        collision: Option<&CollisionWorld>,
    ) -> Option<VehicleStepReport> {
        let idx = self.active_vehicle_idx?;
        let vehicle = self.vehicles.get_mut(idx)?;
        let report = vehicle.step_with_collision(input, ground_z, ground_normal, dt_sec, collision);
        if vehicle.destroyed || !vehicle.driver_seated {
            self.active_vehicle_idx = None;
        }
        Some(report)
    }

    /// Advances all deployed vehicles: the active vehicle uses `active_input` and ground query,
    /// while parked vehicles coast and recharge boost safely.
    pub fn step_all(
        &mut self,
        active_input: VehicleControlInput,
        ground_z: Option<f64>,
        ground_normal: Option<[f64; 3]>,
        dt_sec: f32,
    ) -> Option<VehicleStepReport> {
        self.step_all_with_collision(active_input, ground_z, ground_normal, dt_sec, None)
    }

    /// Advances all deployed vehicles with optional [`CollisionWorld`] hull wall-slide and 4-wheel
    /// slope grounding (`UNVERIFIED` host stand-in).
    pub fn step_all_with_collision(
        &mut self,
        active_input: VehicleControlInput,
        ground_z: Option<f64>,
        ground_normal: Option<[f64; 3]>,
        dt_sec: f32,
        collision: Option<&CollisionWorld>,
    ) -> Option<VehicleStepReport> {
        let active_idx = self.active_vehicle_idx;
        let mut active_report = None;
        for (idx, vehicle) in self.vehicles.iter_mut().enumerate() {
            if Some(idx) == active_idx {
                let report = vehicle.step_with_collision(
                    active_input,
                    ground_z,
                    ground_normal,
                    dt_sec,
                    collision,
                );
                if vehicle.destroyed || !vehicle.driver_seated {
                    self.active_vehicle_idx = None;
                }
                active_report = Some(report);
            } else {
                let _ = vehicle.step_with_collision(
                    VehicleControlInput::default(),
                    None,
                    None,
                    dt_sec,
                    collision,
                );
            }
        }
        active_report
    }

    /// Computes wall-occluded 3rd-person chase camera pose `(position, yaw_rad, pitch_rad)` for
    /// the actively driven vehicle, or `None` when not driving (`UNVERIFIED` host stand-in).
    pub fn active_chase_camera_with_collision(
        &self,
        aim_yaw_rad: f64,
        aim_pitch_rad: f64,
        collision: Option<&CollisionWorld>,
    ) -> Option<([f64; 3], f64, f64)> {
        self.active_vehicle()
            .map(|v| v.compute_chase_camera_with_collision(aim_yaw_rad, aim_pitch_rad, collision))
    }

    /// Computes dynamic turbo-boost chase camera FOV (degrees) for the actively driven vehicle,
    /// or `None` when not driving (`UNVERIFIED` live).
    pub fn active_chase_fov_deg(&self, base_fov_deg: f32) -> Option<f32> {
        self.active_vehicle().map(|v| v.chase_fov_deg(base_fov_deg))
    }

    /// Builds 3D render proxies for every deployed vehicle on the map (`UNVERIFIED` host stand-in).
    pub fn render_proxies(&self) -> Vec<VehicleRenderProxy> {
        self.vehicles.iter().map(VehicleInstance::render_proxy).collect()
    }

    /// Builds rich solid 3D render descriptors (cooked mesh hints + multi-part chassis/wheels/turret
    /// transforms) for every deployed vehicle on the map (`UNVERIFIED` host stand-in).
    pub fn solid_descriptors(&self) -> Vec<VehicleSolidDescriptor> {
        self.vehicles
            .iter()
            .map(VehicleInstance::solid_descriptor)
            .collect()
    }

    /// Evaluates high-speed ramming impacts for the actively driven vehicle against nearby
    /// `targets` (`UNVERIFIED` host stand-in).
    pub fn evaluate_active_ramming_impacts(
        &mut self,
        targets: &[VehicleRamTarget],
    ) -> Vec<VehicleRamImpact> {
        let Some(vehicle) = self.active_vehicle_mut() else {
            return Vec::new();
        };
        vehicle.evaluate_ramming_impacts(targets)
    }

    /// Toggles driving state using [`VehicleInstance::exit_driver_with_collision`] when exiting
    /// so players never dismount inside walls or cliffs (`WillowVehicleBase.FindAutoExitGearbox`;
    /// `UNVERIFIED` live).
    pub fn toggle_enter_exit_with_collision(
        &mut self,
        player_pos: [f64; 3],
        collision: Option<&CollisionWorld>,
    ) -> Option<VehicleSeatTransition> {
        if let Some(idx) = self.active_vehicle_idx {
            self.active_vehicle_idx = None;
            if let Some(vehicle) = self.vehicles.get_mut(idx) {
                let dismount = vehicle.exit_driver_with_collision(collision);
                return Some(VehicleSeatTransition::Exited(dismount.position));
            }
        }
        let nearest = self.nearest_enterable_vehicle(player_pos, DEFAULT_VEHICLE_ENTER_RADIUS_UU)?;
        self.enter_vehicle_index(nearest)
    }

    /// Swaps seats (`C` key) in the actively occupied vehicle (`Driver <-> Gunner` on Runner,
    /// cycling all 4 seats on Bandit Technical; `UNVERIFIED` live).
    pub fn swap_active_vehicle_seat(&mut self) -> Option<VehicleSeatRole> {
        self.active_vehicle_mut()?.swap_seat()
    }

    /// True if the actively occupied vehicle is in the critical burning / eject-warning band
    /// (`<= 20%` HP; `UNVERIFIED` live).
    pub fn active_vehicle_eject_warning(&self) -> bool {
        self.active_vehicle()
            .is_some_and(VehicleInstance::eject_warning_active)
    }

    /// Current damage / burning stage of the actively occupied vehicle, if any.
    pub fn active_vehicle_damage_stage(&self) -> Option<VehicleDamageStage> {
        self.active_vehicle().map(VehicleInstance::damage_stage)
    }

    /// Live-ready damage, burning, eject-warning, boost-FOV, and speed telemetry snapshot for the
    /// actively occupied vehicle, or `None` when not driving (`UNVERIFIED`).
    pub fn active_damage_telemetry(&self) -> Option<VehicleDamageTelemetry> {
        self.active_vehicle().map(VehicleInstance::damage_telemetry)
    }

    /// Drains queued rising-edge [`VehicleDamageStageTransition`] events across all deployed
    /// vehicles as `(vehicle_index, transition)` pairs (`UNVERIFIED`).
    pub fn drain_damage_stage_transitions(&mut self) -> Vec<(usize, VehicleDamageStageTransition)> {
        let mut out = Vec::new();
        for (idx, vehicle) in self.vehicles.iter_mut().enumerate() {
            for ev in vehicle.drain_damage_stage_transitions() {
                out.push((idx, ev));
            }
        }
        out
    }

    /// Drains queued one-shot [`VehicleDetonationEvent`] events across all deployed vehicles as
    /// `(vehicle_index, event)` pairs (`UNVERIFIED`).
    pub fn drain_detonation_events(&mut self) -> Vec<(usize, VehicleDetonationEvent)> {
        let mut out = Vec::new();
        for (idx, vehicle) in self.vehicles.iter_mut().enumerate() {
            for ev in vehicle.drain_detonation_events() {
                out.push((idx, ev));
            }
        }
        out
    }

    /// Drains all queued mounted-turret projectile shots across deployed vehicles (`UNVERIFIED`).
    pub fn take_turret_shots(&mut self) -> Vec<VehicleTurretShot> {
        let mut out = Vec::new();
        for vehicle in &mut self.vehicles {
            out.extend(vehicle.take_turret_shots());
        }
        out
    }

    /// Remaining wreck respawn cooldown (seconds) for `vehicle_idx` (`0.0` when intact or ready
    /// to reclaim, `None` when out of bounds; `UNVERIFIED` host stand-in).
    pub fn vehicle_respawn_cooldown_sec(&self, vehicle_idx: usize) -> Option<f32> {
        let v = self.vehicles.get(vehicle_idx)?;
        if !v.destroyed {
            Some(0.0)
        } else if v.respawn_timer_sec.is_finite() && v.respawn_timer_sec > 0.0 {
            Some(v.respawn_timer_sec)
        } else {
            Some(0.0)
        }
    }

    /// Removes destroyed wrecks whose linger/respawn timer has reached `0.0`, keeping
    /// [`Self::active_vehicle_idx`] and [`CatchARideMenuState::selected_vehicle_slot`] consistent.
    /// Returns the number of reclaimed slots (`UNVERIFIED` host stand-in).
    pub fn reclaim_expired_wrecks(&mut self) -> usize {
        let mut removed = 0usize;
        let mut i = 0usize;
        while i < self.vehicles.len() {
            let expired = self.vehicles[i].destroyed
                && (!self.vehicles[i].respawn_timer_sec.is_finite()
                    || self.vehicles[i].respawn_timer_sec <= 0.0);
            if expired {
                let mut evicted = self.vehicles.remove(i);
                evicted.driver_seated = false;
                evicted.active_seat = None;
                self.active_vehicle_idx = match self.active_vehicle_idx {
                    None => None,
                    Some(act) if act == i => None,
                    Some(act) if act > i => Some(act - 1),
                    Some(act) => Some(act),
                };
                removed += 1;
            } else {
                i += 1;
            }
        }
        if self.vehicles.is_empty() {
            self.menu.selected_vehicle_slot = 0;
            self.active_vehicle_idx = None;
        } else if self.menu.selected_vehicle_slot >= self.vehicles.len() {
            self.menu.selected_vehicle_slot = self.vehicles.len() - 1;
        }
        removed
    }

    /// Safely teleports the player into deployed vehicle `vehicle_idx` (closing the kiosk menu),
    /// rejecting out-of-bounds, destroyed, or non-finite-position vehicles (`UNVERIFIED`).
    pub fn teleport_to_vehicle_checked(
        &mut self,
        vehicle_idx: usize,
    ) -> Option<VehicleSeatTransition> {
        let transition = self.enter_vehicle_index(vehicle_idx)?;
        self.menu.close();
        Some(transition)
    }

    /// Applies damage to the actively driven vehicle and, if destroyed, performs a
    /// collision-validated safe emergency eject with occupant penalty and FFYL safety hook
    /// (`UNVERIFIED` in live game).
    pub fn damage_active_vehicle_with_collision(
        &mut self,
        amount: f32,
        occupant_health: f32,
        occupant_shield: f32,
        collision: Option<&CollisionWorld>,
    ) -> Option<VehicleEmergencyEjectOutcome> {
        let idx = self.active_vehicle_idx?;
        let vehicle = self.vehicles.get_mut(idx)?;
        let outcome = vehicle.apply_damage_with_collision(
            amount,
            occupant_health,
            occupant_shield,
            collision,
        )?;
        if vehicle.destroyed || !vehicle.driver_seated {
            self.active_vehicle_idx = None;
        }
        Some(outcome)
    }

    fn enter_vehicle_index(&mut self, vehicle_idx: usize) -> Option<VehicleSeatTransition> {
        if vehicle_idx >= self.vehicles.len() {
            return None;
        }
        if self.vehicles[vehicle_idx].destroyed {
            return None;
        }
        if !is_finite_vec3(self.vehicles[vehicle_idx].position) {
            return None;
        }
        if let Some(prev_idx) = self.active_vehicle_idx
            && prev_idx != vehicle_idx
            && let Some(prev) = self.vehicles.get_mut(prev_idx)
        {
            let _ = prev.exit_driver();
        }
        if self.vehicles[vehicle_idx].driver_seated || self.vehicles[vehicle_idx].enter_driver() {
            self.active_vehicle_idx = Some(vehicle_idx);
            self.menu.close();
            Some(VehicleSeatTransition::Entered(vehicle_idx))
        } else {
            None
        }
    }
}

// Compile-time `Send` assertions for thread-safe host handoff.
const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<VehicleWorldManager>();
    assert_send::<VehicleInstance>();
    assert_send::<CatchARideStation>();
    assert_send::<CatchARideSpawnPlatform>();
    assert_send::<CatchARideMenuState>();
    assert_send::<VehicleRenderProxy>();
    assert_send::<VehiclePartShape>();
    assert_send::<VehiclePartRole>();
    assert_send::<VehicleRenderPart>();
    assert_send::<VehicleCookedAssetHint>();
    assert_send::<VehicleSolidDescriptor>();
    assert_send::<VehicleTurretMuzzle>();
    assert_send::<VehicleRamTarget>();
    assert_send::<VehicleRamImpact>();
    assert_send::<PadObstacle>();
    assert_send::<SpawnPadCheck>();
    assert_send::<BoostCurveConfig>();
    assert_send::<BoostCurveState>();
    assert_send::<VehicleSuspensionState>();
    assert_send::<VehiclePhysicsClampReport>();
    assert_send::<CookedVehicleProfile>();
    assert_send::<CookedTurretWeaponSpec>();
    assert_send::<VehicleSeatRole>();
    assert_send::<VehicleDamageStage>();
    assert_send::<VehicleDamageTelemetry>();
    assert_send::<VehicleDamageStageTransition>();
    assert_send::<VehicleDetonationEvent>();
    assert_send::<VehicleDeathOccupantPenalty>();
    assert_send::<VehicleWeaponState>();
    assert_send::<VehicleExitSide>();
    assert_send::<VehicleSafeExitResult>();
    assert_send::<VehicleEmergencyEjectOutcome>();
};

// =================================================================================================
// Wave C Lane WC-1 (Flaw #21): 3D Multi-Part Solid Vehicle Geometry, Cooked Asset Hints,
// Wall-Occluded Chase Camera & Enemy Ramming/Turret Combat Helpers.
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// All part proportions, wheel offsets, material metallic/emissive values, chase-cam standoff,
// wall restitution/friction, and ramming thresholds/knockback scales are clean-room host stand-ins.
// =================================================================================================

/// Geometric primitive shape of one solid 3D vehicle render part (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VehiclePartShape {
    /// Oriented 3D box with `half_extents = [hx, hy, hz]` along `axes = [axis_x, axis_y, axis_z]`.
    OrientedBox,
    /// Oriented 3D cylinder whose axis of revolution is `axes[2]` (`half_extents[2]` half-length)
    /// and circular cross-section spans `axes[0]` / `axes[1]` (`half_extents[0]` radius).
    Cylinder,
}

/// Semantic component role of one solid 3D vehicle render part (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VehiclePartRole {
    ChassisLower,
    ChassisHood,
    CabinRollcage,
    FrontBumper,
    RearBedOrSpoiler,
    WheelFrontLeft,
    WheelFrontRight,
    WheelRearLeft,
    WheelRearRight,
    WheelHub,
    TurretBase,
    TurretBarrel,
    HeadlightLeft,
    HeadlightRight,
    ThrusterNozzle,
    BoostFlame,
}

/// World-space solid 3D primitive transform and stylized material hint emitted by
/// [`VehicleInstance::build_vehicle_render_parts`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleRenderPart {
    pub role: VehiclePartRole,
    pub shape: VehiclePartShape,
    /// World-space primitive center in UE3 Z-up uu.
    pub center: [f64; 3],
    /// Orthonormal world-space basis `[axis_x, axis_y, axis_z]` (`det = +1`).
    pub axes: [[f64; 3]; 3],
    /// Positive local half-extents `[hx, hy, hz]` in uu.
    pub half_extents: [f32; 3],
    /// Linear RGB paint/albedo color.
    pub color_rgb: [f32; 3],
    /// Linear metallic factor in `0.0..=1.0` (`UNVERIFIED` host stand-in).
    pub metallic: f32,
    /// Linear emissive intensity (`> 0.0` for active headlights and boost flames; `UNVERIFIED`).
    pub emissive: f32,
}

impl VehicleRenderPart {
    /// Returns a column-major 4x4 transform mapping unit primitive coordinates (`[-1, 1]^3` for
    /// `OrientedBox`, or radius-1 `z in [-1, 1]` for `Cylinder`) into UE3 Z-up world space.
    pub fn world_matrix_f32(&self) -> [[f32; 4]; 4] {
        let hx = f64::from(self.half_extents[0]);
        let hy = f64::from(self.half_extents[1]);
        let hz = f64::from(self.half_extents[2]);
        let [ax, ay, az] = self.axes;
        [
            [(ax[0] * hx) as f32, (ax[1] * hx) as f32, (ax[2] * hx) as f32, 0.0],
            [(ay[0] * hy) as f32, (ay[1] * hy) as f32, (ay[2] * hy) as f32, 0.0],
            [(az[0] * hz) as f32, (az[1] * hz) as f32, (az[2] * hz) as f32, 0.0],
            [self.center[0] as f32, self.center[1] as f32, self.center[2] as f32, 1.0],
        ]
    }

    /// Transforms a local offset `[lx, ly, lz]` (uu) from the part center into UE3 world space.
    pub fn to_world_point(&self, local: [f64; 3]) -> [f64; 3] {
        let [ax, ay, az] = self.axes;
        [
            self.center[0] + ax[0] * local[0] + ay[0] * local[1] + az[0] * local[2],
            self.center[1] + ax[1] * local[0] + ay[1] * local[1] + az[1] * local[2],
            self.center[2] + ax[2] * local[0] + ay[2] * local[1] + az[2] * local[2],
        ]
    }
}

/// Optional cooked UE3 skeletal/static mesh lookup hints for replacing the solid multi-part
/// stand-in when the player's local game install supplies vehicle meshes (`UNVERIFIED` object-name
/// hints; no game assets, coordinates, or export indices are embedded).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VehicleCookedAssetHint {
    /// Canonical archetype key (`"Veh_LightRunner"` or `"BanditTechnical"`).
    pub archetype_key: &'static str,
    /// Candidate cooked package stems to probe in the user's installed game directory.
    pub candidate_packages: &'static [&'static str],
    /// Candidate `SkeletalMesh` / `StaticMesh` object short-name prefixes.
    pub mesh_name_hints: &'static [&'static str],
    /// Candidate wheel bone/socket names `[FL, FR, RL, RR]` for steer/spin binding.
    pub wheel_bone_hints: &'static [&'static str; 4],
    /// Candidate roof turret pivot bone/socket name.
    pub turret_bone_hint: &'static str,
}

/// Complete solid 3D vehicle render package combining optional cooked asset lookup hints with
/// ready-to-draw multi-part solid primitives and turret muzzle pose (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleSolidDescriptor {
    pub chassis: VehicleChassisKind,
    pub turret: VehicleTurretKind,
    pub cooked_asset_hint: VehicleCookedAssetHint,
    pub parts: Vec<VehicleRenderPart>,
    pub turret_muzzle: VehicleTurretMuzzle,
    pub destroyed: bool,
    pub boost_glow: f32,
}

/// World-space roof turret pivot, barrel tip muzzle position, and unit aim direction (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleTurretMuzzle {
    pub pivot_pos: [f64; 3],
    pub muzzle_pos: [f64; 3],
    pub aim_dir: [f64; 3],
    pub yaw_rad: f64,
    pub pitch_rad: f64,
    pub barrel_length_uu: f64,
}

/// Candidate enemy actor tested against a moving vehicle for high-speed ramming (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleRamTarget {
    /// Stable enemy entity identifier used for per-target ramming hit cooldowns.
    pub target_id: u64,
    /// World-space target position `[x, y, z]` in UE3 uu.
    pub position: [f64; 3],
    /// Horizontal target collision radius in uu.
    pub radius_uu: f64,
}

/// Computed ramming damage and knockback impulse against one enemy target (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleRamImpact {
    pub target_id: u64,
    pub impact_point: [f64; 3],
    pub damage: f32,
    pub knockback_impulse_uu: [f64; 3],
    pub impact_speed_uu: f32,
}

/// Free-function wrapper for [`VehicleInstance::compute_chase_camera_with_collision`] (`UNVERIFIED`).
pub fn compute_chase_camera_with_collision(
    vehicle: &VehicleInstance,
    aim_yaw_rad: f64,
    aim_pitch_rad: f64,
    collision: Option<&CollisionWorld>,
) -> ([f64; 3], f64, f64) {
    vehicle.compute_chase_camera_with_collision(aim_yaw_rad, aim_pitch_rad, collision)
}

/// Free-function wrapper for [`VehicleInstance::build_vehicle_render_parts`] (`UNVERIFIED`).
pub fn build_vehicle_solid_parts(vehicle: &VehicleInstance) -> Vec<VehicleRenderPart> {
    vehicle.build_vehicle_render_parts()
}

// =================================================================================================
// Wave 3 (W3-NAV-STATS-VEHICLES): Catch-A-Ride Spawn Validation, Boost Curve & Ice_P Hardening
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// All clearance margins, boost burnout delays, velocity/angular/suspension caps, and spring-damper
// constants below are clean-room host stand-ins preparing seamlessly for Three Horns Divide (Ice_P).
// =================================================================================================

/// Extra planar clearance margin (uu) around a vehicle footprint on a Catch-A-Ride spawn pad
/// (`UNVERIFIED` host stand-in).
pub const SPAWN_PAD_CLEARANCE_MARGIN_UU: f64 = 40.0;

/// Vertical tolerance (uu) when checking whether another vehicle or obstacle blocks a spawn pad
/// (`UNVERIFIED` host stand-in).
pub const SPAWN_PAD_VERTICAL_TOLERANCE_UU: f64 = 160.0;

/// Hard safety cap on planar vehicle speed (uu/s) to prevent runaway impulses (`UNVERIFIED`).
pub const MAX_VEHICLE_PLANAR_SPEED_UU: f64 = 3600.0;

/// Hard symmetric cap on vertical vehicle velocity (uu/s) (`UNVERIFIED`).
pub const MAX_VEHICLE_VERTICAL_SPEED_UU: f64 = 3200.0;

/// Hard symmetric cap on angular velocity components (rad/s) (`UNVERIFIED`).
pub const MAX_VEHICLE_ANGULAR_RATE_RAD_PER_SEC: f64 = 8.0;

/// Maximum per-wheel suspension travel offset from neutral (uu) (`UNVERIFIED`).
pub const MAX_SUSPENSION_TRAVEL_UU: f64 = 32.0;

/// Maximum per-wheel suspension compression/rebound velocity (uu/s) (`UNVERIFIED`).
pub const MAX_SUSPENSION_VELOCITY_UU_PER_SEC: f64 = 480.0;

/// Reason a Catch-A-Ride station spawn pad failed pre-deploy validation (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SpawnPadValidationError {
    StationNotFound(usize),
    StationLocked(usize),
    NonFiniteStationPosition,
    NonFinitePadPosition,
    NonFiniteSpawnYaw,
    InvalidInteractRadius,
    PadBlockedByVehicle {
        blocking_vehicle_idx: usize,
        clearance_deficit_uu: f64,
    },
    PadBlockedByObstacle {
        obstacle_idx: usize,
        clearance_deficit_uu: f64,
    },
}

/// External world actor or prop footprint tested for Catch-A-Ride spawn pad overlap (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadObstacle {
    pub position: [f64; 3],
    pub radius_uu: f64,
}

impl PadObstacle {
    pub fn new(position: [f64; 3], radius_uu: f64) -> Self {
        Self {
            position,
            radius_uu,
        }
    }
}

/// Validated Catch-A-Ride spawn pad pose and footprint clearance (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnPadCheck {
    pub station_idx: usize,
    pub spawn_pad: [f64; 3],
    pub spawn_yaw_rad: f64,
    pub required_clearance_uu: f64,
}

impl CatchARideStation {
    /// Returns `true` when station coordinates, spawn pad coordinates, spawn yaw, and positive
    /// interact radius are all finite (`UNVERIFIED`).
    pub fn has_finite_pose(&self) -> bool {
        self.validate_pose().is_ok()
    }

    /// Validates that this station's kiosk and spawn pad pose are strictly finite (`UNVERIFIED`).
    pub fn validate_pose(&self) -> Result<(), SpawnPadValidationError> {
        if !is_finite_vec3(self.position) {
            return Err(SpawnPadValidationError::NonFiniteStationPosition);
        }
        if !is_finite_vec3(self.spawn_pad) {
            return Err(SpawnPadValidationError::NonFinitePadPosition);
        }
        if !self.spawn_yaw_rad.is_finite() {
            return Err(SpawnPadValidationError::NonFiniteSpawnYaw);
        }
        if !self.interact_radius_uu.is_finite() || self.interact_radius_uu <= 0.0 {
            return Err(SpawnPadValidationError::InvalidInteractRadius);
        }
        Ok(())
    }

    /// Planar bounding radius (uu) needed on a spawn pad for `chassis`, including safety margin
    /// (`UNVERIFIED` host stand-in).
    pub fn pad_footprint_radius_uu(chassis: VehicleChassisKind) -> f64 {
        let [hx, hy, _] = chassis.half_extents_uu();
        let x = f64::from(hx);
        let y = f64::from(hy);
        sqrt_f64(x * x + y * y) + SPAWN_PAD_CLEARANCE_MARGIN_UU
    }
}

impl VehicleWorldManager {
    /// Validates that Catch-A-Ride station `station_idx` has a finite pose and a non-overlapping
    /// digistruct spawn pad clear of intact deployed vehicles and external `obstacles` (`UNVERIFIED`).
    pub fn validate_station_spawn_pad(
        &self,
        station_idx: usize,
        chassis: VehicleChassisKind,
        obstacles: &[PadObstacle],
    ) -> Result<SpawnPadCheck, SpawnPadValidationError> {
        let station = self
            .stations
            .get(station_idx)
            .ok_or(SpawnPadValidationError::StationNotFound(station_idx))?;
        if station.is_locked() {
            return Err(SpawnPadValidationError::StationLocked(station_idx));
        }
        station.validate_pose()?;

        let new_radius = CatchARideStation::pad_footprint_radius_uu(chassis);
        let pad = station.spawn_pad;

        for (idx, existing) in self.vehicles.iter().enumerate() {
            if existing.destroyed || !is_finite_vec3(existing.position) {
                continue;
            }
            if (existing.position[2] - pad[2]).abs() > SPAWN_PAD_VERTICAL_TOLERANCE_UU {
                continue;
            }
            let existing_r = CatchARideStation::pad_footprint_radius_uu(existing.chassis);
            let min_dist = new_radius + existing_r - SPAWN_PAD_CLEARANCE_MARGIN_UU;
            let dx = existing.position[0] - pad[0];
            let dy = existing.position[1] - pad[1];
            let dist_sq = dx * dx + dy * dy;
            let planar_dist = if dist_sq.is_finite() && dist_sq >= 0.0 {
                sqrt_f64(dist_sq)
            } else {
                0.0
            };
            if planar_dist < min_dist {
                return Err(SpawnPadValidationError::PadBlockedByVehicle {
                    blocking_vehicle_idx: idx,
                    clearance_deficit_uu: (min_dist - planar_dist).max(0.0),
                });
            }
        }

        for (idx, obs) in obstacles.iter().enumerate() {
            if !is_finite_vec3(obs.position) || !obs.radius_uu.is_finite() || obs.radius_uu <= 0.0 {
                continue;
            }
            if (obs.position[2] - pad[2]).abs() > SPAWN_PAD_VERTICAL_TOLERANCE_UU {
                continue;
            }
            let min_dist = new_radius + obs.radius_uu;
            let dx = obs.position[0] - pad[0];
            let dy = obs.position[1] - pad[1];
            let dist_sq = dx * dx + dy * dy;
            let planar_dist = if dist_sq.is_finite() && dist_sq >= 0.0 {
                sqrt_f64(dist_sq)
            } else {
                0.0
            };
            if planar_dist < min_dist {
                return Err(SpawnPadValidationError::PadBlockedByObstacle {
                    obstacle_idx: idx,
                    clearance_deficit_uu: (min_dist - planar_dist).max(0.0),
                });
            }
        }

        Ok(SpawnPadCheck {
            station_idx,
            spawn_pad: pad,
            spawn_yaw_rad: wrap_angle_rad(station.spawn_yaw_rad),
            required_clearance_uu: new_radius,
        })
    }

    /// Validated wrapper around [`Self::deploy_vehicle`] that verifies finite station pose and
    /// non-overlapping pad clearance before digistructing a vehicle (`UNVERIFIED`).
    pub fn try_deploy_vehicle_validated(
        &mut self,
        station_idx: usize,
        chassis: VehicleChassisKind,
        turret: VehicleTurretKind,
        skin_idx: usize,
        player_level: u8,
        obstacles: &[PadObstacle],
    ) -> Result<usize, SpawnPadValidationError> {
        let _check = self.validate_station_spawn_pad(station_idx, chassis, obstacles)?;
        self.deploy_vehicle(station_idx, chassis, turret, skin_idx, player_level)
            .ok_or(SpawnPadValidationError::StationNotFound(station_idx))
    }
}

/// Tuning parameters for the vehicle turbo boost recharge/cooldown curve (`UNVERIFIED` stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoostCurveConfig {
    /// Fuel drained per second while boosting (`0..=1` fuel scale).
    pub drain_rate_per_sec: f32,
    /// Base delay (seconds) after releasing boost before recharge begins.
    pub recharge_delay_sec: f32,
    /// Extra cooldown penalty (seconds) added if the tank is completely drained to `0.0`.
    pub burnout_penalty_delay_sec: f32,
    /// Base fuel recharge rate per second at `fuel == 0.0`.
    pub base_recharge_rate_per_sec: f32,
    /// Smooth recharge acceleration multiplier reached near full tank (`>= 1.0`).
    pub full_ramp_multiplier: f32,
    /// Minimum fuel fraction required to clear burnout lock and re-engage boost.
    pub min_reengage_fuel: f32,
}

impl Default for BoostCurveConfig {
    fn default() -> Self {
        Self {
            drain_rate_per_sec: BOOST_DRAIN_RATE_PER_SEC,
            recharge_delay_sec: BOOST_RECHARGE_DELAY_SEC,
            burnout_penalty_delay_sec: 0.75,
            base_recharge_rate_per_sec: BOOST_RECHARGE_RATE_PER_SEC,
            full_ramp_multiplier: 1.45,
            min_reengage_fuel: 0.15,
        }
    }
}

impl BoostCurveConfig {
    /// Builds a [`BoostCurveConfig`] calibrated directly to cooked `AfterburnerPool_*` and
    /// `Class_*.AfterburnerBoostTime` (`Runner`: `4.0 s` burn = `0.25/s` drain; `Technical`:
    /// `10.0 s` burn = `0.10/s` drain; both: `5.0 s` idle delay, `20/100 = 0.20/s` linear regen;
    /// `UNVERIFIED` in live game).
    pub const fn for_cooked_chassis(chassis: VehicleChassisKind) -> Self {
        let prof = chassis.cooked_profile();
        Self {
            drain_rate_per_sec: 1.0 / prof.afterburner_boost_time_sec,
            recharge_delay_sec: prof.afterburner_regen_delay_sec,
            burnout_penalty_delay_sec: 0.0,
            base_recharge_rate_per_sec: prof.afterburner_regen_rate / prof.afterburner_pool_max,
            full_ramp_multiplier: 1.0,
            min_reengage_fuel: 0.10,
        }
    }
}

/// Per-tick telemetry returned by [`BoostCurveState::step`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoostStepSnapshot {
    pub active: bool,
    pub burned_out: bool,
    pub fuel: f32,
    pub cooldown_remaining_sec: f32,
    pub effective_recharge_rate: f32,
    pub glow: f32,
}

/// Stateful boost fuel, burnout hysteresis, and curved recharge helper (`UNVERIFIED` stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoostCurveState {
    pub fuel: f32,
    pub cooldown_remaining_sec: f32,
    pub active: bool,
    pub burned_out: bool,
    pub glow: f32,
}

impl Default for BoostCurveState {
    fn default() -> Self {
        Self::new()
    }
}

impl BoostCurveState {
    /// Initializes a full, ready-to-burn boost tank.
    pub const fn new() -> Self {
        Self {
            fuel: 1.0,
            cooldown_remaining_sec: 0.0,
            active: false,
            burned_out: false,
            glow: 0.0,
        }
    }

    /// Snapshots boost state from an existing [`VehicleInstance`], sanitizing non-finite values.
    pub fn from_vehicle(vehicle: &VehicleInstance) -> Self {
        let fuel = if vehicle.boost_fuel.is_finite() {
            vehicle.boost_fuel.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cooldown = if vehicle.boost_recharge_delay_sec.is_finite()
            && vehicle.boost_recharge_delay_sec >= 0.0
        {
            vehicle.boost_recharge_delay_sec
        } else {
            0.0
        };
        let glow = if vehicle.boost_glow.is_finite() {
            vehicle.boost_glow.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            fuel,
            cooldown_remaining_sec: cooldown,
            active: vehicle.boost_active && fuel > 0.0,
            burned_out: fuel <= 0.0,
            glow,
        }
    }

    /// Evaluates the smooth recharge rate (fuel/s) at `fuel` in `0.0..=1.0` (`UNVERIFIED`).
    pub fn recharge_rate_at_fuel(fuel: f32, cfg: &BoostCurveConfig) -> f32 {
        let f = if fuel.is_finite() {
            fuel.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let base = if cfg.base_recharge_rate_per_sec.is_finite()
            && cfg.base_recharge_rate_per_sec > 0.0
        {
            cfg.base_recharge_rate_per_sec
        } else {
            BOOST_RECHARGE_RATE_PER_SEC
        };
        let ramp = if cfg.full_ramp_multiplier.is_finite() && cfg.full_ramp_multiplier >= 1.0 {
            cfg.full_ramp_multiplier.min(4.0)
        } else {
            1.0
        };
        base * (1.0 + (ramp - 1.0) * f)
    }

    /// Advances boost burn, burnout hysteresis, cooldown timer, and curved recharge by `dt_sec`
    /// (`UNVERIFIED` host stand-in).
    pub fn step(
        &mut self,
        wants_boost: bool,
        can_recharge: bool,
        dt_sec: f32,
        cfg: &BoostCurveConfig,
    ) -> BoostStepSnapshot {
        self.sanitize();
        let dt = sanitize_dt(dt_sec);
        let dt_f32 = dt as f32;

        let drain_rate = if cfg.drain_rate_per_sec.is_finite() && cfg.drain_rate_per_sec > 0.0 {
            cfg.drain_rate_per_sec
        } else {
            BOOST_DRAIN_RATE_PER_SEC
        };
        let base_delay = if cfg.recharge_delay_sec.is_finite() && cfg.recharge_delay_sec >= 0.0 {
            cfg.recharge_delay_sec.min(30.0)
        } else {
            BOOST_RECHARGE_DELAY_SEC
        };
        let penalty_delay = if cfg.burnout_penalty_delay_sec.is_finite()
            && cfg.burnout_penalty_delay_sec >= 0.0
        {
            cfg.burnout_penalty_delay_sec.min(30.0)
        } else {
            0.0
        };
        let min_reengage = if cfg.min_reengage_fuel.is_finite() {
            cfg.min_reengage_fuel.clamp(0.0, 0.95)
        } else {
            0.15
        };

        if self.burned_out && self.fuel >= min_reengage {
            self.burned_out = false;
        }

        let mut eff_recharge_rate = 0.0;
        if dt > 0.0 {
            let can_burn = wants_boost && !self.burned_out && self.fuel > 0.0;
            if can_burn {
                self.active = true;
                self.fuel = (self.fuel - drain_rate * dt_f32).max(0.0);
                if self.fuel <= 0.0 {
                    self.burned_out = true;
                    self.active = false;
                    self.cooldown_remaining_sec = base_delay + penalty_delay;
                } else {
                    self.cooldown_remaining_sec = base_delay;
                }
            } else {
                self.active = false;
                if self.cooldown_remaining_sec > 0.0 {
                    self.cooldown_remaining_sec = (self.cooldown_remaining_sec - dt_f32).max(0.0);
                } else if can_recharge && self.fuel < 1.0 {
                    eff_recharge_rate = Self::recharge_rate_at_fuel(self.fuel, cfg);
                    self.fuel = (self.fuel + eff_recharge_rate * dt_f32).min(1.0);
                    if self.burned_out && self.fuel >= min_reengage {
                        self.burned_out = false;
                    }
                }
            }

            let target_glow = if self.active { 1.0 } else { 0.0 };
            let glow_alpha = 1.0 - exp_f64(-BOOST_GLOW_RATE_PER_SEC * dt);
            self.glow = (f64::from(self.glow)
                + (target_glow - f64::from(self.glow)) * glow_alpha)
                .clamp(0.0, 1.0) as f32;
        }

        BoostStepSnapshot {
            active: self.active,
            burned_out: self.burned_out,
            fuel: self.fuel,
            cooldown_remaining_sec: self.cooldown_remaining_sec,
            effective_recharge_rate: eff_recharge_rate,
            glow: self.glow,
        }
    }

    fn sanitize(&mut self) {
        self.fuel = if self.fuel.is_finite() {
            self.fuel.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.cooldown_remaining_sec = if self.cooldown_remaining_sec.is_finite()
            && self.cooldown_remaining_sec >= 0.0
        {
            self.cooldown_remaining_sec.min(60.0)
        } else {
            0.0
        };
        self.glow = if self.glow.is_finite() {
            self.glow.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
}

/// Four-wheel spring-damper suspension state hardened against NaN/Inf ground probes and extreme
/// ramps on rough snow/ice maps such as `Ice_P` (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleSuspensionState {
    /// Per-wheel compression offset `[FL, FR, RL, RR]` in uu, clamped to `±MAX_SUSPENSION_TRAVEL_UU`.
    pub compression_uu: [f64; 4],
    /// Per-wheel compression velocity `[FL, FR, RL, RR]` in uu/s, clamped to `±MAX_SUSPENSION_VELOCITY_UU_PER_SEC`.
    pub compression_vel_uu: [f64; 4],
    /// Spring stiffness constant (`1/s^2`).
    pub stiffness: f64,
    /// Damper coefficient (`1/s`).
    pub damping: f64,
}

impl Default for VehicleSuspensionState {
    fn default() -> Self {
        Self::new()
    }
}

impl VehicleSuspensionState {
    pub const fn new() -> Self {
        Self {
            compression_uu: [0.0; 4],
            compression_vel_uu: [0.0; 4],
            stiffness: 38.0,
            damping: 11.5,
        }
    }

    /// Returns `true` when every wheel offset, velocity, stiffness, and damping value is finite.
    pub fn is_all_finite(&self) -> bool {
        self.compression_uu.iter().all(|v| v.is_finite())
            && self.compression_vel_uu.iter().all(|v| v.is_finite())
            && self.stiffness.is_finite()
            && self.damping.is_finite()
    }

    /// Clamps non-finite or out-of-range suspension values in place; returns `true` if any value
    /// had to be sanitized or clamped (`UNVERIFIED`).
    pub fn sanitize(&mut self) -> bool {
        let mut clamped = false;
        if !self.stiffness.is_finite() || self.stiffness <= 0.0 || self.stiffness > 400.0 {
            self.stiffness = 38.0;
            clamped = true;
        }
        if !self.damping.is_finite() || self.damping <= 0.0 || self.damping > 100.0 {
            self.damping = 11.5;
            clamped = true;
        }
        for c in &mut self.compression_uu {
            let safe = sanitize_clamped_f64(*c, -MAX_SUSPENSION_TRAVEL_UU, MAX_SUSPENSION_TRAVEL_UU);
            if !c.is_finite() || (safe - *c).abs() > 0.0 {
                *c = safe;
                clamped = true;
            }
        }
        for v in &mut self.compression_vel_uu {
            let safe = sanitize_clamped_f64(
                *v,
                -MAX_SUSPENSION_VELOCITY_UU_PER_SEC,
                MAX_SUSPENSION_VELOCITY_UU_PER_SEC,
            );
            if !v.is_finite() || (safe - *v).abs() > 0.0 {
                *v = safe;
                clamped = true;
            }
        }
        clamped
    }

    /// Integrates 4-wheel suspension offsets toward target `wheel_ground_offsets_uu` by `dt_sec`,
    /// sanitizing toxic inputs and clamping travel and velocity (`UNVERIFIED`).
    pub fn step(&mut self, wheel_ground_offsets_uu: [f64; 4], dt_sec: f32) -> [f64; 4] {
        let _ = self.sanitize();
        let dt = sanitize_dt(dt_sec);
        if dt <= 0.0 {
            return self.compression_uu;
        }
        for i in 0..4 {
            let target = sanitize_clamped_f64(
                wheel_ground_offsets_uu[i],
                -MAX_SUSPENSION_TRAVEL_UU,
                MAX_SUSPENSION_TRAVEL_UU,
            );
            let err = target - self.compression_uu[i];
            let accel = err * self.stiffness - self.compression_vel_uu[i] * self.damping;
            let next_vel = (self.compression_vel_uu[i] + accel * dt).clamp(
                -MAX_SUSPENSION_VELOCITY_UU_PER_SEC,
                MAX_SUSPENSION_VELOCITY_UU_PER_SEC,
            );
            let next_pos = (self.compression_uu[i] + next_vel * dt)
                .clamp(-MAX_SUSPENSION_TRAVEL_UU, MAX_SUSPENSION_TRAVEL_UU);
            // Zero velocity into hard bump-stop so springs don't stick or buzz at travel limits.
            let stop_vel = if (next_pos >= MAX_SUSPENSION_TRAVEL_UU && next_vel > 0.0)
                || (next_pos <= -MAX_SUSPENSION_TRAVEL_UU && next_vel < 0.0)
            {
                0.0
            } else {
                next_vel
            };
            self.compression_uu[i] = next_pos;
            self.compression_vel_uu[i] = stop_vel;
        }
        self.compression_uu
    }
}

/// Summary of which kinematic channels were sanitized or clamped (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VehiclePhysicsClampReport {
    pub position_sanitized: bool,
    pub velocity_clamped: bool,
    pub angular_clamped: bool,
    pub suspension_clamped: bool,
}

impl VehiclePhysicsClampReport {
    /// Returns `true` if any channel required clamping or NaN/Inf recovery.
    pub const fn any_clamped(self) -> bool {
        self.position_sanitized
            || self.velocity_clamped
            || self.angular_clamped
            || self.suspension_clamped
    }
}

/// Hardens linear velocity (`[vx, vy, vz]` uu/s), angular velocity (`[yaw, pitch, roll]` rad/s),
/// and optional 4-wheel suspension state against NaN/Inf and runaway finite spikes (`UNVERIFIED`).
pub fn clamp_vehicle_kinematics(
    velocity: &mut [f64; 3],
    angular_vel_rad_per_sec: &mut [f64; 3],
    suspension: Option<&mut VehicleSuspensionState>,
) -> VehiclePhysicsClampReport {
    let mut report = VehiclePhysicsClampReport::default();

    // Linear velocity sanitization + planar/vertical magnitude envelope.
    let orig_vel = *velocity;
    if !is_finite_vec3(*velocity) {
        *velocity = sanitize_vec3_f64(*velocity, [0.0, 0.0, 0.0]);
        report.velocity_clamped = true;
    }
    let planar_sq = velocity[0] * velocity[0] + velocity[1] * velocity[1];
    if !planar_sq.is_finite() {
        velocity[0] = 0.0;
        velocity[1] = 0.0;
        report.velocity_clamped = true;
    } else if planar_sq > MAX_VEHICLE_PLANAR_SPEED_UU * MAX_VEHICLE_PLANAR_SPEED_UU {
        let scale = MAX_VEHICLE_PLANAR_SPEED_UU / sqrt_f64(planar_sq);
        velocity[0] *= scale;
        velocity[1] *= scale;
        report.velocity_clamped = true;
    }
    let clamped_vz = velocity[2]
        .clamp(-MAX_VEHICLE_VERTICAL_SPEED_UU, MAX_VEHICLE_VERTICAL_SPEED_UU);
    if (clamped_vz - velocity[2]).abs() > 0.0 {
        velocity[2] = clamped_vz;
        report.velocity_clamped = true;
    }
    if orig_vel != *velocity {
        report.velocity_clamped = true;
    }

    // Angular velocity sanitization + per-axis symmetric clamp.
    for w in angular_vel_rad_per_sec.iter_mut() {
        let safe = sanitize_clamped_f64(
            *w,
            -MAX_VEHICLE_ANGULAR_RATE_RAD_PER_SEC,
            MAX_VEHICLE_ANGULAR_RATE_RAD_PER_SEC,
        );
        if !w.is_finite() || (safe - *w).abs() > 0.0 {
            *w = safe;
            report.angular_clamped = true;
        }
    }

    if let Some(susp) = suspension
        && susp.sanitize()
    {
        report.suspension_clamped = true;
    }

    report
}

impl VehicleInstance {
    /// Clamps this vehicle's position, linear velocity, orientation, optional angular velocity,
    /// and optional suspension state to safe finite physics envelopes (`UNVERIFIED`).
    pub fn clamp_physics_state(
        &mut self,
        angular_vel_rad_per_sec: Option<&mut [f64; 3]>,
        suspension: Option<&mut VehicleSuspensionState>,
    ) -> VehiclePhysicsClampReport {
        let mut pos_sanitized = false;
        if !is_finite_vec3(self.position) {
            self.position = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
            pos_sanitized = true;
        }

        let mut dummy_ang = [0.0; 3];
        let ang_ref = angular_vel_rad_per_sec.unwrap_or(&mut dummy_ang);
        let mut report = clamp_vehicle_kinematics(&mut self.velocity, ang_ref, suspension);
        report.position_sanitized = pos_sanitized;

        let bad_angles = !self.yaw_rad.is_finite()
            || !self.pitch_rad.is_finite()
            || !self.roll_rad.is_finite()
            || self.pitch_rad.abs() > MAX_SLOPE_TILT_RAD
            || self.roll_rad.abs() > MAX_SLOPE_TILT_RAD;
        if bad_angles {
            report.angular_clamped = true;
        }

        self.sanitize_internal_state();
        let planar =
            sqrt_f64(self.velocity[0] * self.velocity[0] + self.velocity[1] * self.velocity[1]);
        self.speed_uu = planar as f32;
        report
    }
}

/// Level scaling factor `1.13^(clamped_level - 1)` (`UNVERIFIED` host stand-in).
fn level_scale(player_level: u8) -> f32 {
    let clamped = player_level.clamp(MIN_VEHICLE_LEVEL, MAX_VEHICLE_LEVEL);
    let exp = f64::from(clamped.saturating_sub(1));
    pow_f64(VEHICLE_LEVEL_SCALE_BASE, exp) as f32
}

/// Sanitizes `dt_sec` to a finite value in `0.0..=MAX_VEHICLE_DT_SEC`.
fn sanitize_dt(dt_sec: f32) -> f64 {
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        0.0
    } else {
        f64::from(dt_sec.min(MAX_VEHICLE_DT_SEC))
    }
}

/// Sanitizes a control axis in `-1.0..=1.0`, mapping NaN/inf to `0.0`.
fn sanitize_unit_f32(v: f32) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        f64::from(v.clamp(-1.0, 1.0))
    }
}

fn sanitize_clamped_f64(v: f64, min: f64, max: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        v.clamp(min, max)
    }
}

fn is_finite_vec3(v: [f64; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn sanitize_vec3_f64(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    [
        if v[0].is_finite() { v[0] } else { fallback[0] },
        if v[1].is_finite() { v[1] } else { fallback[1] },
        if v[2].is_finite() { v[2] } else { fallback[2] },
    ]
}

fn wrap_angle_rad(rad: f64) -> f64 {
    if !rad.is_finite() {
        return 0.0;
    }
    let shifted = (rad + PI).rem_euclid(TAU) - PI;
    if shifted <= -PI {
        PI
    } else {
        shifted
    }
}

fn sanitize_angle_rad(rad: f64, fallback: f64) -> f64 {
    if rad.is_finite() {
        wrap_angle_rad(rad)
    } else {
        wrap_angle_rad(fallback)
    }
}

fn approach_zero(value: f64, max_delta: f64) -> f64 {
    if value > max_delta {
        value - max_delta
    } else if value < -max_delta {
        value + max_delta
    } else {
        0.0
    }
}

fn normalize_vec3_f64(v: [f64; 3]) -> Option<[f64; 3]> {
    if !is_finite_vec3(v) {
        return None;
    }
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return None;
    }
    let len = sqrt_f64(len_sq);
    if !len.is_finite() || len <= 1e-12 {
        return None;
    }
    Some([v[0] / len, v[1] / len, v[2] / len])
}

fn distance_3d(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    if !is_finite_vec3(a) || !is_finite_vec3(b) {
        return None;
    }
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    let sq = dx * dx + dy * dy + dz * dz;
    if !sq.is_finite() {
        return None;
    }
    Some(sqrt_f64(sq))
}

/// Computes target `(pitch_rad, roll_rad)` from a world-space surface normal matching UE3's
/// left-handed `rotator_axes` convention (`ow_assets::placement::rotator_axes`).
fn target_slope_angles(yaw_rad: f64, ground_normal: Option<[f64; 3]>) -> (f64, f64) {
    let Some(raw) = ground_normal else {
        return (0.0, 0.0);
    };
    let Some(mut n) = normalize_vec3_f64(raw) else {
        return (0.0, 0.0);
    };
    if n[2] < 0.0 {
        n = [-n[0], -n[1], -n[2]];
    }
    let nz = n[2].max(0.1);
    let cy = cos_f64(yaw_rad);
    let sy = sin_f64(yaw_rad);
    let n_dot_fwd = n[0] * cy + n[1] * sy;
    let n_dot_right = -n[0] * sy + n[1] * cy;
    let pitch = atan2_f64(-n_dot_fwd, nz).clamp(-MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
    let roll = atan2_f64(n_dot_right, nz).clamp(-MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
    (pitch, roll)
}

/// Vehicle local basis `[forward, right, up]` matching `ow_assets::placement::rotator_axes`.
fn vehicle_axes(yaw_rad: f64, pitch_rad: f64, roll_rad: f64) -> [[f64; 3]; 3] {
    let (sp, cp) = (sin_f64(pitch_rad), cos_f64(pitch_rad));
    let (sy, cy) = (sin_f64(yaw_rad), cos_f64(yaw_rad));
    let (sr, cr) = (sin_f64(roll_rad), cos_f64(roll_rad));
    [
        [cp * cy, cp * sy, sp],
        [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp],
        [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp],
    ]
}

fn cross_vec3_f64(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn average_pair(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(0.5 * (x + y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

/// Evaluates a sorted `(in_val, out_val)` piecewise-linear UE3 `InterpCurveFloat` table with
/// endpoint clamping (`UNVERIFIED` live).
fn eval_piecewise_linear(knots: &[(f64, f64)], x: f64) -> f64 {
    if knots.is_empty() || !x.is_finite() {
        return 0.0;
    }
    if x <= knots[0].0 {
        return knots[0].1;
    }
    let last = knots[knots.len() - 1];
    if x >= last.0 {
        return last.1;
    }
    for win in knots.windows(2) {
        let (x0, y0) = win[0];
        let (x1, y1) = win[1];
        if x <= x1 {
            let span = (x1 - x0).max(1e-9);
            let t = ((x - x0) / span).clamp(0.0, 1.0);
            return y0 + (y1 - y0) * t;
        }
    }
    last.1
}

/// Traces a single downward vertical probe at `(x, y)` from above `base_z` against `world`,
/// returning `(ground_z, surface_normal)` for driveable terrain/ramp hits
/// (`normal.z >= VEHICLE_WALKABLE_FLOOR_Z`).
///
/// Uses a zero-radius cylinder of small positive `half_height` so both thick convex hulls and
/// zero-thickness [`ow_assets::movement::Brush::from_triangle`] terrain meshes resolve exact
/// surface height (`ground_z = tr.end[2] - WHEEL_PROBE_HALF_HEIGHT_UU`, independent of slope).
fn probe_ground_ray(
    world: &CollisionWorld,
    x: f64,
    y: f64,
    base_z: f64,
) -> Option<(f64, [f64; 3])> {
    const PROBE: Shape = Shape::Cylinder {
        radius: 0.0,
        half_height: WHEEL_PROBE_HALF_HEIGHT_UU,
    };
    let end = [x, y, base_z - WHEEL_PROBE_DOWN_UU];
    for up_offset in [WHEEL_PROBE_UP_UU, WHEEL_PROBE_FALLBACK_UP_UU] {
        let start = [x, y, base_z + up_offset];
        let tr = world.trace(&PROBE, start, end);
        if tr.start_solid {
            continue;
        }
        if tr.blocked()
            && tr.fraction < 1.0
            && is_finite_vec3(tr.end)
            && is_finite_vec3(tr.normal)
            && tr.normal[2] >= VEHICLE_WALKABLE_FLOOR_Z
        {
            return Some((tr.end[2] - WHEEL_PROBE_HALF_HEIGHT_UU, tr.normal));
        }
        return None;
    }
    None
}

// =================================================================================================
// Wave 9B: Real Cooked Catch-A-Ride Terminal & Spawn Platform Extraction + Multi-Pad Safety
// AI-assisted (Antigravity / Gemini Helium).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// No game-derived coordinates are embedded (AGENTS.md rule 1). All terminal and digistruct spawn
// platform anchors are extracted directly from the player's local cooked `.upk` packages
// (`VehicleSpawnStationTerminal` / `VehicleSpawnStationPlatform`, linked via `SpawnPlatforms`).
// Fallback pairing radius, interact radius, pad clearance margins, and exit offsets are
// clean-room host stand-ins (`UNVERIFIED`).
// =================================================================================================

/// UE3 `RF_ClassDefaultObject | RF_ArchetypeObject` template flag mask (`0x20000` / archetype bit)
/// skipped when scanning placed level actors (`UNVERIFIED`).
const RF_TEMPLATE_MASK: u64 = 0x0000_0000_0002_0000;
/// Maximum planar distance (uu) used when pairing an orphan terminal (missing `SpawnPlatforms`
/// object refs) to the nearest cooked platform in the same package (`UNVERIFIED` host stand-in).
const FALLBACK_PLATFORM_PAIR_RADIUS_UU: f64 = 2500.0;
/// Full UE3 rotator circle units (`2^16 = 65536` maps to `2 * PI` radians).
const UE3_ROTATOR_UNITS_PER_TAU: f64 = 65536.0;

impl CatchARideStation {
    /// Selects the first finite, non-overlapping digistruct spawn platform linked to this station
    /// that is clear of intact `existing_vehicles` and external `obstacles` (`UNVERIFIED` host
    /// clearance margins).
    pub fn select_clear_spawn_platform(
        &self,
        existing_vehicles: &[VehicleInstance],
        chassis: VehicleChassisKind,
        obstacles: &[PadObstacle],
    ) -> Option<CatchARideSpawnPlatform> {
        let new_radius = Self::pad_footprint_radius_uu(chassis);
        let fallback_slice;
        let candidates: &[CatchARideSpawnPlatform] = if self.spawn_platforms.is_empty() {
            fallback_slice = [CatchARideSpawnPlatform::new(
                "",
                self.spawn_pad,
                self.spawn_yaw_rad,
            )];
            &fallback_slice
        } else {
            &self.spawn_platforms
        };

        for platform in candidates {
            if !platform.has_finite_pose() {
                continue;
            }
            if is_pad_clear_of_vehicles_and_obstacles(
                platform.position,
                new_radius,
                existing_vehicles,
                obstacles,
            ) {
                return Some(platform.clone());
            }
        }
        None
    }

    /// Computes a collision-validated safe player exit/dismount position near linked platform
    /// `platform_idx`, reusing [`VehicleInstance::exit_driver_with_collision`] so players never
    /// clip into walls or floors around `Platform_2` or any cooked platform (`UNVERIFIED` host
    /// exit-offset and clearance tuning).
    pub fn safe_exit_near_platform(
        &self,
        platform_idx: usize,
        collision: Option<&CollisionWorld>,
    ) -> Option<VehicleSafeExitResult> {
        let platform = self.platform(platform_idx)?;
        if !platform.has_finite_pose() {
            return None;
        }
        let mut probe_vehicle = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            MIN_VEHICLE_LEVEL,
            platform.position,
            platform.yaw_rad,
        );
        probe_vehicle.driver_seated = true;
        probe_vehicle.active_seat = Some(VehicleSeatRole::Driver);
        let exit = probe_vehicle.exit_driver_with_collision(collision);
        if is_finite_vec3(exit.position) {
            Some(exit)
        } else {
            None
        }
    }
}

impl VehicleWorldManager {
    /// Deploys a vehicle onto the first clear linked spawn platform for `station_idx` so a second
    /// vehicle spawned at a dual-pad terminal automatically selects the free pad (e.g. `Platform_2`
    /// when `Platform_1` is occupied) instead of overlapping (`UNVERIFIED` host clearance tuning).
    pub fn deploy_vehicle_at_clear_platform(
        &mut self,
        station_idx: usize,
        chassis: VehicleChassisKind,
        turret: VehicleTurretKind,
        skin_idx: usize,
        player_level: u8,
        obstacles: &[PadObstacle],
    ) -> Result<(usize, CatchARideSpawnPlatform), SpawnPadValidationError> {
        let station = self
            .stations
            .get(station_idx)
            .ok_or(SpawnPadValidationError::StationNotFound(station_idx))?
            .clone();
        if station.is_locked() {
            return Err(SpawnPadValidationError::StationLocked(station_idx));
        }
        station.validate_pose()?;

        let Some(chosen) =
            station.select_clear_spawn_platform(&self.vehicles, chassis, obstacles)
        else {
            // Delegate to `validate_station_spawn_pad` to return the exact blocking reason.
            return match self.validate_station_spawn_pad(station_idx, chassis, obstacles) {
                Err(err) => Err(err),
                Ok(_) => Err(SpawnPadValidationError::NonFinitePadPosition),
            };
        };

        while self.vehicles.len() >= MAX_DEPLOYED_VEHICLES {
            let mut evicted = self.vehicles.remove(0);
            evicted.driver_seated = false;
            evicted.active_seat = None;
            self.active_vehicle_idx = match self.active_vehicle_idx {
                Some(0) | None => None,
                Some(idx) => idx.checked_sub(1),
            };
        }

        let mut vehicle = VehicleInstance::new(
            chassis,
            turret,
            skin_idx,
            player_level,
            chosen.position,
            wrap_angle_rad(chosen.yaw_rad),
        );
        vehicle.begin_digistruct();
        self.vehicles.push(vehicle);
        let new_idx = self.vehicles.len() - 1;
        if self.active_vehicle_idx.is_some_and(|i| i >= self.vehicles.len()) {
            self.active_vehicle_idx = None;
        }
        self.menu.selected_vehicle_slot = new_idx;
        Ok((new_idx, chosen))
    }

    /// Computes a collision-validated safe player exit position near `station_idx`'s
    /// `platform_idx` (`UNVERIFIED` host exit-offset and clearance tuning).
    pub fn safe_exit_near_station_platform(
        &self,
        station_idx: usize,
        platform_idx: usize,
        collision: Option<&CollisionWorld>,
    ) -> Option<VehicleSafeExitResult> {
        self.stations
            .get(station_idx)?
            .safe_exit_near_platform(platform_idx, collision)
    }
}

fn is_pad_clear_of_vehicles_and_obstacles(
    pad: [f64; 3],
    new_radius: f64,
    vehicles: &[VehicleInstance],
    obstacles: &[PadObstacle],
) -> bool {
    if !is_finite_vec3(pad) || !new_radius.is_finite() || new_radius <= 0.0 {
        return false;
    }
    for existing in vehicles {
        if existing.destroyed || !is_finite_vec3(existing.position) {
            continue;
        }
        if (existing.position[2] - pad[2]).abs() > SPAWN_PAD_VERTICAL_TOLERANCE_UU {
            continue;
        }
        let existing_r = CatchARideStation::pad_footprint_radius_uu(existing.chassis);
        let min_dist = new_radius + existing_r - SPAWN_PAD_CLEARANCE_MARGIN_UU;
        let dx = existing.position[0] - pad[0];
        let dy = existing.position[1] - pad[1];
        let dist_sq = dx * dx + dy * dy;
        let planar_dist = if dist_sq.is_finite() && dist_sq >= 0.0 {
            sqrt_f64(dist_sq)
        } else {
            return false;
        };
        if planar_dist < min_dist {
            return false;
        }
    }
    for obs in obstacles {
        if !is_finite_vec3(obs.position) || !obs.radius_uu.is_finite() || obs.radius_uu <= 0.0 {
            continue;
        }
        if (obs.position[2] - pad[2]).abs() > SPAWN_PAD_VERTICAL_TOLERANCE_UU {
            continue;
        }
        let min_dist = new_radius + obs.radius_uu;
        let dx = obs.position[0] - pad[0];
        let dy = obs.position[1] - pad[1];
        let dist_sq = dx * dx + dy * dy;
        let planar_dist = if dist_sq.is_finite() && dist_sq >= 0.0 {
            sqrt_f64(dist_sq)
        } else {
            return false;
        };
        if planar_dist < min_dist {
            return false;
        }
    }
    true
}

/// Converts UE3 integer rotator yaw units (`65536 = 2*PI`) into wrapped radians in `[-PI, PI]`.
pub fn ue3_yaw_units_to_rad(yaw_units: i32) -> f64 {
    let raw = (f64::from(yaw_units) / UE3_ROTATOR_UNITS_PER_TAU) * TAU;
    wrap_angle_rad(raw)
}

/// Extracts all Catch-A-Ride terminals (`VehicleSpawnStationTerminal`) and their linked digistruct
/// spawn platforms (`VehicleSpawnStationPlatform` via `SpawnPlatforms`) from a single cooked UE3
/// package.
///
/// Rejects template/`Default__` exports, hidden actors, and any entry with non-finite coordinates
/// or yaws. Returns results sorted deterministically by `station_id`.
///
/// **UNVERIFIED** against the running game (`AGENTS.md` rules 4 & 7).
pub fn extract_catcharide_stations_from_package(
    pkg: &Package,
    map_name: &str,
) -> Vec<CatchARideStation> {
    let mut platforms_by_export: BTreeMap<i32, CatchARideSpawnPlatform> = BTreeMap::new();
    struct RawTerminal {
        station_id: String,
        position: [f64; 3],
        terminal_yaw_rad: f64,
        platform_refs: Vec<i32>,
    }
    let mut terminals: Vec<RawTerminal> = Vec::new();
    let pkg_prefix = if pkg.name.is_empty() {
        "Package"
    } else {
        pkg.name.as_str()
    };

    for (zero_idx, entry) in pkg.exports.iter().enumerate() {
        let Ok(export_idx) = i32::try_from(zero_idx + 1) else {
            break;
        };
        if (entry.object_flags & RF_TEMPLATE_MASK) != 0 {
            continue;
        }
        let Ok(object_path) = pkg.path_of(export_idx) else {
            continue;
        };
        if object_path.split('.').any(|seg| seg.starts_with("Default__")) {
            continue;
        }
        let class_path = if entry.class == 0 {
            continue;
        } else {
            pkg.path_of(entry.class).unwrap_or_default()
        };
        let class_leaf = class_path.rsplit('.').next().unwrap_or(class_path.as_str());
        let is_platform = class_leaf.eq_ignore_ascii_case("VehicleSpawnStationPlatform");
        let is_terminal = class_leaf.eq_ignore_ascii_case("VehicleSpawnStationTerminal");
        if !is_platform && !is_terminal {
            continue;
        }

        let Some(entries) = read_actor_props(pkg, export_idx) else {
            continue;
        };
        if prop_bool_value(&entries, "bHidden") == Some(true) {
            continue;
        }
        let Some(position) = prop_vec3_f64(&entries, "Location") else {
            continue;
        };
        if !is_finite_vec3(position) {
            continue;
        }
        let yaw_rad = match prop_rotator_yaw_units(&entries, "Rotation") {
            Some(units) => ue3_yaw_units_to_rad(units),
            None => 0.0,
        };
        if !yaw_rad.is_finite() {
            continue;
        }
        let full_id = format!("{pkg_prefix}.{object_path}");

        if is_platform {
            platforms_by_export.insert(
                export_idx,
                CatchARideSpawnPlatform::new(full_id, position, yaw_rad),
            );
        } else {
            let platform_refs: Vec<i32> = entries
                .iter()
                .filter(|e| e.name.eq_ignore_ascii_case("SpawnPlatforms"))
                .filter_map(|e| match e.value {
                    PropValue::Object(r) if r > 0 => Some(r),
                    _ => None,
                })
                .collect();
            terminals.push(RawTerminal {
                station_id: full_id,
                position,
                terminal_yaw_rad: yaw_rad,
                platform_refs,
            });
        }
    }

    let mut out = Vec::with_capacity(terminals.len());
    for term in terminals {
        let mut linked: Vec<CatchARideSpawnPlatform> = Vec::new();
        let mut seen_refs = BTreeSet::new();
        for pref in term.platform_refs {
            if seen_refs.insert(pref)
                && let Some(plat) = platforms_by_export.get(&pref)
                && plat.has_finite_pose()
            {
                linked.push(plat.clone());
            }
        }
        // Fallback nearest-platform pairing only when `SpawnPlatforms` refs were absent.
        if linked.is_empty() {
            let mut best: Option<(f64, &CatchARideSpawnPlatform)> = None;
            for plat in platforms_by_export.values() {
                if !plat.has_finite_pose() {
                    continue;
                }
                let Some(dist) = distance_3d(term.position, plat.position) else {
                    continue;
                };
                if dist <= FALLBACK_PLATFORM_PAIR_RADIUS_UU
                    && best.is_none_or(|(best_dist, _)| dist < best_dist)
                {
                    best = Some((dist, plat));
                }
            }
            if let Some((_, plat)) = best {
                linked.push(plat.clone());
            }
        }
        let Some(primary) = linked.first() else {
            continue;
        };
        let station = CatchARideStation::new(
            term.position,
            primary.position,
            primary.yaw_rad,
            map_name,
            DEFAULT_STATION_INTERACT_RADIUS_UU,
        )
        .with_station_id(term.station_id)
        .with_terminal_yaw_rad(term.terminal_yaw_rad)
        .with_spawn_platforms(linked);
        if station.has_finite_pose() {
            out.push(station);
        }
    }

    out.sort_by(|a, b| a.station_id.cmp(&b.station_id));
    out
}

/// Resolves candidate cooked package filenames for `map_name` (e.g. `"Ice_P"` ->
/// `["Ice_Dynamic.upk", "Ice_P.upk"]`) and extracts all deduplicated Catch-A-Ride stations from
/// `cooked_dir`. Missing or unreadable packages are silently skipped.
///
/// **UNVERIFIED** against the running game (`AGENTS.md` rules 4 & 7).
pub fn extract_catcharide_stations_from_cooked_dir(
    cooked_dir: &Path,
    map_name: &str,
) -> Vec<CatchARideStation> {
    let candidates = candidate_map_package_names(map_name);
    if candidates.is_empty() || !cooked_dir.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen_ids = BTreeSet::new();
    for file_name in candidates {
        let resolved = ow_core::install::resolve(cooked_dir, &file_name)
            .ok()
            .flatten()
            .unwrap_or_else(|| cooked_dir.join(&file_name));
        if !resolved.is_file() {
            continue;
        }
        let Ok(pkg) = Package::load(&resolved) else {
            continue;
        };
        for station in extract_catcharide_stations_from_package(&pkg, map_name) {
            let key = station.station_id.to_ascii_lowercase();
            if seen_ids.insert(key) {
                out.push(station);
            }
        }
    }
    out.sort_by(|a, b| a.station_id.cmp(&b.station_id));
    out
}

/// Probes the local BL2 `CookedPCConsole` install directory (via `BL2_COOKED` or standard Steam
/// roots) and extracts all Catch-A-Ride stations for `map_name`. Returns an empty `Vec` when no
/// local install is present.
///
/// **UNVERIFIED** against the running game (`AGENTS.md` rules 4 & 7).
pub fn extract_catcharide_stations_from_install(map_name: &str) -> Vec<CatchARideStation> {
    let Some(cooked_dir) = discover_local_cooked_dir() else {
        return Vec::new();
    };
    extract_catcharide_stations_from_cooked_dir(&cooked_dir, map_name)
}

fn candidate_map_package_names(map_name: &str) -> Vec<String> {
    let trimmed = map_name.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let without_ext = trimmed
        .strip_suffix(".upk")
        .or_else(|| trimmed.strip_suffix(".UPK"))
        .unwrap_or(trimmed);
    let stem = without_ext
        .strip_suffix("_P")
        .or_else(|| without_ext.strip_suffix("_p"))
        .unwrap_or(without_ext);
    let mut names = Vec::with_capacity(3);
    names.push(format!("{stem}_Dynamic.upk"));
    names.push(format!("{without_ext}.upk"));
    let p_name = format!("{stem}_P.upk");
    if !names.iter().any(|n| n.eq_ignore_ascii_case(&p_name)) {
        names.push(p_name);
    }
    names
}

fn discover_local_cooked_dir() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("BL2_COOKED") {
        let path = PathBuf::from(raw);
        if path.is_dir() {
            return Some(path);
        }
    }
    let roots = [
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"E:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
    ];
    for root in roots {
        let path = PathBuf::from(root);
        if path.is_dir() {
            return Some(path);
        }
    }
    None
}

fn read_actor_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    props::read_tagged(pkg, export_idx, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
        .or_else(|_| {
            props::read_tagged(pkg, export_idx, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
        })
        .ok()
        .map(|s| s.entries)
}

fn prop_vec3_f64(entries: &[PropEntry], name: &str) -> Option<[f64; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(f64::from(*v)),
        _ => None,
    };
    Some([axis("X")?, axis("Y")?, axis("Z")?])
}

fn prop_rotator_yaw_units(entries: &[PropEntry], name: &str) -> Option<i32> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    match fields.iter().find(|f| f.name == "Yaw").map(|f| &f.value) {
        Some(PropValue::Int(yaw)) => Some(*yaw),
        _ => None,
    }
}

fn prop_bool_value(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

// ------------------------------------------------------------------------------------------------
// Wave 18 #5: Enemy Bandit Technical AI Patrol, Pursuit, Ram-Dodge & Turret-Lead Controller
// All driving, AI, lead, and dismount tunings below are clean-room host stand-ins (`UNVERIFIED`
// in the running game per `AGENTS.md` rules 4 & 7).
// ------------------------------------------------------------------------------------------------

/// Maximum waypoints retained by [`BanditTechnicalAiController`] (`UNVERIFIED` host bound).
pub const BANDIT_TECH_MAX_WAYPOINTS: usize = 64;
/// Default road-waypoint arrival radius in uu (`UNVERIFIED` host stand-in).
pub const BANDIT_TECH_DEFAULT_ARRIVAL_RADIUS_UU: f64 = 320.0;
/// Default target acquisition radius in uu for entering pursuit (`UNVERIFIED` host stand-in).
pub const BANDIT_TECH_DEFAULT_AGGRO_RADIUS_UU: f64 = 4200.0;
/// Default leash radius in uu for returning from pursuit to patrol (`UNVERIFIED` host stand-in).
pub const BANDIT_TECH_DEFAULT_LEASH_RADIUS_UU: f64 = 6400.0;
/// Default duration (seconds) of a ram-dodge reverse + steer-reversal maneuver (`UNVERIFIED`).
pub const BANDIT_TECH_DEFAULT_RAM_DODGE_DURATION_SEC: f32 = 0.85;
/// Default cooldown (seconds) before another automatic ram-dodge can trigger (`UNVERIFIED`).
pub const BANDIT_TECH_DEFAULT_RAM_DODGE_COOLDOWN_SEC: f32 = 0.60;
/// Maximum predictive lead time (seconds) accepted by [`compute_turret_lead_point`] (`UNVERIFIED`).
pub const BANDIT_TECH_DEFAULT_MAX_LEAD_TIME_SEC: f64 = 2.5;
/// Maximum crew seats supported on an enemy Bandit Technical (`Driver`, `Gunner`, 2 rear riders;
/// `UNVERIFIED` live).
pub const BANDIT_TECH_MAX_CREW: u8 = 4;

/// Operating state of [`BanditTechnicalAiController`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BanditTechnicalAiMode {
    /// Following the bounded road-waypoint loop.
    #[default]
    Patrol,
    /// Intercepting an acquired target within leash range.
    Pursuit,
    /// Reversing with inverted steer polarity after an obstacle or collision cue.
    RamDodge,
    /// Vehicle destroyed; surviving crew dismounted once.
    Detonated,
}

/// Tuning parameters for [`BanditTechnicalAiController`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BanditTechnicalAiConfig {
    pub arrival_radius_uu: f64,
    pub aggro_radius_uu: f64,
    pub leash_radius_uu: f64,
    pub ram_dodge_duration_sec: f32,
    pub ram_dodge_cooldown_sec: f32,
    pub max_lead_time_sec: f64,
    pub fire_range_uu: f64,
    pub fire_max_aim_error_rad: f64,
    pub default_projectile_speed_uu: f64,
    pub patrol_throttle: f32,
    pub pursuit_throttle: f32,
    pub reverse_dodge_throttle: f32,
    pub boost_pursuit_distance_uu: f64,
}

impl Default for BanditTechnicalAiConfig {
    fn default() -> Self {
        Self {
            arrival_radius_uu: BANDIT_TECH_DEFAULT_ARRIVAL_RADIUS_UU,
            aggro_radius_uu: BANDIT_TECH_DEFAULT_AGGRO_RADIUS_UU,
            leash_radius_uu: BANDIT_TECH_DEFAULT_LEASH_RADIUS_UU,
            ram_dodge_duration_sec: BANDIT_TECH_DEFAULT_RAM_DODGE_DURATION_SEC,
            ram_dodge_cooldown_sec: BANDIT_TECH_DEFAULT_RAM_DODGE_COOLDOWN_SEC,
            max_lead_time_sec: BANDIT_TECH_DEFAULT_MAX_LEAD_TIME_SEC,
            fire_range_uu: 3800.0,
            fire_max_aim_error_rad: 0.35,
            default_projectile_speed_uu: 2600.0,
            patrol_throttle: 0.65,
            pursuit_throttle: 0.95,
            reverse_dodge_throttle: -0.75,
            boost_pursuit_distance_uu: 1800.0,
        }
    }
}

/// Single surviving bandit crew member ejected when a Bandit Technical detonates (`#1367`;
/// `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BanditTechnicalDismount {
    pub seat: VehicleSeatRole,
    pub position: [f64; 3],
    pub yaw_rad: f64,
    pub hp_fraction_remaining: f32,
    pub shield_depleted: bool,
}

/// Per-tick output produced by [`BanditTechnicalAiController::step`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct BanditTechnicalAiStepResult {
    pub input: VehicleControlInput,
    pub mode: BanditTechnicalAiMode,
    pub aim_point: Option<[f64; 3]>,
    pub waypoint_index: usize,
    pub laps_completed: u32,
    pub ram_dodge_triggered: bool,
    pub dismounted: Vec<BanditTechnicalDismount>,
}

/// Pure quadratic predictive intercept point solver for vehicle turrets (`UNVERIFIED`).
///
/// Guards against `NaN`/`Inf`, zero/negative projectile speeds, negative discriminants, and
/// unbounded lead times. Falls back to `target_pos` (or `[0.0; 3]` if `target_pos` is non-finite).
pub fn compute_turret_lead_point(
    shooter_pos: [f64; 3],
    target_pos: [f64; 3],
    target_vel: [f64; 3],
    proj_speed: f64,
    max_lead_time_sec: f64,
) -> [f64; 3] {
    if !is_finite_vec3(target_pos) {
        return [0.0, 0.0, 0.0];
    }
    if !is_finite_vec3(shooter_pos)
        || !is_finite_vec3(target_vel)
        || !proj_speed.is_finite()
        || proj_speed <= 1e-3
    {
        return target_pos;
    }
    let max_t = if max_lead_time_sec.is_finite() && max_lead_time_sec > 0.0 {
        max_lead_time_sec
    } else {
        BANDIT_TECH_DEFAULT_MAX_LEAD_TIME_SEC
    };

    let dx = target_pos[0] - shooter_pos[0];
    let dy = target_pos[1] - shooter_pos[1];
    let dz = target_pos[2] - shooter_pos[2];
    let vx = target_vel[0];
    let vy = target_vel[1];
    let vz = target_vel[2];

    let a = vx * vx + vy * vy + vz * vz - proj_speed * proj_speed;
    let b = 2.0 * (dx * vx + dy * vy + dz * vz);
    let c = dx * dx + dy * dy + dz * dz;

    let t = if a.abs() < 1e-6 {
        if b.abs() < 1e-6 {
            0.0
        } else {
            (-c / b).max(0.0)
        }
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 || !disc.is_finite() {
            sqrt_f64(c) / proj_speed
        } else {
            let root = sqrt_f64(disc);
            let t1 = (-b - root) / (2.0 * a);
            let t2 = (-b + root) / (2.0 * a);
            let pos_t1 = if t1.is_finite() && t1 > 0.0 { Some(t1) } else { None };
            let pos_t2 = if t2.is_finite() && t2 > 0.0 { Some(t2) } else { None };
            match (pos_t1, pos_t2) {
                (Some(x), Some(y)) => x.min(y),
                (Some(x), None) => x,
                (None, Some(y)) => y,
                (None, None) => sqrt_f64(c) / proj_speed,
            }
        }
    };

    let t_clamped = if t.is_finite() { t.clamp(0.0, max_t) } else { 0.0 };
    let predicted = [
        target_pos[0] + vx * t_clamped,
        target_pos[1] + vy * t_clamped,
        target_pos[2] + vz * t_clamped,
    ];
    if is_finite_vec3(predicted) {
        predicted
    } else {
        target_pos
    }
}

/// Bounded enemy Bandit Technical AI controller handling road-waypoint patrol loops, pursuit
/// intercept, obstacle/collision ram-dodge steer reversal, predictive gunner turret-lead aiming,
/// and one-shot surviving crew dismount on vehicle detonation (`#1367`; `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct BanditTechnicalAiController {
    mode: BanditTechnicalAiMode,
    config: BanditTechnicalAiConfig,
    waypoints: Vec<[f64; 3]>,
    waypoint_index: usize,
    laps_completed: u32,
    last_pos: [f64; 3],
    dodge_remaining_sec: f32,
    dodge_cooldown_sec: f32,
    dodge_steer_sign: f64,
    crew_seats: Vec<VehicleSeatRole>,
    dismounted_on_death: bool,
}

impl BanditTechnicalAiController {
    /// Creates a new bounded controller with sanitized waypoints (capped at
    /// [`BANDIT_TECH_MAX_WAYPOINTS`]) and a default 2-bandit crew (`Driver` + `Gunner`).
    pub fn new(waypoints: Vec<[f64; 3]>, config: BanditTechnicalAiConfig) -> Self {
        let mut clean_waypoints = Vec::with_capacity(waypoints.len().min(BANDIT_TECH_MAX_WAYPOINTS));
        for wp in waypoints {
            if is_finite_vec3(wp) {
                clean_waypoints.push(wp);
                if clean_waypoints.len() >= BANDIT_TECH_MAX_WAYPOINTS {
                    break;
                }
            }
        }
        Self {
            mode: BanditTechnicalAiMode::Patrol,
            config,
            waypoints: clean_waypoints,
            waypoint_index: 0,
            laps_completed: 0,
            last_pos: [0.0, 0.0, 0.0],
            dodge_remaining_sec: 0.0,
            dodge_cooldown_sec: 0.0,
            dodge_steer_sign: 1.0,
            crew_seats: vec![VehicleSeatRole::Driver, VehicleSeatRole::Gunner],
            dismounted_on_death: false,
        }
    }

    /// Configures surviving crew size (clamped to `0..=BANDIT_TECH_MAX_CREW`).
    pub fn with_crew(mut self, crew_count: u8) -> Self {
        const SEAT_ORDER: [VehicleSeatRole; 4] = [
            VehicleSeatRole::Driver,
            VehicleSeatRole::Gunner,
            VehicleSeatRole::RearPassengerLeft,
            VehicleSeatRole::RearPassengerRight,
        ];
        let count = crew_count.min(BANDIT_TECH_MAX_CREW) as usize;
        self.crew_seats = SEAT_ORDER[..count].to_vec();
        self
    }

    pub const fn mode(&self) -> BanditTechnicalAiMode {
        self.mode
    }

    pub const fn waypoint_index(&self) -> usize {
        self.waypoint_index
    }

    pub const fn laps_completed(&self) -> u32 {
        self.laps_completed
    }

    pub fn waypoints(&self) -> &[[f64; 3]] {
        &self.waypoints
    }

    pub fn active_crew_count(&self) -> usize {
        self.crew_seats.len()
    }

    pub const fn has_dismounted_on_death(&self) -> bool {
        self.dismounted_on_death
    }

    /// Predicts where the roof turret should aim for a moving target using the controller's last
    /// observed vehicle position and configured max lead time (`UNVERIFIED`).
    pub fn lead_target_point(
        &self,
        target_pos: [f64; 3],
        target_vel: [f64; 3],
        proj_speed: f64,
    ) -> [f64; 3] {
        compute_turret_lead_point(
            self.last_pos,
            target_pos,
            target_vel,
            proj_speed,
            self.config.max_lead_time_sec,
        )
    }

    /// Forces a bounded obstacle/collision ram-dodge reverse + steer-reversal maneuver unless
    /// already detonated. Consecutive triggers alternate left/right steer polarity.
    pub fn trigger_ram_dodge(&mut self) {
        if self.mode == BanditTechnicalAiMode::Detonated {
            return;
        }
        let duration = if self.config.ram_dodge_duration_sec.is_finite()
            && self.config.ram_dodge_duration_sec > 0.0
        {
            self.config.ram_dodge_duration_sec
        } else {
            BANDIT_TECH_DEFAULT_RAM_DODGE_DURATION_SEC
        };
        let cooldown = if self.config.ram_dodge_cooldown_sec.is_finite()
            && self.config.ram_dodge_cooldown_sec >= 0.0
        {
            self.config.ram_dodge_cooldown_sec
        } else {
            BANDIT_TECH_DEFAULT_RAM_DODGE_COOLDOWN_SEC
        };
        self.dodge_steer_sign = -self.dodge_steer_sign;
        self.dodge_remaining_sec = duration;
        self.dodge_cooldown_sec = cooldown;
        self.mode = BanditTechnicalAiMode::RamDodge;
    }

    /// Cleanly dismounts surviving bandits exactly once when `vehicle.destroyed` becomes true
    /// (`#1367`). Returns an empty `Vec` if the vehicle is still intact or crew already ejected.
    pub fn dismount_survivors_on_detonation(
        &mut self,
        vehicle: &VehicleInstance,
        world: Option<&CollisionWorld>,
    ) -> Vec<BanditTechnicalDismount> {
        if !vehicle.destroyed || self.dismounted_on_death {
            return Vec::new();
        }
        self.dismounted_on_death = true;
        self.mode = BanditTechnicalAiMode::Detonated;
        if self.crew_seats.is_empty() {
            return Vec::new();
        }
        let base_pos = if is_finite_vec3(vehicle.position) {
            vehicle.position
        } else {
            self.last_pos
        };
        let base_yaw = if vehicle.yaw_rad.is_finite() {
            vehicle.yaw_rad
        } else {
            0.0
        };
        let hp_remaining = (1.0 - COOKED_PLAYER_HEALTH_DAMAGE_PCT_ON_VEHICLE_DEATH).clamp(0.0, 1.0);
        let half = vehicle.chassis.half_extents_uu();
        let ring_r = f64::from(half[0].max(half[1])) + DISMOUNT_SIDE_CLEARANCE_UU + 24.0;

        let seats: Vec<VehicleSeatRole> = self.crew_seats.drain(..).collect();
        let mut out = Vec::with_capacity(seats.len());
        for seat in seats {
            let mut probe = vehicle.clone();
            probe.active_seat = Some(seat);
            let safe = probe.exit_driver_with_collision(world).position;
            let mut pos = if is_finite_vec3(safe) {
                safe
            } else {
                let angle = base_yaw + match seat {
                    VehicleSeatRole::Driver => -FRAC_PI_2,
                    VehicleSeatRole::Gunner => FRAC_PI_2,
                    VehicleSeatRole::RearPassengerLeft => PI - 0.55,
                    VehicleSeatRole::RearPassengerRight => PI + 0.55,
                };
                let candidate = [
                    base_pos[0] + cos_f64(angle) * ring_r,
                    base_pos[1] + sin_f64(angle) * ring_r,
                    base_pos[2] + DISMOUNT_Z_LIFT_UU,
                ];
                if is_finite_vec3(candidate) {
                    candidate
                } else {
                    base_pos
                }
            };
            // Fan overlapping survivors slightly apart so rear-bed riders don't spawn on the same point.
            if out.iter().any(|prev: &BanditTechnicalDismount| {
                let dx = prev.position[0] - pos[0];
                let dy = prev.position[1] - pos[1];
                dx * dx + dy * dy < 48.0 * 48.0
            }) {
                let angle = base_yaw + match seat {
                    VehicleSeatRole::Driver => -FRAC_PI_2,
                    VehicleSeatRole::Gunner => FRAC_PI_2,
                    VehicleSeatRole::RearPassengerLeft => PI - 0.55,
                    VehicleSeatRole::RearPassengerRight => PI + 0.55,
                };
                let fanned = [
                    base_pos[0] + cos_f64(angle) * ring_r,
                    base_pos[1] + sin_f64(angle) * ring_r,
                    pos[2],
                ];
                if is_finite_vec3(fanned) {
                    pos = fanned;
                }
            }
            let facing = wrap_angle_rad(atan2_f64(pos[1] - base_pos[1], pos[0] - base_pos[0]));
            out.push(BanditTechnicalDismount {
                seat,
                position: pos,
                yaw_rad: if facing.is_finite() { facing } else { 0.0 },
                hp_fraction_remaining: hp_remaining,
                shield_depleted: COOKED_PLAYER_SHIELD_DAMAGE_PCT_ON_VEHICLE_DEATH >= 1.0,
            });
        }
        out
    }

    /// Advances the AI state machine by `dt_sec` and produces bounded [`VehicleControlInput`]
    /// plus optional detonation dismounts (`UNVERIFIED`).
    pub fn step(
        &mut self,
        vehicle: &VehicleInstance,
        target_pos: Option<[f64; 3]>,
        target_vel: Option<[f64; 3]>,
        obstacle_ahead: bool,
        world: Option<&CollisionWorld>,
        dt_sec: f32,
    ) -> BanditTechnicalAiStepResult {
        let dt = sanitize_dt(dt_sec) as f32;
        if is_finite_vec3(vehicle.position) {
            self.last_pos = vehicle.position;
        }
        let veh_pos = self.last_pos;
        let veh_yaw = if vehicle.yaw_rad.is_finite() {
            vehicle.yaw_rad
        } else {
            0.0
        };

        if vehicle.destroyed {
            let dismounted = self.dismount_survivors_on_detonation(vehicle, world);
            return BanditTechnicalAiStepResult {
                input: VehicleControlInput::default(),
                mode: BanditTechnicalAiMode::Detonated,
                aim_point: None,
                waypoint_index: self.waypoint_index,
                laps_completed: self.laps_completed,
                ram_dodge_triggered: false,
                dismounted,
            };
        }

        if self.dodge_cooldown_sec > 0.0 {
            self.dodge_cooldown_sec = (self.dodge_cooldown_sec - dt).max(0.0);
        }

        let mut ram_dodge_triggered = false;
        if self.dodge_remaining_sec > 0.0 {
            self.dodge_remaining_sec = (self.dodge_remaining_sec - dt).max(0.0);
            if self.dodge_remaining_sec <= 0.0 && self.mode == BanditTechnicalAiMode::RamDodge {
                self.mode = BanditTechnicalAiMode::Patrol;
            }
        } else if obstacle_ahead && self.dodge_cooldown_sec <= 0.0 {
            self.trigger_ram_dodge();
            ram_dodge_triggered = true;
        }

        let valid_target = target_pos.filter(|p| is_finite_vec3(*p));
        let valid_vel = target_vel.filter(|v| is_finite_vec3(*v)).unwrap_or([0.0, 0.0, 0.0]);
        let target_dist = valid_target.map(|tp| {
            let dx = tp[0] - veh_pos[0];
            let dy = tp[1] - veh_pos[1];
            sqrt_f64(dx * dx + dy * dy)
        });

        // Update Patrol <-> Pursuit hysteresis when not mid-dodge.
        if self.mode != BanditTechnicalAiMode::RamDodge {
            let aggro = if self.config.aggro_radius_uu.is_finite() && self.config.aggro_radius_uu > 0.0 {
                self.config.aggro_radius_uu
            } else {
                BANDIT_TECH_DEFAULT_AGGRO_RADIUS_UU
            };
            let leash = if self.config.leash_radius_uu.is_finite() && self.config.leash_radius_uu > aggro {
                self.config.leash_radius_uu
            } else {
                aggro.max(BANDIT_TECH_DEFAULT_LEASH_RADIUS_UU)
            };
            self.mode = match (self.mode, target_dist) {
                (BanditTechnicalAiMode::Pursuit, Some(d)) if d <= leash => BanditTechnicalAiMode::Pursuit,
                (_, Some(d)) if d <= aggro => BanditTechnicalAiMode::Pursuit,
                _ => BanditTechnicalAiMode::Patrol,
            };
        }

        let mut input = VehicleControlInput::default();
        match self.mode {
            BanditTechnicalAiMode::RamDodge => {
                input.throttle = if self.config.reverse_dodge_throttle.is_finite() {
                    self.config.reverse_dodge_throttle.clamp(-1.0, 0.0)
                } else {
                    -0.75
                };
                input.steer = self.dodge_steer_sign.clamp(-1.0, 1.0) as f32;
            }
            BanditTechnicalAiMode::Pursuit => {
                if let Some(tp) = valid_target {
                    let intercept = [
                        tp[0] + valid_vel[0] * 0.45,
                        tp[1] + valid_vel[1] * 0.45,
                        tp[2],
                    ];
                    let dx = intercept[0] - veh_pos[0];
                    let dy = intercept[1] - veh_pos[1];
                    let dist = sqrt_f64(dx * dx + dy * dy);
                    let desired_yaw = atan2_f64(dy, dx);
                    let yaw_err = wrap_angle_rad(desired_yaw - veh_yaw);
                    input.steer = (yaw_err / 0.65).clamp(-1.0, 1.0) as f32;
                    input.throttle = if self.config.pursuit_throttle.is_finite() {
                        self.config.pursuit_throttle.clamp(0.0, 1.0)
                    } else {
                        0.95
                    };
                    input.boost = dist > self.config.boost_pursuit_distance_uu && yaw_err.abs() < 0.35;
                    input.handbrake = yaw_err.abs() > 1.35 && vehicle.speed_uu > 450.0;
                }
            }
            BanditTechnicalAiMode::Patrol => {
                if !self.waypoints.is_empty() {
                    let arrival = if self.config.arrival_radius_uu.is_finite()
                        && self.config.arrival_radius_uu > 10.0
                    {
                        self.config.arrival_radius_uu
                    } else {
                        BANDIT_TECH_DEFAULT_ARRIVAL_RADIUS_UU
                    };
                    let mut wp = self.waypoints[self.waypoint_index % self.waypoints.len()];
                    let mut dx = wp[0] - veh_pos[0];
                    let mut dy = wp[1] - veh_pos[1];
                    let mut dist = sqrt_f64(dx * dx + dy * dy);
                    if dist <= arrival {
                        let next = self.waypoint_index + 1;
                        if next >= self.waypoints.len() {
                            self.waypoint_index = 0;
                            self.laps_completed = self.laps_completed.saturating_add(1);
                        } else {
                            self.waypoint_index = next;
                        }
                        wp = self.waypoints[self.waypoint_index];
                        dx = wp[0] - veh_pos[0];
                        dy = wp[1] - veh_pos[1];
                        dist = sqrt_f64(dx * dx + dy * dy);
                    }
                    if dist > 1e-3 {
                        let desired_yaw = atan2_f64(dy, dx);
                        let yaw_err = wrap_angle_rad(desired_yaw - veh_yaw);
                        input.steer = (yaw_err / 0.75).clamp(-1.0, 1.0) as f32;
                        input.throttle = if self.config.patrol_throttle.is_finite() {
                            self.config.patrol_throttle.clamp(0.0, 1.0)
                        } else {
                            0.65
                        };
                    }
                }
            }
            BanditTechnicalAiMode::Detonated => {}
        }

        // Predictive gunner turret-lead aiming.
        let mut aim_point = None;
        if let (Some(tp), Some(dist)) = (valid_target, target_dist) {
            let proj_speed = if self.config.default_projectile_speed_uu.is_finite()
                && self.config.default_projectile_speed_uu > 1e-3
            {
                self.config.default_projectile_speed_uu
            } else {
                2600.0
            };
            let lead = self.lead_target_point(tp, valid_vel, proj_speed);
            aim_point = Some(lead);
            let ldx = lead[0] - veh_pos[0];
            let ldy = lead[1] - veh_pos[1];
            let ldz = lead[2] - (veh_pos[2] + f64::from(vehicle.chassis.half_extents_uu()[2]));
            let planar = sqrt_f64(ldx * ldx + ldy * ldy).max(1e-3);
            let rel_yaw = wrap_angle_rad(atan2_f64(ldy, ldx) - veh_yaw);
            let rel_pitch = atan2_f64(ldz, planar).clamp(TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD);
            input.turret_yaw_rad = rel_yaw as f32;
            input.turret_pitch_rad = rel_pitch as f32;
            let aim_err = wrap_angle_rad(rel_yaw - vehicle.turret_yaw_rad).abs();
            if dist <= self.config.fire_range_uu && aim_err <= self.config.fire_max_aim_error_rad {
                input.fire_turret = true;
            }
        }

        BanditTechnicalAiStepResult {
            input,
            mode: self.mode,
            aim_point,
            waypoint_index: self.waypoint_index,
            laps_completed: self.laps_completed,
            ram_dodge_triggered,
            dismounted: Vec::new(),
        }
    }
}

// =================================================================================================
// Wave 21B #1: Ice_P Outrunner & Bandit Technical Driving Feel, Suspension, Drift, Turbo-Boost,
// Seat-Swap Cooldown, Turret Heat/Lead & Roadkill Splatter Parity
// AI-assisted (Antigravity / Gemini Helium).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// All suspension pitch/roll weight-transfer scales, landing shock impulses, drift slip curves,
// surface grip multipliers, boost FOV kick caps (0..=14 deg), camera lag, exhaust flame metrics,
// seat-swap cooldowns, turret heat curves, roadkill splatter thresholds, and chassis damage state
// bands below are clean-room host stand-ins (`UNVERIFIED`). Existing APIs, structs, and cooked
// constants above are preserved unchanged.
// =================================================================================================

/// Maximum suspension-driven body pitch tilt in radians (`~13.8` deg; `UNVERIFIED` host stand-in).
pub const MAX_SUSPENSION_BODY_PITCH_RAD: f64 = 0.24;
/// Maximum suspension-driven body roll tilt in radians (`~12.6` deg; `UNVERIFIED` host stand-in).
pub const MAX_SUSPENSION_BODY_ROLL_RAD: f64 = 0.22;
/// Downward landing impact velocity scale converting uu/s into spring compression velocity (`UNVERIFIED`).
pub const DEFAULT_LANDING_SHOCK_SCALE: f64 = 0.085;
/// Landing impact speed (uu/s) yielding normalized shock intensity `1.0` (`UNVERIFIED`).
pub const FULL_LANDING_SHOCK_SPEED_UU_S: f64 = 1200.0;

/// Maximum turbo-boost FOV kick target in degrees (`0.0..=14.0`; `UNVERIFIED` host stand-in).
pub const MAX_BOOST_FOV_KICK_DEG: f32 = 14.0;
/// Default smooth turbo-boost exhaust camera lag offset in uu (`UNVERIFIED` host stand-in).
pub const DEFAULT_BOOST_CAMERA_LAG_UU: f64 = 48.0;

/// Default `[C]` driver/gunner seat-swap cooldown duration in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_SEAT_SWAP_COOLDOWN_SEC: f32 = 0.45;
/// Default heat added per machine-gun shot (`UNVERIFIED` host stand-in).
pub const DEFAULT_TURRET_HEAT_PER_SHOT_MG: f32 = 0.075;
/// Default heat added per rocket-pod shot (`UNVERIFIED` host stand-in).
pub const DEFAULT_TURRET_HEAT_PER_SHOT_ROCKET: f32 = 0.24;
/// Default passive barrel heat cooling rate per second (`UNVERIFIED` host stand-in).
pub const DEFAULT_TURRET_COOL_RATE_PER_SEC: f32 = 0.28;
/// Barrel heat fraction below which overheat lockout clears (`UNVERIFIED` host stand-in).
pub const DEFAULT_TURRET_OVERHEAT_RESET_THRESHOLD: f32 = 0.25;

/// Planar speed threshold (uu/s) awarding high-speed roadkill splatter bonus (`UNVERIFIED`).
pub const ROADKILL_SPLATTER_SPEED_THRESHOLD_UU: f32 = 950.0;
/// Damage multiplier applied to high-speed roadkill splatter hits (`UNVERIFIED`).
pub const ROADKILL_SPLATTER_DAMAGE_BONUS_MULT: f32 = 1.65;
/// Base upward knockback lift (uu/s) added on a bonus roadkill splatter (`UNVERIFIED`).
pub const ROADKILL_SPLATTER_EXTRA_UP_UU_S: f64 = 180.0;

/// Chassis health fraction at or below which `Smoking` state activates (`<= 50%`; `UNVERIFIED`).
pub const CHASSIS_SMOKING_THRESHOLD: f32 = 0.50;
/// Chassis health fraction at or below which `Burning` state activates (`<= 20%`; `UNVERIFIED`).
pub const CHASSIS_BURNING_THRESHOLD: f32 = 0.20;
/// Chassis health fraction at or below which `CriticalEject` activates (`<= 5%`; `UNVERIFIED`).
pub const CHASSIS_CRITICAL_EJECT_THRESHOLD: f32 = 0.05;

/// Per-tick physical inputs driving 4-wheel suspension pitch/roll weight transfer, terrain normal
/// alignment, and jump landing shock compression (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleSuspensionFeelInput {
    /// Forward/backward chassis acceleration in uu/s^2 (`+` squats rear, `-` dives nose).
    pub longitudinal_accel_uu_s2: f64,
    /// Left/right lateral acceleration in uu/s^2 (`+` rolls weight onto left tires).
    pub lateral_accel_uu_s2: f64,
    /// Optional world-space terrain surface normal for chassis slope alignment.
    pub ground_normal: Option<[f64; 3]>,
    /// Current vehicle heading yaw in radians.
    pub yaw_rad: f64,
    /// Non-negative downward vertical impact speed on landing (uu/s; `0.0` when not landing).
    pub landing_impact_speed_uu_s: f64,
    /// Target per-wheel ground height offsets `[FL, FR, RL, RR]` in uu.
    pub wheel_ground_offsets_uu: [f64; 4],
}

/// Finite, `Send + Sync` suspension feel telemetry emitted by
/// [`VehicleSuspensionState::step_with_feel`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleSuspensionTelemetry {
    /// Per-wheel spring compression offsets `[FL, FR, RL, RR]` in uu.
    pub wheel_compression_uu: [f64; 4],
    /// Per-wheel spring compression velocities `[FL, FR, RL, RR]` in uu/s.
    pub wheel_compression_vel_uu: [f64; 4],
    /// Spring-derived body pitch offset in radians (clamped to `±MAX_SUSPENSION_BODY_PITCH_RAD`).
    pub body_pitch_rad: f64,
    /// Spring-derived body roll offset in radians (clamped to `±MAX_SUSPENSION_BODY_ROLL_RAD`).
    pub body_roll_rad: f64,
    /// Terrain-normal target pitch angle in radians (`±MAX_SLOPE_TILT_RAD`).
    pub terrain_pitch_rad: f64,
    /// Terrain-normal target roll angle in radians (`±MAX_SLOPE_TILT_RAD`).
    pub terrain_roll_rad: f64,
    /// Normalized landing shock compression intensity in `0.0..=1.0`.
    pub landing_shock_01: f32,
    /// Bitmask of wheels `[FL=1, FR=2, RL=4, RR=8]` currently at their bump-stop limit.
    pub bottomed_out_mask: u8,
}

impl VehicleSuspensionState {
    /// Creates a suspension spring-damper tuned for `chassis` (`LightRunner` softer & snappier,
    /// `BanditTechnical` heavier & stiffer; `UNVERIFIED` host stand-in).
    pub const fn for_chassis(chassis: VehicleChassisKind) -> Self {
        match chassis {
            VehicleChassisKind::LightRunner => Self {
                compression_uu: [0.0; 4],
                compression_vel_uu: [0.0; 4],
                stiffness: 42.0,
                damping: 12.0,
            },
            VehicleChassisKind::BanditTechnical => Self {
                compression_uu: [0.0; 4],
                compression_vel_uu: [0.0; 4],
                stiffness: 56.0,
                damping: 15.0,
            },
        }
    }

    /// Injects a symmetric jump-landing compression shock across all four wheels from a
    /// downward landing impact speed in uu/s. Returns normalized shock intensity in `0.0..=1.0`
    /// (`UNVERIFIED` host stand-in).
    pub fn apply_landing_shock(&mut self, impact_speed_uu_s: f64) -> f32 {
        let _ = self.sanitize();
        if !impact_speed_uu_s.is_finite() || impact_speed_uu_s <= 0.0 {
            return 0.0;
        }
        let clamped_speed = impact_speed_uu_s.min(MAX_VEHICLE_VERTICAL_SPEED_UU);
        let vel_kick =
            (clamped_speed * DEFAULT_LANDING_SHOCK_SCALE).clamp(0.0, MAX_SUSPENSION_VELOCITY_UU_PER_SEC);
        for v in &mut self.compression_vel_uu {
            *v = (*v + vel_kick).clamp(
                -MAX_SUSPENSION_VELOCITY_UU_PER_SEC,
                MAX_SUSPENSION_VELOCITY_UU_PER_SEC,
            );
        }
        (clamped_speed / FULL_LANDING_SHOCK_SPEED_UU_S).clamp(0.0, 1.0) as f32
    }

    /// Steps the 4-wheel spring-damper with acceleration squat, braking dive, cornering roll,
    /// terrain normal alignment, and jump landing shock compression (`UNVERIFIED` host stand-in).
    pub fn step_with_feel(
        &mut self,
        input: VehicleSuspensionFeelInput,
        chassis: VehicleChassisKind,
        dt_sec: f32,
    ) -> VehicleSuspensionTelemetry {
        let _ = self.sanitize();
        let yaw = sanitize_angle_rad(input.yaw_rad, 0.0);
        let (terrain_pitch_rad, terrain_roll_rad) =
            target_slope_angles(yaw, input.ground_normal);

        let long_accel = sanitize_clamped_f64(input.longitudinal_accel_uu_s2, -4000.0, 4000.0);
        let lat_accel = sanitize_clamped_f64(input.lateral_accel_uu_s2, -4000.0, 4000.0);

        // Positive longitudinal accel squats rear (+comp) and lifts nose (-comp).
        // Positive lateral accel transfers load onto outer left wheels (+comp on FL/RL).
        let (pitch_gain, roll_gain) = match chassis {
            VehicleChassisKind::LightRunner => (0.0065, 0.0058),
            VehicleChassisKind::BanditTechnical => (0.0080, 0.0074),
        };
        let pitch_transfer = (long_accel * pitch_gain).clamp(
            -MAX_SUSPENSION_TRAVEL_UU * 0.65,
            MAX_SUSPENSION_TRAVEL_UU * 0.65,
        );
        let roll_transfer = (lat_accel * roll_gain).clamp(
            -MAX_SUSPENSION_TRAVEL_UU * 0.65,
            MAX_SUSPENSION_TRAVEL_UU * 0.65,
        );

        let landing_shock_01 = if input.landing_impact_speed_uu_s.is_finite()
            && input.landing_impact_speed_uu_s > 0.0
        {
            self.apply_landing_shock(input.landing_impact_speed_uu_s)
        } else { 0.0 };

        let weight_offsets = [
            -pitch_transfer + roll_transfer, // FL
            -pitch_transfer - roll_transfer, // FR
            pitch_transfer + roll_transfer,  // RL
            pitch_transfer - roll_transfer,  // RR
        ];
        let mut combined_targets = [0.0f64; 4];
        for i in 0..4 {
            let base = sanitize_clamped_f64(
                input.wheel_ground_offsets_uu[i],
                -MAX_SUSPENSION_TRAVEL_UU,
                MAX_SUSPENSION_TRAVEL_UU,
            );
            combined_targets[i] =
                (base + weight_offsets[i]).clamp(-MAX_SUSPENSION_TRAVEL_UU, MAX_SUSPENSION_TRAVEL_UU);
        }

        let _ = self.step(combined_targets, dt_sec);

        let wheel_locals = chassis.wheel_offsets_local_uu();
        let wheelbase = (wheel_locals[0][0] - wheel_locals[2][0]).abs().max(1.0);
        let track = (wheel_locals[1][1] - wheel_locals[0][1]).abs().max(1.0);

        let front_avg = 0.5 * (self.compression_uu[0] + self.compression_uu[1]);
        let rear_avg = 0.5 * (self.compression_uu[2] + self.compression_uu[3]);
        let left_avg = 0.5 * (self.compression_uu[0] + self.compression_uu[2]);
        let right_avg = 0.5 * (self.compression_uu[1] + self.compression_uu[3]);

        // Nose dips negative when front compresses more than rear; body rolls positive right
        // when right wheels compress more than left wheels (UE3 left-handed pitch/roll sign).
        let body_pitch_rad = atan2_f64(rear_avg - front_avg, wheelbase)
            .clamp(-MAX_SUSPENSION_BODY_PITCH_RAD, MAX_SUSPENSION_BODY_PITCH_RAD);
        let body_roll_rad = atan2_f64(right_avg - left_avg, track)
            .clamp(-MAX_SUSPENSION_BODY_ROLL_RAD, MAX_SUSPENSION_BODY_ROLL_RAD);

        let mut bottomed_out_mask = 0u8;
        for (i, &c) in self.compression_uu.iter().enumerate() {
            if c.abs() >= MAX_SUSPENSION_TRAVEL_UU - 0.5 {
                bottomed_out_mask |= 1u8 << i;
            }
        }

        VehicleSuspensionTelemetry {
            wheel_compression_uu: self.compression_uu,
            wheel_compression_vel_uu: self.compression_vel_uu,
            body_pitch_rad,
            body_roll_rad,
            terrain_pitch_rad,
            terrain_roll_rad,
            landing_shock_01,
            bottomed_out_mask,
        }
    }
}

/// Drive surface grip profile for handbrake drift feel across `Ice_P` snow/ice roads and dry
/// wasteland terrain (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VehicleSurfaceGrip {
    #[default]
    DryRoad,
    Snow,
    Ice,
}

impl VehicleSurfaceGrip {
    /// Lateral tire grip multiplier relative to dry ground (`UNVERIFIED` host stand-in).
    pub const fn grip_multiplier(self) -> f64 {
        match self {
            Self::DryRoad => 1.0,
            Self::Snow => 0.72,
            Self::Ice => 0.46,
        }
    }
}

/// Tuning parameters for progressive handbrake powerslide drift and counter-steer stabilization
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleDriftConfig {
    /// Maximum progressive rear slip angle magnitude in radians (`~41` deg).
    pub max_slip_angle_rad: f64,
    /// Minimum planar speed (uu/s) before handbrake initiates powerslide drift.
    pub drift_min_speed_uu: f64,
    /// Minimum lateral traction multiplier while handbrake drifting on dry road.
    pub handbrake_grip_floor: f64,
    /// Slip buildup rate (1/s) during active handbrake turning.
    pub slip_build_rate_per_sec: f64,
    /// Slip angle recovery rate (1/s) when handbrake is released.
    pub slip_recover_rate_per_sec: f64,
    /// Recovery multiplier applied while the driver actively counter-steers against the slide.
    pub counter_steer_stab_gain: f64,
    /// Extra yaw authority factor applied smoothly while drifting.
    pub drift_yaw_boost: f64,
}

impl Default for VehicleDriftConfig {
    fn default() -> Self {
        Self::for_chassis(VehicleChassisKind::LightRunner)
    }
}

impl VehicleDriftConfig {
    /// Creates chassis-appropriate drift tuning (`LightRunner` snappier on `Ice_P`,
    /// `BanditTechnical` heavier and slower to break loose; `UNVERIFIED` host stand-in).
    pub const fn for_chassis(chassis: VehicleChassisKind) -> Self {
        match chassis {
            VehicleChassisKind::LightRunner => Self {
                max_slip_angle_rad: 0.72,
                drift_min_speed_uu: 220.0,
                handbrake_grip_floor: 0.22,
                slip_build_rate_per_sec: 6.5,
                slip_recover_rate_per_sec: 8.0,
                counter_steer_stab_gain: 1.45,
                drift_yaw_boost: 1.40,
            },
            VehicleChassisKind::BanditTechnical => Self {
                max_slip_angle_rad: 0.56,
                drift_min_speed_uu: 260.0,
                handbrake_grip_floor: 0.30,
                slip_build_rate_per_sec: 4.8,
                slip_recover_rate_per_sec: 6.0,
                counter_steer_stab_gain: 1.25,
                drift_yaw_boost: 1.22,
            },
        }
    }
}

/// Finite, `Send + Sync` telemetry snapshot produced by [`VehicleDriftState::step`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleDriftTelemetry {
    /// Signed rear-end slip angle in radians (`+` tail kicked left, `-` tail kicked right).
    pub slip_angle_rad: f64,
    /// Deterministic skid-mark / tire-screech / snow-rooster intensity in `0.0..=1.0`.
    pub skid_intensity_01: f32,
    /// Effective normalized lateral tire traction in `0.0..=1.0`.
    pub lateral_traction: f64,
    /// True while the vehicle is actively sliding beyond the drift threshold.
    pub drifting: bool,
    /// True while the driver steers opposite the current slip angle to stabilize the slide.
    pub counter_steering: bool,
    /// Recommended yaw-rate multiplier derived from current drift state (`>= 1.0`).
    pub yaw_rate_scale: f64,
    /// Active surface grip profile.
    pub surface: VehicleSurfaceGrip,
}

/// Stateful handbrake drift, lateral traction curve, and counter-steer stabilizer designed for
/// snappy Outrunner handling on `Ice_P` snow/ice roads (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleDriftState {
    pub slip_angle_rad: f64,
    pub skid_intensity_01: f32,
    pub lateral_traction: f64,
    pub drifting: bool,
    pub counter_steering: bool,
    pub surface: VehicleSurfaceGrip,
}

impl Default for VehicleDriftState {
    fn default() -> Self {
        Self::new()
    }
}

impl VehicleDriftState {
    /// Creates a settled, zero-slip drift state on [`VehicleSurfaceGrip::DryRoad`].
    pub const fn new() -> Self {
        Self {
            slip_angle_rad: 0.0,
            skid_intensity_01: 0.0,
            lateral_traction: 1.0,
            drifting: false,
            counter_steering: false,
            surface: VehicleSurfaceGrip::DryRoad,
        }
    }

    /// Creates a settled drift state initialized for `surface` (`UNVERIFIED`).
    pub const fn with_surface(surface: VehicleSurfaceGrip) -> Self {
        Self {
            slip_angle_rad: 0.0,
            skid_intensity_01: 0.0,
            lateral_traction: surface.grip_multiplier(),
            drifting: false,
            counter_steering: false,
            surface,
        }
    }

    /// Updates the active drive surface (`DryRoad`, `Snow`, or `Ice`).
    pub fn set_surface(&mut self, surface: VehicleSurfaceGrip) {
        self.surface = surface;
    }

    /// Returns `true` when all drift scalar outputs are finite.
    pub fn is_all_finite(&self) -> bool {
        self.slip_angle_rad.is_finite()
            && self.skid_intensity_01.is_finite()
            && self.lateral_traction.is_finite()
    }

    /// Clamps non-finite or out-of-range drift values in place.
    pub fn sanitize(&mut self) {
        self.slip_angle_rad = sanitize_clamped_f64(self.slip_angle_rad, -FRAC_PI_2, FRAC_PI_2);
        self.skid_intensity_01 = if self.skid_intensity_01.is_finite() {
            self.skid_intensity_01.clamp(0.0, 1.0)
        } else { 0.0 };
        self.lateral_traction = sanitize_clamped_f64(self.lateral_traction, 0.05, 1.0);
    }

    /// Advances rear-slip angle, lateral traction, skid intensity, and counter-steer stabilization
    /// by `dt_sec` (`UNVERIFIED` host stand-in).
    pub fn step(
        &mut self,
        forward_speed_uu: f64,
        lateral_speed_uu: f64,
        steer_input: f32,
        handbrake: bool,
        chassis: VehicleChassisKind,
        dt_sec: f32,
    ) -> VehicleDriftTelemetry {
        self.sanitize();
        let cfg = VehicleDriftConfig::for_chassis(chassis);
        let dt = sanitize_dt(dt_sec);
        let fwd = if forward_speed_uu.is_finite() { forward_speed_uu } else { 0.0 };
        let lat = if lateral_speed_uu.is_finite() { lateral_speed_uu } else { 0.0 };
        let steer = sanitize_unit_f32(steer_input);
        let planar_sq = fwd * fwd + lat * lat;
        let planar = if planar_sq.is_finite() && planar_sq > 0.0 {
            sqrt_f64(planar_sq)
        } else { 0.0 };
        let surf_grip = self.surface.grip_multiplier();
        let max_slip = if cfg.max_slip_angle_rad.is_finite() && cfg.max_slip_angle_rad > 0.0 {
            cfg.max_slip_angle_rad.min(FRAC_PI_2)
        } else { 0.72 };

        if dt <= 0.0 {
            let yaw_rate_scale = if self.drifting {
                1.0 + (cfg.drift_yaw_boost - 1.0) * f64::from(self.skid_intensity_01)
            } else { 1.0 };
            return VehicleDriftTelemetry {
                slip_angle_rad: self.slip_angle_rad,
                skid_intensity_01: self.skid_intensity_01,
                lateral_traction: self.lateral_traction,
                drifting: self.drifting,
                counter_steering: self.counter_steering,
                yaw_rate_scale,
                surface: self.surface,
            };
        }

        let speed_factor = ((planar - cfg.drift_min_speed_uu) / 650.0).clamp(0.0, 1.0);
        let initiating_drift = handbrake && planar >= cfg.drift_min_speed_uu && steer.abs() > 0.05;
        let active_slide = self.slip_angle_rad.abs() > 0.05 && planar >= cfg.drift_min_speed_uu;
        let counter_steering = active_slide && steer.abs() > 0.05 && (steer * self.slip_angle_rad) < 0.0;

        // Lateral traction drops during handbrake slides and lower-grip surfaces (Snow / Ice).
        let target_traction = if handbrake && planar >= cfg.drift_min_speed_uu {
            (surf_grip * cfg.handbrake_grip_floor).clamp(0.08, 1.0)
        } else {
            surf_grip.clamp(0.08, 1.0)
        };
        let trac_rate = if handbrake { 9.0 } else { 5.5 };
        let trac_alpha = 1.0 - exp_f64(-trac_rate * dt);
        self.lateral_traction =
            (self.lateral_traction + (target_traction - self.lateral_traction) * trac_alpha)
                .clamp(0.08, 1.0);

        // Velocity-derived physical slip angle blended smoothly with handbrake rear-kick target.
        let vel_slip = if planar > 40.0 {
            atan2_f64(lat, fwd.abs().max(40.0)).clamp(-max_slip, max_slip)
        } else { 0.0 };
        let target_slip = if initiating_drift {
            let ice_bonus = (1.0 + (1.0 - surf_grip) * 0.45).clamp(1.0, 1.35);
            (steer * max_slip * speed_factor * ice_bonus).clamp(-max_slip, max_slip)
        } else if handbrake && planar >= cfg.drift_min_speed_uu {
            (vel_slip * 0.85).clamp(-max_slip, max_slip)
        } else { 0.0 };

        let mut slip_rate = if handbrake && speed_factor > 0.0 {
            cfg.slip_build_rate_per_sec
        } else {
            cfg.slip_recover_rate_per_sec
        };
        if counter_steering {
            slip_rate *= cfg.counter_steer_stab_gain;
        }
        let slip_alpha = 1.0 - exp_f64(-slip_rate * dt);
        self.slip_angle_rad = (self.slip_angle_rad + (target_slip - self.slip_angle_rad) * slip_alpha)
            .clamp(-max_slip, max_slip);
        if !handbrake && self.slip_angle_rad.abs() < 0.002 && steer.abs() < 0.05 {
            self.slip_angle_rad = 0.0;
        }

        let slip_norm = (self.slip_angle_rad.abs() / max_slip).clamp(0.0, 1.0);
        let handbrake_skid = if handbrake && speed_factor > 0.0 {
            0.35 * speed_factor
        } else { 0.0 };
        let target_skid = (slip_norm * 0.85 + handbrake_skid).clamp(0.0, 1.0);
        let skid_alpha = 1.0 - exp_f64(-10.0 * dt);
        self.skid_intensity_01 =
            (f64::from(self.skid_intensity_01) + (target_skid - f64::from(self.skid_intensity_01)) * skid_alpha)
                .clamp(0.0, 1.0) as f32;
        if !handbrake && self.skid_intensity_01 < 0.005 {
            self.skid_intensity_01 = 0.0;
        }

        self.drifting = self.slip_angle_rad.abs() >= 0.08 || (handbrake && speed_factor >= 0.25);
        self.counter_steering = counter_steering;
        let yaw_rate_scale = if self.drifting {
            1.0 + (cfg.drift_yaw_boost - 1.0) * f64::from(self.skid_intensity_01)
        } else { 1.0 };

        VehicleDriftTelemetry {
            slip_angle_rad: self.slip_angle_rad,
            skid_intensity_01: self.skid_intensity_01,
            lateral_traction: self.lateral_traction,
            drifting: self.drifting,
            counter_steering: self.counter_steering,
            yaw_rate_scale,
            surface: self.surface,
        }
    }
}

/// Tuning parameters for [`VehicleBoostFeelState`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleBoostFeelConfig {
    pub curve: BoostCurveConfig,
    /// Peak speed-proportional FOV kick in degrees (clamped to `0.0..=MAX_BOOST_FOV_KICK_DEG`).
    pub max_fov_kick_deg: f32,
    /// Exponential ramp rate (1/s) for FOV kick transitions.
    pub fov_ramp_rate_per_sec: f64,
    /// Peak trailing camera lag offset (uu) during full afterburner boost.
    pub max_camera_lag_uu: f64,
    /// Exponential ramp rate (1/s) for camera lag offset.
    pub camera_lag_rate_per_sec: f64,
    /// Peak exhaust trail flame length (uu) at full boost and top speed.
    pub max_exhaust_trail_uu: f32,
}

impl Default for VehicleBoostFeelConfig {
    fn default() -> Self {
        Self::for_chassis(VehicleChassisKind::LightRunner)
    }
}

impl VehicleBoostFeelConfig {
    /// Creates chassis-tuned turbo-boost feel parameters (`UNVERIFIED` host stand-in).
    pub const fn for_chassis(chassis: VehicleChassisKind) -> Self {
        match chassis {
            VehicleChassisKind::LightRunner => Self {
                curve: BoostCurveConfig {
                    drain_rate_per_sec: BOOST_DRAIN_RATE_PER_SEC,
                    recharge_delay_sec: BOOST_RECHARGE_DELAY_SEC,
                    burnout_penalty_delay_sec: 0.75,
                    base_recharge_rate_per_sec: BOOST_RECHARGE_RATE_PER_SEC,
                    full_ramp_multiplier: 1.45,
                    min_reengage_fuel: 0.15,
                },
                max_fov_kick_deg: MAX_BOOST_FOV_KICK_DEG,
                fov_ramp_rate_per_sec: 6.5,
                max_camera_lag_uu: DEFAULT_BOOST_CAMERA_LAG_UU,
                camera_lag_rate_per_sec: 5.5,
                max_exhaust_trail_uu: 115.0,
            },
            VehicleChassisKind::BanditTechnical => Self {
                curve: BoostCurveConfig {
                    drain_rate_per_sec: 0.34,
                    recharge_delay_sec: 1.35,
                    burnout_penalty_delay_sec: 0.85,
                    base_recharge_rate_per_sec: 0.24,
                    full_ramp_multiplier: 1.30,
                    min_reengage_fuel: 0.15,
                },
                max_fov_kick_deg: 11.5,
                fov_ramp_rate_per_sec: 5.2,
                max_camera_lag_uu: 40.0,
                camera_lag_rate_per_sec: 4.8,
                max_exhaust_trail_uu: 132.0,
            },
        }
    }
}

/// Finite, `Send + Sync` turbo-boost feel, FOV kick, camera lag, and exhaust trail descriptor
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleBoostFeel {
    pub active: bool,
    pub burned_out: bool,
    pub fuel_01: f32,
    pub recharge_delay_remaining_sec: f32,
    /// Speed-proportional FOV kick target in `0.0..=14.0` degrees.
    pub fov_kick_deg: f32,
    /// Smooth trailing camera lag offset (uu) along `-forward`.
    pub camera_lag_offset_uu: f64,
    /// Turbo exhaust flame intensity in `0.0..=1.0`.
    pub flame_intensity_01: f32,
    /// Exhaust flame/trail visual length in uu.
    pub exhaust_trail_length_uu: f32,
    /// Afterburner tint blend (`0.0` = amber idle glow, `1.0` = hot cyan-white turbo flame).
    pub exhaust_heat_tint_01: f32,
}

/// Stateful turbo-boost cadence, FOV kick, camera lag, and exhaust trail controller wrapping
/// [`BoostCurveState`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleBoostFeelState {
    pub curve: BoostCurveState,
    pub fov_kick_deg: f32,
    pub camera_lag_offset_uu: f64,
    pub flame_intensity_01: f32,
    pub exhaust_heat_tint_01: f32,
}

impl Default for VehicleBoostFeelState {
    fn default() -> Self {
        Self::new()
    }
}

impl VehicleBoostFeelState {
    /// Initializes a full-fuel, idle boost feel controller.
    pub const fn new() -> Self {
        Self {
            curve: BoostCurveState::new(),
            fov_kick_deg: 0.0,
            camera_lag_offset_uu: 0.0,
            flame_intensity_01: 0.0,
            exhaust_heat_tint_01: 0.0,
        }
    }

    /// Initializes boost feel state from an existing [`VehicleInstance`].
    pub fn from_vehicle(vehicle: &VehicleInstance) -> Self {
        Self {
            curve: BoostCurveState::from_vehicle(vehicle),
            fov_kick_deg: 0.0,
            camera_lag_offset_uu: 0.0,
            flame_intensity_01: if vehicle.boost_glow.is_finite() {
                vehicle.boost_glow.clamp(0.0, 1.0)
            } else { 0.0 },
            exhaust_heat_tint_01: 0.0,
        }
    }

    /// Clamps non-finite or out-of-range boost feel fields in place.
    pub fn sanitize(&mut self) {
        self.curve.sanitize();
        self.fov_kick_deg = if self.fov_kick_deg.is_finite() {
            self.fov_kick_deg.clamp(0.0, MAX_BOOST_FOV_KICK_DEG)
        } else { 0.0 };
        self.camera_lag_offset_uu = sanitize_clamped_f64(self.camera_lag_offset_uu, 0.0, 160.0);
        self.flame_intensity_01 = if self.flame_intensity_01.is_finite() {
            self.flame_intensity_01.clamp(0.0, 1.0)
        } else { 0.0 };
        self.exhaust_heat_tint_01 = if self.exhaust_heat_tint_01.is_finite() {
            self.exhaust_heat_tint_01.clamp(0.0, 1.0)
        } else { 0.0 };
    }

    /// Builds a [`VehicleBoostFeel`] descriptor from current state without advancing timers.
    pub fn snapshot(&self, speed_uu: f32, cfg: &VehicleBoostFeelConfig) -> VehicleBoostFeel {
        let spd = if speed_uu.is_finite() && speed_uu > 0.0 {
            speed_uu
        } else { 0.0 };
        let speed_ratio = (spd / 2200.0).clamp(0.0, 1.0);
        let max_trail = if cfg.max_exhaust_trail_uu.is_finite() && cfg.max_exhaust_trail_uu > 0.0 {
            cfg.max_exhaust_trail_uu
        } else { 115.0 };
        let flame = if self.flame_intensity_01.is_finite() {
            self.flame_intensity_01.clamp(0.0, 1.0)
        } else { 0.0 };
        let trail_len = max_trail * flame * (0.45 + 0.55 * speed_ratio);
        let fuel = if self.curve.fuel.is_finite() {
            self.curve.fuel.clamp(0.0, 1.0)
        } else { 0.0 };
        let cooldown = if self.curve.cooldown_remaining_sec.is_finite() {
            self.curve.cooldown_remaining_sec.max(0.0)
        } else { 0.0 };
        let fov_kick = if self.fov_kick_deg.is_finite() {
            self.fov_kick_deg.clamp(0.0, MAX_BOOST_FOV_KICK_DEG)
        } else { 0.0 };
        let cam_lag = if self.camera_lag_offset_uu.is_finite() {
            self.camera_lag_offset_uu.max(0.0)
        } else { 0.0 };
        let heat_tint = if self.exhaust_heat_tint_01.is_finite() {
            self.exhaust_heat_tint_01.clamp(0.0, 1.0)
        } else { 0.0 };
        VehicleBoostFeel {
            active: self.curve.active,
            burned_out: self.curve.burned_out,
            fuel_01: fuel,
            recharge_delay_remaining_sec: cooldown,
            fov_kick_deg: fov_kick,
            camera_lag_offset_uu: cam_lag,
            flame_intensity_01: flame,
            exhaust_trail_length_uu: if trail_len.is_finite() { trail_len.max(0.0) } else { 0.0 },
            exhaust_heat_tint_01: heat_tint,
        }
    }

    /// Advances boost fuel recharge delay/fill, speed-proportional FOV kick (`0.0..=14.0 deg`),
    /// camera lag offset, and exhaust trail descriptor by `dt_sec` (`UNVERIFIED` host stand-in).
    pub fn step(
        &mut self,
        wants_boost: bool,
        speed_uu: f32,
        boost_top_speed_uu: f32,
        dt_sec: f32,
        cfg: &VehicleBoostFeelConfig,
    ) -> VehicleBoostFeel {
        self.sanitize();
        let dt = sanitize_dt(dt_sec);
        let snap = self.curve.step(wants_boost, true, dt_sec, &cfg.curve);
        let spd = if speed_uu.is_finite() && speed_uu > 0.0 { speed_uu } else { 0.0 };
        let top = if boost_top_speed_uu.is_finite() && boost_top_speed_uu > 1.0 {
            boost_top_speed_uu
        } else {
            VehicleChassisKind::LightRunner.boost_speed_uu()
        };
        let speed_ratio = f64::from((spd / top).clamp(0.0, 1.0));

        if dt > 0.0 {
            let max_fov = if cfg.max_fov_kick_deg.is_finite() && cfg.max_fov_kick_deg > 0.0 {
                f64::from(cfg.max_fov_kick_deg.min(MAX_BOOST_FOV_KICK_DEG))
            } else {
                f64::from(MAX_BOOST_FOV_KICK_DEG)
            };
            let target_fov = if snap.active {
                max_fov * (0.25 + 0.75 * speed_ratio)
            } else { 0.0 };
            let fov_rate = if cfg.fov_ramp_rate_per_sec.is_finite() && cfg.fov_ramp_rate_per_sec > 0.0 {
                cfg.fov_ramp_rate_per_sec.min(40.0)
            } else { 6.5 };
            let fov_alpha = 1.0 - exp_f64(-fov_rate * dt);
            self.fov_kick_deg = (f64::from(self.fov_kick_deg)
                + (target_fov - f64::from(self.fov_kick_deg)) * fov_alpha)
                .clamp(0.0, f64::from(MAX_BOOST_FOV_KICK_DEG)) as f32;

            let max_lag = if cfg.max_camera_lag_uu.is_finite() && cfg.max_camera_lag_uu >= 0.0 {
                cfg.max_camera_lag_uu.min(160.0)
            } else {
                DEFAULT_BOOST_CAMERA_LAG_UU
            };
            let target_lag = if snap.active {
                max_lag * (0.35 + 0.65 * speed_ratio)
            } else { 0.0 };
            let lag_rate =
                if cfg.camera_lag_rate_per_sec.is_finite() && cfg.camera_lag_rate_per_sec > 0.0 {
                    cfg.camera_lag_rate_per_sec.min(40.0)
                } else { 5.5 };
            let lag_alpha = 1.0 - exp_f64(-lag_rate * dt);
            self.camera_lag_offset_uu =
                (self.camera_lag_offset_uu + (target_lag - self.camera_lag_offset_uu) * lag_alpha)
                    .clamp(0.0, max_lag);

            let target_flame = if snap.active {
                (0.55 + 0.45 * speed_ratio).clamp(0.0, 1.0)
            } else { 0.0 };
            let flame_alpha = 1.0 - exp_f64(-BOOST_GLOW_RATE_PER_SEC * dt);
            self.flame_intensity_01 = (f64::from(self.flame_intensity_01)
                + (target_flame - f64::from(self.flame_intensity_01)) * flame_alpha)
                .clamp(0.0, 1.0) as f32;

            let target_tint = if snap.active { 1.0 } else { 0.0 };
            let tint_alpha = 1.0 - exp_f64(-9.0 * dt);
            self.exhaust_heat_tint_01 = (f64::from(self.exhaust_heat_tint_01)
                + (target_tint - f64::from(self.exhaust_heat_tint_01)) * tint_alpha)
                .clamp(0.0, 1.0) as f32;
        }

        self.snapshot(spd, cfg)
    }
}

/// Anti-clipping turret pitch elevation and yaw cone limits for a specific chassis + seat role
/// (`UNVERIFIED` in live game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleTurretElevationLimits {
    pub min_pitch_rad: f64,
    pub max_pitch_rad: f64,
    /// `Some(half_cone)` for limited-arc mounts (`coax_mg`), `None` for full `360°` roof turrets.
    pub yaw_half_cone_rad: Option<f64>,
}

impl VehicleTurretElevationLimits {
    /// Returns turret aim clamps matching the chassis and seat so barrels never clip the hull
    /// (`UNVERIFIED` in live game).
    pub const fn for_seat(chassis: VehicleChassisKind, seat: VehicleSeatRole) -> Self {
        match seat {
            VehicleSeatRole::Driver => Self {
                min_pitch_rad: -COOKED_COAX_AIM_LIMIT_RAD,
                max_pitch_rad: COOKED_COAX_AIM_LIMIT_RAD,
                yaw_half_cone_rad: Some(COOKED_COAX_AIM_LIMIT_RAD),
            },
            VehicleSeatRole::Gunner => match chassis {
                VehicleChassisKind::LightRunner => Self {
                    min_pitch_rad: COOKED_RUNNER_TURRET_MIN_PITCH_RAD,
                    max_pitch_rad: COOKED_RUNNER_TURRET_MAX_PITCH_RAD,
                    yaw_half_cone_rad: None,
                },
                VehicleChassisKind::BanditTechnical => Self {
                    min_pitch_rad: TURRET_MIN_PITCH_RAD,
                    max_pitch_rad: TURRET_MAX_PITCH_RAD,
                    yaw_half_cone_rad: None,
                },
            },
            VehicleSeatRole::RearPassengerLeft | VehicleSeatRole::RearPassengerRight => Self {
                min_pitch_rad: TURRET_MIN_PITCH_RAD,
                max_pitch_rad: TURRET_MAX_PITCH_RAD,
                yaw_half_cone_rad: None,
            },
        }
    }

    /// Clamps `(desired_yaw_rad, desired_pitch_rad)` safely inside this mount's envelope.
    pub fn clamp_aim(
        &self,
        chassis_yaw_rad: f64,
        desired_yaw_rad: f64,
        desired_pitch_rad: f64,
    ) -> (f64, f64) {
        let base_yaw = sanitize_angle_rad(chassis_yaw_rad, 0.0);
        let raw_yaw = sanitize_angle_rad(desired_yaw_rad, base_yaw);
        let raw_pitch = if desired_pitch_rad.is_finite() {
            desired_pitch_rad
        } else { 0.0 };
        let clamped_yaw = match self.yaw_half_cone_rad {
            Some(half_cone) if half_cone.is_finite() && half_cone >= 0.0 => {
                let rel = wrap_angle_rad(raw_yaw - base_yaw).clamp(-half_cone, half_cone);
                wrap_angle_rad(base_yaw + rel)
            }
            _ => raw_yaw,
        };
        let min_p = if self.min_pitch_rad.is_finite() {
            self.min_pitch_rad
        } else {
            TURRET_MIN_PITCH_RAD
        };
        let max_p = if self.max_pitch_rad.is_finite() {
            self.max_pitch_rad
        } else {
            TURRET_MAX_PITCH_RAD
        };
        let (lo, hi) = if min_p <= max_p { (min_p, max_p) } else { (max_p, min_p) };
        let clamped_pitch = raw_pitch.clamp(lo, hi);
        (clamped_yaw, clamped_pitch)
    }
}

/// Smooth `[C]` Driver/Gunner seat-switch cooldown and camera blend state (`UNVERIFIED` stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleSeatSwitchState {
    pub active_seat: VehicleSeatRole,
    pub cooldown_remaining_sec: f32,
    pub cooldown_duration_sec: f32,
    /// Seat camera transition progress in `0.0..=1.0` (`1.0` = fully settled in `active_seat`).
    pub transition_progress_01: f32,
    pub swap_count: u64,
}

impl Default for VehicleSeatSwitchState {
    fn default() -> Self {
        Self::new(VehicleSeatRole::Driver)
    }
}

impl VehicleSeatSwitchState {
    /// Creates a settled seat-switch tracker starting in `initial_seat`.
    pub const fn new(initial_seat: VehicleSeatRole) -> Self {
        Self {
            active_seat: initial_seat,
            cooldown_remaining_sec: 0.0,
            cooldown_duration_sec: DEFAULT_SEAT_SWAP_COOLDOWN_SEC,
            transition_progress_01: 1.0,
            swap_count: 0,
        }
    }

    /// True when the seat-swap cooldown has elapsed.
    pub const fn can_swap(&self) -> bool {
        self.cooldown_remaining_sec <= 0.0
    }

    /// Swaps cleanly between `Driver` and `Gunner` if cooldown is ready (`UNVERIFIED` stand-in).
    pub fn try_swap_driver_gunner(&mut self) -> Option<VehicleSeatRole> {
        if !self.can_swap() {
            return None;
        }
        let next = match self.active_seat {
            VehicleSeatRole::Driver => VehicleSeatRole::Gunner,
            _ => VehicleSeatRole::Driver,
        };
        self.active_seat = next;
        let cd = if self.cooldown_duration_sec.is_finite() && self.cooldown_duration_sec > 0.0 {
            self.cooldown_duration_sec
        } else {
            DEFAULT_SEAT_SWAP_COOLDOWN_SEC
        };
        self.cooldown_remaining_sec = cd;
        self.transition_progress_01 = 0.0;
        self.swap_count = self.swap_count.saturating_add(1);
        Some(next)
    }

    /// Advances cooldown timer and seat-camera blend progress by `dt_sec`.
    pub fn step(&mut self, dt_sec: f32) {
        if !self.cooldown_remaining_sec.is_finite() || self.cooldown_remaining_sec < 0.0 {
            self.cooldown_remaining_sec = 0.0;
        }
        if !self.transition_progress_01.is_finite() {
            self.transition_progress_01 = 1.0;
        }
        let dt = sanitize_dt(dt_sec) as f32;
        if dt <= 0.0 {
            return;
        }
        let dur = if self.cooldown_duration_sec.is_finite() && self.cooldown_duration_sec > 0.0 {
            self.cooldown_duration_sec
        } else {
            DEFAULT_SEAT_SWAP_COOLDOWN_SEC
        };
        if self.cooldown_remaining_sec > 0.0 {
            self.cooldown_remaining_sec = (self.cooldown_remaining_sec - dt).max(0.0);
        }
        self.transition_progress_01 = (self.transition_progress_01 + dt / dur).clamp(0.0, 1.0);
    }
}

/// Standalone rocket/MG turret barrel heat buildup & cooldown helper (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleTurretHeatState {
    /// Normalized barrel heat in `0.0..=1.0`.
    pub heat_01: f32,
    pub heat_per_shot: f32,
    pub cool_rate_per_sec: f32,
    pub overheat_reset_threshold: f32,
    pub overheated: bool,
}

impl Default for VehicleTurretHeatState {
    fn default() -> Self {
        Self::for_turret(VehicleTurretKind::MachineGun)
    }
}

impl VehicleTurretHeatState {
    /// Initializes barrel heat tuning for a mounted turret kind (`UNVERIFIED` host stand-in).
    pub const fn for_turret(turret: VehicleTurretKind) -> Self {
        let heat_per_shot = match turret {
            VehicleTurretKind::MachineGun => DEFAULT_TURRET_HEAT_PER_SHOT_MG,
            VehicleTurretKind::RocketLauncher => DEFAULT_TURRET_HEAT_PER_SHOT_ROCKET,
            VehicleTurretKind::SawbladeLauncher => 0.18,
            VehicleTurretKind::BarrelCatapult => 0.28,
        };
        Self {
            heat_01: 0.0,
            heat_per_shot,
            cool_rate_per_sec: DEFAULT_TURRET_COOL_RATE_PER_SEC,
            overheat_reset_threshold: DEFAULT_TURRET_OVERHEAT_RESET_THRESHOLD,
            overheated: false,
        }
    }

    /// True when the turret barrel is not locked out by overheat.
    pub const fn can_fire(&self) -> bool {
        !self.overheated
    }

    /// Registers one fired shot and adds barrel heat; returns `false` if already overheated.
    pub fn register_shot(&mut self) -> bool {
        if !self.heat_01.is_finite() {
            self.heat_01 = 0.0;
        }
        if self.overheated {
            return false;
        }
        let delta = if self.heat_per_shot.is_finite() && self.heat_per_shot > 0.0 {
            self.heat_per_shot
        } else {
            DEFAULT_TURRET_HEAT_PER_SHOT_MG
        };
        self.heat_01 = (self.heat_01 + delta).clamp(0.0, 1.0);
        if self.heat_01 >= 1.0 {
            self.overheated = true;
        }
        true
    }

    /// Cools barrel heat over `dt_sec` and clears overheat lockout below threshold.
    pub fn step(&mut self, dt_sec: f32) {
        let dt = sanitize_dt(dt_sec) as f32;
        if dt <= 0.0 {
            return;
        }
        if !self.heat_01.is_finite() {
            self.heat_01 = 0.0;
            self.overheated = false;
            return;
        }
        let cool = if self.cool_rate_per_sec.is_finite() && self.cool_rate_per_sec > 0.0 {
            self.cool_rate_per_sec
        } else {
            DEFAULT_TURRET_COOL_RATE_PER_SEC
        };
        let reset = if self.overheat_reset_threshold.is_finite() {
            self.overheat_reset_threshold.clamp(0.0, 0.95)
        } else {
            DEFAULT_TURRET_OVERHEAT_RESET_THRESHOLD
        };
        self.heat_01 = (self.heat_01 - cool * dt).clamp(0.0, 1.0);
        if self.overheated && self.heat_01 <= reset {
            self.overheated = false;
        }
    }
}

/// Result of a seat-clamped predictive turret lead query wrapping [`compute_turret_lead_point`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleTurretLeadSolution {
    pub aim_point: [f64; 3],
    pub aim_yaw_rad: f64,
    pub aim_pitch_rad: f64,
    pub time_of_flight_sec: f64,
    pub was_clamped: bool,
}

/// Computes a predictive turret lead solution and clamps resulting aim angles against `limits`
/// so barrels never clip the vehicle chassis (`UNVERIFIED` host stand-in).
pub fn turret_lead_solution(
    shooter_pos: [f64; 3],
    target_pos: [f64; 3],
    target_vel: [f64; 3],
    projectile_speed_uu: f64,
    chassis_yaw_rad: f64,
    limits: VehicleTurretElevationLimits,
    max_lead_time_sec: f64,
) -> VehicleTurretLeadSolution {
    let lead = compute_turret_lead_point(
        shooter_pos,
        target_pos,
        target_vel,
        projectile_speed_uu,
        max_lead_time_sec,
    );
    let safe_shooter = sanitize_vec3_f64(shooter_pos, [0.0, 0.0, 0.0]);
    let dx = lead[0] - safe_shooter[0];
    let dy = lead[1] - safe_shooter[1];
    let dz = lead[2] - safe_shooter[2];
    let planar = sqrt_f64(dx * dx + dy * dy);
    let raw_yaw = if planar > 1e-6 {
        atan2_f64(dy, dx)
    } else {
        sanitize_angle_rad(chassis_yaw_rad, 0.0)
    };
    let raw_pitch = if planar > 1e-6 || dz.abs() > 1e-6 {
        atan2_f64(dz, planar.max(1e-6))
    } else { 0.0 };
    let (clamped_yaw, clamped_pitch) = limits.clamp_aim(chassis_yaw_rad, raw_yaw, raw_pitch);
    let was_clamped =
        wrap_angle_rad(clamped_yaw - raw_yaw).abs() > 1e-6 || (clamped_pitch - raw_pitch).abs() > 1e-6;
    let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
    let tof = if projectile_speed_uu.is_finite() && projectile_speed_uu > 1e-3 {
        let raw_t = dist / projectile_speed_uu;
        if raw_t.is_finite() && raw_t >= 0.0 { raw_t } else { 0.0 }
    } else { 0.0 };
    VehicleTurretLeadSolution {
        aim_point: lead,
        aim_yaw_rad: clamped_yaw,
        aim_pitch_rad: clamped_pitch,
        time_of_flight_sec: tof,
        was_clamped,
    }
}

/// High-level low-HP chassis damage band (`Healthy`, `Smoking <= 50%`, `Burning <= 20%`,
/// `CriticalEject`; `UNVERIFIED` host stand-in complementing cooked [`VehicleDamageStage`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VehicleChassisDamageState {
    #[default]
    Healthy,
    /// Health `<= 50%` and `> 20%`.
    Smoking,
    /// Health `<= 20%` and `> 5%`.
    Burning,
    /// Health `<= 5%` or vehicle destroyed — eject immediately!
    CriticalEject,
}

impl VehicleChassisDamageState {
    /// Classifies a normalized health fraction (`0.0..=1.0`) and destroyed flag into a chassis
    /// damage state (`UNVERIFIED` host stand-in).
    pub fn from_health_fraction(health_fraction: f32, destroyed: bool) -> Self {
        if destroyed || !health_fraction.is_finite() || health_fraction <= 0.0 {
            return Self::CriticalEject;
        }
        let frac = health_fraction.clamp(0.0, 1.0);
        if frac <= CHASSIS_CRITICAL_EJECT_THRESHOLD {
            Self::CriticalEject
        } else if frac <= CHASSIS_BURNING_THRESHOLD {
            Self::Burning
        } else if frac <= CHASSIS_SMOKING_THRESHOLD {
            Self::Smoking
        } else {
            Self::Healthy
        }
    }

    /// Smoke VFX intensity in `0.0..=1.0` for `health_fraction` (`UNVERIFIED`).
    pub fn smoke_intensity_01(health_fraction: f32) -> f32 {
        let frac = if health_fraction.is_finite() {
            health_fraction.clamp(0.0, 1.0)
        } else { 0.0 };
        if frac > CHASSIS_SMOKING_THRESHOLD { 0.0 } else {
            ((CHASSIS_SMOKING_THRESHOLD - frac) / CHASSIS_SMOKING_THRESHOLD).clamp(0.0, 1.0)
        }
    }

    /// Fire VFX intensity in `0.0..=1.0` for `health_fraction` (`UNVERIFIED`).
    pub fn fire_intensity_01(health_fraction: f32) -> f32 {
        let frac = if health_fraction.is_finite() {
            health_fraction.clamp(0.0, 1.0)
        } else { 0.0 };
        if frac > CHASSIS_BURNING_THRESHOLD { 0.0 } else {
            ((CHASSIS_BURNING_THRESHOLD - frac) / CHASSIS_BURNING_THRESHOLD).clamp(0.0, 1.0)
        }
    }

    /// True when the HUD should prompt urgent eject (`CriticalEject`).
    pub const fn should_warn_eject(self) -> bool {
        matches!(self, Self::CriticalEject)
    }

    /// Human-readable label for diagnostics and telemetry.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Healthy => "Healthy",
            Self::Smoking => "Smoking",
            Self::Burning => "Burning",
            Self::CriticalEject => "CriticalEject",
        }
    }
}

/// Finite, `Send + Sync` result of a speed-threshold roadkill splatter evaluation (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleRoadkillResult {
    /// True when planar speed met or exceeded the requested impact threshold.
    pub triggered: bool,
    /// True when planar speed met or exceeded [`ROADKILL_SPLATTER_SPEED_THRESHOLD_UU`] for bonus
    /// splatter damage, upward launch, and hitstop.
    pub splatter: bool,
    /// Evaluated planar speed in uu/s.
    pub impact_speed_uu_s: f32,
    /// Computed ramming damage (`0.0` when `triggered == false`).
    pub damage: f32,
    /// World-space knockback velocity impulse `[kx, ky, kz]` in uu/s.
    pub knockback_impulse_uu: [f64; 3],
    /// Recommended brief impact hitstop duration in seconds (`UNVERIFIED`).
    pub hitstop_sec: f32,
    /// Recommended camera impact shake intensity in `0.0..=1.0` (`UNVERIFIED`).
    pub camera_shake_01: f32,
}

/// Evaluates speed-threshold roadkill impact damage, impulse, and high-speed bonus splatter flag
/// (`UNVERIFIED` host stand-in).
pub fn evaluate_roadkill_splatter(
    chassis: VehicleChassisKind,
    level: u8,
    velocity_uu: [f64; 3],
    vehicle_yaw_rad: f64,
    target_offset_uu: [f64; 3],
    speed_threshold_uu_s: f32,
) -> VehicleRoadkillResult {
    let safe_vel = sanitize_vec3_f64(velocity_uu, [0.0, 0.0, 0.0]);
    let safe_yaw = sanitize_angle_rad(vehicle_yaw_rad, 0.0);
    let safe_off = sanitize_vec3_f64(target_offset_uu, [1.0, 0.0, 0.0]);
    let threshold = if speed_threshold_uu_s.is_finite() && speed_threshold_uu_s > 0.0 {
        speed_threshold_uu_s
    } else {
        RAM_IMPACT_MIN_SPEED_UU
    };
    let abs_max = safe_vel[0].abs().max(safe_vel[1].abs());
    let speed_f64 = if abs_max > 0.0 {
        let sx = safe_vel[0] / abs_max;
        let sy = safe_vel[1] / abs_max;
        let mag = abs_max * sqrt_f64(sx * sx + sy * sy);
        if mag.is_finite() {
            mag.min(MAX_VEHICLE_PLANAR_SPEED_UU)
        } else {
            MAX_VEHICLE_PLANAR_SPEED_UU
        }
    } else { 0.0 };
    let speed_uu_s = speed_f64 as f32;
    if !speed_uu_s.is_finite() || speed_uu_s < threshold {
        return VehicleRoadkillResult {
            impact_speed_uu_s: if speed_uu_s.is_finite() { speed_uu_s.max(0.0) } else { 0.0 },
            ..VehicleRoadkillResult::default()
        };
    }

    let splatter_threshold = ROADKILL_SPLATTER_SPEED_THRESHOLD_UU.max(threshold);
    let splatter = speed_uu_s >= splatter_threshold;
    let excess = speed_uu_s - threshold;
    let span = (chassis.top_speed_uu() - threshold).max(1.0);
    let speed_ratio = (excess / span).max(0.10);
    let mass_mult = chassis.ram_damage_mult();
    let splatter_mult = if splatter {
        ROADKILL_SPLATTER_DAMAGE_BONUS_MULT
    } else { 1.0 };
    let damage = RAM_DAMAGE_BASE_AT_TOP_SPEED * speed_ratio * mass_mult * level_scale(level) * splatter_mult;

    let fwd = [cos_f64(safe_yaw), sin_f64(safe_yaw)];
    let motion_dir = if abs_max > 1e-3 {
        let raw_len = abs_max * sqrt_f64((safe_vel[0] / abs_max) * (safe_vel[0] / abs_max) + (safe_vel[1] / abs_max) * (safe_vel[1] / abs_max));
        if raw_len.is_finite() && raw_len > 1e-3 {
            [safe_vel[0] / raw_len, safe_vel[1] / raw_len]
        } else {
            fwd
        }
    } else {
        fwd
    };
    let off_len = sqrt_f64(safe_off[0] * safe_off[0] + safe_off[1] * safe_off[1]);
    let radial = if off_len.is_finite() && off_len > 1e-3 {
        [safe_off[0] / off_len, safe_off[1] / off_len]
    } else {
        motion_dir
    };
    let bx = motion_dir[0] * 0.72 + radial[0] * 0.28;
    let by = motion_dir[1] * 0.72 + radial[1] * 0.28;
    let bl = sqrt_f64(bx * bx + by * by);
    let dir = if bl.is_finite() && bl > 1e-6 { [bx / bl, by / bl] } else { motion_dir };

    let kb_horiz = RAM_KNOCKBACK_BASE_UU_S
        * (0.50 + 0.85 * f64::from(speed_ratio).min(2.0))
        * f64::from(mass_mult)
        * if splatter { 1.35 } else { 1.0 };
    let kb_up = RAM_KNOCKBACK_UP_UU_S
        * (0.55 + 0.55 * f64::from(speed_ratio).min(1.5))
        + if splatter { ROADKILL_SPLATTER_EXTRA_UP_UU_S } else { 0.0 };
    let hitstop_sec = if splatter { 0.045 } else { 0.018 };
    let camera_shake_01 = if splatter {
        (0.55 + 0.35 * speed_ratio.min(1.0)).clamp(0.0, 1.0)
    } else {
        (0.18 + 0.32 * speed_ratio.min(1.0)).clamp(0.0, 1.0)
    };

    VehicleRoadkillResult {
        triggered: true,
        splatter,
        impact_speed_uu_s: speed_uu_s,
        damage: if damage.is_finite() { damage.max(0.0) } else { 0.0 },
        knockback_impulse_uu: sanitize_vec3_f64([dir[0] * kb_horiz, dir[1] * kb_horiz, kb_up], [0.0; 3]),
        hitstop_sec,
        camera_shake_01,
    }
}

/// Unified, `Send + Sync` driving feel telemetry snapshot covering suspension, drift, turbo-boost,
/// seat role, and low-HP chassis damage states (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleChassisTelemetry {
    pub damage_state: VehicleChassisDamageState,
    pub health_fraction: f32,
    pub smoke_intensity_01: f32,
    pub fire_intensity_01: f32,
    pub eject_warning: bool,
    pub speed_uu_s: f32,
    pub speed_kmh: f32,
    pub active_seat: Option<VehicleSeatRole>,
    pub suspension: VehicleSuspensionTelemetry,
    pub drift: VehicleDriftTelemetry,
    pub boost_feel: VehicleBoostFeel,
}

impl VehicleInstance {
    /// Returns this vehicle's Wave 21B chassis damage state (`Healthy`, `Smoking <= 50%`,
    /// `Burning <= 20%`, `CriticalEject`; `UNVERIFIED` host stand-in).
    pub fn chassis_damage_state(&self) -> VehicleChassisDamageState {
        VehicleChassisDamageState::from_health_fraction(self.health_fraction(), self.destroyed)
    }

    /// Evaluates speed-threshold roadkill splatter for this vehicle against `target_pos`
    /// (`UNVERIFIED` host stand-in).
    pub fn evaluate_roadkill_splatter_against(
        &self,
        target_pos: [f64; 3],
        speed_threshold_uu_s: f32,
    ) -> VehicleRoadkillResult {
        if self.destroyed || !is_finite_vec3(target_pos) {
            return VehicleRoadkillResult::default();
        }
        let safe_pos = sanitize_vec3_f64(self.position, [0.0, 0.0, 0.0]);
        let offset = [
            target_pos[0] - safe_pos[0],
            target_pos[1] - safe_pos[1],
            target_pos[2] - safe_pos[2],
        ];
        evaluate_roadkill_splatter(
            self.chassis,
            self.level,
            self.velocity,
            self.yaw_rad,
            offset,
            speed_threshold_uu_s,
        )
    }

    /// Swaps between `Driver` and `Gunner` seats while enforcing `state`'s cooldown (`[C]`;
    /// `UNVERIFIED` host stand-in).
    pub fn swap_driver_gunner_with_cooldown(
        &mut self,
        state: &mut VehicleSeatSwitchState,
    ) -> Option<VehicleSeatRole> {
        if self.destroyed || !self.driver_seated || self.seat_swap_disabled || !state.can_swap() {
            return None;
        }
        let next = self.swap_driver_gunner()?;
        state.active_seat = next;
        let cd = if state.cooldown_duration_sec.is_finite() && state.cooldown_duration_sec > 0.0 {
            state.cooldown_duration_sec
        } else {
            DEFAULT_SEAT_SWAP_COOLDOWN_SEC
        };
        state.cooldown_remaining_sec = cd;
        state.transition_progress_01 = 0.0;
        state.swap_count = state.swap_count.saturating_add(1);
        Some(next)
    }

    /// Computes a seat-clamped predictive turret lead solution from this vehicle's turret pivot
    /// (`UNVERIFIED` host stand-in).
    pub fn compute_seat_turret_lead(
        &self,
        seat: VehicleSeatRole,
        target_pos: [f64; 3],
        target_vel: [f64; 3],
    ) -> VehicleTurretLeadSolution {
        let muzzle = self.turret_muzzle_pose();
        let proj_speed = f64::from(match seat {
            VehicleSeatRole::Driver => VehicleTurretKind::cooked_driver_coax_spec().projectile_speed_uu,
            _ => self.turret.projectile_speed_uu(),
        });
        let limits = VehicleTurretElevationLimits::for_seat(self.chassis, seat);
        turret_lead_solution(
            muzzle.pivot_pos,
            target_pos,
            target_vel,
            proj_speed,
            self.yaw_rad,
            limits,
            BANDIT_TECH_DEFAULT_MAX_LEAD_TIME_SEC,
        )
    }

    /// Packages a unified `Send + Sync` [`VehicleChassisTelemetry`] snapshot (`UNVERIFIED`).
    pub fn build_chassis_telemetry(
        &self,
        suspension: VehicleSuspensionTelemetry,
        drift: VehicleDriftTelemetry,
        boost_feel: VehicleBoostFeel,
    ) -> VehicleChassisTelemetry {
        let health_fraction = self.health_fraction();
        let damage_state =
            VehicleChassisDamageState::from_health_fraction(health_fraction, self.destroyed);
        let speed_uu_s = if !self.destroyed && self.speed_uu.is_finite() && self.speed_uu > 0.0 {
            self.speed_uu
        } else { 0.0 };
        VehicleChassisTelemetry {
            damage_state,
            health_fraction,
            smoke_intensity_01: VehicleChassisDamageState::smoke_intensity_01(health_fraction),
            fire_intensity_01: VehicleChassisDamageState::fire_intensity_01(health_fraction),
            eject_warning: damage_state.should_warn_eject(),
            speed_uu_s,
            speed_kmh: speed_uu_s * UU_PER_SEC_TO_KMH,
            active_seat: self.active_seat(),
            suspension,
            drift,
            boost_feel,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec3_len(v: [f32; 3]) -> f64 {
        let x = f64::from(v[0]);
        let y = f64::from(v[1]);
        let z = f64::from(v[2]);
        sqrt_f64(x * x + y * y + z * z)
    }

    #[test]
    fn chassis_archetype_specs_match_outrunner_and_technical_roles() {
        assert_eq!(VehicleChassisKind::LightRunner.base_health(), 600.0);
        assert_eq!(VehicleChassisKind::LightRunner.top_speed_uu(), 1450.0);
        assert_eq!(VehicleChassisKind::LightRunner.boost_speed_uu(), 2150.0);

        assert_eq!(VehicleChassisKind::BanditTechnical.base_health(), 900.0);
        assert_eq!(VehicleChassisKind::BanditTechnical.top_speed_uu(), 1220.0);
        assert_eq!(VehicleChassisKind::BanditTechnical.boost_speed_uu(), 1850.0);

        assert!(
            VehicleChassisKind::LightRunner.top_speed_uu()
                > VehicleChassisKind::BanditTechnical.top_speed_uu()
        );
        assert!(
            VehicleChassisKind::BanditTechnical.base_health()
                > VehicleChassisKind::LightRunner.base_health()
        );
        assert!(
            VehicleChassisKind::LightRunner.health_at_level(10)
                > VehicleChassisKind::LightRunner.health_at_level(1)
        );
        assert_eq!(VEHICLE_SKIN_PRESETS.len(), 4);
        assert_eq!(skin_preset(0).label, "Default Rust");
        assert_eq!(skin_preset(4).label, "Default Rust");
    }

    #[test]
    fn outrunner_and_technical_accelerate_to_respective_top_speeds() {
        let mut runner = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            1,
            [0.0, 0.0, 0.0],
            0.0,
        );
        let mut tech = VehicleInstance::new(
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::SawbladeLauncher,
            1,
            1,
            [0.0, 0.0, 0.0],
            0.0,
        );
        assert!(runner.enter_driver());
        assert!(tech.enter_driver());

        let gas = VehicleControlInput {
            throttle: 1.0,
            ..VehicleControlInput::default()
        };
        for _ in 0..180 {
            let _ = runner.step(gas, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
            let _ = tech.step(gas, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }

        assert!(
            (runner.speed_uu - VehicleChassisKind::LightRunner.top_speed_uu()).abs() < 5.0,
            "runner speed={}",
            runner.speed_uu
        );
        assert!(
            (tech.speed_uu - VehicleChassisKind::BanditTechnical.top_speed_uu()).abs() < 5.0,
            "tech speed={}",
            tech.speed_uu
        );
        assert!(runner.position[0] > tech.position[0]);
        assert!(runner.wheel_spin_rad.is_finite());
    }

    #[test]
    fn steering_and_handbrake_drift_increase_yaw_and_lateral_slip() {
        let mut normal = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            1,
            [0.0, 0.0, 0.0],
            0.0,
        );
        let mut drifter = normal.clone();
        assert!(normal.enter_driver());
        assert!(drifter.enter_driver());

        // Accelerate both vehicles to cruising speed first.
        let gas = VehicleControlInput {
            throttle: 1.0,
            ..VehicleControlInput::default()
        };
        for _ in 0..60 {
            normal.step(gas, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
            drifter.step(gas, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }

        let turn_normal = VehicleControlInput {
            throttle: 1.0,
            steer: 1.0,
            handbrake: false,
            ..VehicleControlInput::default()
        };
        let turn_drift = VehicleControlInput {
            throttle: 1.0,
            steer: 1.0,
            handbrake: true,
            ..VehicleControlInput::default()
        };
        for _ in 0..18 {
            normal.step(turn_normal, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
            drifter.step(turn_drift, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }

        // Steering right (+1) turns toward +Y (positive yaw in UE3 left-handed frame).
        assert!(normal.yaw_rad > 0.25, "normal yaw={}", normal.yaw_rad);
        assert!(
            drifter.yaw_rad > normal.yaw_rad,
            "handbrake should tighten yaw turn-in: drift={} normal={}",
            drifter.yaw_rad,
            normal.yaw_rad
        );

        let lateral_slip = |v: &VehicleInstance| -> f64 {
            let rx = -sin_f64(v.yaw_rad);
            let ry = cos_f64(v.yaw_rad);
            (v.velocity[0] * rx + v.velocity[1] * ry).abs()
        };
        assert!(
            lateral_slip(&drifter) > lateral_slip(&normal),
            "handbrake should sustain larger lateral drift velocity: drift={} normal={}",
            lateral_slip(&drifter),
            lateral_slip(&normal)
        );
    }

    #[test]
    fn boost_exceeds_top_speed_drains_fuel_and_recharges_after_delay() {
        let mut runner = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            1,
            [0.0, 0.0, 0.0],
            0.0,
        );
        assert!(runner.enter_driver());

        let boost_in = VehicleControlInput {
            throttle: 1.0,
            boost: true,
            ..VehicleControlInput::default()
        };
        let mut saw_boost_active = false;
        for _ in 0..90 {
            let rep = runner.step(boost_in, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
            saw_boost_active |= rep.boost_active;
        }
        assert!(saw_boost_active);
        assert!(
            runner.speed_uu > VehicleChassisKind::LightRunner.top_speed_uu() + 200.0,
            "boost should exceed normal top speed: {}",
            runner.speed_uu
        );
        assert!(runner.speed_uu <= VehicleChassisKind::LightRunner.boost_speed_uu() + 1.0);
        let fuel_after_boost = runner.boost_fuel;
        assert!(fuel_after_boost < 0.5, "fuel should drain: {}", fuel_after_boost);
        assert!(runner.boost_glow > 0.5);

        // Release boost: fuel stays flat during recharge delay, then smoothly recharges to 1.0.
        let cruise = VehicleControlInput {
            throttle: 1.0,
            boost: false,
            ..VehicleControlInput::default()
        };
        for _ in 0..30 {
            let rep = runner.step(cruise, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
            assert!(!rep.boost_active);
        }
        assert!(
            (runner.boost_fuel - fuel_after_boost).abs() < 1e-4,
            "fuel should wait for recharge delay before climbing"
        );

        for _ in 0..240 {
            let _ = runner.step(cruise, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }
        assert!(
            runner.boost_fuel > fuel_after_boost + 0.3,
            "fuel should recharge after delay: {}",
            runner.boost_fuel
        );
        assert!(
            (runner.speed_uu - VehicleChassisKind::LightRunner.top_speed_uu()).abs() < 10.0,
            "overspeed should decay back toward normal top speed: {}",
            runner.speed_uu
        );
    }

    #[test]
    fn ground_snapping_airborne_fall_and_slope_alignment() {
        let mut v = VehicleInstance::new(
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::SawbladeLauncher,
            2,
            1,
            [0.0, 0.0, 180.0],
            0.0,
        );
        assert!(v.enter_driver());

        // Falling onto ground_z = 20.0 on an uphill +X slope (normal tilted toward -X) + right bank.
        let uphill_normal = [-0.35, 0.20, 0.915];
        for _ in 0..120 {
            v.step(
                VehicleControlInput::default(),
                Some(20.0),
                Some(uphill_normal),
                1.0 / 60.0,
            );
        }
        assert!((v.position[2] - 20.0).abs() < 1e-3, "z={}", v.position[2]);
        assert!(v.velocity[2].abs() < 1e-3);
        // Uphill in +X tilts nose up (positive pitch); normal leaning +Y banks right down (positive roll).
        assert!(v.pitch_rad > 0.30, "pitch={}", v.pitch_rad);
        assert!(v.roll_rad > 0.15, "roll={}", v.roll_rad);
    }

    #[test]
    fn turret_cadence_direction_normalization_and_ram_damage_scaling() {
        let mut mg = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            5,
            [10.0, 20.0, 0.0],
            0.0,
        );
        let mut rocket = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::RocketLauncher,
            0,
            5,
            [10.0, 20.0, 0.0],
            0.0,
        );
        let mut saw = VehicleInstance::new(
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::SawbladeLauncher,
            0,
            5,
            [10.0, 20.0, 0.0],
            0.0,
        );
        mg.enter_driver();
        rocket.enter_driver();
        saw.enter_driver();

        let fire_input = VehicleControlInput {
            fire_turret: true,
            turret_yaw_rad: 0.7,
            turret_pitch_rad: 0.2,
            ..VehicleControlInput::default()
        };

        let mut mg_shots = Vec::new();
        let mut rocket_shots = Vec::new();
        let mut saw_shots = Vec::new();

        // Simulate 2.0 seconds of continuous fire.
        for _ in 0..120 {
            mg_shots.extend(mg.step(fire_input, Some(0.0), None, 1.0 / 60.0).shots_fired);
            rocket_shots.extend(
                rocket
                    .step(fire_input, Some(0.0), None, 1.0 / 60.0)
                    .shots_fired,
            );
            saw_shots.extend(saw.step(fire_input, Some(0.0), None, 1.0 / 60.0).shots_fired);
        }

        assert!(
            mg_shots.len() > saw_shots.len() && saw_shots.len() >= rocket_shots.len(),
            "cadence mismatch: mg={} saw={} rocket={}",
            mg_shots.len(),
            saw_shots.len(),
            rocket_shots.len()
        );
        assert!(mg_shots.len() >= 15);
        assert!(rocket_shots.len() >= 2);
        assert!(saw_shots.len() >= 2);

        for shot in mg_shots.iter().chain(&rocket_shots).chain(&saw_shots) {
            let len = vec3_len(shot.direction);
            assert!((len - 1.0).abs() < 1e-4, "shot dir not unit length: {}", len);
            assert!(shot.damage > 0.0 && shot.speed_uu > 0.0);
        }
        assert_eq!(mg_shots[0].explosive_radius_uu, 0.0);
        assert!(rocket_shots[0].explosive_radius_uu > saw_shots[0].explosive_radius_uu);
        assert!(saw_shots[0].explosive_radius_uu > 0.0);

        // Roadkill ram damage: 0 at low speed, scales proportionally above threshold & higher on Technical.
        mg.speed_uu = RAM_DAMAGE_MIN_SPEED_UU - 10.0;
        assert_eq!(mg.ram_damage_at_current_speed(), 0.0);
        mg.speed_uu = 900.0;
        let low_ram = mg.ram_damage_at_current_speed();
        mg.speed_uu = 1800.0;
        let high_ram = mg.ram_damage_at_current_speed();
        assert!(low_ram > 0.0 && high_ram > low_ram * 2.0);
        saw.speed_uu = 1220.0;
        mg.speed_uu = 1450.0;
        assert!(
            saw.ram_damage_at_current_speed() > mg.ram_damage_at_current_speed(),
            "heavier BanditTechnical should deal higher ram damage at top speed"
        );
    }

    #[test]
    fn enter_exit_dismount_chase_camera_and_destruction() {
        let yaw = FRAC_PI_2; // Facing +Y; driver-side left is +X.
        let mut v = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            3,
            1,
            [100.0, 200.0, 10.0],
            yaw,
        );
        assert!(v.enter_driver());
        assert!(!v.enter_driver(), "cannot double-enter an occupied vehicle");

        let (cam_pos, cam_yaw, cam_pitch) = v.chase_camera_pose(yaw, -0.15);
        assert!((cam_yaw - yaw).abs() < 1e-6);
        assert!((cam_pitch - (-0.15)).abs() < 1e-6);
        // Trailing behind +Y means camera Y is well behind vehicle Y (200.0).
        assert!(cam_pos[1] < v.position[1] - 300.0, "cam_pos={:?}", cam_pos);
        assert!(cam_pos[2] >= v.position[2] + CHASE_CAM_MIN_Z_CLEARANCE_UU);

        let dismount = v.exit_driver();
        assert!(!v.driver_seated);
        let dx = dismount[0] - v.position[0];
        let dy = dismount[1] - v.position[1];
        let fwd_dot = dx * cos_f64(yaw) + dy * sin_f64(yaw);
        let side_dist = sqrt_f64(dx * dx + dy * dy);
        assert!(fwd_dot.abs() < 1e-6, "dismount must be perpendicular to yaw");
        assert!(
            side_dist > f64::from(v.chassis.half_extents_uu()[1]),
            "dismount must clear hull width"
        );

        // Damage & destruction ejects driver and blocks re-entry.
        assert!(v.enter_driver());
        assert!(!v.apply_damage(100.0));
        assert!(!v.destroyed);
        assert!(v.apply_damage(1000.0));
        assert!(v.destroyed);
        assert!(!v.driver_seated);
        assert!(!v.enter_driver());
        let rep = v.step(VehicleControlInput::default(), Some(10.0), None, 1.0 / 60.0);
        assert!(rep.destroyed_this_tick);
        assert_eq!(v.ram_damage_at_current_speed(), 0.0);
        let rep2 = v.step(VehicleControlInput::default(), Some(10.0), None, 1.0 / 60.0);
        assert!(!rep2.destroyed_this_tick);
    }

    #[test]
    fn catch_a_ride_kiosk_deployment_two_vehicle_cap_and_map_gating() {
        // Vehicle-free hub (e.g. Sanctuary): zero stations, cannot deploy.
        let mut hub = VehicleWorldManager::for_map("Sanctuary", false);
        assert!(!hub.supports_vehicles);
        assert!(hub.stations.is_empty());
        assert_eq!(hub.nearest_station_in_range([0.0, 0.0, 0.0]), None);
        assert_eq!(
            hub.deploy_vehicle(
                0,
                VehicleChassisKind::LightRunner,
                VehicleTurretKind::MachineGun,
                0,
                1,
            ),
            None
        );

        // Vehicle-enabled map (e.g. Three Horns - Divide).
        let mut mgr = VehicleWorldManager::for_map("ThreeHornsDivide", true);
        assert!(mgr.supports_vehicles);
        assert_eq!(mgr.stations.len(), 1);
        let station_pos = mgr.stations[0].position;
        assert_eq!(mgr.nearest_station_in_range(station_pos), Some(0));
        assert_eq!(
            mgr.nearest_station_in_range([station_pos[0] + 10_000.0, 0.0, 0.0]),
            None
        );

        // Cycle kiosk selections & verify chassis-turret pairing.
        mgr.menu.open_at(0);
        assert!(mgr.menu.open);
        mgr.menu.cycle_chassis();
        assert_eq!(mgr.menu.selected_chassis, VehicleChassisKind::BanditTechnical);
        assert_eq!(mgr.menu.selected_turret, VehicleTurretKind::SawbladeLauncher);
        mgr.menu.cycle_turret();
        assert_eq!(mgr.menu.selected_turret, VehicleTurretKind::MachineGun);
        mgr.menu.cycle_skin();
        assert_eq!(mgr.menu.selected_skin().label, "Cobalt Digi");

        // Deploy 3 vehicles -> capped at MAX_DEPLOYED_VEHICLES = 2, oldest evicted.
        let idx0 = mgr
            .deploy_vehicle(
                0,
                VehicleChassisKind::LightRunner,
                VehicleTurretKind::MachineGun,
                0,
                1,
            )
            .expect("deploy 1");
        assert_eq!(idx0, 0);
        let idx1 = mgr
            .deploy_vehicle(
                0,
                VehicleChassisKind::BanditTechnical,
                VehicleTurretKind::SawbladeLauncher,
                2,
                1,
            )
            .expect("deploy 2");
        assert_eq!(idx1, 1);
        assert_eq!(mgr.vehicles.len(), 2);

        // Enter vehicle 1 (Bandit Technical), then deploy a 3rd vehicle: vehicle 0 is evicted
        // and active_vehicle_idx shifts cleanly from 1 to 0!
        let enter_pos = mgr.vehicles[1].position;
        // Move vehicle 0 away so toggle_enter_exit picks vehicle 1 unambiguously.
        mgr.vehicles[0].position = [5000.0, 0.0, 0.0];
        assert_eq!(
            mgr.toggle_enter_exit(enter_pos),
            Some(VehicleSeatTransition::Entered(1))
        );
        assert!(mgr.is_driving());

        let idx2 = mgr
            .deploy_vehicle(
                0,
                VehicleChassisKind::LightRunner,
                VehicleTurretKind::RocketLauncher,
                3,
                5,
            )
            .expect("deploy 3");
        assert_eq!(mgr.vehicles.len(), MAX_DEPLOYED_VEHICLES);
        assert_eq!(idx2, 1);
        assert_eq!(mgr.active_vehicle_idx, Some(0));
        assert_eq!(
            mgr.active_vehicle().unwrap().chassis,
            VehicleChassisKind::BanditTechnical
        );
        assert_eq!(mgr.vehicles[1].turret, VehicleTurretKind::RocketLauncher);

        // Render proxies match deployed vehicles.
        let proxies = mgr.render_proxies();
        assert_eq!(proxies.len(), 2);
        assert_eq!(proxies[1].primary_rgb, skin_preset(3).primary);

        // Exit vehicle cleanly.
        let exited = mgr.toggle_enter_exit([0.0, 0.0, 0.0]);
        assert!(matches!(exited, Some(VehicleSeatTransition::Exited(_))));
        assert!(!mgr.is_driving());
    }

    #[test]
    fn nan_inf_negative_and_huge_dt_hardening_never_produces_non_finite_state() {
        let mut v = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::RocketLauncher,
            99,
            0,
            [f64::NAN, f64::INFINITY, f64::NEG_INFINITY],
            f64::NAN,
        );
        assert!(is_finite_vec3(v.position));
        assert!(v.yaw_rad.is_finite());
        assert!(v.enter_driver());

        let toxic_input = VehicleControlInput {
            throttle: f32::NAN,
            steer: f32::INFINITY,
            handbrake: true,
            boost: true,
            fire_turret: true,
            turret_yaw_rad: f32::NEG_INFINITY,
            turret_pitch_rad: f32::NAN,
        };

        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0, 0.0, 9999.0] {
            let rep = v.step(
                toxic_input,
                Some(f64::NAN),
                Some([f64::INFINITY, f64::NAN, 0.0]),
                bad_dt,
            );
            assert!(is_finite_vec3(v.position), "pos non-finite after dt={bad_dt}");
            assert!(is_finite_vec3(v.velocity), "vel non-finite after dt={bad_dt}");
            assert!(v.yaw_rad.is_finite());
            assert!(v.pitch_rad.is_finite());
            assert!(v.roll_rad.is_finite());
            assert!(v.speed_uu.is_finite());
            assert!(v.boost_fuel.is_finite() && (0.0..=1.0).contains(&v.boost_fuel));
            assert!(v.boost_glow.is_finite() && (0.0..=1.0).contains(&v.boost_glow));
            assert!(v.wheel_spin_rad.is_finite());
            assert!(rep.ram_impulse_speed_uu.is_finite());
            for shot in &rep.shots_fired {
                assert!(shot.origin.iter().all(|c| c.is_finite()));
                assert!(shot.direction.iter().all(|c| c.is_finite()));
            }
        }

        // Bad damage, chase camera, dismount, and manager queries stay finite and panic-free.
        assert!(!v.apply_damage(f32::NAN));
        assert!(!v.apply_damage(f32::INFINITY));
        assert!(!v.apply_damage(-50.0));
        let (cam_pos, cam_yaw, cam_pitch) = v.chase_camera_pose(f64::NAN, f64::INFINITY);
        assert!(is_finite_vec3(cam_pos) && cam_yaw.is_finite() && cam_pitch.is_finite());
        let dismount = v.exit_driver();
        assert!(is_finite_vec3(dismount));

        let mgr = VehicleWorldManager::for_map("TestMap", true);
        assert_eq!(mgr.nearest_station_in_range([f64::NAN, 0.0, 0.0]), None);
        assert_eq!(
            mgr.nearest_enterable_vehicle([0.0, f64::INFINITY, 0.0], f64::NAN),
            None
        );
    }

    #[test]
    fn reverse_driving_and_manager_menu_actions_and_step_active() {
        // Reverse throttle accelerates backward and flips steering sign cleanly.
        let start_pos = [0.0, 0.0, 0.0];
        let mut v = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0, 1, start_pos, 0.0,
        );
        assert!(v.enter_driver());
        let rev = VehicleControlInput {
            throttle: -1.0,
            steer: 1.0,
            ..VehicleControlInput::default()
        };
        for _ in 0..45 {
            v.step(rev, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }
        assert!(v.forward_speed_uu() < -200.0, "fwd={}", v.forward_speed_uu());
        assert!(v.yaw_rad < -0.1, "reversing with +steer should turn negative yaw: {}", v.yaw_rad);

        // Manager menu actions: DeploySelected enters deployed vehicle & closes menu;
        // TeleportToVehicle switches seat; step_active clears seat when destroyed.
        let mut mgr = VehicleWorldManager::for_map("TheDust", true);
        mgr.menu.open_at(0);
        let entered = mgr.apply_menu_action(CatchARideAction::DeploySelected, 4);
        assert_eq!(entered, Some(VehicleSeatTransition::Entered(0)));
        assert!(!mgr.menu.open);
        assert!(mgr.is_driving());

        let rep = mgr
            .step_active(
                VehicleControlInput {
                    throttle: 1.0,
                    ..VehicleControlInput::default()
                },
                Some(0.0),
                Some([0.0, 0.0, 1.0]),
                1.0 / 60.0,
            )
            .expect("active step report");
        assert!(!rep.destroyed_this_tick);

        // Deploy a second vehicle and teleport into it via kiosk action.
        let second = mgr
            .deploy_vehicle(
                0,
                VehicleChassisKind::BanditTechnical,
                VehicleTurretKind::SawbladeLauncher,
                1,
                4,
            )
            .expect("second deploy");
        assert_eq!(second, 1);
        assert_eq!(
            mgr.apply_menu_action(CatchARideAction::TeleportToVehicle(1), 4),
            Some(VehicleSeatTransition::Entered(1))
        );
        assert!(!mgr.vehicles[0].driver_seated);
        assert!(mgr.vehicles[1].driver_seated);

        // Destroying active vehicle and stepping clears active_vehicle_idx.
        assert!(mgr.active_vehicle_mut().unwrap().apply_damage(50_000.0));
        let final_rep = mgr
            .step_all(VehicleControlInput::default(), Some(0.0), None, 1.0 / 60.0)
            .expect("final step report");
        assert!(final_rep.destroyed_this_tick);
        assert!(!mgr.is_driving());
        assert_eq!(mgr.active_vehicle_idx, None);
    }

    #[test]
    fn catch_a_ride_spawn_pad_validation_rejects_bad_pose_and_overlaps() {
        let mut mgr = VehicleWorldManager::for_map("Ice_P", true);

        // Fresh station has finite pose and clear pad.
        assert!(mgr.stations[0].has_finite_pose());
        let check = mgr
            .validate_station_spawn_pad(0, VehicleChassisKind::LightRunner, &[])
            .expect("clear pad should validate");
        assert_eq!(check.station_idx, 0);
        assert!(check.required_clearance_uu > 150.0);

        // Non-existent station index fails cleanly.
        assert_eq!(
            mgr.validate_station_spawn_pad(99, VehicleChassisKind::LightRunner, &[]),
            Err(SpawnPadValidationError::StationNotFound(99))
        );

        // Obstacle standing directly on the spawn pad blocks deployment.
        let pad = mgr.stations[0].spawn_pad;
        let blocking_obs = [PadObstacle::new([pad[0] + 20.0, pad[1], pad[2]], 36.0)];
        let obs_err = mgr
            .try_deploy_vehicle_validated(
                0,
                VehicleChassisKind::LightRunner,
                VehicleTurretKind::MachineGun,
                0,
                10,
                &blocking_obs,
            )
            .unwrap_err();
        assert!(matches!(
            obs_err,
            SpawnPadValidationError::PadBlockedByObstacle {
                obstacle_idx: 0,
                ..
            }
        ));
        assert!(mgr.vehicles.is_empty());

        // Clear obstacle -> validated deploy succeeds.
        let deployed_idx = mgr
            .try_deploy_vehicle_validated(
                0,
                VehicleChassisKind::BanditTechnical,
                VehicleTurretKind::SawbladeLauncher,
                1,
                10,
                &[],
            )
            .expect("clear pad should deploy");
        assert_eq!(deployed_idx, 0);

        // Deploying a second vehicle while the first is still parked on the pad is blocked.
        let blocked = mgr
            .validate_station_spawn_pad(0, VehicleChassisKind::LightRunner, &[])
            .unwrap_err();
        assert!(matches!(
            blocked,
            SpawnPadValidationError::PadBlockedByVehicle {
                blocking_vehicle_idx: 0,
                ..
            }
        ));

        // Driving the parked vehicle away clears the pad.
        mgr.vehicles[0].position[0] += 800.0;
        assert!(
            mgr.validate_station_spawn_pad(0, VehicleChassisKind::LightRunner, &[])
                .is_ok()
        );

        // Mutating station pose to NaN is rejected cleanly.
        mgr.stations[0].spawn_pad[1] = f64::NAN;
        assert!(!mgr.stations[0].has_finite_pose());
        assert_eq!(
            mgr.validate_station_spawn_pad(0, VehicleChassisKind::LightRunner, &[]),
            Err(SpawnPadValidationError::NonFinitePadPosition)
        );
    }

    #[test]
    fn boost_curve_burnout_penalty_hysteresis_and_curved_recharge() {
        let cfg = BoostCurveConfig::default();
        let mut boost = BoostCurveState::new();

        // Recharge curve accelerates smoothly as tank refills.
        let low_rate = BoostCurveState::recharge_rate_at_fuel(0.0, &cfg);
        let high_rate = BoostCurveState::recharge_rate_at_fuel(1.0, &cfg);
        assert!(high_rate > low_rate * 1.3);

        // Burn tank completely dry -> triggers burnout lock and extra penalty cooldown.
        for _ in 0..300 {
            let snap = boost.step(true, true, 0.05, &cfg);
            if snap.burned_out {
                break;
            }
        }
        assert!(boost.burned_out);
        assert_eq!(boost.fuel, 0.0);
        assert!(
            boost.cooldown_remaining_sec
                >= cfg.recharge_delay_sec + cfg.burnout_penalty_delay_sec - 1e-4
        );

        // Holding boost during cooldown & below min_reengage_fuel must NOT sputter active.
        for _ in 0..40 {
            let snap = boost.step(true, true, 0.05, &cfg);
            assert!(!snap.active, "boost must not sputter while burned out");
        }

        // Let cooldown finish and fuel climb past min_reengage_fuel, then boost re-engages.
        for _ in 0..80 {
            let _ = boost.step(false, true, 0.05, &cfg);
        }
        assert!(!boost.burned_out);
        assert!(boost.fuel >= cfg.min_reengage_fuel);
        let reengage = boost.step(true, true, 0.05, &cfg);
        assert!(reengage.active);

        // Toxic NaN/Inf inputs stay finite.
        let bad = boost.step(true, true, f32::NAN, &cfg);
        assert!(bad.fuel.is_finite() && (0.0..=1.0).contains(&bad.fuel));
        assert!(bad.glow.is_finite() && (0.0..=1.0).contains(&bad.glow));
    }

    #[test]
    fn kinematics_and_suspension_clamping_hardens_against_nan_inf_and_ice_spikes() {
        let mut v = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            12,
            [100.0, 200.0, 30.0],
            0.0,
        );
        let mut ang_vel = [f64::NAN, 99.0, f64::NEG_INFINITY];
        let mut susp = VehicleSuspensionState::new();

        // Inject extreme finite velocity & toxic NaN/Inf values.
        v.position = [100.0, f64::NAN, 30.0];
        v.velocity = [1e9, 1e9, -50_000.0];
        v.pitch_rad = 4.0;
        susp.compression_uu = [f64::INFINITY, -500.0, 10.0, f64::NAN];
        susp.compression_vel_uu = [9999.0, f64::NEG_INFINITY, 0.0, 12.0];

        let rep = v.clamp_physics_state(Some(&mut ang_vel), Some(&mut susp));
        assert!(rep.any_clamped());
        assert!(rep.position_sanitized);
        assert!(rep.velocity_clamped);
        assert!(rep.angular_clamped);
        assert!(rep.suspension_clamped);

        let planar = sqrt_f64(v.velocity[0] * v.velocity[0] + v.velocity[1] * v.velocity[1]);
        assert!(planar <= MAX_VEHICLE_PLANAR_SPEED_UU + 1e-6);
        assert!(v.velocity[2] >= -MAX_VEHICLE_VERTICAL_SPEED_UU);
        assert!(v.pitch_rad.abs() <= MAX_SLOPE_TILT_RAD + 1e-6);
        assert!(ang_vel
            .iter()
            .all(|w| w.is_finite() && w.abs() <= MAX_VEHICLE_ANGULAR_RATE_RAD_PER_SEC));
        assert!(susp.is_all_finite());

        // Step suspension over extreme Ice_P ramps and NaN wheel traces -> stays bounded.
        for _ in 0..60 {
            let offsets = susp.step([500.0, -500.0, f64::NAN, f64::INFINITY], 1.0 / 60.0);
            for (i, &c) in offsets.iter().enumerate() {
                assert!(
                    c.is_finite() && c.abs() <= MAX_SUSPENSION_TRAVEL_UU + 1e-6,
                    "wheel {i} exceeded suspension travel: {c}"
                );
                assert!(
                    susp.compression_vel_uu[i].is_finite()
                        && susp.compression_vel_uu[i].abs()
                            <= MAX_SUSPENSION_VELOCITY_UU_PER_SEC + 1e-6
                );
            }
        }
    }

    // =============================================================================================
    // Wave C Lane WC-1 (Flaw #21) Synthetic Unit Tests
    // =============================================================================================

    fn synthetic_box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> ow_assets::movement::Brush {
        let pts = [
            [lo[0], lo[1], lo[2]],
            [hi[0], lo[1], lo[2]],
            [hi[0], hi[1], lo[2]],
            [lo[0], hi[1], lo[2]],
            [lo[0], lo[1], hi[2]],
            [hi[0], lo[1], hi[2]],
            [hi[0], hi[1], hi[2]],
            [lo[0], hi[1], hi[2]],
        ];
        ow_assets::movement::Brush::from_hull(&pts, &[], source).expect("synthetic box brush")
    }

    fn synthetic_sloped_terrain_world(slope_x: f64, slope_y: f64) -> CollisionWorld {
        let z_at = |x: f64, y: f64| slope_x * x + slope_y * y;
        let p00 = [-600.0, -900.0, z_at(-600.0, -900.0)];
        let p10 = [2600.0, -900.0, z_at(2600.0, -900.0)];
        let p11 = [2600.0, 900.0, z_at(2600.0, 900.0)];
        let p01 = [-600.0, 900.0, z_at(-600.0, 900.0)];
        let t0 = ow_assets::movement::Brush::from_triangle(p00, p10, p11, 10)
            .expect("synthetic slope tri 0");
        let t1 = ow_assets::movement::Brush::from_triangle(p00, p11, p01, 11)
            .expect("synthetic slope tri 1");
        CollisionWorld::new(vec![t0, t1])
    }

    #[test]
    fn wc1_hull_collision_stops_and_slides_along_solid_wall_without_penetrating() {
        // Synthetic solid wall at x in [500, 720], plus flat floor at z = 0.
        let wall = synthetic_box_brush([500.0, -1600.0, -50.0], [720.0, 1600.0, 500.0], 1);
        let floor = synthetic_box_brush([-1000.0, -1600.0, -120.0], [1000.0, 1600.0, 0.0], 2);
        let world = CollisionWorld::new(vec![wall, floor]);

        // 1. Head-on boosted impact against wall at x = 500: nose must never cross x = 500.
        let origin = [0.0, 0.0, 0.0];
        let mut runner = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0, 5, origin, 0.0,
        );
        assert!(runner.enter_driver());
        let hx = f64::from(runner.chassis.half_extents_uu()[0]);
        let boost_gas = VehicleControlInput {
            throttle: 1.0,
            boost: true,
            ..VehicleControlInput::default()
        };
        let mut saw_wall_hit = false;
        let mut max_impact_speed = 0.0f32;
        for _ in 0..150 {
            let _ = runner.step_with_collision(boost_gas, None, None, 1.0 / 60.0, Some(&world));
            if runner.last_wall_impact_normal.is_some() {
                saw_wall_hit = true;
                max_impact_speed = max_impact_speed.max(runner.last_wall_impact_speed_uu);
            }
            let nose_x = runner.position[0] + hx;
            assert!(
                nose_x <= 500.5,
                "vehicle nose penetrated solid wall: nose_x={nose_x:?}, pos={:?}",
                runner.position
            );
        }
        assert!(saw_wall_hit, "expected wall collision impact event");
        assert!(
            max_impact_speed > 500.0,
            "expected high-speed wall impact recorded: {max_impact_speed:?}"
        );
        assert!(
            runner.speed_uu < VehicleChassisKind::LightRunner.top_speed_uu() * 0.5,
            "head-on wall crash should clamp residual speed: {:?}",
            runner.speed_uu
        );

        // 2. Oblique 30-degree approach: must deflect and slide cleanly along +Y without penetration.
        let oblique_start = [120.0, -300.0, 0.0];
        let mut tech = VehicleInstance::new(
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::SawbladeLauncher,
            1, 5, oblique_start, 0.52,
        );
        assert!(tech.enter_driver());
        let tech_hx = f64::from(tech.chassis.half_extents_uu()[0]);
        let tech_hy = f64::from(tech.chassis.half_extents_uu()[1]);
        let gas = VehicleControlInput {
            throttle: 1.0,
            ..VehicleControlInput::default()
        };
        let mut slid_along_wall = false;
        for _ in 0..120 {
            let _ = tech.step_with_collision(gas, None, None, 1.0 / 60.0, Some(&world));
            if tech.last_wall_impact_normal.is_some() {
                slid_along_wall = true;
            }
            let front_reach_x =
                tech.position[0] + cos_f64(tech.yaw_rad) * (tech_hx - tech_hy) + tech_hy;
            assert!(
                front_reach_x <= 501.0,
                "oblique sliding hull penetrated wall: front_reach_x={front_reach_x:?}, pos={:?}",
                tech.position
            );
        }
        assert!(slid_along_wall, "oblique drive should register wall contact");
        assert!(
            tech.position[1] > 100.0,
            "vehicle should slide smoothly along +Y wall tangent: y={:?}",
            tech.position[1]
        );
    }

    #[test]
    fn wc1_sloped_terrain_updates_ground_z_pitch_roll_steer_and_monotonic_wheel_spin() {
        // Uphill (+X slope = +0.22) and banked down to the right (+Y slope = -0.14).
        let slope_x = 0.22;
        let slope_y = -0.14;
        let world = synthetic_sloped_terrain_world(slope_x, slope_y);

        let start_pos = [0.0, 0.0, 0.0];
        let mut v = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0, 3, start_pos, 0.0,
        );
        assert!(v.enter_driver());

        let gas = VehicleControlInput {
            throttle: 1.0,
            ..VehicleControlInput::default()
        };
        let mut prev_spin = v.wheel_spin_rad;
        let mut prev_z = v.position[2];
        for tick in 0..80 {
            let _ = v.step_with_collision(gas, None, None, 1.0 / 60.0, Some(&world));
            assert!(v.grounded, "vehicle should stay grounded on slope at tick {tick}");
            assert!(
                v.wheel_spin_rad > prev_spin,
                "wheel spin must increase monotonically while driving forward: tick={tick} prev={prev_spin:?} now={:?}",
                v.wheel_spin_rad
            );
            prev_spin = v.wheel_spin_rad;
            if tick > 2 {
                assert!(
                    v.position[2] >= prev_z - 0.1,
                    "ground Z must climb smoothly uphill: tick={tick} prev_z={prev_z:?} now_z={:?}",
                    v.position[2]
                );
            }
            prev_z = v.position[2];
        }

        let expected_z = slope_x * v.position[0] + slope_y * v.position[1];
        assert!(
            (v.position[2] - expected_z).abs() < 4.0,
            "vehicle ground Z should conform to sloped terrain: got={:?}, expected={expected_z:?}",
            v.position[2]
        );
        assert!(
            v.wheel_ground_z.iter().all(|z| z.is_some()),
            "all 4 wheel probes should contact sloped terrain: {:?}",
            v.wheel_ground_z
        );
        assert!(
            v.pitch_rad > 0.18,
            "uphill slope should pitch vehicle nose up: pitch={:?}",
            v.pitch_rad
        );
        assert!(
            v.roll_rad > 0.10,
            "right-down banked slope should roll vehicle right: roll={:?}",
            v.roll_rad
        );

        // Steering right & left updates live `steer_angle_rad` cleanly within bounds.
        let right_turn = VehicleControlInput {
            throttle: 0.5,
            steer: 1.0,
            ..VehicleControlInput::default()
        };
        for _ in 0..20 {
            let _ = v.step_with_collision(right_turn, None, None, 1.0 / 60.0, Some(&world));
        }
        assert!(
            v.steer_angle_rad > 0.35 && f64::from(v.steer_angle_rad) <= MAX_FRONT_WHEEL_STEER_RAD + 1e-4,
            "right steer should pivot front wheels positive: {:?}",
            v.steer_angle_rad
        );
        let left_turn = VehicleControlInput {
            throttle: 0.5,
            steer: -1.0,
            ..VehicleControlInput::default()
        };
        for _ in 0..35 {
            let _ = v.step_with_collision(left_turn, None, None, 1.0 / 60.0, Some(&world));
        }
        assert!(
            v.steer_angle_rad < -0.35 && f64::from(v.steer_angle_rad) >= -MAX_FRONT_WHEEL_STEER_RAD - 1e-4,
            "left steer should pivot front wheels negative: {:?}",
            v.steer_angle_rad
        );
    }

    #[test]
    fn wc1_chase_camera_pulls_inward_smoothly_when_backed_against_solid_wall() {
        // Wall behind vehicle with front face at x = -140.0.
        let back_wall = synthetic_box_brush([-360.0, -1200.0, -50.0], [-140.0, 1200.0, 600.0], 20);
        let world = CollisionWorld::new(vec![back_wall]);

        let start_pos = [0.0, 0.0, 0.0];
        let mut v = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0, 1, start_pos, 0.0,
        );

        // Without collision, trailing camera sits well behind x = -140.
        let (open_cam, open_yaw, open_pitch) = v.compute_chase_camera_with_collision(0.0, -0.10, None);
        assert!(
            open_cam[0] < -350.0,
            "unoccluded chase cam should trail far behind vehicle: {open_cam:?}"
        );

        // With wall behind vehicle, camera pulls inward with ~18 uu wall standoff (never behind -140).
        let (wall_cam, wall_yaw, wall_pitch) =
            compute_chase_camera_with_collision(&v, 0.0, -0.10, Some(&world));
        assert!((wall_yaw - open_yaw).abs() < 1e-6);
        assert!((wall_pitch - open_pitch).abs() < 1e-6);
        assert!(
            wall_cam[0] >= -140.0 + CHASE_CAM_WALL_STANDOFF_UU - 0.5,
            "chase cam must maintain wall standoff in front of x=-140: {wall_cam:?}"
        );
        assert!(
            wall_cam[0] < v.position[0],
            "chase cam should stay behind vehicle center while occluded: {wall_cam:?}"
        );

        // Backing closer toward the wall shrinks vehicle-to-camera distance smoothly without clipping.
        v.position[0] = -60.0;
        let (closer_cam, _, _) = v.compute_chase_camera_with_collision(0.0, -0.10, Some(&world));
        assert!(
            closer_cam[0] >= -140.0 + CHASE_CAM_WALL_STANDOFF_UU - 0.5,
            "backed-in chase cam must never clip past wall standoff: {closer_cam:?}"
        );
        let dist_far = v.position[0] + 60.0 - wall_cam[0];
        let dist_near = v.position[0] - closer_cam[0];
        assert!(
            dist_near < dist_far,
            "backing closer to wall must pull chase cam smoothly closer: near={dist_near:?} far={dist_far:?}"
        );

        // Tight wall right behind roof pivot (triggers sphere start_solid -> ray fallback): never clips behind wall.
        v.position[0] = -132.0;
        let (tight_cam, _, _) = v.compute_chase_camera_with_collision(0.0, -0.10, Some(&world));
        assert!(is_finite_vec3(tight_cam));
        assert!(
            tight_cam[0] >= -140.0,
            "tight-wall fallback chase cam must never clip behind wall: {tight_cam:?}"
        );
    }

    #[test]
    fn wc1_build_vehicle_render_parts_emits_valid_solid_geometry_for_runner_and_technical() {
        let check_orthonormal = |axes: [[f64; 3]; 3], role: VehiclePartRole| {
            for a in axes {
                assert!(is_finite_vec3(a), "{role:?} axis non-finite: {a:?}");
                let len = sqrt_f64(a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
                assert!((len - 1.0).abs() < 1e-5, "{role:?} axis not unit length: {len:?}");
            }
            let d01 = axes[0][0] * axes[1][0] + axes[0][1] * axes[1][1] + axes[0][2] * axes[1][2];
            let d02 = axes[0][0] * axes[2][0] + axes[0][1] * axes[2][1] + axes[0][2] * axes[2][2];
            let d12 = axes[1][0] * axes[2][0] + axes[1][1] * axes[2][1] + axes[1][2] * axes[2][2];
            assert!(d01.abs() < 1e-5 && d02.abs() < 1e-5 && d12.abs() < 1e-5,
                "{role:?} axes not orthogonal: d01={d01:?} d02={d02:?} d12={d12:?}");
        };

        for (chassis, turret, expected_key) in [
            (VehicleChassisKind::LightRunner, VehicleTurretKind::RocketLauncher, "Veh_LightRunner"),
            (VehicleChassisKind::BanditTechnical, VehicleTurretKind::SawbladeLauncher, "BanditTechnical"),
        ] {
            let mut v = VehicleInstance::new(chassis, turret, 2, 10, [250.0, -120.0, 40.0], 0.65);
            v.steer_angle_rad = 0.42;
            v.wheel_spin_rad = 2.35;
            v.turret_yaw_rad = 1.25;
            v.turret_pitch_rad = 0.28;
            v.boost_glow = 0.85;

            let desc = v.solid_descriptor();
            assert_eq!(desc.cooked_asset_hint.archetype_key, expected_key);
            assert!(!desc.cooked_asset_hint.mesh_name_hints.is_empty());

            let parts = build_vehicle_solid_parts(&v);
            assert_eq!(parts, desc.parts);
            assert!(
                parts.len() >= 21,
                "{expected_key} boosted solid parts count too small: {}",
                parts.len()
            );

            for part in &parts {
                assert!(is_finite_vec3(part.center), "{:?} center non-finite", part.role);
                assert!(
                    part.half_extents.iter().all(|e| e.is_finite() && *e > 0.0),
                    "{:?} half_extents invalid: {:?}",
                    part.role,
                    part.half_extents
                );
                assert!(part.color_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
                assert!(part.metallic.is_finite() && (0.0..=1.0).contains(&part.metallic));
                assert!(part.emissive.is_finite() && part.emissive >= 0.0);
                check_orthonormal(part.axes, part.role);
                let mat = part.world_matrix_f32();
                assert!(mat.iter().flatten().all(|c| c.is_finite()));
            }

            // Must include chassis, all 4 wheels, turret base/barrel, headlights, thrusters, and boost flames.
            for required_role in [
                VehiclePartRole::ChassisLower,
                VehiclePartRole::ChassisHood,
                VehiclePartRole::CabinRollcage,
                VehiclePartRole::FrontBumper,
                VehiclePartRole::RearBedOrSpoiler,
                VehiclePartRole::WheelFrontLeft,
                VehiclePartRole::WheelFrontRight,
                VehiclePartRole::WheelRearLeft,
                VehiclePartRole::WheelRearRight,
                VehiclePartRole::TurretBase,
                VehiclePartRole::TurretBarrel,
                VehiclePartRole::HeadlightLeft,
                VehiclePartRole::HeadlightRight,
                VehiclePartRole::ThrusterNozzle,
                VehiclePartRole::BoostFlame,
            ] {
                assert!(
                    parts.iter().any(|p| p.role == required_role),
                    "{expected_key} missing required part {required_role:?}"
                );
            }

            // Front wheel axle pivots by steer_angle_rad while rear wheel axle stays unsteered.
            let fl = parts.iter().find(|p| p.role == VehiclePartRole::WheelFrontLeft).unwrap();
            let rl = parts.iter().find(|p| p.role == VehiclePartRole::WheelRearLeft).unwrap();
            let axle_dot = fl.axes[2][0] * rl.axes[2][0]
                + fl.axes[2][1] * rl.axes[2][1]
                + fl.axes[2][2] * rl.axes[2][2];
            assert!(
                (axle_dot - cos_f64(f64::from(v.steer_angle_rad))).abs() < 1e-4,
                "front wheel steer angle should rotate front axle relative to rear: dot={axle_dot:?}"
            );

            // Turret barrel revolution axis matches turret aim_dir and barrel tip reaches muzzle_pos.
            let barrel = parts.iter().find(|p| p.role == VehiclePartRole::TurretBarrel).unwrap();
            let muzzle = v.turret_muzzle_pose();
            let aim_dot = barrel.axes[2][0] * muzzle.aim_dir[0]
                + barrel.axes[2][1] * muzzle.aim_dir[1]
                + barrel.axes[2][2] * muzzle.aim_dir[2];
            assert!(
                (aim_dot - 1.0).abs() < 1e-5,
                "turret barrel axis must align with muzzle aim_dir: dot={aim_dot:?}"
            );
            let tip = barrel.to_world_point([0.0, 0.0, f64::from(barrel.half_extents[2])]);
            let tip_err = distance_3d(tip, muzzle.muzzle_pos).unwrap();
            assert!(tip_err < 1e-3, "barrel tip must match muzzle_pos: err={tip_err:?}");

            // Destroyed vehicles extinguish headlights and omit boost flames.
            assert!(v.apply_damage(99_999.0));
            let wreck_parts = v.build_vehicle_render_parts();
            assert!(wreck_parts.iter().all(|p| p.role != VehiclePartRole::BoostFlame));
            for hl in wreck_parts
                .iter()
                .filter(|p| matches!(p.role, VehiclePartRole::HeadlightLeft | VehiclePartRole::HeadlightRight))
            {
                assert_eq!(hl.emissive, 0.0);
            }
        }
    }

    #[test]
    fn wc1_ramming_impacts_scale_with_speed_mass_and_enforce_cooldown_and_turret_shots() {
        let start_pos = [0.0, 0.0, 0.0];
        let mut runner = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::RocketLauncher,
            0, 6, start_pos, 0.0,
        );
        assert!(runner.enter_driver());

        let enemy_ahead = VehicleRamTarget {
            target_id: 101,
            position: [120.0, 10.0, 0.0],
            radius_uu: 38.0,
        };
        let enemy_beside = VehicleRamTarget {
            target_id: 202,
            position: [90.0, -70.0, 0.0],
            radius_uu: 38.0,
        };
        let enemy_far = VehicleRamTarget {
            target_id: 303,
            position: [950.0, 0.0, 0.0],
            radius_uu: 38.0,
        };

        // 1. Parked vehicle deals ZERO ramming damage.
        assert!(runner.evaluate_ramming_impacts(&[enemy_ahead, enemy_beside]).is_empty());

        // 2. Creeping below threshold (260 uu/s) deals ZERO ramming damage.
        runner.velocity = [240.0, 0.0, 0.0];
        runner.speed_uu = 240.0;
        assert!(runner.evaluate_ramming_impacts(&[enemy_ahead]).is_empty());

        // 3. Driving fast (> 260 uu/s) deals scaled damage + upward/forward knockback.
        runner.velocity = [950.0, 0.0, 0.0];
        runner.speed_uu = 950.0;
        let first_hits = runner.evaluate_ramming_impacts(&[enemy_ahead, enemy_far]);
        assert_eq!(first_hits.len(), 1, "only overlapping enemy should be rammed");
        let hit = first_hits[0];
        assert_eq!(hit.target_id, 101);
        assert!(hit.damage > 0.0, "ram damage must be positive: {:?}", hit.damage);
        assert!(
            hit.knockback_impulse_uu[0] > 200.0 && hit.knockback_impulse_uu[2] > 100.0,
            "ram knockback should launch target forward and upward: {:?}",
            hit.knockback_impulse_uu
        );

        // 4. Per-target cooldown blocks immediate re-hit on target 101 while still hitting target 202.
        let second_hits = runner.evaluate_ramming_impacts(&[enemy_ahead, enemy_beside]);
        assert_eq!(second_hits.len(), 1);
        assert_eq!(second_hits[0].target_id, 202);
        assert!(runner.evaluate_ramming_impacts(&[enemy_ahead, enemy_beside]).is_empty());

        // 5. After cooldown elapses, target 101 can be rammed again; higher speed deals more damage.
        runner.tick_ram_cooldowns(RAM_TARGET_COOLDOWN_SEC + 0.05);
        runner.velocity = [1600.0, 0.0, 0.0];
        runner.speed_uu = 1600.0;
        let faster_hits = runner.evaluate_ramming_impacts(&[enemy_ahead]);
        assert_eq!(faster_hits.len(), 1);
        assert!(
            faster_hits[0].damage > hit.damage * 1.5,
            "faster ram must scale damage upward: slow={:?} fast={:?}",
            hit.damage,
            faster_hits[0].damage
        );

        // 6. Heavier BanditTechnical deals more ram damage & knockback at the same speed.
        let mut tech = VehicleInstance::new(
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::MachineGun,
            1, 6, start_pos, 0.0,
        );
        tech.velocity = [950.0, 0.0, 0.0];
        tech.speed_uu = 950.0;
        let tech_hits = tech.evaluate_ramming_impacts(&[enemy_ahead]);
        assert_eq!(tech_hits.len(), 1);
        assert!(
            tech_hits[0].damage > hit.damage,
            "heavier Technical should deal higher ram damage: tech={:?} runner={:?}",
            tech_hits[0].damage,
            hit.damage
        );

        // 7. Mounted turret muzzle pose & `take_turret_shots` drain cleanly.
        let fire = VehicleControlInput {
            fire_turret: true,
            turret_yaw_rad: 0.45,
            turret_pitch_rad: 0.15,
            ..VehicleControlInput::default()
        };
        let _ = runner.step_with_collision(fire, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0, None);
        let muzzle = runner.turret_muzzle_pose();
        let shots = runner.take_turret_shots();
        assert_eq!(shots.len(), 1, "expected 1 queued turret shot");
        assert!(runner.take_turret_shots().is_empty(), "second take_turret_shots must be empty");
        let shot = shots[0];
        let orig_dist = distance_3d(
            [f64::from(shot.origin[0]), f64::from(shot.origin[1]), f64::from(shot.origin[2])],
            muzzle.muzzle_pos,
        )
        .unwrap();
        assert!(
            orig_dist < 1.0,
            "turret shot must originate at barrel muzzle tip: dist={orig_dist:?}"
        );
        assert_eq!(shot.turret, VehicleTurretKind::RocketLauncher);
        assert!(shot.explosive_radius_uu > 0.0);
    }

    // =============================================================================================
    // Wave 5B (lane P5-18) Synthetic Unit Tests: Cooked WillowVehicle Parity Calibration
    // =============================================================================================

    #[test]
    fn p5_18_cooked_runner_and_technical_profiles_boost_pool_and_steering_curve() {
        let runner_prof = VehicleChassisKind::LightRunner.cooked_profile();
        let tech_prof = VehicleChassisKind::BanditTechnical.cooked_profile();

        // Cooked AfterburnerPool & Class_* defaults (`GD_Runner_Streaming_SF` / `GD_BTech_Streaming_SF`).
        assert_eq!(runner_prof.afterburner_speed_uu, 3500.0);
        assert_eq!(runner_prof.afterburner_boost_time_sec, 4.0);
        assert_eq!(runner_prof.afterburner_regen_delay_sec, 5.0);
        assert_eq!(runner_prof.afterburner_regen_rate, 20.0);
        assert_eq!(runner_prof.health_pool_scale_constant, 5.0);
        assert_eq!(runner_prof.seat_count, 2);

        assert_eq!(tech_prof.afterburner_speed_uu, 4400.0);
        assert_eq!(tech_prof.afterburner_boost_time_sec, 10.0);
        assert_eq!(tech_prof.afterburner_regen_delay_sec, 5.0);
        assert_eq!(tech_prof.afterburner_regen_rate, 20.0);
        assert_eq!(tech_prof.health_pool_scale_constant, 6.0);
        assert_eq!(tech_prof.seat_count, 4);

        // Cooked MaxSteerAngleCurve decreases smoothly from 45 deg at rest to 10 deg at 4400 uu/s.
        let s0 = VehicleChassisKind::LightRunner.cooked_max_steer_angle_rad(0.0);
        let s2000 = VehicleChassisKind::LightRunner.cooked_max_steer_angle_rad(2000.0);
        let s4400 = VehicleChassisKind::LightRunner.cooked_max_steer_angle_rad(4400.0);
        assert!((s0 - 45.0 * PI / 180.0).abs() < 1e-5);
        assert!((s2000 - 35.0 * PI / 180.0).abs() < 1e-5);
        assert!((s4400 - 10.0 * PI / 180.0).abs() < 1e-5);

        // Cooked BoostCurveConfig drains Runner in 4 s vs Technical in 10 s and delays 5 s before 20%/s regen.
        let runner_boost_cfg = BoostCurveConfig::for_cooked_chassis(VehicleChassisKind::LightRunner);
        let tech_boost_cfg = BoostCurveConfig::for_cooked_chassis(VehicleChassisKind::BanditTechnical);
        assert!((runner_boost_cfg.drain_rate_per_sec - 0.25).abs() < 1e-5);
        assert!((tech_boost_cfg.drain_rate_per_sec - 0.10).abs() < 1e-5);
        assert_eq!(runner_boost_cfg.recharge_delay_sec, 5.0);
        assert!((runner_boost_cfg.base_recharge_rate_per_sec - 0.20).abs() < 1e-5);

        // Cooked-calibrated Runner accelerates past 2950 uu/s under boost toward 3500 uu/s and drains in ~4 s.
        let origin = [0.0, 0.0, 0.0];
        let mut runner = VehicleInstance::new_cooked_calibrated(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::RocketLauncher,
            0, 8, origin, 0.0,
        );
        assert!(runner.uses_cooked_handling_profile());
        assert!(runner.enter_driver());
        let boost_in = VehicleControlInput {
            throttle: 1.0,
            boost: true,
            ..VehicleControlInput::default()
        };
        for _ in 0..120 {
            let _ = runner.step(boost_in, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }
        // After 2.0 s of 4.0 s boost, ~50% fuel remains and speed exceeds normal top speed.
        assert!((runner.boost_fuel - 0.50).abs() < 0.03, "fuel={:?}", runner.boost_fuel);
        assert!(runner.speed_uu > 2950.0, "cooked boost speed={:?}", runner.speed_uu);
    }

    #[test]
    fn p5_18_seat_swap_turret_aim_clamping_and_weapon_reload_overheat_cadence() {
        let origin = [0.0, 0.0, 0.0];
        let mut runner = VehicleInstance::new_cooked_calibrated(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::RocketLauncher,
            0, 10, origin, 0.0,
        );
        assert!(runner.enter_driver());
        assert_eq!(runner.active_seat(), Some(VehicleSeatRole::Driver));

        // 1. Driver seat coax MG clamps yaw & pitch to cooked +-45 deg (`coax_mg`).
        let (cy, cp) = runner.clamp_turret_aim_for_seat(VehicleSeatRole::Driver, 1.4, 1.2);
        assert!((cy - COOKED_COAX_AIM_LIMIT_RAD).abs() < 1e-5);
        assert!((cp - COOKED_COAX_AIM_LIMIT_RAD).abs() < 1e-5);

        // 2. Seat swap (`C` key) switches Driver -> Gunner on Runner; Gunner allows 360 deg yaw
        //    and clamps pitch to cooked [-10 deg, +30 deg] (`LightVehicle_turret_pitch`).
        assert_eq!(runner.swap_seat(), Some(VehicleSeatRole::Gunner));
        assert_eq!(runner.active_seat(), Some(VehicleSeatRole::Gunner));
        let (gy, gp_hi) = runner.clamp_turret_aim_for_seat(VehicleSeatRole::Gunner, 2.5, 1.0);
        let (_, gp_lo) = runner.clamp_turret_aim_for_seat(VehicleSeatRole::Gunner, 2.5, -0.8);
        assert!((gy - 2.5).abs() < 1e-5, "gunner yaw must rotate full 360 deg");
        assert!((gp_hi - COOKED_RUNNER_TURRET_MAX_PITCH_RAD).abs() < 1e-5);
        assert!((gp_lo - COOKED_RUNNER_TURRET_MIN_PITCH_RAD).abs() < 1e-5);

        // While seated in Gunner, throttle does NOT drive the vehicle forward, while rocket turret fires
        // 3-rocket clip (`WeaponType_RocketLauncher.ClipSize = 3`, `FireRate = 1.0`, `AmmoRegen = 1/s`).
        let gunner_in = VehicleControlInput {
            throttle: 1.0,
            fire_turret: true,
            turret_yaw_rad: 2.2,
            turret_pitch_rad: 0.9,
            ..VehicleControlInput::default()
        };
        let mut rockets_fired = 0usize;
        for _ in 0..180 {
            let rep = runner.step(gunner_in, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
            rockets_fired += rep.shots_fired.len();
        }
        assert!(runner.speed_uu < 1.0, "gunner seat must not engage throttle: {:?}", runner.speed_uu);
        assert!(rockets_fired >= 3, "rocket turret should fire across 3 s: {rockets_fired:?}");
        assert!(
            (runner.turret_pitch_rad - COOKED_RUNNER_TURRET_MAX_PITCH_RAD).abs() < 1e-5,
            "runner gunner pitch must clamp at +30 deg"
        );

        // 3. Swapping back to Driver restores throttle and tests coax MG overheat lockout & cooling.
        assert_eq!(runner.swap_seat(), Some(VehicleSeatRole::Driver));
        let coax_fire = VehicleControlInput {
            fire_turret: true,
            ..VehicleControlInput::default()
        };
        let mut saw_overheat = false;
        for _ in 0..420 {
            let _ = runner.step(coax_fire, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
            if runner.driver_coax_weapon().overheated {
                saw_overheat = true;
                break;
            }
        }
        assert!(saw_overheat, "sustained coax MG fire should trigger overheat lockout");
        assert!(!runner.driver_coax_weapon().can_fire());
        // Release trigger and cool below 0.25 -> overheat clears cleanly.
        for _ in 0..240 {
            let _ = runner.step(VehicleControlInput::default(), Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }
        assert!(!runner.driver_coax_weapon().overheated);

        // 4. Bandit Technical cycles all 4 seats (Driver -> Gunner -> RearLeft -> RearRight -> Driver)
        //    and exposes BarrelCatapult cooked spec (`FireRate = 1.25`, `DamageRadius = 1024`).
        let mut tech = VehicleInstance::new_cooked_calibrated(
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::BarrelCatapult,
            0, 10, origin, 0.0,
        );
        let cat_spec = VehicleTurretKind::BarrelCatapult.cooked_weapon_spec();
        assert_eq!(cat_spec.fire_rate_sec, 1.25);
        assert_eq!(cat_spec.clip_size, 3);
        assert_eq!(cat_spec.damage_radius_uu, 1024.0);
        assert_eq!(VehicleTurretKind::SawbladeLauncher.cooked_weapon_spec().projectiles_per_shot, 3);

        assert!(tech.enter_driver());
        assert_eq!(tech.swap_seat(), Some(VehicleSeatRole::Gunner));
        assert_eq!(tech.swap_seat(), Some(VehicleSeatRole::RearPassengerLeft));
        assert_eq!(tech.swap_seat(), Some(VehicleSeatRole::RearPassengerRight));
        assert_eq!(tech.swap_seat(), Some(VehicleSeatRole::Driver));
    }

    #[test]
    fn p5_18_damage_burning_eject_warning_shield_regen_and_death_occupant_penalty() {
        let origin = [0.0, 0.0, 0.0];
        let mut runner = VehicleInstance::new_cooked_calibrated(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0, 1, origin, 0.0,
        );
        runner.configure_shield(100.0, 2.0, 40.0);
        assert_eq!(runner.damage_stage(), VehicleDamageStage::Healthy);
        assert!(!runner.is_burning() && !runner.eject_warning_active());

        // Shield absorbs first 100 damage without reducing hull HP, then recharges after delay.
        assert!(!runner.apply_damage(60.0));
        assert_eq!(runner.shield(), 40.0);
        assert_eq!(runner.health, runner.max_health);
        for _ in 0..180 {
            let _ = runner.step(VehicleControlInput::default(), Some(0.0), None, 1.0 / 60.0);
        }
        assert!(runner.shield() > 75.0, "shield should recharge after 2s delay: {:?}", runner.shield());

        // Drain shield + take hull down through LightSmoke (<= 70%), HeavySmokeBurning (<= 33%),
        // CriticalEjectWarning (<= 20%), and Destroyed (0%).
        let max_hp = runner.max_health;
        assert!(!runner.apply_damage(runner.shield() + max_hp * 0.35));
        assert_eq!(runner.damage_stage(), VehicleDamageStage::LightSmoke);
        assert!(!runner.is_burning());

        assert!(!runner.apply_damage(max_hp * 0.35));
        assert_eq!(runner.damage_stage(), VehicleDamageStage::HeavySmokeBurning);
        assert!(runner.is_burning());
        assert!(!runner.eject_warning_active());

        assert!(!runner.apply_damage(max_hp * 0.15));
        assert_eq!(runner.damage_stage(), VehicleDamageStage::CriticalEjectWarning);
        assert!(runner.is_burning());
        assert!(runner.eject_warning_active());

        // Cooked vehicle-death occupant penalty: strips 100% shield & 40% HP (`ProcessOneEjectedPassenger`).
        let penalty = runner.death_occupant_penalty(200.0, 150.0);
        assert!((penalty.remaining_shield - 0.0).abs() < 1e-4);
        assert!((penalty.shield_damage_taken - 150.0).abs() < 1e-4);
        assert!((penalty.remaining_health - 120.0).abs() < 1e-4);
        assert!((penalty.health_damage_taken - 80.0).abs() < 1e-4);

        assert!(runner.apply_damage(max_hp));
        assert_eq!(runner.damage_stage(), VehicleDamageStage::Destroyed);
    }

    #[test]
    fn p5_18_safe_exit_avoids_walls_and_cooked_ram_damage_curve_scales() {
        // Wall blocking driver-side left (-Y at yaw = 0), while right (+Y) is completely open!
        let left_wall = synthetic_box_brush([-400.0, -350.0, -50.0], [400.0, -90.0, 500.0], 41);
        let world_left_blocked = CollisionWorld::new(vec![left_wall]);

        let origin = [0.0, 0.0, 0.0];
        let mut runner = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0, 8, origin, 0.0,
        );
        assert!(runner.enter_driver());
        let exit = runner.exit_driver_with_collision(Some(&world_left_blocked));
        assert_eq!(exit.side, VehicleExitSide::Right, "blocked left side must fall over to right: {exit:?}");
        assert!(exit.position[1] > 90.0, "right-side exit must clear chassis +Y: {:?}", exit.position);
        assert!(!exit.used_roof_fallback);

        // Box enclosing all 4 horizontal sides around the vehicle -> falls back cleanly to RoofFallback!
        let w_l = synthetic_box_brush([-500.0, -500.0, -50.0], [500.0, -90.0, 500.0], 51);
        let w_r = synthetic_box_brush([-500.0, 90.0, -50.0], [500.0, 500.0, 500.0], 52);
        let w_f = synthetic_box_brush([140.0, -500.0, -50.0], [600.0, 500.0, 500.0], 53);
        let w_b = synthetic_box_brush([-600.0, -500.0, -50.0], [-140.0, 500.0, 500.0], 54);
        let enclosed_world = CollisionWorld::new(vec![w_l, w_r, w_f, w_b]);
        assert!(runner.enter_driver());
        let roof_exit = runner.exit_driver_with_collision(Some(&enclosed_world));
        assert!(roof_exit.used_roof_fallback);
        assert_eq!(roof_exit.side, VehicleExitSide::RoofFallback);
        assert!(
            roof_exit.position[2] > f64::from(runner.chassis.half_extents_uu()[2]) * 2.0,
            "roof fallback must clear vehicle roof: {:?}",
            roof_exit.position
        );

        // Cooked SpeedVDamageCurve (`[(0,0),(200,0.3),(500,1.0),(1000,1.8)]`) & Init_VehicleDamage scaling.
        assert_eq!(VehicleChassisKind::cooked_speed_damage_multiplier(0.0), 0.0);
        assert!((VehicleChassisKind::cooked_speed_damage_multiplier(200.0) - 0.3).abs() < 1e-5);
        assert!((VehicleChassisKind::cooked_speed_damage_multiplier(500.0) - 1.0).abs() < 1e-5);
        assert!((VehicleChassisKind::cooked_speed_damage_multiplier(1000.0) - 1.8).abs() < 1e-5);
        let impact_dmg = VehicleChassisKind::LightRunner.cooked_ram_damage(8, 1000.0, false);
        let runover_dmg = VehicleChassisKind::LightRunner.cooked_ram_damage(8, 1000.0, true);
        assert!((impact_dmg - runover_dmg * 2.0).abs() < 1e-3, "impact (2.4x) == 2 * runover (1.2x)");
        assert!(
            VehicleChassisKind::BanditTechnical.cooked_ram_damage(8, 1000.0, false) > impact_dmg
        );
    }

    #[test]
    fn bandit_technical_ai_patrol_pursuit_ram_dodge_lead_and_detonation_dismount() {
        let waypoints = vec![
            [400.0, 0.0, 0.0],
            [900.0, 500.0, 0.0],
            [0.0, 500.0, 0.0],
        ];
        let cfg = BanditTechnicalAiConfig {
            arrival_radius_uu: 180.0,
            aggro_radius_uu: 1500.0,
            leash_radius_uu: 2400.0,
            fire_range_uu: 2000.0,
            ..BanditTechnicalAiConfig::default()
        };
        let mut ai = BanditTechnicalAiController::new(waypoints, cfg).with_crew(4);
        let mut tech = VehicleInstance::new_cooked_calibrated(
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::MachineGun,
            0,
            10,
            [0.0, 0.0, 0.0],
            0.0,
        );
        assert!(tech.enter_driver());

        // 1. Patrol loop advances waypoints cleanly with finite throttle & steering.
        let dt = 1.0 / 30.0;
        let mut saw_wp_advance = false;
        for _ in 0..120 {
            let step = ai.step(&tech, None, None, false, None, dt);
            assert_eq!(step.mode, BanditTechnicalAiMode::Patrol);
            if step.waypoint_index > 0 || step.laps_completed > 0 {
                saw_wp_advance = true;
            }
            let _ = tech.step(step.input, Some(0.0), Some([0.0, 0.0, 1.0]), dt);
        }
        assert!(saw_wp_advance, "patrol loop should advance past waypoint 0");

        // 2. Obstacle cue triggers bounded ram-dodge reverse + alternating steer polarity.
        let d1 = ai.step(&tech, None, None, true, None, dt);
        assert!(d1.ram_dodge_triggered);
        assert_eq!(d1.mode, BanditTechnicalAiMode::RamDodge);
        assert!(d1.input.throttle < 0.0);
        let first_sign = d1.input.steer.signum();
        ai.trigger_ram_dodge();
        let d2 = ai.step(&tech, None, None, false, None, dt);
        assert_eq!(d2.mode, BanditTechnicalAiMode::RamDodge);
        assert!(d2.input.steer.signum() * first_sign < 0.0, "consecutive dodges alternate steer");

        // Clear dodge timer and check Pursuit + predictive turret lead.
        for _ in 0..40 {
            let _ = ai.step(&tech, None, None, false, None, dt);
        }
        let target_pos = [tech.position[0] + 900.0, tech.position[1], 0.0];
        let target_vel = [0.0, 450.0, 0.0];
        let lead = ai.lead_target_point(target_pos, target_vel, 2600.0);
        assert!(lead[1] > target_pos[1], "lead point must lead moving target along +Y: {lead:?}");
        // NaN / zero-speed guards return sanitized target_pos without panicking.
        assert_eq!(ai.lead_target_point(target_pos, target_vel, 0.0), target_pos);
        assert_eq!(ai.lead_target_point(target_pos, [f64::NAN, 0.0, 0.0], 2600.0), target_pos);
        assert_eq!(ai.lead_target_point([f64::NAN; 3], target_vel, 2600.0), [0.0, 0.0, 0.0]);

        let pursuit = ai.step(&tech, Some(target_pos), Some(target_vel), false, None, dt);
        assert_eq!(pursuit.mode, BanditTechnicalAiMode::Pursuit);
        assert!(pursuit.aim_point.is_some());

        // 3. Detonation cleanly dismounts all 4 surviving crew exactly once (#1367).
        assert!(tech.apply_damage(tech.max_health));
        let death_step = ai.step(&tech, Some(target_pos), Some(target_vel), false, None, dt);
        assert_eq!(death_step.mode, BanditTechnicalAiMode::Detonated);
        assert_eq!(death_step.dismounted.len(), 4);
        assert!(ai.has_dismounted_on_death());
        assert_eq!(ai.active_crew_count(), 0);
        for member in &death_step.dismounted {
            assert!(is_finite_vec3(member.position));
            assert!(member.yaw_rad.is_finite());
            assert!(member.hp_fraction_remaining > 0.0 && member.hp_fraction_remaining < 1.0);
            assert!(member.shield_depleted);
        }
        let second_call = ai.step(&tech, None, None, false, None, dt);
        assert!(second_call.dismounted.is_empty(), "detonation dismount must fire once");
    }
}
