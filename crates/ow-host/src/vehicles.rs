//! Owner: lane PHASE-C3 (Catch-A-Ride Vehicle Driving Physics, Mounted Turret & Station Kiosk).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Clean-room host stand-in simulation for Borderlands 2 Catch-A-Ride vehicles:
//! - Vehicle archetypes ([`VehicleChassisKind`]: `LightRunner` Outrunner and `BanditTechnical`),
//!   mounted turrets ([`VehicleTurretKind`]: `MachineGun`, `RocketLauncher`, `SawbladeLauncher`),
//!   and 4 clean-room paint presets ([`VehicleSkinTint`], [`VEHICLE_SKIN_PRESETS`]).
//! - Deterministic arcade driving physics ([`VehicleInstance`], [`VehicleControlInput`],
//!   [`VehicleStepReport`]) in UE3's left-handed Z-up coordinate frame (`+X` forward at yaw 0,
//!   `+Y` right, `+Z` up), including acceleration, braking, reverse, speed-scaled steering,
//!   handbrake powerslide drift, boost fuel drain/recharge, ground height snapping, smooth
//!   slope pitch/roll alignment, mounted turret cadence & normalized aim shots, roadkill ram
//!   damage scaling, safe side dismount offsets, 3rd-person trailing chase camera pose, damage,
//!   and destruction.
//! - Catch-A-Ride station kiosk state & world manager ([`CatchARideStation`],
//!   [`CatchARideMenuState`], [`VehicleWorldManager`]) supporting up to 2 deployed vehicles per
//!   map ([`MAX_DEPLOYED_VEHICLES`]), oldest-vehicle eviction, vehicle-enabled vs vehicle-free
//!   map gating, enter/exit seat transitions, and procedural 3D draw proxies
//!   ([`VehicleRenderProxy`]).
//!
//! **Status: UNVERIFIED in the running game** (`AGENTS.md` rules 4 & 7).
//! All speeds, accelerations, grip curves, boost drain/recharge rates, turret fire intervals,
//! projectile speeds, damages, spread angles, roadkill ram thresholds, dismount offsets, chase
//! camera distances, station placement coordinates, paint tints, and the 2-vehicle map cap are
//! clean-room host stand-in tunings awaiting live `bl-sdk` calibration against the running game.
//! No game-derived assets, coordinates, or payloads are embedded (`AGENTS.md` rule 1), and all
//! unit tests use synthetic fixtures only (`AGENTS.md` rule 9).

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use ow_core::num::{atan2_f64, cos_f64, exp_f64, pow_f64, sin_f64, sqrt_f64};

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

/// Stand-in Catch-A-Ride station position for vehicle-enabled maps (`UNVERIFIED` clean-room placeholder).
const DEFAULT_STANDIN_STATION_POS: [f64; 3] = [320.0, 0.0, 0.0];
/// Stand-in Catch-A-Ride digistruct spawn pad position for vehicle-enabled maps (`UNVERIFIED`).
const DEFAULT_STANDIN_SPAWN_PAD: [f64; 3] = [760.0, 0.0, 0.0];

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

/// Mounted vehicle weapon archetype (`UNVERIFIED` host stand-in combat tuning).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VehicleTurretKind {
    /// Rapid-fire ballistic turret (`UNVERIFIED`).
    #[default]
    MachineGun,
    /// Slow-cadence high-explosive rocket pod (`UNVERIFIED`).
    RocketLauncher,
    /// Heavy bandit sawblade/catapult launcher with splash radius (`UNVERIFIED`).
    SawbladeLauncher,
}

impl VehicleTurretKind {
    /// All turret archetypes in deterministic order.
    pub const fn all() -> &'static [VehicleTurretKind] {
        &[
            VehicleTurretKind::MachineGun,
            VehicleTurretKind::RocketLauncher,
            VehicleTurretKind::SawbladeLauncher,
        ]
    }

    /// Human-readable display label (`UNVERIFIED` host stand-in).
    pub const fn label(self) -> &'static str {
        match self {
            Self::MachineGun => "Machine Gun",
            Self::RocketLauncher => "Rocket Launcher",
            Self::SawbladeLauncher => "Sawblade Launcher",
        }
    }

    /// Seconds between consecutive shots (`UNVERIFIED` host stand-in).
    pub const fn fire_interval_sec(self) -> f32 {
        match self {
            Self::MachineGun => 0.11,
            Self::RocketLauncher => 1.15,
            Self::SawbladeLauncher => 0.85,
        }
    }

    /// Base damage per shot at level 1 (`UNVERIFIED` host stand-in).
    pub const fn base_damage(self) -> f32 {
        match self {
            Self::MachineGun => 28.0,
            Self::RocketLauncher => 165.0,
            Self::SawbladeLauncher => 140.0,
        }
    }

    /// Level-scaled damage per shot (`UNVERIFIED` host stand-in).
    pub fn damage_at_level(self, player_level: u8) -> f32 {
        self.base_damage() * level_scale(player_level)
    }

    /// Projectile muzzle velocity in uu/s (`UNVERIFIED` host stand-in).
    pub const fn projectile_speed_uu(self) -> f32 {
        match self {
            Self::MachineGun => 5200.0,
            Self::RocketLauncher => 2400.0,
            Self::SawbladeLauncher => 2900.0,
        }
    }

    /// Half-angle firing spread cone in radians (`UNVERIFIED` host stand-in).
    pub const fn spread_rad(self) -> f32 {
        match self {
            Self::MachineGun => 0.022,
            Self::RocketLauncher => 0.008,
            Self::SawbladeLauncher => 0.012,
        }
    }

    /// Splash explosion radius in uu (`0.0` for ballistic rounds; `UNVERIFIED` host stand-in).
    pub const fn explosive_radius_uu(self) -> f32 {
        match self {
            Self::MachineGun => 0.0,
            Self::RocketLauncher => 260.0,
            Self::SawbladeLauncher => 180.0,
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
    /// Cumulative wheel roll angle in radians for 3D proxy animation.
    pub wheel_spin_rad: f32,
    pub destroyed: bool,
    /// Remaining wreck linger/respawn countdown (seconds) after destruction.
    pub respawn_timer_sec: f32,
    /// Deterministic shot counter for repeatable micro-spread patterns.
    shot_sequence: u32,
    /// One-shot flag so destruction triggered via [`Self::apply_damage`] is also reported on the
    /// next [`Self::step`] tick.
    pending_destroyed_report: bool,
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
            destroyed: false,
            respawn_timer_sec: 0.0,
            shot_sequence: 0,
            pending_destroyed_report: false,
        }
    }

    /// Seats the driver in this vehicle. Returns `false` if already occupied or destroyed.
    pub fn enter_driver(&mut self) -> bool {
        if self.destroyed || self.driver_seated {
            return false;
        }
        self.driver_seated = true;
        true
    }

    /// Exits the driver seat and returns a safe side dismount world position perpendicular to the
    /// vehicle's current yaw (driver-side left, strictly outside the chassis hull; `UNVERIFIED`).
    pub fn exit_driver(&mut self) -> [f64; 3] {
        self.driver_seated = false;
        self.boost_active = false;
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

    /// Applies positive finite damage to the vehicle. Returns `true` on the hit that transitions
    /// the vehicle into the destroyed state.
    pub fn apply_damage(&mut self, amount: f32) -> bool {
        if self.destroyed || !amount.is_finite() || amount <= 0.0 {
            return false;
        }
        if !self.health.is_finite() {
            self.health = self.max_health;
        }
        self.health = (self.health - amount).max(0.0);
        if self.health <= 0.0 {
            self.mark_destroyed();
            return true;
        }
        false
    }

    /// Returns proportional roadkill ram damage for the vehicle's current planar speed (`0.0`
    /// below [`RAM_DAMAGE_MIN_SPEED_UU`] or while destroyed; `UNVERIFIED` host stand-in).
    pub fn ram_damage_at_current_speed(&self) -> f32 {
        if self.destroyed || !self.speed_uu.is_finite() || self.speed_uu < RAM_DAMAGE_MIN_SPEED_UU {
            return 0.0;
        }
        let excess = self.speed_uu - RAM_DAMAGE_MIN_SPEED_UU;
        let ref_span = (self.chassis.top_speed_uu() - RAM_DAMAGE_MIN_SPEED_UU).max(1.0);
        let ratio = excess / ref_span;
        let scaled_base = RAM_DAMAGE_BASE_AT_TOP_SPEED
            * self.chassis.ram_damage_mult()
            * level_scale(self.level);
        (scaled_base * ratio).max(0.0)
    }

    /// Computes a 3rd-person trailing chase camera pose `(position, yaw_rad, pitch_rad)` orbiting
    /// behind the vehicle using `aim_yaw_rad` and `aim_pitch_rad` (`UNVERIFIED` host stand-in).
    pub fn chase_camera_pose(&self, aim_yaw_rad: f64, aim_pitch_rad: f64) -> ([f64; 3], f64, f64) {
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
        let anchor_z =
            safe_pos[2] + f64::from(self.chassis.half_extents_uu()[2]) + CHASE_CAM_HEIGHT_UU;

        let cam_x = safe_pos[0] - look[0] * dist;
        let cam_y = safe_pos[1] - look[1] * dist;
        let min_z = safe_pos[2] + CHASE_CAM_MIN_Z_CLEARANCE_UU;
        let cam_z = (anchor_z - look[2] * dist).max(min_z);
        ([cam_x, cam_y, cam_z], cam_yaw, cam_pitch)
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
            boost_glow: if self.boost_glow.is_finite() {
                self.boost_glow.clamp(0.0, 1.0)
            } else {
                0.0
            },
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
        self.sanitize_internal_state();

        let mut report = VehicleStepReport::default();

        // Catch health externally reduced to <= 0 or pending destruction from `apply_damage`.
        if !self.destroyed && self.health <= 0.0 {
            self.mark_destroyed();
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

        // Tick destruction wreck timer.
        if self.destroyed {
            self.respawn_timer_sec = (self.respawn_timer_sec - dt_f32).max(0.0);
        }

        // Tick turret cooldown regardless of seat state.
        self.turret_cooldown_sec = (self.turret_cooldown_sec - dt_f32).max(0.0);

        // Sanitize control inputs.
        let active_driver = self.driver_seated && !self.destroyed;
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

        // Boost fuel drain & delayed smooth recharge.
        let wants_boost = active_driver && input.boost && self.boost_fuel > 0.0;
        if wants_boost {
            self.boost_active = true;
            self.boost_fuel = (self.boost_fuel - BOOST_DRAIN_RATE_PER_SEC * dt_f32).max(0.0);
            self.boost_recharge_delay_sec = BOOST_RECHARGE_DELAY_SEC;
        } else {
            self.boost_active = false;
            if self.boost_recharge_delay_sec > 0.0 {
                self.boost_recharge_delay_sec =
                    (self.boost_recharge_delay_sec - dt_f32).max(0.0);
            } else if !self.destroyed {
                self.boost_fuel =
                    (self.boost_fuel + BOOST_RECHARGE_RATE_PER_SEC * dt_f32).min(1.0);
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
        let top_speed = f64::from(if self.boost_active {
            self.chassis.boost_speed_uu()
        } else {
            self.chassis.top_speed_uu()
        });
        let accel = f64::from(if self.boost_active {
            self.chassis.boost_accel_uu()
        } else {
            self.chassis.accel_uu()
        });
        let reverse_speed = f64::from(self.chassis.reverse_speed_uu());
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

        // Horizontal position integration.
        self.position[0] += self.velocity[0] * dt;
        self.position[1] += self.velocity[1] * dt;

        // Vertical ground snapping & airborne gravity.
        let valid_ground_z = ground_z.filter(|z| z.is_finite());
        match valid_ground_z {
            Some(gz) => {
                if self.position[2] <= gz + GROUND_SNAP_TOLERANCE_UU && self.velocity[2] <= 50.0 {
                    self.position[2] = gz;
                    self.velocity[2] = 0.0;
                } else {
                    self.velocity[2] =
                        (self.velocity[2] - VEHICLE_GRAVITY_UU * dt).max(-VEHICLE_MAX_FALL_SPEED_UU);
                    self.position[2] += self.velocity[2] * dt;
                    if self.position[2] <= gz {
                        self.position[2] = gz;
                        self.velocity[2] = 0.0;
                    }
                }
            }
            None => {
                // No floor surface supplied: damp vertical drift smoothly instead of falling into void.
                self.velocity[2] *= exp_f64(-6.0 * dt);
                self.position[2] += self.velocity[2] * dt;
            }
        }

        // Smooth pitch/roll alignment to supplied ground normal (UE3 left-handed Z-up axes).
        let (target_pitch, target_roll) = target_slope_angles(self.yaw_rad, ground_normal);
        let align_alpha = 1.0 - exp_f64(-SLOPE_ALIGN_RATE_PER_SEC * dt);
        self.pitch_rad = (self.pitch_rad + (target_pitch - self.pitch_rad) * align_alpha)
            .clamp(-MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);
        self.roll_rad = (self.roll_rad + (target_roll - self.roll_rad) * align_alpha)
            .clamp(-MAX_SLOPE_TILT_RAD, MAX_SLOPE_TILT_RAD);

        // Update planar speed and visual wheel rotation.
        let planar_speed =
            sqrt_f64(self.velocity[0] * self.velocity[0] + self.velocity[1] * self.velocity[1]);
        self.speed_uu = planar_speed as f32;
        let wheel_radius = f64::from(self.chassis.wheel_radius_uu()).max(1.0);
        let spin_delta = (v_fwd * dt) / wheel_radius;
        self.wheel_spin_rad = wrap_angle_rad(f64::from(self.wheel_spin_rad) + spin_delta) as f32;

        // Mounted turret aim tracking & firing cadence.
        if active_driver {
            if input.turret_yaw_rad.is_finite() {
                self.turret_yaw_rad = wrap_angle_rad(f64::from(input.turret_yaw_rad));
            }
            if input.turret_pitch_rad.is_finite() {
                self.turret_pitch_rad =
                    f64::from(input.turret_pitch_rad).clamp(TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD);
            }
            if input.fire_turret && self.turret_cooldown_sec <= 0.0 {
                let shot = self.emit_turret_shot();
                report.shots_fired.push(shot);
                self.turret_cooldown_sec = self.turret.fire_interval_sec();
                self.shot_sequence = self.shot_sequence.wrapping_add(1);
            }
        }

        self.sanitize_internal_state();
        report.boost_active = self.boost_active;
        report.ram_impulse_speed_uu = self.ram_impulse_speed();
        report
    }

    fn ram_impulse_speed(&self) -> f32 {
        if !self.destroyed && self.speed_uu.is_finite() && self.speed_uu >= RAM_DAMAGE_MIN_SPEED_UU
        {
            self.speed_uu
        } else {
            0.0
        }
    }

    fn mark_destroyed(&mut self) {
        self.destroyed = true;
        self.health = 0.0;
        self.driver_seated = false;
        self.boost_active = false;
        self.boost_glow = 0.0;
        self.respawn_timer_sec = VEHICLE_DESTROYED_LINGER_SEC;
        self.pending_destroyed_report = true;
    }

    fn emit_turret_shot(&self) -> VehicleTurretShot {
        let [fwd, right, up] = vehicle_axes(self.yaw_rad, self.pitch_rad, self.roll_rad);
        let mount = self.chassis.turret_mount_offset_uu();
        let origin = [
            (self.position[0] + fwd[0] * mount[0] + right[0] * mount[1] + up[0] * mount[2]) as f32,
            (self.position[1] + fwd[1] * mount[0] + right[1] * mount[1] + up[1] * mount[2]) as f32,
            (self.position[2] + fwd[2] * mount[0] + right[2] * mount[1] + up[2] * mount[2]) as f32,
        ];

        // Deterministic micro-spread inside the turret's cone (zero RNG, fully reproducible).
        let spread = f64::from(self.turret.spread_rad());
        let phase = f64::from(self.shot_sequence % 16) * (TAU / 16.0);
        let ring = if self.shot_sequence == 0 { 0.0 } else { 0.5 };
        let aim_yaw = wrap_angle_rad(self.turret_yaw_rad + cos_f64(phase) * spread * ring);
        let aim_pitch = (self.turret_pitch_rad + sin_f64(phase) * spread * ring)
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
            speed_uu: self.turret.projectile_speed_uu(),
            damage: self.turret.damage_at_level(self.level),
            explosive_radius_uu: self.turret.explosive_radius_uu(),
            turret: self.turret,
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
        self.turret_pitch_rad =
            sanitize_clamped_f64(self.turret_pitch_rad, TURRET_MIN_PITCH_RAD, TURRET_MAX_PITCH_RAD);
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
        self.respawn_timer_sec =
            if self.respawn_timer_sec.is_finite() && self.respawn_timer_sec >= 0.0 {
                self.respawn_timer_sec
            } else {
                0.0
            };
        self.skin_index %= VEHICLE_SKIN_PRESETS.len();
    }
}

/// Interactive Catch-A-Ride station kiosk placement on a map (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct CatchARideStation {
    pub position: [f64; 3],
    pub spawn_pad: [f64; 3],
    pub spawn_yaw_rad: f64,
    pub map_name: String,
    pub interact_radius_uu: f64,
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
        Self {
            position: sanitize_vec3_f64(position, [0.0, 0.0, 0.0]),
            spawn_pad: sanitize_vec3_f64(spawn_pad, [0.0, 0.0, 0.0]),
            spawn_yaw_rad: sanitize_angle_rad(spawn_yaw_rad, 0.0),
            map_name: map_name.into(),
            interact_radius_uu: safe_radius,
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
    pub fn for_map(map_name: &str, supports_vehicles: bool) -> Self {
        let stations = if supports_vehicles {
            vec![CatchARideStation::new(
                DEFAULT_STANDIN_STATION_POS,
                DEFAULT_STANDIN_SPAWN_PAD,
                0.0,
                map_name,
                DEFAULT_STATION_INTERACT_RADIUS_UU,
            )]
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
    /// Enforces [`MAX_DEPLOYED_VEHICLES`] by evicting the oldest deployed vehicle (index `0`)
    /// before inserting the new one, updating [`Self::active_vehicle_idx`] if needed.
    pub fn deploy_vehicle(
        &mut self,
        station_idx: usize,
        chassis: VehicleChassisKind,
        turret: VehicleTurretKind,
        skin_idx: usize,
        player_level: u8,
    ) -> Option<usize> {
        let station = self.stations.get(station_idx)?.clone();
        while self.vehicles.len() >= MAX_DEPLOYED_VEHICLES {
            self.vehicles.remove(0);
            self.active_vehicle_idx = match self.active_vehicle_idx {
                Some(0) | None => None,
                Some(idx) => Some(idx - 1),
            };
        }
        let vehicle = VehicleInstance::new(
            chassis,
            turret,
            skin_idx,
            player_level,
            station.spawn_pad,
            station.spawn_yaw_rad,
        );
        self.vehicles.push(vehicle);
        let new_idx = self.vehicles.len() - 1;
        self.menu.selected_vehicle_slot = new_idx;
        Some(new_idx)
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
        let idx = self.active_vehicle_idx?;
        let vehicle = self.vehicles.get_mut(idx)?;
        let report = vehicle.step(input, ground_z, ground_normal, dt_sec);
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
        let active_idx = self.active_vehicle_idx;
        let mut active_report = None;
        for (idx, vehicle) in self.vehicles.iter_mut().enumerate() {
            if Some(idx) == active_idx {
                let report = vehicle.step(active_input, ground_z, ground_normal, dt_sec);
                if vehicle.destroyed || !vehicle.driver_seated {
                    self.active_vehicle_idx = None;
                }
                active_report = Some(report);
            } else {
                let _ = vehicle.step(VehicleControlInput::default(), None, None, dt_sec);
            }
        }
        active_report
    }

    /// Builds 3D render proxies for every deployed vehicle on the map (`UNVERIFIED` host stand-in).
    pub fn render_proxies(&self) -> Vec<VehicleRenderProxy> {
        self.vehicles.iter().map(VehicleInstance::render_proxy).collect()
    }

    fn enter_vehicle_index(&mut self, vehicle_idx: usize) -> Option<VehicleSeatTransition> {
        if vehicle_idx >= self.vehicles.len() {
            return None;
        }
        if self.vehicles[vehicle_idx].destroyed {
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
    assert_send::<CatchARideMenuState>();
    assert_send::<VehicleRenderProxy>();
    assert_send::<PadObstacle>();
    assert_send::<SpawnPadCheck>();
    assert_send::<BoostCurveConfig>();
    assert_send::<BoostCurveState>();
    assert_send::<VehicleSuspensionState>();
    assert_send::<VehiclePhysicsClampReport>();
};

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
        let mut v = VehicleInstance::new(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            1,
            [0.0, 0.0, 0.0],
            0.0,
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
}
