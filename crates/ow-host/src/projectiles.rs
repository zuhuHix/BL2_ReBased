//! Owner: lane W1-GUN-FIRING-LOGIC (`lane/w1-generic-part-driven-gun-firing-and-projectiles`).
//!
//! Deterministic projectile simulation (`ProjectileWorld`) and elemental status-effect / DOT tracker
//! (`TargetStatusTracker`) for Borderlands 2 weapons in `ow-host`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! ## Verification status
//! Live-confirmed formulas cite exact rows of `docs/verification/WEAPON_PROJECTILES.md`:
//! - **Confirmed live**:
//!   - Light bullets fly straight at `Speed * WeaponProjectileSpeedMultiplier`, no gravity, damage on arrival
//!     (`WEAPON_PROJECTILES.md:58`).
//!   - `AirFriction` step `vel *= (1.0 - air_friction * dt)` — negative values (`-10.0` / `-6.0` on Torgue gyrojets)
//!     accelerate smoothly per frame (`WEAPON_PROJECTILES.md:59`; host adds a finite safety cap of
//!     [`MAX_PROJECTILE_SPEED_UU_S`] = `250_000.0 uu/s`, UNVERIFIED).
//!   - Rocket `MaxSpeed = SpeedFormula * WeaponProjectileSpeedMultiplier` (`WEAPON_PROJECTILES.md:60`); weapon rockets
//!     do not fall (`gravity = 0.0`), while Tediore thrown weapons fall at `GravityScaling * 1000.0`
//!     (`WEAPON_PROJECTILES.md:61`).
//!   - Spread disc distribution via `ow_combat::firing::spread_offset` (`WEAPON_PROJECTILES.md:63`, section 10).
//!   - `bDisableRadiusDamageFalloff` full splash damage inside radius (`WEAPON_PROJECTILES.md:66`) and
//!     `ow_combat::firing::radius_damage_scale` (`CalcRadiusDamageScale`) band falloff (`WEAPON_PROJECTILES.md:67`).
//!   - Elemental DOT `0.33 s` clock via `ow_combat::firing::dot_advance` / `dot_finish` (`WEAPON_PROJECTILES.md:69`,
//!     94 live ticks, ratio `1.00000`).
//!   - Tediore reload throw damage = `card_damage * rounds_left`, `50%` direct + `50%` radius-120 splash with
//!     explosive falloff (`WEAPON_PROJECTILES.md:73`).
//! - **UNVERIFIED in the running game (host simulation models)**:
//!   - Pattern offset application in aim local frame (`WEAPON_PROJECTILES.md:64`).
//!   - Wide `TraceExtent` box/cylinder sweep (`WEAPON_PROJECTILES.md:77`).
//!   - Ricochet reflection elasticity ([`DEFAULT_BOUNCE_ELASTICITY`]) and mid-flight split-projectile primitive.
//!   - Status proc level-difference scaling (`WEAPON_PROJECTILES.md:79`), shock single-entry refresh vs fire/corrosive
//!     parallel stacks (`WEAPON_PROJECTILES.md:70`), Slag `2.0x` damage multiplier (UVHM `3.0x` unmodelled), and
//!     non-flesh entries of [`element_surface_multiplier`] (flesh fire `1.5x` and corrosive `0.9x` noted live in
//!     `WEAPON_PROJECTILES.md:102`).
//!   - Ballistic grenade pool ([`GrenadePool`], [`GrenadeDelivery`], [`GrenadeArchetype`], [`GrenadePayload`],
//!     [`GrenadeSpec`], [`GrenadeSignal`], [`ActiveGrenadeVisual`], [`grenade_aoe_damage`]; lanes WD1 / WB-3
//!     host stand-in, UNVERIFIED in the running game).
//!   - Anatomical weakpoint crit spheres ([`PawnCritTarget`], [`trace_against_targets`], [`ray_intersect_crit_spheres`];
//!     lane WB-3 host stand-in, UNVERIFIED in the running game).

use ow_combat::firing::{
    DOT_PERIOD, Falloff, Offset, Vec3 as CombatVec3, dot_advance, dot_finish, momentum_velocity, pattern_offset,
    radius_damage_scale, radius_status_scale, spread_offset,
};
use ow_core::DetMap;
use ow_core::num::{acos_f64, atan2_f64, cos_f64, sin_f64, sqrt_f64};
use ow_core::rand::{CrtStream, GameRng, frand_f32};
use ow_core::units::Rotator;
use ow_object::ids::ObjRef;

use crate::movement::collide::{CollisionWorld, Shape};
use crate::movement::geom::{V3, add, dot, is_finite, length, normalize, scale, sub};
use crate::vfx::VfxElement;
use crate::weapon::{MAX_HOST_PELLETS, PawnShotHit, PawnTarget, TraceTarget, apply_spread_to_aim, ray_intersect_shape};
use crate::weapon_firing_data::{
    DEFAULT_TEDIORE_THROW_LIFETIME_S, DamageElement, MAX_AIR_FRICTION_ABS, MAX_GRAVITY_SCALE,
    MAX_PROJECTILE_LIFETIME_S, MAX_SPLASH_RADIUS_UU, MIN_PROJECTILE_LIFETIME_S, SplashSpec, StatusEffectSpec,
    TedioreThrowSpec, WeaponFireKind, WeaponFiringProfile,
};

/// Hard cap on simultaneously simulated projectiles in [`ProjectileWorld`] (host memory/CPU bound, UNVERIFIED).
pub const MAX_ACTIVE_PROJECTILES: usize = 512;

/// Hard cap on simultaneously active elemental status effects per target pawn (host bound, UNVERIFIED).
pub const MAX_ACTIVE_EFFECTS_PER_TARGET: usize = 16;

/// Finite velocity safety cap in uu/s for accelerating negative-`AirFriction` projectiles (live gyrojets reached
/// `120_000 uu/s` uncapped in `WEAPON_PROJECTILES.md:59`; cap is a host numeric guard, UNVERIFIED).
pub const MAX_PROJECTILE_SPEED_UU_S: f64 = 250_000.0;

/// Maximum `dt` accepted per [`ProjectileWorld::step`] call before clamping (host hitch guard, UNVERIFIED).
pub const MAX_PROJECTILE_STEP_DT_S: f64 = 30.0;

/// Maximum substep size used when a single [`ProjectileWorld::step`] call exceeds `0.10 s` (host hitch guard, UNVERIFIED).
pub const MAX_PROJECTILE_SUBSTEP_S: f64 = 0.05;

/// Default fixed physics tick (`1 / 60 s`) for [`ProjectileWorld::step_fixed`] guaranteeing identical trajectories
/// across `60 Hz`, `144 Hz`, and `240 Hz` framerates including accelerating gyrojets (`UNVERIFIED` host step).
pub const PROJECTILE_FIXED_STEP_S: f64 = 1.0 / 60.0;

/// Upper bound on fixed substeps executed in a single [`ProjectileWorld::step_fixed`] call (`UNVERIFIED` host guard).
pub const MAX_PROJECTILE_FIXED_STEPS_PER_CALL: usize = 600;

/// Base UE3/BL2 gravity acceleration for thrown/arcing projectiles, uu/s^2 (live Tediore pistol throw measured `vz`
/// slope `-850 = 0.85 * 1000`, `WEAPON_PROJECTILES.md:61`).
pub const GRAVITY_BASE_UU_S2: f64 = 1_000.0;

/// Default bounce velocity retention on surface reflection (host stand-in, UNVERIFIED).
pub const DEFAULT_BOUNCE_ELASTICITY: f64 = 0.85;

/// Slag damage multiplier on non-slag incoming damage (NVHM/TVHM `2.0x`; UVHM `3.0x` not modelled, UNVERIFIED).
pub const SLAG_DAMAGE_MULTIPLIER: f64 = 2.0;

/// Live-observed Slag duration in seconds (`WEAPON_PROJECTILES.md` section 4, UNVERIFIED in cooked recipe).
pub const SLAG_DEFAULT_DURATION_S: f64 = 8.0;

/// Explosive damage type's live-confirmed falloff bands (`MaxDamageRadius = 0.3`, `MinDamageRadius = 0.9`,
/// `MinDamagePercent = 0.6`; `WEAPON_PROJECTILES.md:67,73`).
pub const EXPLOSIVE_FALLOFF: Falloff = Falloff {
    max_damage_radius: 0.3,
    min_damage_radius: 0.9,
    min_damage_percent: 0.6,
};

/// Cooked `Default__WillowProjectile` / `Default__Behavior_Explode` `InstigatorSelfDamageScale` for weapon rockets
/// (`1.0`; script-read `WillowPawn.AdjustDamage`, UNVERIFIED live).
pub const DEFAULT_ROCKET_SELF_DAMAGE_SCALE: f64 = 1.0;

/// Cooked `Startup.upk` `Grenade_DefaultFrag` `InstigatorSelfDamageScale` (`1.0`; UNVERIFIED live).
pub const DEFAULT_GRENADE_SELF_DAMAGE_SCALE: f64 = 1.0;

/// Cooked `Startup.upk` Tediore reload-throw `InstigatorSelfDamageScale` (`0.5`; Gunerang `0.2`; UNVERIFIED live).
pub const DEFAULT_TEDIORE_SELF_DAMAGE_SCALE: f64 = 0.5;

/// Cooked `Startup.upk` standard weapon rocket explosion `Behavior_Explode` momentum (`10,000.0`; UNVERIFIED live).
pub const COOKED_ROCKET_SPLASH_MOMENTUM: f64 = 10_000.0;

/// Cooked `Startup.upk` manufacturer rocket `MaxSpeed` defaults in uu/s (`WEAPON_PROJECTILES.md:60` speed formula
/// confirmed live; per-brand values cooked, UNVERIFIED live).
pub const COOKED_BANDIT_MALIWAN_ROCKET_SPEED_UU_S: f64 = 3_000.0;
pub const COOKED_TEDIORE_ROCKET_SPEED_UU_S: f64 = 3_300.0;
pub const COOKED_TORGUE_ROCKET_SPEED_UU_S: f64 = 2_600.0;
pub const COOKED_VLADOF_ROCKET_SPEED_UU_S: f64 = 5_200.0;

/// Torgue gyrojet launch speeds (uu/s) and negative `AirFriction` (`1/s`): AR (`1000`, `-10.0`) and Shotgun
/// (`600`, `-6.0`) confirmed live at `WEAPON_PROJECTILES.md:59`; Pistol (`800`, `-8.0`) cooked in `Startup.upk`
/// (UNVERIFIED live).
pub const COOKED_TORGUE_AR_GYROJET_SPEED_UU_S: f64 = 1_000.0;
pub const COOKED_TORGUE_AR_AIR_FRICTION: f64 = -10.0;
pub const COOKED_TORGUE_PISTOL_GYROJET_SPEED_UU_S: f64 = 800.0;
pub const COOKED_TORGUE_PISTOL_AIR_FRICTION: f64 = -8.0;
pub const COOKED_TORGUE_SHOTGUN_GYROJET_SPEED_UU_S: f64 = 600.0;
pub const COOKED_TORGUE_SHOTGUN_AIR_FRICTION: f64 = -6.0;

/// Live-confirmed grenade release delay from pressing throw to projectile spawn, seconds (`0.52-0.53 s`, 4/4 throws;
/// `WEAPON_PROJECTILES.md:455`).
pub const GRENADE_THROW_RELEASE_DELAY_S: f32 = 0.52;

/// Live-confirmed total grenade throw lockout duration from press to next throw ready, seconds (`1.04-1.19 s`, 4/4
/// throws; `WEAPON_PROJECTILES.md:456`).
pub const GRENADE_THROW_LOCKOUT_S: f32 = 1.05;

/// Script-read `WillowProjectile.DoHitWall` resting speed threshold below which a bouncing projectile comes to rest,
/// uu/s (UNVERIFIED live).
pub const GRENADE_AT_REST_SPEED_THRESHOLD_UU_S: f32 = 20.0;

/// Deterministic grenade throw animation/release timer matching live measurements in `WEAPON_PROJECTILES.md:455-456`
/// (release projectile at `0.52 s`, next throw unlocked at `1.05 s`, 4/4 live throws).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrenadeThrowTimer {
    elapsed_s: f32,
    active: bool,
    released: bool,
    release_delay_s: f32,
    lockout_s: f32,
}

impl Default for GrenadeThrowTimer {
    fn default() -> Self {
        Self::new()
    }
}

impl GrenadeThrowTimer {
    pub const fn new() -> Self {
        Self {
            elapsed_s: 0.0,
            active: false,
            released: false,
            release_delay_s: GRENADE_THROW_RELEASE_DELAY_S,
            lockout_s: GRENADE_THROW_LOCKOUT_S,
        }
    }

    /// True while a throw is in progress (locked out from starting another throw).
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// True after the projectile has been released during the current throw lockout.
    pub const fn has_released(&self) -> bool {
        self.released
    }

    /// Starts a new grenade throw if not currently locked out. Returns `true` when accepted.
    pub fn begin_throw(&mut self) -> bool {
        if self.active {
            return false;
        }
        self.elapsed_s = 0.0;
        self.active = true;
        self.released = false;
        true
    }

    /// Advances the throw timer by `dt` seconds. Returns `true` on the exact step the grenade projectile releases
    /// (`elapsed >= 0.52 s`), and clears lockout once `elapsed >= 1.05 s`.
    pub fn tick(&mut self, dt: f32) -> bool {
        if !self.active || !(dt.is_finite() && dt > 0.0) {
            return false;
        }
        self.elapsed_s += dt;
        let mut release_now = false;
        if !self.released && self.elapsed_s + 1e-4 >= self.release_delay_s {
            self.released = true;
            release_now = true;
        }
        if self.elapsed_s + 1e-4 >= self.lockout_s {
            self.active = false;
            self.released = false;
            self.elapsed_s = 0.0;
        }
        release_now
    }
}

/// Evaluates `Engine.Actor.TakeRadiusDamage` cylinder-adjusted splash scale: reduces center-to-center distance by the
/// target's collision cylinder radius (`(center_dist - target_cylinder_radius).max(0.0)`) before applying
/// `ow_combat::firing::radius_damage_scale` (consistent with live observation at `WEAPON_PROJECTILES.md:526` where a
/// `500 uu` blast struck a pawn at `523 uu` center distance; exact cylinder-edge formula script-read, UNVERIFIED live).
pub fn radius_damage_scale_to_cylinder(
    center_dist: f64,
    target_cylinder_radius: f64,
    blast_radius: f64,
    falloff: &Falloff,
    full_damage: bool,
) -> f64 {
    if !(center_dist.is_finite() && blast_radius.is_finite() && blast_radius > 0.0) {
        return 0.0;
    }
    let cyl_r = if target_cylinder_radius.is_finite() && target_cylinder_radius > 0.0 {
        target_cylinder_radius
    } else {
        0.0
    };
    let adj_dist = (center_dist - cyl_r).max(0.0);
    radius_damage_scale(adj_dist, blast_radius, falloff, full_damage)
}

/// Computes `WillowProjectile.SetVelocityAndAcceleration` initial `(velocity, acceleration)` in world space:
/// `Velocity = MaxSpeed * Normal(direction); Velocity.Z += UpwardVelocityBonus; Acceleration = AccelRate * Normal(Velocity)`
/// (script-read, UNVERIFIED live).
pub fn rocket_launch_velocity_and_accel(
    direction: V3,
    max_speed: f64,
    upward_velocity_bonus: f64,
    accel_rate: f64,
) -> Option<(V3, V3)> {
    if !(max_speed.is_finite() && max_speed > 0.0) {
        return None;
    }
    let dir = normalize(direction)?;
    let mut vel = scale(dir, max_speed.min(MAX_PROJECTILE_SPEED_UU_S));
    if upward_velocity_bonus.is_finite() {
        vel[2] += upward_velocity_bonus;
    }
    let accel = if accel_rate.is_finite() && accel_rate != 0.0 {
        let v_dir = normalize(vel).unwrap_or(dir);
        scale(v_dir, accel_rate)
    } else {
        [0.0; 3]
    };
    Some((vel, accel))
}

/// Computes radial rocket-jump / splash knockback velocity change `[vx, vy, vz]` in uu/s for a pawn of `pawn_mass`
/// at `pawn_location` relative to an explosion at `explosion_origin` (`Pawn.TakeDamage`: `momentum / mass`, NOT scaled
/// down by `InstigatorSelfDamageScale`; script-read, UNVERIFIED live).
pub fn rocket_jump_velocity_impulse(
    explosion_origin: V3,
    pawn_location: V3,
    splash: &SplashSpec,
    pawn_mass: f64,
) -> V3 {
    if !(is_finite(explosion_origin)
        && is_finite(pawn_location)
        && splash.radius.is_finite()
        && splash.radius > 0.0
        && splash.momentum.is_finite()
        && pawn_mass.is_finite()
        && pawn_mass >= 0.0)
    {
        return [0.0; 3];
    }
    let delta = sub(pawn_location, explosion_origin);
    let dist = length(delta);
    let scale_dmg = radius_damage_scale(dist, splash.radius, &splash.falloff, splash.full_damage);
    if scale_dmg <= 0.0 {
        return [0.0; 3];
    }
    let dir = normalize(delta).unwrap_or([0.0, 0.0, 1.0]);
    let mom = scale(dir, splash.momentum * scale_dmg);
    let dv = momentum_velocity(&CombatVec3 { x: mom[0], y: mom[1], z: mom[2] }, pawn_mass);
    [dv.x, dv.y, dv.z]
}

/// Point-ray collision shape (zero extent).
const POINT_RAY: Shape = Shape::Cylinder { radius: 0.0, half_height: 0.0 };

/// Category of a simulated projectile in [`ProjectileWorld`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectileKind {
    LightBullet,
    Rocket,
    ThrownWeapon,
    /// Parabolic enemy-thrown ice/rock boulder (e.g. Bullymong / Knuckle Dragger `Projectile_IceRock`;
    /// HOST STAND-IN, UNVERIFIED in game).
    ThrownRock,
    /// Parabolic explosive artillery shell fired by Boom's Big Bertha cannon in `SouthernShelf_P`
    /// (HOST STAND-IN, UNVERIFIED in game).
    CannonShell,
    SplitChild,
}

/// Default collision and visual radius (uu) of Boom's Big Bertha explosive cannon shell (`UNVERIFIED`).
pub const BIG_BERTHA_SHELL_RADIUS_UU: f64 = 24.0;
/// Default AoE blast radius (uu) of Boom's Big Bertha explosive cannon shell (`UNVERIFIED`).
pub const BIG_BERTHA_BLAST_RADIUS_UU: f64 = 360.0;
/// Default downward gravity acceleration (uu/s^2) of Boom's Big Bertha arcing cannon shell (`UNVERIFIED`).
pub const BIG_BERTHA_GRAVITY_UU_S2: f64 = 900.0;
/// Default radial knockback momentum of Boom's Big Bertha cannon shell splash (`UNVERIFIED`).
pub const BIG_BERTHA_SPLASH_MOMENTUM: f64 = 14_000.0;
/// Default max flight lifetime (seconds) of Boom's Big Bertha cannon shell (`UNVERIFIED`).
pub const BIG_BERTHA_MAX_LIFETIME_S: f64 = 6.0;

/// Per-frame 3D visual & telegraph sample for an active [`ProjectileKind::CannonShell`] in flight
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CannonShellVisualSample {
    pub id: u64,
    pub pos: V3,
    pub prev_pos: V3,
    pub vel: V3,
    pub radius_uu: f32,
    pub blast_radius_uu: f32,
    pub age_s: f64,
}

/// Default collision and visual radius (uu) of a Bullymong-thrown ice/rock boulder (`56 uu` diameter,
/// clearly readable at `300..1500 uu`; HOST STAND-IN, UNVERIFIED in game).
pub const THROWN_ROCK_DEFAULT_RADIUS_UU: f64 = 28.0;

/// Default impact shatter VFX / splash radius (uu) when a thrown rock collides with terrain or a pawn
/// (HOST STAND-IN, UNVERIFIED in game).
pub const THROWN_ROCK_SHATTER_RADIUS_UU: f64 = 110.0;

/// Default tumble angular rate (rad/s) for a spinning 3D thrown rock in flight (HOST STAND-IN, UNVERIFIED).
pub const THROWN_ROCK_DEFAULT_TUMBLE_RAD_S: f64 = 7.5;

/// Default max lifetime (seconds) for an enemy thrown rock projectile (HOST STAND-IN, UNVERIFIED).
pub const THROWN_ROCK_MAX_LIFETIME_S: f64 = 5.0;

/// Per-frame 3D visual sample for an active [`ProjectileKind::ThrownRock`] in flight, driving
/// tumbled boulder mesh rendering + trailing snow/ice dust puffs (HOST STAND-IN, UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThrownRockVisualSample {
    pub id: u64,
    pub pos: V3,
    pub prev_pos: V3,
    pub vel: V3,
    pub radius_uu: f32,
    pub tumble_angles_rad: [f32; 3],
    pub dust_trail_points: [[f32; 3]; 3],
    pub age_s: f64,
    pub is_ice_rock: bool,
}

/// Clean-room faceted 3D boulder mesh geometry (`vertices`, flat per-triangle outward `normals`,
/// triangle `indices`) used to render visible thrown ice/rock boulders in flight when no cooked
/// static mesh is bound yet (HOST STAND-IN, UNVERIFIED).
#[derive(Debug, Clone, PartialEq)]
pub struct BoulderMeshGeometry {
    pub vertices: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

/// Generates a crisp, watertight faceted 3D rock/ice boulder mesh derived from a perturbed regular
/// icosahedron (`20` jagged rock facets, `60` flat-shaded vertices with unit outward normals) scaled
/// to `radius_uu` (clamped to `[4.0, 256.0]`; clean-room HOST STAND-IN, UNVERIFIED).
pub fn generate_faceted_boulder_mesh(radius_uu: f32, seed: u64) -> BoulderMeshGeometry {
    let base_r = if radius_uu.is_finite() && radius_uu > 0.0 {
        f64::from(radius_uu.clamp(4.0, 256.0))
    } else {
        THROWN_ROCK_DEFAULT_RADIUS_UU
    };
    let phi = 0.5 * (1.0 + sqrt_f64(5.0));
    let mut raw_verts = Vec::with_capacity(12);
    for sa in [-1.0_f64, 1.0] {
        for sb in [-1.0_f64, 1.0] {
            raw_verts.push([sa, sb * phi, 0.0]);
            raw_verts.push([0.0, sa, sb * phi]);
            raw_verts.push([sb * phi, 0.0, sa]);
        }
    }
    let mut perturbed = [[0.0_f64; 3]; 12];
    for (i, v) in raw_verts.iter().enumerate() {
        let mut h = seed
            .wrapping_add((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
            .wrapping_add(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        let u = ((h >> 40) as f64) / ((1u64 << 24) as f64);
        // Jagged rock silhouette: radial factor in [0.78, 1.18] with slight Z flattening.
        let r = base_r * (0.78 + 0.40 * u);
        let unit = normalize(*v).unwrap_or([0.0, 0.0, 1.0]);
        perturbed[i] = [unit[0] * r, unit[1] * r, unit[2] * r * 0.88];
    }
    // Every triangle of a regular icosahedron consists of three mutually adjacent vertices at edge^2 == 4.0.
    let edge_sq = |a: [f64; 3], b: [f64; 3]| {
        let d = sub(a, b);
        dot(d, d)
    };
    let mut vertices = Vec::with_capacity(60);
    let mut normals = Vec::with_capacity(60);
    let mut indices = Vec::with_capacity(60);
    for i in 0..12 {
        for j in (i + 1)..12 {
            if (edge_sq(raw_verts[i], raw_verts[j]) - 4.0).abs() > 1e-3 {
                continue;
            }
            for k in (j + 1)..12 {
                if (edge_sq(raw_verts[i], raw_verts[k]) - 4.0).abs() > 1e-3
                    || (edge_sq(raw_verts[j], raw_verts[k]) - 4.0).abs() > 1e-3
                {
                    continue;
                }
                let (a, b, c) = (perturbed[i], perturbed[j], perturbed[k]);
                let ab = sub(b, a);
                let ac = sub(c, a);
                let cross = [
                    ab[1] * ac[2] - ab[2] * ac[1],
                    ab[2] * ac[0] - ab[0] * ac[2],
                    ab[0] * ac[1] - ab[1] * ac[0],
                ];
                let centroid = [
                    (a[0] + b[0] + c[0]) / 3.0,
                    (a[1] + b[1] + c[1]) / 3.0,
                    (a[2] + b[2] + c[2]) / 3.0,
                ];
                let mut n = normalize(cross).unwrap_or([0.0, 0.0, 1.0]);
                let (v0, v1, v2) = if dot(n, centroid) < 0.0 {
                    n = scale(n, -1.0);
                    (a, c, b)
                } else {
                    (a, b, c)
                };
                let n_f32 = [n[0] as f32, n[1] as f32, n[2] as f32];
                let base_idx = vertices.len() as u32;
                for pt in [v0, v1, v2] {
                    vertices.push([pt[0] as f32, pt[1] as f32, pt[2] as f32]);
                    normals.push(n_f32);
                }
                indices.push(base_idx);
                indices.push(base_idx + 1);
                indices.push(base_idx + 2);
            }
        }
    }
    BoulderMeshGeometry {
        vertices,
        normals,
        indices,
    }
}

/// Computes the column-major 4x4 world matrix for a tumbling 3D boulder [`ThrownRockVisualSample`]
/// centered at `sample.pos`, scaled by `sample.radius_uu` (clamped `[4.0, 256.0]`), and rotated by
/// `sample.tumble_angles_rad` (`[rx, ry, rz]`). Returns `None` if any coordinate is non-finite
/// (**UNVERIFIED** host rendering helper).
pub fn boulder_world_matrix(sample: &ThrownRockVisualSample) -> Option<[[f32; 4]; 4]> {
    if !sample.pos.iter().all(|v| v.is_finite())
        || !sample.tumble_angles_rad.iter().all(|v| v.is_finite())
        || !(sample.radius_uu.is_finite() && sample.radius_uu > 0.0)
    {
        return None;
    }
    let s = f64::from(sample.radius_uu.clamp(4.0, 256.0));
    let (sx, cx) = (
        sin_f64(f64::from(sample.tumble_angles_rad[0])),
        cos_f64(f64::from(sample.tumble_angles_rad[0])),
    );
    let (sy, cy) = (
        sin_f64(f64::from(sample.tumble_angles_rad[1])),
        cos_f64(f64::from(sample.tumble_angles_rad[1])),
    );
    let (sz, cz) = (
        sin_f64(f64::from(sample.tumble_angles_rad[2])),
        cos_f64(f64::from(sample.tumble_angles_rad[2])),
    );
    // R = Rz * Ry * Rx, columns scaled by `s`.
    let r00 = cz * cy * s;
    let r10 = sz * cy * s;
    let r20 = -sy * s;

    let r01 = (cz * sy * sx - sz * cx) * s;
    let r11 = (sz * sy * sx + cz * cx) * s;
    let r21 = cy * sx * s;

    let r02 = (cz * sy * cx + sz * sx) * s;
    let r12 = (sz * sy * cx - cz * sx) * s;
    let r22 = cy * cx * s;

    Some([
        [r00 as f32, r10 as f32, r20 as f32, 0.0],
        [r01 as f32, r11 as f32, r21 as f32, 0.0],
        [r02 as f32, r12 as f32, r22 as f32, 0.0],
        [sample.pos[0] as f32, sample.pos[1] as f32, sample.pos[2] as f32, 1.0],
    ])
}

/// Visual rendering archetype derived from a live [`ActiveProjectile`] so `vfx.rs` / `play/drawer.rs`
/// can render distinct glowing projectile cores, exhaust ribbons, and smoke/elemental trails for
/// Torgue gyrojets, rockets, thrown Tediore guns, E-Tech/elemental plasma bolts, and normal bullets
/// (`UNVERIFIED` host visual classification).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectileVisualStyle {
    /// Accelerating or explosive Torgue-style gyrojet (`LightBullet` / `SplitChild` with `air_friction < 0`
    /// or `DamageElement::Explosive`): fiery yellow-orange glowing core + exhaust ribbon + smoke puffs.
    TorgueGyrojet,
    /// Dedicated launcher warhead (`ProjectileKind::Rocket`).
    Rocket,
    /// Tumbling Tediore reload-thrown weapon (`ProjectileKind::ThrownWeapon`).
    TedioreThrow,
    /// Non-normal elemental or wide-extent `LightBullet` / `SplitChild` (E-Tech darts, Maliwan plasma).
    ElementalPlasma,
    /// Standard kinetic bullet tracer (`LightBullet` / `SplitChild`).
    BulletTracer,
}

/// Clean-room elemental & manufacturer projectile trail rendering metadata derived from a live projectile or
/// [`ProjectileRenderSample`] (`UNVERIFIED` host visual classification).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalTrailMetadata {
    pub element: DamageElement,
    pub visual_style: ProjectileVisualStyle,
    /// Distinct sRGB core trail tint `[r, g, b]` in `0.0..=1.0`.
    pub trail_rgb: [f32; 3],
    /// Outer emissive glow intensity multiplier (`>= 0.0`).
    pub glow_intensity: f32,
    /// Suggested world-space ribbon width in uu (`> 0.0`).
    pub trail_width_uu: f32,
    /// True when this projectile carries a distinct elemental splash aura (e.g. Maliwan elemental bolts).
    pub has_elemental_splash_aura: bool,
    /// True when this projectile leaves a rocket/gyrojet exhaust smoke trail (e.g. Torgue gyrojets & rockets).
    pub has_smoke_trail: bool,
}

/// Computes distinct [`ElementalTrailMetadata`] for a projectile's element, visual style, and splash capability
/// (`UNVERIFIED` host visual metadata).
pub const fn elemental_trail_metadata_for(
    element: DamageElement,
    visual_style: ProjectileVisualStyle,
    has_splash: bool,
) -> ElementalTrailMetadata {
    let trail_rgb = match element {
        DamageElement::Fire => [1.0, 0.36, 0.08],
        DamageElement::Shock => [0.18, 0.72, 1.0],
        DamageElement::Corrosive => [0.35, 0.96, 0.16],
        DamageElement::Slag => [0.72, 0.18, 1.0],
        DamageElement::Explosive => [1.0, 0.68, 0.12],
        DamageElement::Normal => [1.0, 0.92, 0.72],
    };
    let (glow_intensity, trail_width_uu, has_smoke_trail) = match visual_style {
        ProjectileVisualStyle::TorgueGyrojet => (2.4, 5.5, true),
        ProjectileVisualStyle::Rocket => (2.2, 8.0, true),
        ProjectileVisualStyle::TedioreThrow => (1.8, 6.0, true),
        ProjectileVisualStyle::ElementalPlasma => (2.0, 4.5, false),
        ProjectileVisualStyle::BulletTracer => (1.0, 1.6, false),
    };
    let has_elemental_splash_aura =
        element.has_status_effect() && (has_splash || matches!(visual_style, ProjectileVisualStyle::ElementalPlasma));
    ElementalTrailMetadata {
        element,
        visual_style,
        trail_rgb,
        glow_intensity,
        trail_width_uu,
        has_elemental_splash_aura,
        has_smoke_trail,
    }
}

/// True when `profile` launches a Torgue-style rocket-propelled gyrojet or explosive round
/// (`WeaponFireKind::LightBullet` with accelerating negative `air_friction < 0.0` or
/// `DamageElement::Explosive`; `UNVERIFIED` host visual classification).
pub fn is_torgue_gyrojet_profile(profile: &WeaponFiringProfile) -> bool {
    profile.fire_kind == WeaponFireKind::LightBullet
        && (profile.air_friction < 0.0 || profile.element == DamageElement::Explosive)
}

/// One live projectile simulated by [`ProjectileWorld`].
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveProjectile {
    pub id: u64,
    pub kind: ProjectileKind,
    pub pos: V3,
    pub prev_pos: V3,
    pub vel: V3,
    pub air_friction: f64,
    pub gravity_uu_s2: f64,
    /// Constant world-space acceleration `[ax, ay, az]` in `uu/s^2` (`FiringModeDefinition.Acceleration`, e.g.
    /// Hail `Z = -1300`, Fibber `Z = -800`, Tinderbox `Z = -200`, Longbow `Z = -180`).
    pub acceleration_uu_s2: V3,
    pub trace_extent_uu: f64,
    pub damage: f64,
    pub element: DamageElement,
    pub splash: Option<SplashSpec>,
    pub status: Option<StatusEffectSpec>,
    pub max_bounces: u8,
    pub bounces_done: u8,
    pub age_s: f64,
    pub max_lifetime_s: f64,
    pub split_after_s: Option<(f64, u8, f64)>,
    pub owner_pawn: Option<ObjRef>,
    /// Optional explicit splash base damage (used by Tediore throws so `splash_fraction` is independent of
    /// `direct_fraction`; `None` computes `damage * splash.damage_scale`).
    splash_damage_override: Option<f64>,
    /// True when impact delivers damage solely via explosion splash (rockets and rocket split children).
    splash_only: bool,
    /// `WillowProjectile.bCauseRadiusDamageToInstigator` (default `true` on rockets & thrown weapons; evaluated only
    /// when `ProjectileWorld::allow_instigator_self_damage` is enabled to preserve legacy test defaults).
    cause_radius_damage_to_instigator: bool,
    /// `Behavior_Explode.InstigatorSelfDamageScale` (`1.0` rockets/grenades, `0.5` Tediore throws; applied in
    /// `WillowPawn.AdjustDamage` when `owner_pawn == Some(target.pawn)`).
    instigator_self_damage_scale: f64,
}

impl ActiveProjectile {
    /// True when this in-flight projectile is a Torgue-style rocket-propelled gyrojet or explosive round
    /// (`kind == LightBullet | SplitChild` with negative accelerating `air_friction < 0.0` or
    /// `DamageElement::Explosive`; `UNVERIFIED` host visual classification).
    pub fn is_torgue_gyrojet(&self) -> bool {
        matches!(self.kind, ProjectileKind::LightBullet | ProjectileKind::SplitChild)
            && (self.air_friction < 0.0 || self.element == DamageElement::Explosive)
    }

    /// Classifies this projectile's visual presentation archetype for 3D VFX rendering (`UNVERIFIED`).
    pub fn visual_style(&self) -> ProjectileVisualStyle {
        match self.kind {
            ProjectileKind::Rocket | ProjectileKind::CannonShell => ProjectileVisualStyle::Rocket,
            ProjectileKind::ThrownWeapon | ProjectileKind::ThrownRock => ProjectileVisualStyle::TedioreThrow,
            ProjectileKind::LightBullet | ProjectileKind::SplitChild => {
                if self.is_torgue_gyrojet() {
                    ProjectileVisualStyle::TorgueGyrojet
                } else if self.element != DamageElement::Normal || self.trace_extent_uu > 0.0 {
                    ProjectileVisualStyle::ElementalPlasma
                } else {
                    ProjectileVisualStyle::BulletTracer
                }
            }
        }
    }

    /// Returns distinct elemental & manufacturer trail metadata for this in-flight projectile (`UNVERIFIED`).
    pub fn elemental_trail_metadata(&self) -> ElementalTrailMetadata {
        elemental_trail_metadata_for(self.element, self.visual_style(), self.splash.is_some())
    }
}

/// A direct impact from a projectile or instant-hit pellet against a pawn or world brush.
#[derive(Debug, Clone, PartialEq)]
pub struct DirectHitEvent {
    pub projectile_id: u64,
    pub kind: ProjectileKind,
    /// `Some(pawn)` when a [`PawnTarget`] was struck; `None` when world geometry was struck.
    pub target: Option<ObjRef>,
    pub point: V3,
    pub normal: V3,
    pub direction: V3,
    pub damage: f64,
    pub element: DamageElement,
    pub is_crit: bool,
    pub bone_name: Option<String>,
    pub status: Option<StatusEffectSpec>,
    pub owner_pawn: Option<ObjRef>,
}

/// An area-of-effect splash damage hit against one [`PawnTarget`] in an explosion's radius.
#[derive(Debug, Clone, PartialEq)]
pub struct SplashHitEvent {
    pub projectile_id: u64,
    pub kind: ProjectileKind,
    pub origin: V3,
    pub target: ObjRef,
    pub distance: f64,
    pub radius_scale: f64,
    pub damage: f64,
    pub momentum: V3,
    pub element: DamageElement,
    pub status: Option<StatusEffectSpec>,
    pub status_radius_scale: f64,
    pub owner_pawn: Option<ObjRef>,
}

/// Lightweight render sample emitted per active projectile each simulation tick so a renderer (Wave 2) can draw
/// glowing bullet tracers, rocket orbs, and spinning thrown Tediore guns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectileRenderSample {
    pub id: u64,
    pub kind: ProjectileKind,
    pub pos: V3,
    pub prev_pos: V3,
    pub vel: V3,
    pub element: DamageElement,
    pub age_s: f64,
    pub trace_extent_uu: f64,
}

impl ProjectileRenderSample {
    /// Classifies this render sample into a [`ProjectileVisualStyle`] for `vfx.rs` / `play/drawer.rs`
    /// (`UNVERIFIED` host visual classification).
    pub fn visual_style(&self) -> ProjectileVisualStyle {
        match self.kind {
            ProjectileKind::Rocket | ProjectileKind::CannonShell => {
                if matches!(self.element, DamageElement::Explosive) {
                    ProjectileVisualStyle::TorgueGyrojet
                } else {
                    ProjectileVisualStyle::Rocket
                }
            }
            ProjectileKind::ThrownWeapon | ProjectileKind::ThrownRock => ProjectileVisualStyle::TedioreThrow,
            ProjectileKind::LightBullet | ProjectileKind::SplitChild => {
                if matches!(self.element, DamageElement::Explosive) {
                    ProjectileVisualStyle::TorgueGyrojet
                } else if !matches!(self.element, DamageElement::Normal) || self.trace_extent_uu > 0.0 {
                    ProjectileVisualStyle::ElementalPlasma
                } else {
                    ProjectileVisualStyle::BulletTracer
                }
            }
        }
    }

    /// Returns distinct elemental & manufacturer trail metadata for this render sample (`UNVERIFIED`).
    pub fn elemental_trail_metadata(&self) -> ElementalTrailMetadata {
        let style = self.visual_style();
        let has_splash = matches!(
            style,
            ProjectileVisualStyle::TorgueGyrojet
                | ProjectileVisualStyle::Rocket
                | ProjectileVisualStyle::TedioreThrow
                | ProjectileVisualStyle::ElementalPlasma
        );
        elemental_trail_metadata_for(self.element, style, has_splash)
    }
}

/// Lightweight explosion VFX trigger emitted whenever a projectile or instant-hit impact splashes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExplosionVfxEvent {
    pub origin: V3,
    pub normal: V3,
    pub radius: f64,
    pub element: DamageElement,
    pub kind: ProjectileKind,
}

/// Immediate trace result for one pellet of an `InstantHit` or `Beam` weapon.
#[derive(Debug, Clone, PartialEq)]
pub struct InstantHitResult {
    pub pellet_index: usize,
    pub origin: V3,
    pub direction: V3,
    pub end_point: V3,
    pub direct_hit: Option<DirectHitEvent>,
    pub splash_hits: Vec<SplashHitEvent>,
    pub explosion_vfx: Option<ExplosionVfxEvent>,
}

/// Output of [`ProjectileWorld::spawn_shot`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpawnShotReport {
    /// IDs of newly spawned in-flight projectiles (light bullets / rockets).
    pub spawned_ids: Vec<u64>,
    /// Immediate trace results for instant-hit / beam pellets.
    pub instant_hits: Vec<InstantHitResult>,
    /// World-space direction of every pellet generated for this shot (in pellet order).
    pub pellet_directions: Vec<V3>,
}

/// Output of one [`ProjectileWorld::step`] simulation tick.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectileStepReport {
    pub direct_hits: Vec<DirectHitEvent>,
    pub splash_hits: Vec<SplashHitEvent>,
    pub explosions: Vec<ExplosionVfxEvent>,
    pub render_samples: Vec<ProjectileRenderSample>,
    pub bounced_ids: Vec<u64>,
    pub split_parent_ids: Vec<u64>,
    pub expired_ids: Vec<u64>,
}

/// Wraps a [`PawnTarget`] with optional world-space anatomical crit-zone spheres `(center_uu, radius_uu)`
/// (e.g. Bullymong face, Loader eye & shoulder joints; `UNVERIFIED` host stand-in).
///
/// When `crit_spheres` is empty, hit detection falls back cleanly to `target.head_zone_fraction`.
#[derive(Debug, Clone, PartialEq)]
pub struct PawnCritTarget {
    pub target: PawnTarget,
    /// Optional world-space `(center_uu, radius_uu)` anatomical weakpoints (`UNVERIFIED` host stand-in).
    /// When empty, hit detection falls back to `target.head_zone_fraction`.
    pub crit_spheres: Vec<([f32; 3], f32)>,
}

impl PawnCritTarget {
    /// Creates a [`PawnCritTarget`] with empty `crit_spheres` (falling back to `target.head_zone_fraction`).
    pub fn from_target(target: PawnTarget) -> Self {
        Self {
            target,
            crit_spheres: Vec::new(),
        }
    }

    /// Attaches world-space `(center_uu, radius_uu)` anatomical crit-zone spheres (`UNVERIFIED` host stand-in).
    pub fn with_crit_spheres(mut self, crit_spheres: Vec<([f32; 3], f32)>) -> Self {
        self.crit_spheres = crit_spheres;
        self
    }
}

impl From<PawnTarget> for PawnCritTarget {
    fn from(target: PawnTarget) -> Self {
        Self::from_target(target)
    }
}

/// Tests a ray `(origin, unit dir)` up to `max_dist` against world-space anatomical weakpoint spheres
/// `(center_uu, radius_uu)` expanded by `extra_extent_uu` (`UNVERIFIED` host stand-in).
///
/// Returns the nearest hit `(distance, hit_point, outward_normal, sphere_index)` with `distance < max_dist`,
/// ignoring non-finite or non-positive-radius spheres.
pub fn ray_intersect_crit_spheres(
    origin: V3,
    dir: V3,
    max_dist: f64,
    crit_spheres: &[([f32; 3], f32)],
    extra_extent_uu: f64,
) -> Option<(f64, V3, V3, usize)> {
    if !(is_finite(origin) && is_finite(dir) && max_dist.is_finite() && max_dist > 0.0) {
        return None;
    }
    let ext = if extra_extent_uu.is_finite() && extra_extent_uu > 0.0 {
        extra_extent_uu
    } else {
        0.0
    };
    let mut best_dist = max_dist;
    let mut best: Option<(f64, V3, V3, usize)> = None;
    for (idx, &(center_f32, radius_f32)) in crit_spheres.iter().enumerate() {
        if !(is_finite_f3(center_f32) && radius_f32.is_finite() && radius_f32 > 0.0) {
            continue;
        }
        let center = [
            f64::from(center_f32[0]),
            f64::from(center_f32[1]),
            f64::from(center_f32[2]),
        ];
        let r = f64::from(radius_f32) + ext;
        if !(r.is_finite() && r > 0.0) {
            continue;
        }
        let m = sub(origin, center);
        let b = dot(m, dir);
        let c = dot(m, m) - r * r;
        if c > 0.0 && b > 0.0 {
            continue;
        }
        let disc = b * b - c;
        if !disc.is_finite() || disc < 0.0 {
            continue;
        }
        let t = if c <= 0.0 {
            0.0
        } else {
            let root = -b - sqrt_f64(disc);
            if root > 0.0 { root } else { 0.0 }
        };
        if !t.is_finite() || t >= best_dist {
            continue;
        }
        let point = add(origin, scale(dir, t));
        if !is_finite(point) {
            continue;
        }
        let normal = normalize(sub(point, center)).unwrap_or_else(|| scale(dir, -1.0));
        best_dist = t;
        best = Some((t, point, normal, idx));
    }
    best
}

fn target_pair_plain(target: &PawnTarget) -> (&PawnTarget, &[([f32; 3], f32)]) {
    (target, &[])
}

fn target_pair_crit(target: &PawnCritTarget) -> (&PawnTarget, &[([f32; 3], f32)]) {
    (&target.target, target.crit_spheres.as_slice())
}

fn sweep_segment_impl<T, F>(
    collision: &CollisionWorld,
    targets: &[T],
    as_target: F,
    origin: V3,
    dir: V3,
    distance: f64,
    extent_uu: f64,
    owner_pawn: Option<ObjRef>,
) -> Option<TraceTarget>
where
    F: Fn(&T) -> (&PawnTarget, &[([f32; 3], f32)]),
{
    if !(is_finite(origin) && is_finite(dir) && distance.is_finite() && distance > 0.0) {
        return None;
    }
    let dir = normalize(dir)?;
    let ext = if extent_uu.is_finite() && extent_uu > 0.0 { extent_uu } else { 0.0 };
    let sweep_shape = if ext > 0.0 {
        Shape::Cylinder { radius: ext, half_height: ext }
    } else {
        POINT_RAY
    };
    let end = add(origin, scale(dir, distance));
    let trace = collision.trace(&sweep_shape, origin, end);
    let (mut best_dist, mut best) = match trace.brush {
        Some(brush) => {
            let d = trace.fraction * distance;
            let mut hit = crate::weapon::ShotHit { point: trace.end, normal: trace.normal, brush, distance: d };
            if length(hit.normal) < 1e-9 {
                hit.normal = scale(dir, -1.0);
            }
            (d, Some(TraceTarget::World(hit)))
        }
        None => (distance, None),
    };

    for entry in targets {
        let (target, crit_spheres) = as_target(entry);
        if owner_pawn == Some(target.pawn) || !is_finite(target.location) {
            continue;
        }
        let expanded = expand_shape(target.shape, ext);
        let body_hit = ray_intersect_shape(origin, dir, best_dist, target.location, expanded)
            .filter(|(d, _, _)| *d < best_dist);

        if !crit_spheres.is_empty() {
            // Anatomical weakpoint spheres override the coarse `head_zone_fraction` band (`UNVERIFIED` host model).
            if let Some((d_s, pt_s, n_s, _sphere_idx)) =
                ray_intersect_crit_spheres(origin, dir, best_dist, crit_spheres, ext)
            {
                let bone_name = target
                    .head_bone
                    .clone()
                    .or_else(|| Some("CritZone".to_string()));
                best_dist = d_s;
                best = Some(TraceTarget::Pawn(PawnShotHit {
                    pawn: target.pawn,
                    point: pt_s,
                    normal: n_s,
                    distance: d_s,
                    is_crit: true,
                    bone_name,
                }));
            } else if let Some((d_body, pt_body, n_body)) = body_hit {
                best_dist = d_body;
                best = Some(TraceTarget::Pawn(PawnShotHit {
                    pawn: target.pawn,
                    point: pt_body,
                    normal: n_body,
                    distance: d_body,
                    is_crit: false,
                    bone_name: None,
                }));
            }
        } else if let Some((d, point, normal)) = body_hit {
            let half_h = target.shape.half_height();
            let frac = if target.head_zone_fraction.is_finite() {
                target.head_zone_fraction.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let crit_z_min = target.location[2] + half_h - (2.0 * half_h) * frac;
            let is_crit = frac > 0.0 && point[2] >= crit_z_min - 1e-6;
            let bone_name = if is_crit { target.head_bone.clone() } else { None };
            best_dist = d;
            best = Some(TraceTarget::Pawn(PawnShotHit {
                pawn: target.pawn,
                point,
                normal,
                distance: d,
                is_crit,
                bone_name,
            }));
        }
    }
    best
}

/// Traces a segment `origin -> origin + dir * distance` against `collision` and `targets` (skipping `owner_pawn`),
/// expanding both the world brush sweep and pawn bounds by `extent_uu` when `extent_uu > 0.0` (wide `TraceExtent`,
/// `WEAPON_PROJECTILES.md:77`, UNVERIFIED).
pub fn sweep_segment_world_and_pawns(
    collision: &CollisionWorld,
    targets: &[PawnTarget],
    origin: V3,
    dir: V3,
    distance: f64,
    extent_uu: f64,
    owner_pawn: Option<ObjRef>,
) -> Option<TraceTarget> {
    sweep_segment_impl(collision, targets, target_pair_plain, origin, dir, distance, extent_uu, owner_pawn)
}

/// Traces a segment `origin -> origin + dir * distance` against `collision` and anatomical [`PawnCritTarget`]s
/// (skipping `owner_pawn`), checking each target's world-space `crit_spheres` and falling back to
/// `head_zone_fraction` when `crit_spheres` is empty (`UNVERIFIED` host stand-in).
pub fn trace_against_targets(
    collision: &CollisionWorld,
    targets: &[PawnCritTarget],
    origin: V3,
    dir: V3,
    distance: f64,
    extent_uu: f64,
    owner_pawn: Option<ObjRef>,
) -> Option<TraceTarget> {
    sweep_segment_impl(collision, targets, target_pair_crit, origin, dir, distance, extent_uu, owner_pawn)
}

fn expand_shape(shape: Shape, extra: f64) -> Shape {
    if extra <= 0.0 {
        return shape;
    }
    match shape {
        Shape::Cylinder { radius, half_height } => {
            Shape::Cylinder { radius: radius + extra, half_height: half_height + extra }
        }
        Shape::Capsule { radius, half_height } => {
            Shape::Capsule { radius: radius + extra, half_height: half_height + extra }
        }
        other => other,
    }
}

fn target_cylinder_radius(shape: Shape) -> f64 {
    match shape {
        Shape::Cylinder { radius, .. } | Shape::Capsule { radius, .. } => radius.max(0.0),
        _ => 0.0,
    }
}

/// Evaluates `Behavior_Explode` splash damage (`ow_combat::firing::radius_damage_scale`) across all `targets` within
/// `spec.radius`.
///
/// - When `allow_self_damage` is `false`, `owner_pawn` is skipped (legacy host default).
/// - When `allow_self_damage` is `true` (`WillowProjectile.bCauseRadiusDamageToInstigator`), `owner_pawn` receives
///   self-damage scaled by `instigator_self_damage_scale` (`WillowPawn.AdjustDamage`: `1.0` rockets/grenades, `0.5`
///   Tediore throws) and FULL radial knockback `momentum` (enabling rocket-jumping).
/// - Honors `Status_Amp.bNoStatusEffectChanceFalloff = true` (`Startup.upk` / `WillowPawn.TakeRadiusDamage`): Slag
///   splash keeps `status_radius_scale = 1.0` across the entire blast radius.
#[allow(clippy::too_many_arguments)]
fn evaluate_splash_impl<T, F>(
    projectile_id: u64,
    kind: ProjectileKind,
    origin: V3,
    spec: &SplashSpec,
    base_splash_damage: f64,
    status: Option<StatusEffectSpec>,
    owner_pawn: Option<ObjRef>,
    allow_self_damage: bool,
    instigator_self_damage_scale: f64,
    targets: &[T],
    as_target: F,
    out_hits: &mut Vec<SplashHitEvent>,
) where
    F: Fn(&T) -> (&PawnTarget, &[([f32; 3], f32)]),
{
    if !(spec.radius.is_finite() && spec.radius > 0.0 && base_splash_damage.is_finite() && base_splash_damage >= 0.0) {
        return;
    }
    let self_scale = if instigator_self_damage_scale.is_finite() && instigator_self_damage_scale >= 0.0 {
        instigator_self_damage_scale
    } else {
        1.0
    };
    for entry in targets {
        let (target, _) = as_target(entry);
        if !is_finite(target.location) {
            continue;
        }
        let is_self = owner_pawn == Some(target.pawn);
        if is_self && !allow_self_damage {
            continue;
        }
        let delta = sub(target.location, origin);
        let dist = length(delta);
        let scale_dmg = radius_damage_scale(dist, spec.radius, &spec.falloff, spec.full_damage);
        if scale_dmg <= 0.0 {
            continue;
        }
        let damage = if is_self {
            base_splash_damage * scale_dmg * self_scale
        } else {
            base_splash_damage * scale_dmg
        };
        let dir = normalize(delta).unwrap_or([0.0, 0.0, 1.0]);
        let mom_mag = if spec.momentum.is_finite() { spec.momentum * scale_dmg } else { 0.0 };
        let momentum = scale(dir, mom_mag);
        // `Startup.upk` `Status_Amp` (Slag) sets `bNoStatusEffectChanceFalloff = True` (`WillowPawn.TakeRadiusDamage`).
        let status_r_scale = if status.is_some_and(|s| s.element == DamageElement::Slag) {
            1.0
        } else {
            radius_status_scale(dist, target_cylinder_radius(target.shape), spec.radius)
        };
        out_hits.push(SplashHitEvent {
            projectile_id,
            kind,
            origin,
            target: target.pawn,
            distance: dist,
            radius_scale: scale_dmg,
            damage,
            momentum,
            element: spec.element,
            status,
            status_radius_scale: status_r_scale,
            owner_pawn,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_splash(
    projectile_id: u64,
    kind: ProjectileKind,
    origin: V3,
    spec: &SplashSpec,
    base_splash_damage: f64,
    status: Option<StatusEffectSpec>,
    owner_pawn: Option<ObjRef>,
    allow_self_damage: bool,
    instigator_self_damage_scale: f64,
    targets: &[PawnTarget],
    out_hits: &mut Vec<SplashHitEvent>,
) {
    evaluate_splash_impl(
        projectile_id,
        kind,
        origin,
        spec,
        base_splash_damage,
        status,
        owner_pawn,
        allow_self_damage,
        instigator_self_damage_scale,
        targets,
        target_pair_plain,
        out_hits,
    );
}

/// Computes one pellet's combined pattern + spread offset in rotator units (`WEAPON_PROJECTILES.md` section 3,
/// `NATIVE_WEAPON_FIRING.md` sections 1.2-1.4).
pub fn sample_pellet_offset(
    pattern: &ow_combat::firing::Pattern,
    spread_degrees: f64,
    pattern_index: &mut i32,
    rng: &mut GameRng,
) -> Offset {
    let pat = if !pattern.lines.is_empty() {
        let stream = rng.crt(CrtStream::FiringSpread);
        let pick = if pattern.fire_randomly { f64::from(frand_f32(stream)) } else { 0.0 };
        let t = f64::from(frand_f32(stream));
        pattern_offset(pattern, spread_degrees, pattern_index, pick, t)
    } else {
        Offset::default()
    };
    let spr = if spread_degrees.is_finite() && spread_degrees > 0.0 {
        let stream = rng.crt(CrtStream::FiringSpread);
        let r1 = f64::from(frand_f32(stream));
        let r2 = f64::from(frand_f32(stream));
        spread_offset(spread_degrees, r1, r2)
    } else {
        Offset::default()
    };
    Offset {
        pitch: pat.pitch + spr.pitch,
        yaw: pat.yaw + spr.yaw,
    }
}

/// Builds an orthonormal `(forward, right, up)` basis around unit vector `forward`.
fn basis_from_forward(forward: V3) -> (V3, V3, V3) {
    let f = normalize(forward).unwrap_or([1.0, 0.0, 0.0]);
    let ref_up = if f[2].abs() < 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
    // right = normalize(ref_up x f) in UE3 Z-up left-handed coordinates, keeping orthogonal vectors.
    let rx = ref_up[1] * f[2] - ref_up[2] * f[1];
    let ry = ref_up[2] * f[0] - ref_up[0] * f[2];
    let rz = ref_up[0] * f[1] - ref_up[1] * f[0];
    let r = normalize([rx, ry, rz]).unwrap_or([0.0, 1.0, 0.0]);
    let ux = f[1] * r[2] - f[2] * r[1];
    let uy = f[2] * r[0] - f[0] * r[2];
    let uz = f[0] * r[1] - f[1] * r[0];
    let u = normalize([ux, uy, uz]).unwrap_or([0.0, 0.0, 1.0]);
    (f, r, u)
}

/// Bounded, deterministic projectile simulation container (`MAX_ACTIVE_PROJECTILES = 512`).
#[derive(Debug, Clone, Default)]
pub struct ProjectileWorld {
    next_id: u64,
    projectiles: Vec<ActiveProjectile>,
    /// When `true`, explosions with `cause_radius_damage_to_instigator` hit `owner_pawn` using
    /// `instigator_self_damage_scale` (`WillowProjectile.bCauseRadiusDamageToInstigator` + `WillowPawn.AdjustDamage`)
    /// plus full radial knockback (default `false` for backwards compatibility with existing host tests).
    allow_instigator_self_damage: bool,
    /// Residual time accumulator for [`ProjectileWorld::step_fixed`] (`UNVERIFIED` host fixed-step accumulator).
    fixed_accum_s: f64,
}

impl ProjectileWorld {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            projectiles: Vec::new(),
            allow_instigator_self_damage: false,
            fixed_accum_s: 0.0,
        }
    }

    /// Enables or disables instigator splash self-damage & knockback (`WillowProjectile.bCauseRadiusDamageToInstigator`,
    /// script-read, UNVERIFIED live).
    pub fn with_instigator_self_damage(mut self, allow: bool) -> Self {
        self.allow_instigator_self_damage = allow;
        self
    }

    /// Sets whether explosions may damage and knock back their own `owner_pawn`.
    pub fn set_allow_instigator_self_damage(&mut self, allow: bool) {
        self.allow_instigator_self_damage = allow;
    }

    /// True when instigator splash self-damage & knockback is enabled on this world.
    pub const fn allow_instigator_self_damage(&self) -> bool {
        self.allow_instigator_self_damage
    }

    /// Overrides `bCauseRadiusDamageToInstigator` and `InstigatorSelfDamageScale` on one active projectile by `id`
    /// (e.g. Gunerang `0.2`, custom rocket launcher `1.0`). Returns `true` if found.
    pub fn set_projectile_self_damage(
        &mut self,
        projectile_id: u64,
        cause_self_damage: bool,
        self_damage_scale: f64,
    ) -> bool {
        let Some(p) = self.projectiles.iter_mut().find(|p| p.id == projectile_id) else {
            return false;
        };
        p.cause_radius_damage_to_instigator = cause_self_damage;
        if self_damage_scale.is_finite() && self_damage_scale >= 0.0 {
            p.instigator_self_damage_scale = self_damage_scale;
        }
        true
    }

    /// Applies `WillowProjectile.SetVelocityAndAcceleration` (`AccelRate * Normal(Velocity)`) onto one active
    /// projectile by `id`. Returns `true` if found.
    pub fn set_projectile_forward_accel_rate(&mut self, projectile_id: u64, accel_rate_uu_s2: f64) -> bool {
        let Some(p) = self.projectiles.iter_mut().find(|p| p.id == projectile_id) else {
            return false;
        };
        if !accel_rate_uu_s2.is_finite() {
            return false;
        }
        if let Some(dir) = normalize(p.vel) {
            p.acceleration_uu_s2 = scale(dir, accel_rate_uu_s2);
            true
        } else {
            false
        }
    }

    pub fn active(&self) -> &[ActiveProjectile] {
        &self.projectiles
    }

    /// Returns current-tick [`ProjectileRenderSample`] visual snapshots for all active in-flight
    /// projectiles (promoting Torgue gyrojets to rocket-orb + smoke-trail visuals; `UNVERIFIED`).
    pub fn active_visuals(&self) -> Vec<ProjectileRenderSample> {
        self.projectiles.iter().map(render_sample_of).collect()
    }

    /// Returns per-frame 3D boulder visual samples (tumble Euler angles + snow/ice dust trail)
    /// for every active [`ProjectileKind::ThrownRock`] currently in flight (`UNVERIFIED`).
    pub fn active_thrown_rock_visuals(&self) -> Vec<ThrownRockVisualSample> {
        self.projectiles
            .iter()
            .filter(|p| p.kind == ProjectileKind::ThrownRock)
            .map(thrown_rock_visual_of)
            .collect()
    }

    /// Spawns a visible 3D enemy-thrown parabolic ice/rock boulder (`ProjectileKind::ThrownRock`)
    /// flying along an exact ballistic gravity arc with wide sphere/cylinder [`CollisionWorld`]
    /// hit detection and an impact shatter burst (`ExplosionVfxEvent`; HOST STAND-IN, UNVERIFIED).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_enemy_thrown_rock(
        &mut self,
        origin: V3,
        initial_velocity: V3,
        gravity_uu_s2: f64,
        damage: f64,
        radius_uu: f64,
        element: DamageElement,
        owner_pawn: Option<ObjRef>,
    ) -> Option<u64> {
        if !is_finite(origin)
            || !is_finite(initial_velocity)
            || !gravity_uu_s2.is_finite()
            || gravity_uu_s2 < 0.0
            || !damage.is_finite()
            || damage < 0.0
        {
            return None;
        }
        let speed = length(initial_velocity);
        if !speed.is_finite() || speed <= 1e-3 {
            return None;
        }
        let clamped_vel = if speed > MAX_PROJECTILE_SPEED_UU_S {
            scale(initial_velocity, MAX_PROJECTILE_SPEED_UU_S / speed)
        } else {
            initial_velocity
        };
        let rock_radius = if radius_uu.is_finite() && radius_uu > 0.0 {
            radius_uu.clamp(6.0, 96.0)
        } else {
            THROWN_ROCK_DEFAULT_RADIUS_UU
        };
        let id = self.alloc_id();
        let proj = ActiveProjectile {
            id,
            kind: ProjectileKind::ThrownRock,
            pos: origin,
            prev_pos: origin,
            vel: clamped_vel,
            air_friction: 0.0,
            gravity_uu_s2,
            acceleration_uu_s2: [0.0; 3],
            trace_extent_uu: rock_radius,
            damage,
            element,
            splash: Some(SplashSpec {
                radius: THROWN_ROCK_SHATTER_RADIUS_UU,
                damage_scale: 0.35,
                full_damage: false,
                falloff: EXPLOSIVE_FALLOFF,
                momentum: 50_000.0,
                element,
            }),
            status: None,
            max_bounces: 0,
            bounces_done: 0,
            age_s: 0.0,
            max_lifetime_s: THROWN_ROCK_MAX_LIFETIME_S,
            split_after_s: None,
            owner_pawn,
            splash_damage_override: None,
            splash_only: false,
            cause_radius_damage_to_instigator: false,
            instigator_self_damage_scale: 0.0,
        };
        Some(self.push_bounded(proj))
    }

    /// Bridges an [`crate::ai::EnemyProjectileShot`] directly into [`ProjectileWorld`]:
    /// - [`crate::ai::EnemyProjectileKind::BigBerthaCannonShell`] spawns as an arcing explosive
    ///   [`ProjectileKind::CannonShell`] with AoE blast radius and radial knockback momentum,
    /// - [`crate::ai::EnemyProjectileKind::TechnicalRocket`] spawns as an explosive
    ///   [`ProjectileKind::Rocket`] with finite velocity/gravity/bounds guards,
    /// - [`crate::ai::EnemyProjectileKind::TechnicalMgBurst`] spawns as a velocity-clamped
    ///   [`ProjectileKind::LightBullet`],
    /// - ballistic Bullymong boulder shots spawn as visible [`ProjectileKind::ThrownRock`] boulders,
    /// - straight ranged shots spawn as [`ProjectileKind::LightBullet`] (HOST STAND-IN, UNVERIFIED).
    pub fn spawn_from_enemy_shot(
        &mut self,
        shot: &crate::ai::EnemyProjectileShot,
        owner_pawn: Option<ObjRef>,
    ) -> Option<u64> {
        let origin = [
            f64::from(shot.origin[0]),
            f64::from(shot.origin[1]),
            f64::from(shot.origin[2]),
        ];
        let vel = [
            f64::from(shot.initial_velocity[0]),
            f64::from(shot.initial_velocity[1]),
            f64::from(shot.initial_velocity[2]),
        ];
        if !is_finite(origin) || !is_finite(vel) || !shot.damage.is_finite() || shot.damage < 0.0 {
            return None;
        }
        let speed = length(vel);
        if !speed.is_finite() || speed <= 1e-3 {
            return None;
        }
        let elem = match shot.element {
            Some(crate::ai::ElementalDotKind::Fire) => DamageElement::Fire,
            Some(crate::ai::ElementalDotKind::Shock) => DamageElement::Shock,
            Some(crate::ai::ElementalDotKind::Corrosive) => DamageElement::Corrosive,
            Some(crate::ai::ElementalDotKind::Slag) => DamageElement::Slag,
            None => DamageElement::Normal,
        };
        if shot.projectile_kind == crate::ai::EnemyProjectileKind::BigBerthaCannonShell {
            let g = if shot.gravity_uu_s2.is_finite() && shot.gravity_uu_s2 > 0.0 {
                f64::from(shot.gravity_uu_s2)
            } else {
                BIG_BERTHA_GRAVITY_UU_S2
            };
            let radius = if shot.blast_radius_uu.is_finite() && shot.blast_radius_uu > 0.0 {
                f64::from(shot.blast_radius_uu)
            } else {
                BIG_BERTHA_BLAST_RADIUS_UU
            };
            let momentum = if shot.knockback_speed_uu_s.is_finite() && shot.knockback_speed_uu_s > 0.0 {
                (f64::from(shot.knockback_speed_uu_s) * 25.0).clamp(1_000.0, 80_000.0)
            } else {
                BIG_BERTHA_SPLASH_MOMENTUM
            };
            return self.spawn_cannon_shell(
                origin,
                vel,
                f64::from(shot.damage.max(0.0)),
                radius,
                momentum,
                g,
                owner_pawn,
            );
        }
        if shot.is_ballistic {
            let g = if shot.gravity_uu_s2.is_finite() && shot.gravity_uu_s2 > 0.0 {
                f64::from(shot.gravity_uu_s2)
            } else {
                f64::from(crate::ai::BOULDER_GRAVITY_UU_S2)
            };
            return self.spawn_enemy_thrown_rock(
                origin,
                vel,
                g,
                f64::from(shot.damage.max(0.0)),
                THROWN_ROCK_DEFAULT_RADIUS_UU,
                elem,
                owner_pawn,
            );
        }
        let is_tech_rocket = shot.projectile_kind == crate::ai::EnemyProjectileKind::TechnicalRocket;
        let is_tech_mg = shot.projectile_kind == crate::ai::EnemyProjectileKind::TechnicalMgBurst;
        let max_speed = if is_tech_rocket {
            6_000.0_f64.min(MAX_PROJECTILE_SPEED_UU_S)
        } else if is_tech_mg {
            12_000.0_f64.min(MAX_PROJECTILE_SPEED_UU_S)
        } else {
            MAX_PROJECTILE_SPEED_UU_S
        };
        let clamped_vel = if speed > max_speed {
            scale(vel, max_speed / speed)
        } else {
            vel
        };
        let (kind, gravity_uu_s2, trace_extent_uu, splash, max_lifetime_s, splash_only) =
            if is_tech_rocket {
                // Bandit Technical rocket volley projectile with strict finite velocity/gravity/bounds guards (`UNVERIFIED`).
                let g = (shot.gravity_uu_s2.is_finite() && shot.gravity_uu_s2 >= 0.0)
                    .then(|| f64::from(shot.gravity_uu_s2).clamp(0.0, 2_500.0))
                    .unwrap_or(0.0);
                let radius = (shot.blast_radius_uu.is_finite() && shot.blast_radius_uu > 0.0)
                    .then(|| f64::from(shot.blast_radius_uu).clamp(40.0, 600.0))
                    .unwrap_or_else(|| f64::from(crate::ai::TECHNICAL_ROCKET_BLAST_RADIUS_UU));
                let momentum = (shot.knockback_speed_uu_s.is_finite() && shot.knockback_speed_uu_s > 0.0)
                    .then(|| (f64::from(shot.knockback_speed_uu_s) * 20.0).clamp(1_000.0, 60_000.0))
                    .unwrap_or(10_000.0);
                let sp = SplashSpec {
                    radius,
                    damage_scale: 1.0,
                    full_damage: false,
                    falloff: EXPLOSIVE_FALLOFF,
                    momentum,
                    element: elem,
                };
                (ProjectileKind::Rocket, g, 10.0, Some(sp), 5.0, true)
            } else {
                let life = if is_tech_mg { 3.5 } else { 4.0 };
                (ProjectileKind::LightBullet, 0.0, 0.0, None, life, false)
            };
        let id = self.alloc_id();
        let proj = ActiveProjectile {
            id,
            kind,
            pos: origin,
            prev_pos: origin,
            vel: clamped_vel,
            air_friction: 0.0,
            gravity_uu_s2,
            acceleration_uu_s2: [0.0; 3],
            trace_extent_uu,
            damage: f64::from(shot.damage.max(0.0)),
            element: elem,
            splash,
            status: None,
            max_bounces: 0,
            bounces_done: 0,
            age_s: 0.0,
            max_lifetime_s,
            split_after_s: None,
            owner_pawn,
            splash_damage_override: None,
            splash_only,
            cause_radius_damage_to_instigator: false,
            instigator_self_damage_scale: 0.0,
        };
        Some(self.push_bounded(proj))
    }

    pub fn len(&self) -> usize {
        self.projectiles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.projectiles.is_empty()
    }

    pub fn clear(&mut self) {
        self.projectiles.clear();
        self.fixed_accum_s = 0.0;
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    fn push_bounded(&mut self, proj: ActiveProjectile) -> u64 {
        let id = proj.id;
        if self.projectiles.len() >= MAX_ACTIVE_PROJECTILES {
            self.projectiles.remove(0);
        }
        self.projectiles.push(proj);
        id
    }

    /// Spawns one weapon shot's pellets using `profile`: applies `FiringPatternLines` + `spread_offset` in `view`'s
    /// local frame (`WEAPON_PROJECTILES.md` section 3), immediately resolves `InstantHit`/`Beam` rays, and queues
    /// `LightBullet`/`RocketProjectile` entries into the simulation.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_shot(
        &mut self,
        profile: &WeaponFiringProfile,
        origin: V3,
        view: Rotator,
        pellet_count: usize,
        spread_degrees: f64,
        damage_per_pellet: f64,
        owner_pawn: Option<ObjRef>,
        pattern_index: &mut i32,
        rng: &mut GameRng,
        collision: &CollisionWorld,
        pawn_targets: &[PawnTarget],
    ) -> SpawnShotReport {
        self.spawn_shot_impl(
            profile,
            origin,
            view,
            pellet_count,
            spread_degrees,
            damage_per_pellet,
            owner_pawn,
            pattern_index,
            rng,
            collision,
            pawn_targets,
            target_pair_plain,
        )
    }

    /// Spawns one weapon shot's pellets against [`PawnCritTarget`]s supporting anatomical `crit_spheres`
    /// (`UNVERIFIED` host stand-in; falls back to `head_zone_fraction` when `crit_spheres` is empty).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_shot_with_crit(
        &mut self,
        profile: &WeaponFiringProfile,
        origin: V3,
        view: Rotator,
        pellet_count: usize,
        spread_degrees: f64,
        damage_per_pellet: f64,
        owner_pawn: Option<ObjRef>,
        pattern_index: &mut i32,
        rng: &mut GameRng,
        collision: &CollisionWorld,
        pawn_targets: &[PawnCritTarget],
    ) -> SpawnShotReport {
        self.spawn_shot_impl(
            profile,
            origin,
            view,
            pellet_count,
            spread_degrees,
            damage_per_pellet,
            owner_pawn,
            pattern_index,
            rng,
            collision,
            pawn_targets,
            target_pair_crit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_shot_impl<T, F>(
        &mut self,
        profile: &WeaponFiringProfile,
        origin: V3,
        view: Rotator,
        pellet_count: usize,
        spread_degrees: f64,
        damage_per_pellet: f64,
        owner_pawn: Option<ObjRef>,
        pattern_index: &mut i32,
        rng: &mut GameRng,
        collision: &CollisionWorld,
        pawn_targets: &[T],
        as_target: F,
    ) -> SpawnShotReport
    where
        F: Fn(&T) -> (&PawnTarget, &[([f32; 3], f32)]),
    {
        let mut report = SpawnShotReport::default();
        if !is_finite(origin) {
            return report;
        }
        let count = pellet_count.clamp(1, MAX_HOST_PELLETS);
        let damage = if damage_per_pellet.is_finite() && damage_per_pellet >= 0.0 {
            damage_per_pellet
        } else {
            0.0
        };
        let range = if profile.max_range_uu.is_finite() && profile.max_range_uu > 0.0 {
            profile.max_range_uu.min(crate::weapon_firing_data::MAX_PROJECTILE_RANGE_UU)
        } else {
            crate::weapon_firing_data::DEFAULT_MAX_RANGE_UU
        };
        let lifetime = if profile.max_lifetime_s.is_finite() && profile.max_lifetime_s > 0.0 {
            profile.max_lifetime_s.clamp(MIN_PROJECTILE_LIFETIME_S, MAX_PROJECTILE_LIFETIME_S)
        } else {
            crate::weapon_firing_data::DEFAULT_PROJECTILE_LIFETIME_S
        };
        let clean_spread = if spread_degrees.is_finite() && spread_degrees > 0.0 {
            spread_degrees.min(180.0)
        } else {
            0.0
        };
        let clean_splash = profile.impact_splash.and_then(SplashSpec::sanitized);

        report.pellet_directions.reserve(count);

        for pellet_index in 0..count {
            let offset = sample_pellet_offset(&profile.pattern, clean_spread, pattern_index, rng);
            let dir = apply_spread_to_aim(view, offset);
            report.pellet_directions.push(dir);

            match profile.fire_kind {
                WeaponFireKind::InstantHit | WeaponFireKind::Beam => {
                    let id = self.alloc_id();
                    let hit = sweep_segment_impl(
                        collision,
                        pawn_targets,
                        &as_target,
                        origin,
                        dir,
                        range,
                        profile.trace_extent_uu,
                        owner_pawn,
                    );
                    let mut splash_hits = Vec::new();
                    let mut explosion_vfx = None;
                    let (end_point, direct_hit) = match hit {
                        Some(TraceTarget::Pawn(ph)) => {
                            if let Some(spec) = clean_splash {
                                evaluate_splash_impl(
                                    id,
                                    ProjectileKind::LightBullet,
                                    ph.point,
                                    &spec,
                                    damage * spec.damage_scale,
                                    profile.status,
                                    owner_pawn,
                                    self.allow_instigator_self_damage,
                                    DEFAULT_ROCKET_SELF_DAMAGE_SCALE,
                                    pawn_targets,
                                    &as_target,
                                    &mut splash_hits,
                                );
                                explosion_vfx = Some(ExplosionVfxEvent {
                                    origin: ph.point,
                                    normal: ph.normal,
                                    radius: spec.radius,
                                    element: spec.element,
                                    kind: ProjectileKind::LightBullet,
                                });
                            }
                            (
                                ph.point,
                                Some(DirectHitEvent {
                                    projectile_id: id,
                                    kind: ProjectileKind::LightBullet,
                                    target: Some(ph.pawn),
                                    point: ph.point,
                                    normal: ph.normal,
                                    direction: dir,
                                    damage,
                                    element: profile.element,
                                    is_crit: ph.is_crit,
                                    bone_name: ph.bone_name,
                                    status: profile.status,
                                    owner_pawn,
                                }),
                            )
                        }
                        Some(TraceTarget::World(wh)) => {
                            if let Some(spec) = clean_splash {
                                evaluate_splash_impl(
                                    id,
                                    ProjectileKind::LightBullet,
                                    wh.point,
                                    &spec,
                                    damage * spec.damage_scale,
                                    profile.status,
                                    owner_pawn,
                                    self.allow_instigator_self_damage,
                                    DEFAULT_ROCKET_SELF_DAMAGE_SCALE,
                                    pawn_targets,
                                    &as_target,
                                    &mut splash_hits,
                                );
                                explosion_vfx = Some(ExplosionVfxEvent {
                                    origin: wh.point,
                                    normal: wh.normal,
                                    radius: spec.radius,
                                    element: spec.element,
                                    kind: ProjectileKind::LightBullet,
                                });
                            }
                            (
                                wh.point,
                                Some(DirectHitEvent {
                                    projectile_id: id,
                                    kind: ProjectileKind::LightBullet,
                                    target: None,
                                    point: wh.point,
                                    normal: wh.normal,
                                    direction: dir,
                                    damage,
                                    element: profile.element,
                                    is_crit: false,
                                    bone_name: None,
                                    status: None,
                                    owner_pawn,
                                }),
                            )
                        }
                        None => (add(origin, scale(dir, range)), None),
                    };
                    report.instant_hits.push(InstantHitResult {
                        pellet_index,
                        origin,
                        direction: dir,
                        end_point,
                        direct_hit,
                        splash_hits,
                        explosion_vfx,
                    });
                }
                WeaponFireKind::LightBullet | WeaponFireKind::RocketProjectile => {
                    let kind = match profile.fire_kind {
                        WeaponFireKind::RocketProjectile => ProjectileKind::Rocket,
                        _ => ProjectileKind::LightBullet,
                    };
                    let speed = if profile.speed_uu_s.is_finite() && profile.speed_uu_s > 0.0 {
                        profile.speed_uu_s.min(MAX_PROJECTILE_SPEED_UU_S)
                    } else if kind == ProjectileKind::Rocket {
                        crate::weapon_firing_data::DEFAULT_ROCKET_SPEED_UU_S
                    } else {
                        crate::weapon_firing_data::DEFAULT_LIGHT_BULLET_SPEED_UU_S
                    };
                    let id = self.alloc_id();
                    let proj = ActiveProjectile {
                        id,
                        kind,
                        pos: origin,
                        prev_pos: origin,
                        vel: scale(dir, speed),
                        air_friction: if profile.air_friction.is_finite() {
                            profile.air_friction.clamp(-MAX_AIR_FRICTION_ABS, MAX_AIR_FRICTION_ABS)
                        } else {
                            0.0
                        },
                        gravity_uu_s2: if profile.gravity_scale.is_finite() && profile.gravity_scale >= 0.0 {
                            profile.gravity_scale.clamp(0.0, MAX_GRAVITY_SCALE) * GRAVITY_BASE_UU_S2
                        } else {
                            0.0
                        },
                        acceleration_uu_s2: if is_finite(profile.acceleration_uu_s2) {
                            profile.acceleration_uu_s2
                        } else {
                            [0.0; 3]
                        },
                        trace_extent_uu: if profile.trace_extent_uu.is_finite() && profile.trace_extent_uu > 0.0 {
                            profile.trace_extent_uu.clamp(0.0, 250.0)
                        } else {
                            0.0
                        },
                        damage,
                        element: profile.element,
                        splash: clean_splash,
                        status: profile.status,
                        max_bounces: profile.max_bounces,
                        bounces_done: 0,
                        age_s: 0.0,
                        max_lifetime_s: lifetime,
                        split_after_s: profile.split_after_s,
                        owner_pawn,
                        splash_damage_override: None,
                        splash_only: kind == ProjectileKind::Rocket && clean_splash.is_some(),
                        cause_radius_damage_to_instigator: clean_splash.is_some(),
                        instigator_self_damage_scale: DEFAULT_ROCKET_SELF_DAMAGE_SCALE,
                    };
                    report.spawned_ids.push(self.push_bounded(proj));
                }
            }
        }
        report
    }

    /// Launches a Tediore reload-throw weapon projectile (`WEAPON_PROJECTILES.md:61,73`, confirmed live:
    /// `total_damage = card_damage * rounds_left`, `50%` direct + `50%` radius-120 splash with explosive falloff,
    /// parabolic gravity `gravity_scale * 1000.0`).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_tediore_throw(
        &mut self,
        spec: &TedioreThrowSpec,
        origin: V3,
        direction: V3,
        card_damage: f64,
        rounds_left: i32,
        element: DamageElement,
        status: Option<StatusEffectSpec>,
        owner_pawn: Option<ObjRef>,
    ) -> Option<u64> {
        self.spawn_tediore_throw_with_scale_and_fuse(
            spec,
            origin,
            direction,
            rounds_left,
            card_damage,
            DEFAULT_TEDIORE_THROW_LIFETIME_S,
            element,
            status,
            owner_pawn,
        )
    }

    /// Launches a Tediore reload-throw projectile whose total explosion damage scales linearly as
    /// `remaining_ammo * per_bullet_scale`, with an explicit bounded fuse lifetime `fuse_s` so the thrown gun
    /// detonates with explosive splash on either impact OR fuse expiry (`UNVERIFIED` host fuse extension of live
    /// `WEAPON_PROJECTILES.md:61,73`).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_tediore_throw_with_scale_and_fuse(
        &mut self,
        spec: &TedioreThrowSpec,
        origin: V3,
        direction: V3,
        remaining_ammo: i32,
        per_bullet_scale: f64,
        fuse_s: f64,
        element: DamageElement,
        status: Option<StatusEffectSpec>,
        owner_pawn: Option<ObjRef>,
    ) -> Option<u64> {
        if !spec.enabled
            || remaining_ammo <= 0
            || !is_finite(origin)
            || !(per_bullet_scale.is_finite() && per_bullet_scale >= 0.0)
        {
            return None;
        }
        let dir = normalize(direction)?;
        let clean = spec.sanitized();
        let total_damage = per_bullet_scale * f64::from(remaining_ammo);
        if !total_damage.is_finite() || total_damage < 0.0 {
            return None;
        }
        let direct_damage = total_damage * clean.direct_fraction;
        let splash_damage = total_damage * clean.splash_fraction;
        let throw_element = if element == DamageElement::Normal {
            DamageElement::Explosive
        } else {
            element
        };
        let mut vel = scale(dir, clean.speed.min(MAX_PROJECTILE_SPEED_UU_S));
        vel[2] += clean.upward_velocity_bonus;
        let speed_mag = length(vel);
        if !speed_mag.is_finite() {
            return None;
        }
        if speed_mag > MAX_PROJECTILE_SPEED_UU_S {
            vel = scale(vel, MAX_PROJECTILE_SPEED_UU_S / speed_mag);
        }
        let lifetime = if fuse_s.is_finite() && fuse_s > 0.0 {
            fuse_s.clamp(MIN_PROJECTILE_LIFETIME_S, MAX_PROJECTILE_LIFETIME_S)
        } else {
            DEFAULT_TEDIORE_THROW_LIFETIME_S
        };
        let id = self.alloc_id();
        let proj = ActiveProjectile {
            id,
            kind: ProjectileKind::ThrownWeapon,
            pos: origin,
            prev_pos: origin,
            vel,
            air_friction: 0.0,
            gravity_uu_s2: clean.gravity_scale * GRAVITY_BASE_UU_S2,
            acceleration_uu_s2: [0.0; 3],
            trace_extent_uu: 0.0,
            damage: direct_damage,
            element: throw_element,
            splash: Some(SplashSpec {
                radius: clean.splash_radius,
                damage_scale: 1.0,
                full_damage: clean.full_damage,
                falloff: EXPLOSIVE_FALLOFF,
                momentum: 0.0,
                element: throw_element,
            }),
            status,
            max_bounces: 0,
            bounces_done: 0,
            age_s: 0.0,
            max_lifetime_s: lifetime,
            split_after_s: None,
            owner_pawn,
            splash_damage_override: Some(splash_damage),
            splash_only: false,
            cause_radius_damage_to_instigator: true,
            instigator_self_damage_scale: DEFAULT_TEDIORE_SELF_DAMAGE_SCALE,
        };
        Some(self.push_bounded(proj))
    }

    /// Launches a Tediore reload-throw projectile directly from a [`crate::weapon::TedioreThrowRequest`],
    /// supporting both remaining-ammo throws (`rounds_left > 0`) and an optional explicit fuse lifetime (`UNVERIFIED`).
    pub fn spawn_tediore_throw_from_request(
        &mut self,
        req: &crate::weapon::TedioreThrowRequest,
        origin: V3,
        direction: V3,
        fuse_s: Option<f64>,
        owner_pawn: Option<ObjRef>,
    ) -> Option<u64> {
        self.spawn_tediore_throw_with_scale_and_fuse(
            &req.spec,
            origin,
            direction,
            req.rounds_left,
            req.card_damage,
            fuse_s.unwrap_or(DEFAULT_TEDIORE_THROW_LIFETIME_S),
            req.element,
            req.status,
            owner_pawn,
        )
    }

    /// Launches Boom's arcing explosive **Big Bertha** cannon shell (`ProjectileKind::CannonShell`) from `origin`
    /// with ballistic `initial_velocity` (uu/s), downward gravity [`BIG_BERTHA_GRAVITY_UU_S2`], AoE `blast_radius_uu`,
    /// and radial knockback `momentum` (`UNVERIFIED` host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_cannon_shell(
        &mut self,
        origin: V3,
        initial_velocity: V3,
        damage: f64,
        blast_radius_uu: f64,
        momentum: f64,
        gravity_uu_s2: f64,
        owner_pawn: Option<ObjRef>,
    ) -> Option<u64> {
        if !is_finite(origin)
            || !is_finite(initial_velocity)
            || !(damage.is_finite() && damage >= 0.0)
        {
            return None;
        }
        let speed = length(initial_velocity);
        if !(speed.is_finite() && speed > 1e-3) {
            return None;
        }
        let vel = if speed > MAX_PROJECTILE_SPEED_UU_S {
            scale(initial_velocity, MAX_PROJECTILE_SPEED_UU_S / speed)
        } else {
            initial_velocity
        };
        let radius = if blast_radius_uu.is_finite() && blast_radius_uu > 0.0 {
            blast_radius_uu.clamp(48.0, 2000.0)
        } else {
            BIG_BERTHA_BLAST_RADIUS_UU
        };
        let mom = if momentum.is_finite() && momentum >= 0.0 {
            momentum.clamp(0.0, 80_000.0)
        } else {
            BIG_BERTHA_SPLASH_MOMENTUM
        };
        let grav = if gravity_uu_s2.is_finite() && gravity_uu_s2 >= 0.0 {
            gravity_uu_s2.clamp(0.0, 6_000.0)
        } else {
            BIG_BERTHA_GRAVITY_UU_S2
        };
        let id = self.alloc_id();
        let proj = ActiveProjectile {
            id,
            kind: ProjectileKind::CannonShell,
            pos: origin,
            prev_pos: origin,
            vel,
            air_friction: 0.0,
            gravity_uu_s2: grav,
            acceleration_uu_s2: [0.0; 3],
            trace_extent_uu: BIG_BERTHA_SHELL_RADIUS_UU,
            damage,
            element: DamageElement::Explosive,
            splash: Some(SplashSpec {
                radius,
                damage_scale: 1.0,
                full_damage: false,
                falloff: EXPLOSIVE_FALLOFF,
                momentum: mom,
                element: DamageElement::Explosive,
            }),
            status: None,
            max_bounces: 0,
            bounces_done: 0,
            age_s: 0.0,
            max_lifetime_s: BIG_BERTHA_MAX_LIFETIME_S,
            split_after_s: None,
            owner_pawn,
            splash_damage_override: Some(damage),
            splash_only: false,
            cause_radius_damage_to_instigator: false,
            instigator_self_damage_scale: DEFAULT_ROCKET_SELF_DAMAGE_SCALE,
        };
        Some(self.push_bounded(proj))
    }

    /// Returns 3D render/telegraph samples for all currently in-flight [`ProjectileKind::CannonShell`] projectiles
    /// (`UNVERIFIED` host stand-in).
    pub fn active_cannon_shell_visuals(&self) -> Vec<CannonShellVisualSample> {
        self.projectiles
            .iter()
            .filter(|p| p.kind == ProjectileKind::CannonShell)
            .map(|p| CannonShellVisualSample {
                id: p.id,
                pos: p.pos,
                prev_pos: p.prev_pos,
                vel: p.vel,
                radius_uu: p.trace_extent_uu.max(BIG_BERTHA_SHELL_RADIUS_UU) as f32,
                blast_radius_uu: p.splash.map_or(BIG_BERTHA_BLAST_RADIUS_UU as f32, |s| s.radius as f32),
                age_s: p.age_s,
            })
            .collect()
    }

    /// Advances every active projectile by `dt` seconds: applies `AirFriction` (`vel *= 1.0 - air_friction * dt`,
    /// clamped to `<= MAX_PROJECTILE_SPEED_UU_S`), applies gravity (`vel.z -= gravity * dt`), resolves mid-flight
    /// splits, sweeps `prev_pos -> next_pos` against `collision_world` and `pawn_targets` (honouring `trace_extent_uu`),
    /// handles bounces, direct hits, `Behavior_Explode` splash damage, and emits render & VFX samples.
    pub fn step(
        &mut self,
        dt: f64,
        collision_world: &CollisionWorld,
        pawn_targets: &[PawnTarget],
        rng: &mut GameRng,
    ) -> ProjectileStepReport {
        self.step_impl(dt, collision_world, pawn_targets, target_pair_plain, rng)
    }

    /// Advances every active projectile against [`PawnCritTarget`]s supporting anatomical `crit_spheres`
    /// (`UNVERIFIED` host stand-in; falls back to `head_zone_fraction` when `crit_spheres` is empty).
    pub fn step_with_crit(
        &mut self,
        dt: f64,
        collision_world: &CollisionWorld,
        pawn_targets: &[PawnCritTarget],
        rng: &mut GameRng,
    ) -> ProjectileStepReport {
        self.step_impl(dt, collision_world, pawn_targets, target_pair_crit, rng)
    }

    /// Advances active projectiles using a deterministic fixed-timestep accumulator (`fixed_dt`, e.g.
    /// [`PROJECTILE_FIXED_STEP_S`]) so `60 Hz`, `144 Hz`, and `240 Hz` framerates produce identical trajectories
    /// across ballistic arcs, Tediore throws, bounces, splits, AND accelerating Torgue gyrojets (`UNVERIFIED`).
    pub fn step_fixed(
        &mut self,
        dt: f64,
        fixed_dt: f64,
        collision_world: &CollisionWorld,
        pawn_targets: &[PawnTarget],
        rng: &mut GameRng,
    ) -> ProjectileStepReport {
        self.step_fixed_impl(dt, fixed_dt, collision_world, pawn_targets, target_pair_plain, rng)
    }

    /// Fixed-timestep variant of [`Self::step_with_crit`] guaranteeing identical trajectories across `60 Hz`,
    /// `144 Hz`, and `240 Hz` framerates (`UNVERIFIED`).
    pub fn step_fixed_with_crit(
        &mut self,
        dt: f64,
        fixed_dt: f64,
        collision_world: &CollisionWorld,
        pawn_targets: &[PawnCritTarget],
        rng: &mut GameRng,
    ) -> ProjectileStepReport {
        self.step_fixed_impl(dt, fixed_dt, collision_world, pawn_targets, target_pair_crit, rng)
    }

    fn step_fixed_impl<T, F>(
        &mut self,
        dt: f64,
        fixed_dt: f64,
        collision_world: &CollisionWorld,
        pawn_targets: &[T],
        as_target: F,
        rng: &mut GameRng,
    ) -> ProjectileStepReport
    where
        F: Fn(&T) -> (&PawnTarget, &[([f32; 3], f32)]),
    {
        let mut combined = ProjectileStepReport::default();
        if !(dt.is_finite() && dt > 0.0) {
            return combined;
        }
        let h = if fixed_dt.is_finite() && fixed_dt > 0.0 {
            fixed_dt.clamp(1e-4, MAX_PROJECTILE_SUBSTEP_S)
        } else {
            PROJECTILE_FIXED_STEP_S
        };
        if !self.fixed_accum_s.is_finite() || self.fixed_accum_s < 0.0 {
            self.fixed_accum_s = 0.0;
        }
        self.fixed_accum_s = (self.fixed_accum_s + dt.min(MAX_PROJECTILE_STEP_DT_S)).min(MAX_PROJECTILE_STEP_DT_S);
        let eps = 1e-9;
        let mut ticks = 0usize;
        while self.fixed_accum_s + eps >= h && ticks < MAX_PROJECTILE_FIXED_STEPS_PER_CALL {
            self.fixed_accum_s = (self.fixed_accum_s - h).max(0.0);
            ticks += 1;
            let sub = self.step_single_impl(h, collision_world, pawn_targets, &as_target, rng);
            combined.direct_hits.extend(sub.direct_hits);
            combined.splash_hits.extend(sub.splash_hits);
            combined.explosions.extend(sub.explosions);
            combined.bounced_ids.extend(sub.bounced_ids);
            combined.split_parent_ids.extend(sub.split_parent_ids);
            combined.expired_ids.extend(sub.expired_ids);
            if self.projectiles.is_empty() {
                break;
            }
        }
        combined.render_samples.reserve(self.projectiles.len());
        for p in &self.projectiles {
            combined.render_samples.push(render_sample_of(p));
        }
        combined
    }

    fn step_impl<T, F>(
        &mut self,
        dt: f64,
        collision_world: &CollisionWorld,
        pawn_targets: &[T],
        as_target: F,
        rng: &mut GameRng,
    ) -> ProjectileStepReport
    where
        F: Fn(&T) -> (&PawnTarget, &[([f32; 3], f32)]),
    {
        if !(dt.is_finite() && dt > 0.0) {
            return ProjectileStepReport::default();
        }
        let clamped_dt = dt.min(MAX_PROJECTILE_STEP_DT_S);
        if clamped_dt <= 0.100_001 {
            return self.step_single_impl(clamped_dt, collision_world, pawn_targets, &as_target, rng);
        }
        let mut combined = ProjectileStepReport::default();
        let mut rem = clamped_dt;
        let mut substeps = 0usize;
        while rem > 1e-9 && substeps < MAX_PROJECTILE_FIXED_STEPS_PER_CALL && !self.projectiles.is_empty() {
            let chunk = rem.min(MAX_PROJECTILE_SUBSTEP_S);
            rem -= chunk;
            substeps += 1;
            let sub = self.step_single_impl(chunk, collision_world, pawn_targets, &as_target, rng);
            combined.direct_hits.extend(sub.direct_hits);
            combined.splash_hits.extend(sub.splash_hits);
            combined.explosions.extend(sub.explosions);
            combined.bounced_ids.extend(sub.bounced_ids);
            combined.split_parent_ids.extend(sub.split_parent_ids);
            combined.expired_ids.extend(sub.expired_ids);
        }
        combined.render_samples.reserve(self.projectiles.len());
        for p in &self.projectiles {
            combined.render_samples.push(render_sample_of(p));
        }
        combined
    }

    fn step_single_impl<T, F>(
        &mut self,
        dt: f64,
        collision_world: &CollisionWorld,
        pawn_targets: &[T],
        as_target: &F,
        rng: &mut GameRng,
    ) -> ProjectileStepReport
    where
        F: Fn(&T) -> (&PawnTarget, &[([f32; 3], f32)]),
    {
        let mut report = ProjectileStepReport::default();
        if !(dt.is_finite() && dt > 0.0) {
            return report;
        }

        let current = std::mem::take(&mut self.projectiles);
        let mut survivors = Vec::with_capacity(current.len());
        let mut spawned_children: Vec<ActiveProjectile> = Vec::new();

        for mut p in current {
            if !is_finite(p.pos) || !is_finite(p.vel) || !p.age_s.is_finite() || !p.max_lifetime_s.is_finite() {
                report.expired_ids.push(p.id);
                continue;
            }
            p.prev_pos = p.pos;
            let prev_vel = p.vel;

            // 1. AirFriction (`WEAPON_PROJECTILES.md:59`, confirmed live): vel *= (1 - F * dt), clamped to finite cap.
            // Positive drag clamps at 0.0 so a large dt hitch never reverses projectile direction.
            let raw_drag = 1.0 - p.air_friction * dt;
            let drag = if p.air_friction > 0.0 { raw_drag.max(0.0) } else { raw_drag };
            if drag.is_finite() && drag >= 0.0 {
                p.vel = scale(p.vel, drag);
            }
            // 2. Gravity (`WEAPON_PROJECTILES.md:61`, confirmed live for Tediore throws; 0 for bullets/rockets)
            //    and constant `FiringModeDefinition.Acceleration` (e.g. Hail Z=-1300, Fibber Z=-800).
            if is_finite(p.acceleration_uu_s2) {
                p.vel[0] += p.acceleration_uu_s2[0] * dt;
                p.vel[1] += p.acceleration_uu_s2[1] * dt;
                p.vel[2] += p.acceleration_uu_s2[2] * dt;
            }
            p.vel[2] -= p.gravity_uu_s2 * dt;

            // Clamp speed to sane finite cap so negative AirFriction gyrojets never overflow.
            let speed = length(p.vel);
            if !speed.is_finite() {
                report.expired_ids.push(p.id);
                continue;
            }
            if speed > MAX_PROJECTILE_SPEED_UU_S {
                p.vel = scale(p.vel, MAX_PROJECTILE_SPEED_UU_S / speed);
            }

            // Use exact trapezoidal position integration (`0.5 * (prev_vel + vel) * dt`) when `air_friction == 0.0`
            // so parabolic gravity and constant-acceleration trajectories are framerate-exact across 60/144/240 Hz
            // (`UNVERIFIED` host integrator); keep semi-implicit Euler for non-zero `AirFriction` light bullets.
            let step_vel = if p.air_friction == 0.0 {
                scale(add(prev_vel, p.vel), 0.5)
            } else {
                p.vel
            };
            let next_pos = add(p.prev_pos, scale(step_vel, dt));
            if !is_finite(next_pos) {
                report.expired_ids.push(p.id);
                continue;
            }
            p.age_s += dt;

            // 3. Segment sweep against CollisionWorld + PawnTarget slice BEFORE split checks so impacts take
            // precedence and projectiles cannot tunnel through walls/pawns on their split tick.
            let seg = sub(next_pos, p.prev_pos);
            let seg_len = length(seg);
            let hit = if seg_len > 1e-9 {
                let dir = scale(seg, 1.0 / seg_len);
                sweep_segment_impl(
                    collision_world,
                    pawn_targets,
                    as_target,
                    p.prev_pos,
                    dir,
                    seg_len,
                    p.trace_extent_uu,
                    p.owner_pawn,
                )
            } else {
                None
            };

            if let Some(impact) = hit {
                let travel_dir = normalize(p.vel).unwrap_or([1.0, 0.0, 0.0]);
                match impact {
                    TraceTarget::World(wh) if p.bounces_done < p.max_bounces => {
                        // Bounce off world surface (UNVERIFIED host model).
                        let n = normalize(wh.normal).unwrap_or_else(|| scale(travel_dir, -1.0));
                        let vn = dot(p.vel, n);
                        let reflected = sub(p.vel, scale(n, 2.0 * vn));
                        p.vel = scale(reflected, DEFAULT_BOUNCE_ELASTICITY);
                        p.pos = add(wh.point, scale(n, 0.5));
                        p.bounces_done = p.bounces_done.saturating_add(1);
                        report.bounced_ids.push(p.id);
                        survivors.push(p);
                        continue;
                    }
                    TraceTarget::World(wh) => {
                        if !p.splash_only {
                            report.direct_hits.push(DirectHitEvent {
                                projectile_id: p.id,
                                kind: p.kind,
                                target: None,
                                point: wh.point,
                                normal: wh.normal,
                                direction: travel_dir,
                                damage: p.damage,
                                element: p.element,
                                is_crit: false,
                                bone_name: None,
                                status: None,
                                owner_pawn: p.owner_pawn,
                            });
                        }
                        if let Some(spec) = p.splash {
                            let splash_dmg = p.splash_damage_override.unwrap_or(p.damage * spec.damage_scale);
                            evaluate_splash_impl(
                                p.id,
                                p.kind,
                                wh.point,
                                &spec,
                                splash_dmg,
                                p.status,
                                p.owner_pawn,
                                self.allow_instigator_self_damage && p.cause_radius_damage_to_instigator,
                                p.instigator_self_damage_scale,
                                pawn_targets,
                                as_target,
                                &mut report.splash_hits,
                            );
                            report.explosions.push(ExplosionVfxEvent {
                                origin: wh.point,
                                normal: wh.normal,
                                radius: spec.radius,
                                element: spec.element,
                                kind: p.kind,
                            });
                        }
                        continue;
                    }
                    TraceTarget::Pawn(ph) => {
                        // Rockets (and rocket split children) deliver damage through their explosion splash
                        // (`WEAPON_PROJECTILES.md:147,304`); light bullets and thrown weapons deliver direct + splash.
                        if !p.splash_only {
                            report.direct_hits.push(DirectHitEvent {
                                projectile_id: p.id,
                                kind: p.kind,
                                target: Some(ph.pawn),
                                point: ph.point,
                                normal: ph.normal,
                                direction: travel_dir,
                                damage: p.damage,
                                element: p.element,
                                is_crit: ph.is_crit,
                                bone_name: ph.bone_name,
                                status: p.status,
                                owner_pawn: p.owner_pawn,
                            });
                        }
                        if let Some(spec) = p.splash {
                            let splash_dmg = p.splash_damage_override.unwrap_or(p.damage * spec.damage_scale);
                            evaluate_splash_impl(
                                p.id,
                                p.kind,
                                ph.point,
                                &spec,
                                splash_dmg,
                                p.status,
                                p.owner_pawn,
                                self.allow_instigator_self_damage && p.cause_radius_damage_to_instigator,
                                p.instigator_self_damage_scale,
                                pawn_targets,
                                as_target,
                                &mut report.splash_hits,
                            );
                            report.explosions.push(ExplosionVfxEvent {
                                origin: ph.point,
                                normal: ph.normal,
                                radius: spec.radius,
                                element: spec.element,
                                kind: p.kind,
                            });
                        }
                        continue;
                    }
                }
            }

            // 4. Mid-flight split primitive (UNVERIFIED host model), bounded by MAX_ACTIVE_PROJECTILES per tick.
            if let Some((delay_s, child_count, spread_deg)) = p.split_after_s
                && child_count > 0
                && p.age_s >= delay_s
            {
                let remaining_budget = MAX_ACTIVE_PROJECTILES.saturating_sub(spawned_children.len());
                let n = usize::from(child_count).min(remaining_budget);
                let raw_speed = length(p.vel);
                let speed_now = if raw_speed.is_finite() && raw_speed > 1.0 { raw_speed.min(MAX_PROJECTILE_SPEED_UU_S) } else { 1.0 };
                let clean_spread = if spread_deg.is_finite() && spread_deg > 0.0 { spread_deg.min(180.0) } else { 0.0 };
                let (fwd, right, up) = basis_from_forward(p.vel);
                let half_rad = (clean_spread * 0.5).to_radians();
                for i in 0..n {
                    let frac = if n > 1 {
                        (i as f64) / ((n - 1) as f64) * 2.0 - 1.0
                    } else {
                        0.0
                    };
                    let yaw_angle = frac * half_rad;
                    let jitter = if clean_spread > 0.0 {
                        let r = f64::from(frand_f32(rng.crt(CrtStream::FiringSpread))) - 0.5;
                        r * half_rad * 0.25
                    } else {
                        0.0
                    };
                    let (sy, cy) = (ow_core::num::sin_f64(yaw_angle), ow_core::num::cos_f64(yaw_angle));
                    let (sp, cp) = (ow_core::num::sin_f64(jitter), ow_core::num::cos_f64(jitter));
                    let raw_dir = add(add(scale(fwd, cp * cy), scale(right, cp * sy)), scale(up, sp));
                    let child_dir = normalize(raw_dir).unwrap_or(fwd);
                    let cid = self.alloc_id();
                    spawned_children.push(ActiveProjectile {
                        id: cid,
                        kind: ProjectileKind::SplitChild,
                        pos: next_pos,
                        prev_pos: next_pos,
                        vel: scale(child_dir, speed_now),
                        air_friction: p.air_friction,
                        gravity_uu_s2: p.gravity_uu_s2,
                        acceleration_uu_s2: p.acceleration_uu_s2,
                        trace_extent_uu: p.trace_extent_uu,
                        damage: p.damage,
                        element: p.element,
                        splash: p.splash,
                        status: p.status,
                        max_bounces: p.max_bounces.saturating_sub(p.bounces_done),
                        bounces_done: 0,
                        age_s: 0.0,
                        max_lifetime_s: (p.max_lifetime_s - p.age_s).clamp(0.5, MAX_PROJECTILE_LIFETIME_S),
                        split_after_s: None,
                        owner_pawn: p.owner_pawn,
                        splash_damage_override: p.splash_damage_override,
                        splash_only: p.splash_only,
                        cause_radius_damage_to_instigator: p.cause_radius_damage_to_instigator,
                        instigator_self_damage_scale: p.instigator_self_damage_scale,
                    });
                }
                report.split_parent_ids.push(p.id);
                continue;
            }

            // 5. Lifetime / fuse expiry: Tediore thrown weapons detonate with explosive splash on fuse expiry
            //    (`UNVERIFIED` host fuse detonation).
            if p.age_s + 1e-9 >= p.max_lifetime_s {
                if p.kind == ProjectileKind::ThrownWeapon
                    && let Some(spec) = p.splash
                {
                    let splash_dmg = p.splash_damage_override.unwrap_or(p.damage * spec.damage_scale);
                    evaluate_splash_impl(
                        p.id,
                        p.kind,
                        next_pos,
                        &spec,
                        splash_dmg,
                        p.status,
                        p.owner_pawn,
                        self.allow_instigator_self_damage && p.cause_radius_damage_to_instigator,
                        p.instigator_self_damage_scale,
                        pawn_targets,
                        as_target,
                        &mut report.splash_hits,
                    );
                    report.explosions.push(ExplosionVfxEvent {
                        origin: next_pos,
                        normal: [0.0, 0.0, 1.0],
                        radius: spec.radius,
                        element: spec.element,
                        kind: p.kind,
                    });
                }
                report.expired_ids.push(p.id);
                continue;
            }

            p.pos = next_pos;
            survivors.push(p);
        }

        self.projectiles = survivors;
        for child in spawned_children {
            self.push_bounded(child);
        }
        report.render_samples.reserve(self.projectiles.len());
        for p in &self.projectiles {
            report.render_samples.push(render_sample_of(p));
        }
        report
    }
}

fn thrown_rock_visual_of(p: &ActiveProjectile) -> ThrownRockVisualSample {
    let radius_uu = if p.trace_extent_uu.is_finite() && p.trace_extent_uu > 0.0 {
        p.trace_extent_uu as f32
    } else {
        THROWN_ROCK_DEFAULT_RADIUS_UU as f32
    };
    let phase = ((p.id.wrapping_mul(2654435761)) & 0xFFFF) as f64 * 0.001;
    let spin = p.age_s * THROWN_ROCK_DEFAULT_TUMBLE_RAD_S;
    let tumble_angles_rad = [
        (spin + phase) as f32,
        (spin * 0.73 + phase * 1.7) as f32,
        (spin * 0.41 - phase * 0.9) as f32,
    ];
    let back = normalize(p.vel).map_or([-1.0, 0.0, 0.0], |d| scale(d, -1.0));
    let trail_step = f64::from(radius_uu) * 1.35;
    let pt = |k: f64| -> [f32; 3] {
        [
            (p.pos[0] + back[0] * trail_step * k) as f32,
            (p.pos[1] + back[1] * trail_step * k) as f32,
            (p.pos[2] + back[2] * trail_step * k) as f32,
        ]
    };
    ThrownRockVisualSample {
        id: p.id,
        pos: p.pos,
        prev_pos: p.prev_pos,
        vel: p.vel,
        radius_uu,
        tumble_angles_rad,
        dust_trail_points: [pt(1.0), pt(2.2), pt(3.6)],
        age_s: p.age_s,
        is_ice_rock: p.element == DamageElement::Normal,
    }
}

fn render_sample_of(p: &ActiveProjectile) -> ProjectileRenderSample {
    // Torgue gyrojets (`LightBullet` / `SplitChild` with accelerating negative `AirFriction` or
    // `DamageElement::Explosive`, e.g. Torgue explosive pistols, ARs, and shotguns) keep
    // `ActiveProjectile::kind == LightBullet` and `splash_only == false` for direct + splash damage
    // semantics while publishing `ProjectileKind::Rocket` visual samples so `play/drawer.rs` renders
    // a visible fiery yellow-orange orb core, bright exhaust streak, and expanding smoke puffs
    // instead of a bare 1.25 uu bullet tracer (`UNVERIFIED` host visual routing).
    let visual_kind = if p.is_torgue_gyrojet() {
        ProjectileKind::Rocket
    } else {
        p.kind
    };
    ProjectileRenderSample {
        id: p.id,
        kind: visual_kind,
        pos: p.pos,
        prev_pos: p.prev_pos,
        vel: p.vel,
        element: p.element,
        age_s: p.age_s,
        trace_extent_uu: p.trace_extent_uu,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Elemental surface multipliers & DOT status tracker (`WEAPON_PROJECTILES.md:69-70`)
// ---------------------------------------------------------------------------------------------------------------

/// Target defensive surface type for elemental damage scaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TargetSurface {
    #[default]
    Flesh,
    Shield,
    Armor,
}

/// Returns the Borderlands 2 elemental-vs-surface multiplier (Normal Vault Hunter Mode table).
///
/// Status: flesh fire (`1.5`) and corrosive (`0.9`) are noted from live observations in `WEAPON_PROJECTILES.md:102`;
/// all other entries (Shield / Armor / Explosive / Normal) are host table values, **UNVERIFIED** in game.
pub const fn element_surface_multiplier(element: DamageElement, surface: TargetSurface) -> f64 {
    match (element, surface) {
        (DamageElement::Normal, TargetSurface::Flesh) => 1.0,
        (DamageElement::Normal, TargetSurface::Shield) => 1.0,
        (DamageElement::Normal, TargetSurface::Armor) => 0.8,
        (DamageElement::Fire, TargetSurface::Flesh) => 1.5,
        (DamageElement::Fire, TargetSurface::Shield) => 0.75,
        (DamageElement::Fire, TargetSurface::Armor) => 0.75,
        (DamageElement::Shock, TargetSurface::Flesh) => 1.0,
        (DamageElement::Shock, TargetSurface::Shield) => 2.0,
        (DamageElement::Shock, TargetSurface::Armor) => 1.0,
        (DamageElement::Corrosive, TargetSurface::Flesh) => 0.9,
        (DamageElement::Corrosive, TargetSurface::Shield) => 0.75,
        (DamageElement::Corrosive, TargetSurface::Armor) => 1.5,
        (DamageElement::Slag, TargetSurface::Flesh) => 1.0,
        (DamageElement::Slag, TargetSurface::Shield) => 1.0,
        (DamageElement::Slag, TargetSurface::Armor) => 1.0,
        (DamageElement::Explosive, TargetSurface::Flesh) => 1.0,
        (DamageElement::Explosive, TargetSurface::Shield) => 0.8,
        (DamageElement::Explosive, TargetSurface::Armor) => 1.0,
    }
}

/// One active elemental status effect running on a target pawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveStatusEffect {
    pub element: DamageElement,
    pub dps: f64,
    pub remaining_s: f64,
    /// Accumulated time on BL2's `0.33 s` DOT clock (`ow_combat::firing::DOT_PERIOD`, confirmed live in
    /// `WEAPON_PROJECTILES.md:69`).
    pub clock_s: f64,
    /// Optional weapon identifier credited with ticks even after a weapon swap (`WEAPON_PROJECTILES.md` section 9).
    pub source_weapon_id: Option<u32>,
}

/// One damage tick emitted by [`TargetStatusTracker::step`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatusTickEvent {
    pub target: ObjRef,
    pub element: DamageElement,
    pub damage: f64,
    pub source_weapon_id: Option<u32>,
}

/// Deterministic per-target elemental DOT & Slag debuff tracker (`MAX_ACTIVE_EFFECTS_PER_TARGET = 16`).
///
/// Uses BL2's live-confirmed `0.33 s` DOT clock (`WEAPON_PROJECTILES.md:69`), Slag `2.0x` damage bonus
/// (`8.0 s` live duration; UVHM `3.0x` UNVERIFIED), and Shock single-entry refresh vs Fire/Corrosive parallel stacks
/// (`WEAPON_PROJECTILES.md:70`, UNVERIFIED).
#[derive(Debug, Clone, Default)]
pub struct TargetStatusTracker {
    targets: DetMap<ObjRef, Vec<ActiveStatusEffect>>,
}

impl TargetStatusTracker {
    pub fn new() -> Self {
        Self { targets: DetMap::new() }
    }

    /// Applies an elemental status effect directly to `target`.
    /// - `Shock`: refreshes the single active shock entry (restarts duration, keeps existing DOT clock;
    ///   `WEAPON_PROJECTILES.md:70`, UNVERIFIED).
    /// - `Slag`: refreshes the single active slag entry (no DOT ticks, enables `2.0x` damage bonus).
    /// - `Fire` / `Corrosive`: pushes a parallel entry up to [`MAX_ACTIVE_EFFECTS_PER_TARGET`]
    ///   (`WEAPON_PROJECTILES.md:70`, UNVERIFIED).
    pub fn apply(&mut self, target: ObjRef, spec: StatusEffectSpec, source_weapon_id: Option<u32>) -> bool {
        if !spec.element.has_status_effect() || !(spec.duration_s.is_finite() && spec.duration_s > 0.0) {
            return false;
        }
        let dps = if spec.element == DamageElement::Slag {
            0.0
        } else if spec.dps.is_finite() && spec.dps >= 0.0 {
            spec.dps
        } else {
            0.0
        };
        let list = self.targets.entry(target).or_default();

        if matches!(spec.element, DamageElement::Shock | DamageElement::Slag) {
            if let Some(existing) = list.iter_mut().find(|e| e.element == spec.element) {
                existing.remaining_s = spec.duration_s;
                existing.dps = dps;
                existing.source_weapon_id = source_weapon_id;
                return true;
            }
        }

        if list.len() >= MAX_ACTIVE_EFFECTS_PER_TARGET {
            // Deterministic eviction: replace the entry with the least remaining duration.
            if let Some((min_idx, _)) = list
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.remaining_s.total_cmp(&b.remaining_s))
            {
                list.remove(min_idx);
            }
        }

        list.push(ActiveStatusEffect {
            element: spec.element,
            dps,
            remaining_s: spec.duration_s,
            clock_s: 0.0,
            source_weapon_id,
        });
        true
    }

    /// Rolls `spec.effective_chance(level_scale, radius_scale)` against `GameRng` and applies on proc
    /// (`NATIVE_WEAPON_FIRING.md` section 4.1-4.2, UNVERIFIED).
    #[allow(clippy::too_many_arguments)]
    pub fn roll_and_apply(
        &mut self,
        target: ObjRef,
        spec: StatusEffectSpec,
        level_scale: f64,
        radius_scale: f64,
        source_weapon_id: Option<u32>,
        rng: &mut GameRng,
    ) -> bool {
        let chance = spec.effective_chance(level_scale, radius_scale);
        if chance <= 0.0001 {
            return false;
        }
        let roll = f64::from(frand_f32(rng.crt(CrtStream::FiringSpread)));
        if roll <= chance {
            self.apply(target, spec, source_weapon_id)
        } else {
            false
        }
    }

    /// True if `target` currently has an active Slag debuff.
    pub fn is_slagged(&self, target: ObjRef) -> bool {
        self.targets
            .get(&target)
            .is_some_and(|list| list.iter().any(|e| e.element == DamageElement::Slag && e.remaining_s > 0.0))
    }

    /// Returns [`SLAG_DAMAGE_MULTIPLIER`] (`2.0`) when `target` is slagged and `incoming_element != Slag`, else `1.0`
    /// (NVHM/TVHM host model; UVHM `3.0x` UNVERIFIED).
    pub fn slag_damage_multiplier(&self, target: ObjRef, incoming_element: DamageElement) -> f64 {
        if incoming_element != DamageElement::Slag && self.is_slagged(target) {
            SLAG_DAMAGE_MULTIPLIER
        } else {
            1.0
        }
    }

    /// Active status effects on `target`.
    pub fn active_effects(&self, target: ObjRef) -> &[ActiveStatusEffect] {
        self.targets.get(&target).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Removes all status effects on `target` (e.g. on death / respawn).
    pub fn clear_target(&mut self, target: ObjRef) {
        self.targets.remove(&target);
    }

    /// Advances all active status effects by `dt` seconds using BL2's live-confirmed `0.33 s` DOT clock
    /// (`ow_combat::firing::dot_advance` + `dot_finish`, `WEAPON_PROJECTILES.md:69`).
    pub fn step(&mut self, dt: f64) -> Vec<StatusTickEvent> {
        let mut ticks = Vec::new();
        if !(dt.is_finite() && dt > 0.0) {
            return ticks;
        }

        let mut empty_targets = Vec::new();
        for (&target, list) in &mut self.targets {
            let mut idx = 0;
            while idx < list.len() {
                let eff = &mut list[idx];
                let step_dt = dt.min(eff.remaining_s.max(0.0));
                eff.remaining_s -= step_dt;

                if eff.dps > 0.0 && step_dt > 0.0 {
                    // Substep coarse dt chunks (<= DOT_PERIOD) so dot_advance never leaves excess accumulated time;
                    // bit-identical to a single call at normal 60 Hz steps (dt = 1/60 s < 0.33 s).
                    let mut rem = step_dt;
                    while rem > 0.0 {
                        let chunk = rem.min(DOT_PERIOD);
                        rem -= chunk;
                        let tick_dmg = dot_advance(&mut eff.clock_s, chunk, eff.dps, DOT_PERIOD);
                        if tick_dmg > 0.0 {
                            ticks.push(StatusTickEvent {
                                target,
                                element: eff.element,
                                damage: tick_dmg,
                                source_weapon_id: eff.source_weapon_id,
                            });
                        }
                    }
                }

                if eff.remaining_s <= 1e-9 {
                    if eff.dps > 0.0 && eff.clock_s > 0.0 {
                        let final_dmg = dot_finish(&mut eff.clock_s, eff.dps);
                        if final_dmg > 0.0 {
                            ticks.push(StatusTickEvent {
                                target,
                                element: eff.element,
                                damage: final_dmg,
                                source_weapon_id: eff.source_weapon_id,
                            });
                        }
                    }
                    list.remove(idx);
                } else {
                    idx += 1;
                }
            }
            if list.is_empty() {
                empty_targets.push(target);
            }
        }
        for target in empty_targets {
            self.targets.remove(&target);
        }
        ticks
    }
}

/// Helper: Euclidean distance between two 3D points (using deterministic `ow_core::num::sqrt_f64`).
pub fn distance_3d(a: V3, b: V3) -> f64 {
    let d = sub(b, a);
    sqrt_f64(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
}

// ---------------------------------------------------------------------------------------------------------------
// Real BL2-style Ballistic Grenade Pool (lane WD1; UNVERIFIED host stand-in)
// ---------------------------------------------------------------------------------------------------------------

/// Hard cap on simultaneously active grenades in [`GrenadePool`] (host bound, UNVERIFIED).
pub const MAX_ACTIVE_GRENADES: usize = 24;

/// Initial forward launch speed for lobbed / MIRV grenades, uu/s
/// (live-confirmed `1694-1701 uu/s`, `SpeedFormula = 1700`; `docs/verification/WEAPON_PROJECTILES.md:456,534`).
pub const GRENADE_LOB_FORWARD_SPEED_UU_S: f32 = 1700.0;

/// Initial upward lob velocity bias for lobbed / MIRV grenades in world Z, uu/s
/// (`Grenade_DefaultFrag` upward bonus `270 uu/s`; `docs/verification/WEAPON_PROJECTILES.md:534`, UNVERIFIED direct view read).
pub const GRENADE_LOB_UP_SPEED_UU_S: f32 = 270.0;

/// Downward gravity acceleration applied to thrown grenades, uu/s^2
/// (4/4 live-confirmed `-800 uu/s^2`, scale `0.8` of `1000`; `docs/verification/WEAPON_PROJECTILES.md:524`).
pub const GRENADE_GRAVITY_UU_S2: f32 = -800.0;

/// Normal bounce restitution coefficient on world geometry impact
/// (4/4 live-confirmed world elasticity `0.40`; `docs/verification/WEAPON_PROJECTILES.md:514,522`).
pub const GRENADE_BOUNCE_RESTITUTION: f32 = 0.40;

/// Bounce restitution coefficient on damageable target impact
/// (4/4 live-confirmed target elasticity `0.20`, no direct impact damage; `docs/verification/WEAPON_PROJECTILES.md:515,521`).
pub const GRENADE_TARGET_BOUNCE_RESTITUTION: f32 = 0.20;

/// Stock frag contact fuse started once on first world or target contact, seconds
/// (4/4 live-confirmed `1.80-1.88 s` after first contact; `docs/verification/WEAPON_PROJECTILES.md:515,522`).
pub const GRENADE_CONTACT_FUSE_S: f32 = 1.8;

/// Stock frag maximum spawn fuse when no contact occurs, seconds
/// (`Grenade_DefaultFrag` behaviour graph `6.0 s` spawn timer; `docs/verification/WEAPON_PROJECTILES.md:515-516,532`, UNVERIFIED live).
pub const GRENADE_MAX_SPAWN_FUSE_S: f32 = 6.0;

/// Stock frag disables radial splash damage falloff (`bDisableRadiusDamageFalloff = true`, live-confirmed
/// `bFullDamage = true`, 7/7 pawn hits took full damage; `docs/verification/WEAPON_PROJECTILES.md:518,525`).
pub const GRENADE_DISABLE_RADIUS_DAMAGE_FALLOFF: bool = true;

/// Host stand-in collision sphere radius (uu) around damageable targets for grenade target bounces (**UNVERIFIED**).
pub const GRENADE_TARGET_HIT_RADIUS_UU: f32 = 42.0;

/// Tangential surface friction velocity multiplier on world bounce (host stand-in, UNVERIFIED).
pub const GRENADE_BOUNCE_FRICTION: f32 = 0.78;

/// Maximum instant teleport range along the look ray for `Longbow` grenades, uu (host stand-in, UNVERIFIED).
pub const GRENADE_LONGBOW_RANGE_UU: f32 = 2400.0;

/// Cruise speed of `Homing` grenades while steering toward a target, uu/s (host stand-in, UNVERIFIED).
pub const GRENADE_HOMING_SPEED_UU_S: f32 = 760.0;

/// Steering responsiveness of `Homing` grenades in rad/s (host stand-in, UNVERIFIED).
pub const GRENADE_HOMING_TURN_RATE_RAD_S: f32 = 3.8;

/// Fuse duration for spawned MIRV child sub-grenades, seconds (host stand-in, UNVERIFIED).
pub const GRENADE_MIRV_CHILD_FUSE_S: f32 = 0.45;

/// Damage multiplier for spawned MIRV child sub-grenades (host stand-in, UNVERIFIED).
pub const GRENADE_MIRV_CHILD_DAMAGE_SCALE: f32 = 0.60;

/// Blast radius multiplier for spawned MIRV child sub-grenades (host stand-in, UNVERIFIED).
pub const GRENADE_MIRV_CHILD_RADIUS_SCALE: f32 = 0.75;

/// Outward ring launch speed for MIRV child sub-grenades, uu/s (host stand-in, UNVERIFIED).
pub const GRENADE_MIRV_CHILD_OUTWARD_SPEED_UU_S: f32 = 320.0;

/// Upward pop speed for MIRV child sub-grenades, uu/s (host stand-in, UNVERIFIED).
pub const GRENADE_MIRV_CHILD_UP_SPEED_UU_S: f32 = 360.0;

/// Minimum linear AoE falloff fraction at the outer edge of `blast_radius_uu` (host stand-in, UNVERIFIED).
pub const GRENADE_AOE_EDGE_FALLOFF: f32 = 0.35;

/// Launch forward speed for `Standard` thrown grenades, uu/s (host stand-in, UNVERIFIED).
pub const GRENADE_STANDARD_FORWARD_SPEED_UU_S: f32 = 1450.0;

/// Launch upward bias for `Standard` thrown grenades, uu/s (host stand-in, UNVERIFIED).
pub const GRENADE_STANDARD_UP_SPEED_UU_S: f32 = 220.0;

/// High-elasticity restitution for `Rubberized` bouncing grenades (host stand-in, UNVERIFIED).
pub const GRENADE_RUBBERIZED_BOUNCE_RESTITUTION: f32 = 0.88;

/// Tangential retention for `Rubberized` bouncing grenades (host stand-in, UNVERIFIED).
pub const GRENADE_RUBBERIZED_BOUNCE_FRICTION: f32 = 0.96;

/// Minimum upward hop speed preserved on `Rubberized` floor bounces while bounce budget remains, uu/s (UNVERIFIED).
pub const GRENADE_RUBBERIZED_MIN_HOP_Z_UU_S: f32 = 220.0;

/// Maximum energetic bounces for a `Rubberized` grenade before settling (host bound, UNVERIFIED).
pub const GRENADE_RUBBERIZED_MAX_BOUNCES: u8 = 8;

/// Hard per-parent cap on MIRV child sub-grenades spawned on detonation (host bound, UNVERIFIED).
pub const MAX_GRENADE_CHILDREN: u8 = 8;

/// Hard pool-wide cap on simultaneously live child sub-grenades inside [`GrenadePool`] (host bound, UNVERIFIED).
pub const MAX_ACTIVE_CHILD_GRENADES: usize = 16;

/// Hard cap on healing orbs signaled by a single `Transfusion` grenade detonation (host bound, UNVERIFIED).
pub const MAX_TRANSFUSION_ORBS: u8 = 8;

/// Safety velocity magnitude clamp for thrown grenades, uu/s (numeric NaN/Inf guard, UNVERIFIED).
pub const GRENADE_MAX_SPEED_UU_S: f32 = 20_000.0;

/// Default Singularity pull radius, uu (host stand-in, UNVERIFIED).
pub const GRENADE_SINGULARITY_DEFAULT_RADIUS_UU: f32 = 550.0;

/// Default Singularity peak inward pull impulse, uu/s (host stand-in, UNVERIFIED).
pub const GRENADE_SINGULARITY_DEFAULT_IMPULSE_UU_S: f32 = 900.0;

/// Default Singularity pull lead time before blast detonation, seconds (host stand-in, UNVERIFIED).
pub const GRENADE_SINGULARITY_DEFAULT_LEAD_S: f32 = 0.65;

/// Upright pop height for a deployed `BouncingBetty` spin-mine after fuse expiry, uu (host stand-in, UNVERIFIED).
pub const GRENADE_BOUNCING_BETTY_POP_HEIGHT_UU: f32 = 48.0;

/// Total active spin duration for a default `BouncingBetty` (`6 * 0.4 s = 2.4 s`), seconds (host stand-in, UNVERIFIED).
pub const GRENADE_BOUNCING_BETTY_SPIN_DURATION_S: f32 = 2.4;

/// Radial pulse burst cadence for a spinning `BouncingBetty`, seconds (host stand-in, UNVERIFIED).
pub const GRENADE_BOUNCING_BETTY_PULSE_INTERVAL_S: f32 = 0.4;

/// Default number of radial pulse bursts emitted by a `BouncingBetty` before despawning (host stand-in, UNVERIFIED).
pub const GRENADE_BOUNCING_BETTY_DEFAULT_PULSES: u8 = 6;

/// Hard upper bound on radial pulses emitted by one `BouncingBetty` grenade (host bound, UNVERIFIED).
pub const MAX_BOUNCING_BETTY_PULSES: u8 = 12;

/// Yaw spin rate of a deployed upright `BouncingBetty` canister, rad/s (host stand-in, UNVERIFIED).
pub const GRENADE_BOUNCING_BETTY_SPIN_RATE_RAD_S: f32 = 11.0;

/// Default radial blast radius for a `BouncingBetty` pulse, uu (host stand-in, UNVERIFIED).
pub const GRENADE_BOUNCING_BETTY_DEFAULT_RADIUS_UU: f32 = 360.0;

/// Default radial outward momentum per `BouncingBetty` pulse, uu/s (host stand-in, UNVERIFIED).
pub const GRENADE_BOUNCING_BETTY_DEFAULT_MOMENTUM_UU_S: f32 = 600.0;

/// Default number of homing heal trails signaled by a `Transfusion` grenade (host stand-in, UNVERIFIED).
pub const GRENADE_TRANSFUSION_DEFAULT_ORBS: u8 = 4;

/// Default fraction of grenade card damage converted to per-orb Transfusion healing (host stand-in, UNVERIFIED).
pub const GRENADE_TRANSFUSION_HEAL_FRACTION: f32 = 0.25;

/// Nominal pitch tumble rate for airborne grenades, rad/s (host visual stand-in, UNVERIFIED).
const GRENADE_TUMBLE_PITCH_RAD_S: f32 = 8.0;

/// Nominal roll tumble rate for airborne grenades, rad/s (host visual stand-in, UNVERIFIED).
const GRENADE_TUMBLE_ROLL_RAD_S: f32 = 5.5;

/// Maximum substep interval used inside [`GrenadePool::step`] so coarse `dt` calls still bounce accurately.
const GRENADE_MAX_SUBSTEP_S: f32 = 0.05;

/// Maximum clamped total `dt` accepted by a single [`GrenadePool::step`] call.
const GRENADE_MAX_STEP_DT_S: f32 = 30.0;

/// Grenade delivery archetype (`UNVERIFIED` host stand-in for BL2 grenade mod delivery methods).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GrenadeDelivery {
    #[default]
    Lobbed,
    Longbow,
    Homing,
    Mirv,
    /// Classic overhand throw arc with standard bounce and contact fuse (`UNVERIFIED` host stand-in).
    Standard,
    /// High-elasticity bouncing delivery that hops across surfaces and detonates on target contact or fuse
    /// expiry (`UNVERIFIED` host stand-in).
    Rubberized,
}

impl GrenadeDelivery {
    /// Parses an explicit delivery keyword from a grenade mod name or delivery tag (`UNVERIFIED` host stand-in).
    ///
    /// Returns `None` when no delivery keyword appears (never aliasing `"bouncing"` to `Mirv`).
    pub fn parse_mod_name_or_hint(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        if lower.contains("longbow") {
            Some(Self::Longbow)
        } else if lower.contains("homing") {
            Some(Self::Homing)
        } else if lower.contains("rubberized") {
            Some(Self::Rubberized)
        } else if lower.contains("lobbed") {
            Some(Self::Lobbed)
        } else if lower.contains("standard") {
            Some(Self::Standard)
        } else {
            None
        }
    }

    /// Classifies a grenade delivery method from a mod name or delivery hint, defaulting to [`Self::Lobbed`]
    /// (`UNVERIFIED` host stand-in).
    pub fn from_mod_name_or_hint(name: &str) -> Self {
        Self::parse_mod_name_or_hint(name).unwrap_or(Self::Lobbed)
    }
}

/// Hard upper bound on child sub-grenades carried by [`GrenadeDeliveryKind::Mirv`] (`<= 10`; **UNVERIFIED**).
pub const MAX_MIRV_CHILD_COUNT: u8 = 10;

/// Hard upper bound on MIRV child spread radius, uu (**UNVERIFIED**).
pub const MAX_MIRV_CHILD_SPREAD_UU: f32 = 2_000.0;

/// Default MIRV child spread radius, uu (**UNVERIFIED**).
pub const DEFAULT_MIRV_CHILD_SPREAD_UU: f32 = 220.0;

/// Maximum instant-ray range for [`GrenadeDeliveryKind::Longbow`], uu (**UNVERIFIED**).
pub const MAX_LONGBOW_RANGE_UU: f32 = GRENADE_LONGBOW_RANGE_UU;

/// Maximum clamped steering turn rate for [`GrenadeDeliveryKind::Homing`], rad/s (**UNVERIFIED**).
pub const MAX_HOMING_TURN_RATE_RAD_S: f32 = 12.0;

/// Maximum velocity damping factor for [`GrenadeDeliveryKind::Rubberized`] bounces (**UNVERIFIED**).
pub const MAX_RUBBERIZED_BOUNCE_DAMPING: f32 = 0.98;

/// Parameterized first-hour grenade delivery archetype (**UNVERIFIED** host stand-in; `AGENTS.md` rules 4 & 7).
///
/// Additive companion to [`GrenadeDelivery`] providing bounded MIRV child caps (`<= 10`), Longbow instant-ray
/// placement, Rubberized bounce velocity dampening, and Homing target-seek turn rate clamping (all finite/NaN-safe).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum GrenadeDeliveryKind {
    #[default]
    Lobbed,
    Longbow,
    Rubberized,
    Homing,
    Mirv {
        child_count: u8,
        child_spread_uu: f32,
    },
}

impl GrenadeDeliveryKind {
    /// Returns a strictly bounded, finite-safe copy of this delivery archetype (`UNVERIFIED`).
    ///
    /// Clamps `Mirv::child_count` to `0..=MAX_MIRV_CHILD_COUNT` (`<= 10`) and `child_spread_uu` to
    /// `0.0..=MAX_MIRV_CHILD_SPREAD_UU`.
    pub fn sanitized(self) -> Self {
        match self {
            Self::Mirv {
                child_count,
                child_spread_uu,
            } => Self::Mirv {
                child_count: child_count.min(MAX_MIRV_CHILD_COUNT),
                child_spread_uu: if child_spread_uu.is_finite() {
                    child_spread_uu.clamp(0.0, MAX_MIRV_CHILD_SPREAD_UU)
                } else {
                    DEFAULT_MIRV_CHILD_SPREAD_UU
                },
            },
            other => other,
        }
    }

    /// Projects this delivery archetype onto the unit [`GrenadeDelivery`] enum (`UNVERIFIED`).
    pub const fn to_grenade_delivery(self) -> GrenadeDelivery {
        match self {
            Self::Lobbed => GrenadeDelivery::Lobbed,
            Self::Longbow => GrenadeDelivery::Longbow,
            Self::Rubberized => GrenadeDelivery::Rubberized,
            Self::Homing => GrenadeDelivery::Homing,
            Self::Mirv { .. } => GrenadeDelivery::Mirv,
        }
    }

    /// Computes instant-ray placement for a `Longbow` grenade (`UNVERIFIED` host stand-in).
    ///
    /// Returns `None` if `origin` or `dir` is non-finite/degenerate. If `hit` carries a finite `(hit_pos,
    /// hit_normal)`, offsets `hit_pos` outward by `2.0 uu` along the hit normal (falling back to `-unit_dir`).
    pub fn longbow_place_instant(
        origin: [f32; 3],
        dir: [f32; 3],
        max_range_uu: f32,
        hit: Option<([f32; 3], [f32; 3])>,
    ) -> Option<[f32; 3]> {
        if !is_finite_f3(origin) {
            return None;
        }
        let unit_dir = normalize_f3(dir)?;
        let range = if max_range_uu.is_finite() {
            max_range_uu.clamp(0.0, MAX_LONGBOW_RANGE_UU)
        } else {
            MAX_LONGBOW_RANGE_UU
        };
        if let Some((hit_pos, hit_normal)) = hit
            && is_finite_f3(hit_pos)
        {
            let delta = [
                hit_pos[0] - origin[0],
                hit_pos[1] - origin[1],
                hit_pos[2] - origin[2],
            ];
            let dist = len_f3(delta);
            if dist.is_finite() && dist <= range + 1e-3 {
                let n = normalize_f3(hit_normal).unwrap_or([-unit_dir[0], -unit_dir[1], -unit_dir[2]]);
                let placed = [
                    hit_pos[0] + n[0] * 2.0,
                    hit_pos[1] + n[1] * 2.0,
                    hit_pos[2] + n[2] * 2.0,
                ];
                return is_finite_f3(placed).then_some(placed);
            }
        }
        let end = [
            origin[0] + unit_dir[0] * range,
            origin[1] + unit_dir[1] * range,
            origin[2] + unit_dir[2] * range,
        ];
        is_finite_f3(end).then_some(end)
    }

    /// Computes a damped reflection velocity for a `Rubberized` bounce (`UNVERIFIED` host stand-in).
    ///
    /// Clamps `damping` to `0.0..=MAX_RUBBERIZED_BOUNCE_DAMPING` and rejects non-finite inputs safely
    /// (returning `[0.0; 3]` for non-finite `vel`, or damped `vel` for degenerate normals).
    pub fn rubberized_bounce_velocity(vel: [f32; 3], normal: [f32; 3], damping: f32) -> [f32; 3] {
        if !is_finite_f3(vel) {
            return Default::default();
        }
        let safe_vel = clamp_grenade_vel_f3(vel);
        let d = if damping.is_finite() {
            damping.clamp(0.0, MAX_RUBBERIZED_BOUNCE_DAMPING)
        } else {
            GRENADE_RUBBERIZED_BOUNCE_RESTITUTION.clamp(0.0, MAX_RUBBERIZED_BOUNCE_DAMPING)
        };
        let Some(n) = normalize_f3(normal) else {
            return [safe_vel[0] * d, safe_vel[1] * d, safe_vel[2] * d];
        };
        let vn = dot_f3(safe_vel, n);
        let reflected = if vn < 0.0 {
            [
                safe_vel[0] - 2.0 * n[0] * vn,
                safe_vel[1] - 2.0 * n[1] * vn,
                safe_vel[2] - 2.0 * n[2] * vn,
            ]
        } else {
            safe_vel
        };
        clamp_grenade_vel_f3([reflected[0] * d, reflected[1] * d, reflected[2] * d])
    }

    /// Computes one turn-rate-clamped steering step for a `Homing` grenade toward `target_pos` (`UNVERIFIED`).
    ///
    /// Clamps `turn_rate_rad_s` to `0.0..=MAX_HOMING_TURN_RATE_RAD_S`. Returns sanitized `current_vel`
    /// unchanged when `current_pos`, `target_pos`, or `dt_s` is non-finite or `dt_s <= 0.0`.
    pub fn homing_steer_velocity(
        current_pos: [f32; 3],
        current_vel: [f32; 3],
        target_pos: [f32; 3],
        speed_uu_s: f32,
        turn_rate_rad_s: f32,
        dt_s: f32,
    ) -> [f32; 3] {
        let safe_vel = if is_finite_f3(current_vel) {
            clamp_grenade_vel_f3(current_vel)
        } else {
            Default::default()
        };
        if !is_finite_f3(current_pos)
            || !is_finite_f3(target_pos)
            || !dt_s.is_finite()
            || dt_s <= 0.0
        {
            return safe_vel;
        }
        let speed = if speed_uu_s.is_finite() && speed_uu_s > 0.0 {
            speed_uu_s.min(GRENADE_MAX_SPEED_UU_S)
        } else {
            GRENADE_HOMING_SPEED_UU_S
        };
        let clamped_turn = if turn_rate_rad_s.is_finite() {
            turn_rate_rad_s.clamp(0.0, MAX_HOMING_TURN_RATE_RAD_S)
        } else {
            GRENADE_HOMING_TURN_RATE_RAD_S.clamp(0.0, MAX_HOMING_TURN_RATE_RAD_S)
        };
        if clamped_turn <= 0.0 {
            return safe_vel;
        }
        let delta = [
            target_pos[0] - current_pos[0],
            target_pos[1] - current_pos[1],
            target_pos[2] - current_pos[2],
        ];
        let Some(desired_dir) = normalize_f3(delta) else {
            return safe_vel;
        };
        let cur_dir = normalize_f3(safe_vel).unwrap_or(desired_dir);
        let dot = dot_f3(cur_dir, desired_dir).clamp(-1.0, 1.0);
        let angle = acos_f64(f64::from(dot)) as f32;
        let max_angle = clamped_turn * dt_s.min(GRENADE_MAX_STEP_DT_S);
        let steer_dir = if !angle.is_finite() || angle <= 1e-5 || max_angle >= angle {
            desired_dir
        } else {
            let t = (max_angle / angle).clamp(0.0, 1.0);
            let blended = [
                cur_dir[0] + (desired_dir[0] - cur_dir[0]) * t,
                cur_dir[1] + (desired_dir[1] - cur_dir[1]) * t,
                cur_dir[2] + (desired_dir[2] - cur_dir[2]) * t,
            ];
            normalize_f3(blended).unwrap_or(desired_dir)
        };
        clamp_grenade_vel_f3([steer_dir[0] * speed, steer_dir[1] * speed, steer_dir[2] * speed])
    }

    /// Generates bounded (`<= MAX_MIRV_CHILD_COUNT = 10`) evenly-spaced radial child offsets for [`Self::Mirv`]
    /// (`UNVERIFIED` host stand-in). Returns an empty `Vec` for non-`Mirv` variants or `child_count == 0`.
    pub fn mirv_child_offsets(self) -> Vec<[f32; 3]> {
        let Self::Mirv {
            child_count,
            child_spread_uu,
        } = self.sanitized()
        else {
            return Vec::new();
        };
        if child_count == 0 {
            return Vec::new();
        }
        let count = usize::from(child_count);
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let theta = std::f64::consts::TAU * (i as f64) / (count as f64);
            let s = sin_f64(theta) as f32;
            let c = cos_f64(theta) as f32;
            out.push([c * child_spread_uu, s * child_spread_uu, 0.0]);
        }
        out
    }

    /// Builds bounded (`<= 10`) MIRV child `(GrenadeSpec, offset_uu)` pairs from `parent_spec` (`UNVERIFIED`).
    pub fn spawn_mirv_children_spec(self, parent_spec: GrenadeSpec) -> Vec<(GrenadeSpec, [f32; 3])> {
        let offsets = self.mirv_child_offsets();
        if offsets.is_empty() {
            return Vec::new();
        }
        let safe_dmg = if parent_spec.damage.is_finite() { (parent_spec.damage.max(0.0) * GRENADE_MIRV_CHILD_DAMAGE_SCALE).min(1e9) } else { 0.0 };
        let safe_rad = if parent_spec.blast_radius_uu.is_finite() { (parent_spec.blast_radius_uu.max(0.0) * GRENADE_MIRV_CHILD_RADIUS_SCALE).min(10_000.0) } else { 0.0 };
        let child_spec = GrenadeSpec {
            damage: safe_dmg,
            blast_radius_uu: safe_rad,
            fuse_time_s: GRENADE_MIRV_CHILD_FUSE_S,
            element: parent_spec.element,
            delivery: GrenadeDelivery::Lobbed,
            child_count: u8::MIN,
        };
        offsets.into_iter().map(|off| (child_spec, off)).collect()
    }
}

/// High-level Borderlands 2 grenade mod payload archetype (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GrenadeArchetype {
    /// Plain explosive / elemental frag grenade.
    #[default]
    Standard,
    /// Multi-child MIRV / cluster grenade (splits into sub-grenades on detonation).
    Mirv,
    /// Bouncing Betty / Bonny spin-mine (pops upright after fuse expiry and emits radial elemental pulses).
    BouncingBetty,
    /// Singularity / Quasar grenade (emits pre-blast inward pull impulse before detonation).
    Singularity,
    /// Transfusion / Leech grenade (emits homing crimson health trails back to thrower on detonation).
    Transfusion,
    /// Area-of-Effect / Elemental Nova grenade (Tesla, Corrosive Cloud, Fire Burst, Storm Front).
    AreaOfEffect,
}

impl GrenadeArchetype {
    /// Convenience alias for [`GrenadeArchetype::AreaOfEffect`] (`UNVERIFIED` host stand-in).
    pub const NOVA: Self = Self::AreaOfEffect;

    /// Classifies a Borderlands 2 grenade mod archetype from its display name, part path, or delivery/payload hint
    /// (`UNVERIFIED` host stand-in).
    ///
    /// Classification rules:
    /// - `"bouncing"` / `"betty"` / `"bonny"` -> [`Self::BouncingBetty`]
    /// - `"singularity"` / `"quasar"` -> [`Self::Singularity`]
    /// - `"transfusion"` / `"leech"` -> [`Self::Transfusion`]
    /// - `"mirv"` / `"bonus package"` / `"cluster"` -> [`Self::Mirv`]
    /// - `"nova"` / `"aoe"` / `"area of effect"` / `"areaeffect"` / `"tesla"` / `"cloud"` / `"storm front"` -> [`Self::AreaOfEffect`]
    /// - anything else -> [`Self::Standard`]
    pub fn from_mod_name_or_hint(name: &str) -> Self {
        let lower = name.trim().to_ascii_lowercase();
        if lower.contains("bouncing") || lower.contains("betty") || lower.contains("bonny") {
            Self::BouncingBetty
        } else if lower.contains("singularity") || lower.contains("quasar") {
            Self::Singularity
        } else if lower.contains("transfusion") || lower.contains("leech") {
            Self::Transfusion
        } else if lower.contains("mirv")
            || lower.contains("bonus package")
            || lower.contains("bonus_package")
            || lower.contains("cluster")
        {
            Self::Mirv
        } else if lower.contains("nova")
            || lower.contains("aoe")
            || lower.contains("area of effect")
            || lower.contains("areaeffect")
            || lower.contains("area_effect")
            || lower.contains("area_affect")
            || lower.contains("tesla")
            || lower.contains("cloud")
            || lower.contains("storm front")
            || lower.contains("storm_front")
            || lower.contains("stormfront")
        {
            Self::AreaOfEffect
        } else {
            Self::Standard
        }
    }

    /// Maps a [`GrenadePayload`] to its corresponding [`GrenadeArchetype`].
    pub const fn from_payload(payload: GrenadePayload) -> Self {
        match payload {
            GrenadePayload::Standard => Self::Standard,
            GrenadePayload::Mirv { .. } => Self::Mirv,
            GrenadePayload::BouncingBetty { .. } => Self::BouncingBetty,
            GrenadePayload::Singularity { .. } => Self::Singularity,
            GrenadePayload::Transfusion { .. } => Self::Transfusion,
            GrenadePayload::ElementalNova { .. } => Self::AreaOfEffect,
        }
    }

    /// Builds a sanitized default [`GrenadePayload`] for this archetype using stats from `spec`
    /// (`UNVERIFIED` host stand-in).
    pub fn default_payload(self, spec: &GrenadeSpec) -> GrenadePayload {
        self.default_payload_with_hint("", spec)
    }

    /// Builds a sanitized default [`GrenadePayload`] for this archetype using `spec` and optional element hints from
    /// `name` (e.g. `"Tesla"` / `"Storm Front"` -> Shock, `"Cloud"` -> Corrosive when `spec.element` is non-elemental;
    /// `UNVERIFIED` host stand-in).
    pub fn default_payload_with_hint(self, name: &str, spec: &GrenadeSpec) -> GrenadePayload {
        let clean = spec.sanitized();
        let radius = if clean.blast_radius_uu > 0.0 {
            clean.blast_radius_uu
        } else {
            GRENADE_BOUNCING_BETTY_DEFAULT_RADIUS_UU
        };
        match self {
            Self::Standard => GrenadePayload::Standard,
            Self::Mirv => GrenadePayload::Mirv {
                child_count: if clean.child_count > 0 {
                    clean.child_count.clamp(1, MAX_GRENADE_CHILDREN)
                } else {
                    4
                },
            }
            .sanitized(),
            Self::BouncingBetty => GrenadePayload::BouncingBetty {
                pulse_count: GRENADE_BOUNCING_BETTY_DEFAULT_PULSES,
                pulse_interval_s: GRENADE_BOUNCING_BETTY_PULSE_INTERVAL_S,
                pop_height_uu: GRENADE_BOUNCING_BETTY_POP_HEIGHT_UU,
                pulse_radius_uu: radius,
                pulse_momentum_uu_s: GRENADE_BOUNCING_BETTY_DEFAULT_MOMENTUM_UU_S,
            }
            .sanitized(),
            Self::Singularity => GrenadePayload::Singularity {
                pull_radius_uu: GRENADE_SINGULARITY_DEFAULT_RADIUS_UU.max(radius),
                pull_impulse_uu_s: GRENADE_SINGULARITY_DEFAULT_IMPULSE_UU_S,
                pull_lead_time_s: GRENADE_SINGULARITY_DEFAULT_LEAD_S,
            }
            .sanitized(),
            Self::Transfusion => GrenadePayload::Transfusion {
                orb_count: if clean.child_count > 0 {
                    clean.child_count.clamp(1, MAX_TRANSFUSION_ORBS)
                } else {
                    GRENADE_TRANSFUSION_DEFAULT_ORBS
                },
                heal_per_orb: (clean.damage * GRENADE_TRANSFUSION_HEAL_FRACTION).max(15.0),
            }
            .sanitized(),
            Self::AreaOfEffect => {
                let elem = match vfx_element_to_damage(clean.element) {
                    DamageElement::Fire
                    | DamageElement::Shock
                    | DamageElement::Corrosive
                    | DamageElement::Slag => vfx_element_to_damage(clean.element),
                    DamageElement::Normal | DamageElement::Explosive => {
                        let lower = name.trim().to_ascii_lowercase();
                        if lower.contains("tesla")
                            || lower.contains("storm front")
                            || lower.contains("storm_front")
                            || lower.contains("stormfront")
                            || lower.contains("shock")
                        {
                            DamageElement::Shock
                        } else if lower.contains("corrosive") || lower.contains("cloud") {
                            DamageElement::Corrosive
                        } else if lower.contains("slag") {
                            DamageElement::Slag
                        } else {
                            DamageElement::Fire
                        }
                    }
                };
                let default_dur = default_status_duration_s(elem) as f32;
                GrenadePayload::ElementalNova {
                    element: elem,
                    nova_radius_uu: radius.max(420.0),
                    status_dps: if elem == DamageElement::Slag {
                        0.0
                    } else {
                        (clean.damage * 0.35).max(0.0)
                    },
                    status_duration_s: default_dur,
                }
                .sanitized()
            }
        }
    }
}

/// Grenade detonation payload archetype (`UNVERIFIED` host stand-in for BL2 grenade mod payloads).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum GrenadePayload {
    /// Plain explosive or elemental blast.
    #[default]
    Standard,
    /// Splits into `child_count` (`1..=MAX_GRENADE_CHILDREN`) child grenades on detonation (`UNVERIFIED`).
    Mirv { child_count: u8 },
    /// After fuse expiry, pops upright (`+pop_height_uu`, default `+48 uu`), spins in place for
    /// `pulse_count * pulse_interval_s` (`~2.4 s` default), emitting `pulse_count` (`6` default) radial elemental
    /// pulse bursts (`0.4 s` cadence) with momentum before despawning cleanly (`UNVERIFIED` host stand-in).
    BouncingBetty {
        pulse_count: u8,
        pulse_interval_s: f32,
        pop_height_uu: f32,
        pulse_radius_uu: f32,
        pulse_momentum_uu_s: f32,
    },
    /// Emits an inward pull impulse signal `pull_lead_time_s` (`~0.65 s` default) before blast detonation (`UNVERIFIED`).
    Singularity {
        pull_radius_uu: f32,
        pull_impulse_uu_s: f32,
        pull_lead_time_s: f32,
    },
    /// Emits a healing-orb / crimson trail spawn signal on detonation (`orb_count <= MAX_TRANSFUSION_ORBS`; `UNVERIFIED`).
    Transfusion { orb_count: u8, heal_per_orb: f32 },
    /// Emits an elemental nova burst (`Fire`, `Shock`, `Corrosive`, or `Slag`) with status DoT/Slag data
    /// (`UNVERIFIED`).
    ElementalNova {
        element: DamageElement,
        nova_radius_uu: f32,
        status_dps: f32,
        status_duration_s: f32,
    },
}

impl GrenadePayload {
    /// Default Bouncing Betty payload (`6` pulses at `0.4 s` cadence = `2.4 s`, `+48 uu` upright pop; `UNVERIFIED`).
    pub const fn bouncing_betty_default() -> Self {
        Self::BouncingBetty {
            pulse_count: GRENADE_BOUNCING_BETTY_DEFAULT_PULSES,
            pulse_interval_s: GRENADE_BOUNCING_BETTY_PULSE_INTERVAL_S,
            pop_height_uu: GRENADE_BOUNCING_BETTY_POP_HEIGHT_UU,
            pulse_radius_uu: GRENADE_BOUNCING_BETTY_DEFAULT_RADIUS_UU,
            pulse_momentum_uu_s: GRENADE_BOUNCING_BETTY_DEFAULT_MOMENTUM_UU_S,
        }
    }

    /// Default Singularity payload (`0.65 s` pre-blast pull lead time; `UNVERIFIED`).
    pub const fn singularity_default() -> Self {
        Self::Singularity {
            pull_radius_uu: GRENADE_SINGULARITY_DEFAULT_RADIUS_UU,
            pull_impulse_uu_s: GRENADE_SINGULARITY_DEFAULT_IMPULSE_UU_S,
            pull_lead_time_s: GRENADE_SINGULARITY_DEFAULT_LEAD_S,
        }
    }

    /// Returns a finite, clamped copy of this payload (`UNVERIFIED`).
    pub fn sanitized(self) -> Self {
        match self {
            Self::Standard => Self::Standard,
            Self::Mirv { child_count } => Self::Mirv {
                child_count: child_count.clamp(1, MAX_GRENADE_CHILDREN),
            },
            Self::BouncingBetty {
                pulse_count,
                pulse_interval_s,
                pop_height_uu,
                pulse_radius_uu,
                pulse_momentum_uu_s,
            } => Self::BouncingBetty {
                pulse_count: pulse_count.clamp(1, MAX_BOUNCING_BETTY_PULSES),
                pulse_interval_s: if pulse_interval_s.is_finite() && pulse_interval_s > 0.0 {
                    pulse_interval_s.clamp(0.05, 5.0)
                } else {
                    GRENADE_BOUNCING_BETTY_PULSE_INTERVAL_S
                },
                pop_height_uu: if pop_height_uu.is_finite() && pop_height_uu >= 0.0 {
                    pop_height_uu.clamp(0.0, 256.0)
                } else {
                    GRENADE_BOUNCING_BETTY_POP_HEIGHT_UU
                },
                pulse_radius_uu: if pulse_radius_uu.is_finite() && pulse_radius_uu > 0.0 {
                    pulse_radius_uu.clamp(32.0, 2500.0)
                } else {
                    GRENADE_BOUNCING_BETTY_DEFAULT_RADIUS_UU
                },
                pulse_momentum_uu_s: if pulse_momentum_uu_s.is_finite() && pulse_momentum_uu_s >= 0.0 {
                    pulse_momentum_uu_s.clamp(0.0, 10_000.0)
                } else {
                    GRENADE_BOUNCING_BETTY_DEFAULT_MOMENTUM_UU_S
                },
            },
            Self::Singularity {
                pull_radius_uu,
                pull_impulse_uu_s,
                pull_lead_time_s,
            } => Self::Singularity {
                pull_radius_uu: if pull_radius_uu.is_finite() && pull_radius_uu > 0.0 {
                    pull_radius_uu.clamp(32.0, 2500.0)
                } else {
                    GRENADE_SINGULARITY_DEFAULT_RADIUS_UU
                },
                pull_impulse_uu_s: if pull_impulse_uu_s.is_finite() && pull_impulse_uu_s > 0.0 {
                    pull_impulse_uu_s.clamp(50.0, 4000.0)
                } else {
                    GRENADE_SINGULARITY_DEFAULT_IMPULSE_UU_S
                },
                pull_lead_time_s: if pull_lead_time_s.is_finite() && pull_lead_time_s > 0.0 {
                    pull_lead_time_s.clamp(0.05, 5.0)
                } else {
                    GRENADE_SINGULARITY_DEFAULT_LEAD_S
                },
            },
            Self::Transfusion { orb_count, heal_per_orb } => Self::Transfusion {
                orb_count: orb_count.clamp(1, MAX_TRANSFUSION_ORBS),
                heal_per_orb: if heal_per_orb.is_finite() && heal_per_orb > 0.0 {
                    heal_per_orb
                } else {
                    0.0
                },
            },
            Self::ElementalNova {
                element,
                nova_radius_uu,
                status_dps,
                status_duration_s,
            } => {
                let valid_element = match element {
                    DamageElement::Fire
                    | DamageElement::Shock
                    | DamageElement::Corrosive
                    | DamageElement::Slag => element,
                    DamageElement::Normal | DamageElement::Explosive => DamageElement::Fire,
                };
                let default_dur = default_status_duration_s(valid_element) as f32;
                Self::ElementalNova {
                    element: valid_element,
                    nova_radius_uu: if nova_radius_uu.is_finite() && nova_radius_uu > 0.0 {
                        nova_radius_uu.clamp(32.0, 2500.0)
                    } else {
                        420.0
                    },
                    status_dps: if valid_element == DamageElement::Slag {
                        0.0
                    } else if status_dps.is_finite() && status_dps >= 0.0 {
                        status_dps
                    } else {
                        0.0
                    },
                    status_duration_s: if status_duration_s.is_finite() && status_duration_s > 0.0 {
                        status_duration_s.clamp(0.1, 30.0)
                    } else {
                        default_dur
                    },
                }
            }
        }
    }
}

const fn damage_element_to_vfx(element: DamageElement) -> VfxElement {
    match element {
        DamageElement::Normal => VfxElement::Kinetic,
        DamageElement::Fire => VfxElement::Fire,
        DamageElement::Shock => VfxElement::Shock,
        DamageElement::Corrosive => VfxElement::Corrosive,
        DamageElement::Slag => VfxElement::Slag,
        DamageElement::Explosive => VfxElement::Explosive,
    }
}

const fn vfx_element_to_damage(element: VfxElement) -> DamageElement {
    match element {
        VfxElement::Kinetic => DamageElement::Normal,
        VfxElement::Fire => DamageElement::Fire,
        VfxElement::Shock => DamageElement::Shock,
        VfxElement::Corrosive => DamageElement::Corrosive,
        VfxElement::Slag => DamageElement::Slag,
        VfxElement::Explosive => DamageElement::Explosive,
    }
}

const fn default_status_duration_s(element: DamageElement) -> f64 {
    match element {
        DamageElement::Fire => 5.0,
        DamageElement::Shock => 2.0,
        DamageElement::Corrosive | DamageElement::Slag => 8.0,
        DamageElement::Normal | DamageElement::Explosive => 0.0,
    }
}

/// Full delivery + payload grenade archetype configuration (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrenadeArchetypeSpec {
    pub base: GrenadeSpec,
    pub payload: GrenadePayload,
    /// When `true`, callers can apply linear distance-falloff splash scaling via [`grenade_aoe_damage_with_falloff`].
    pub use_distance_falloff: bool,
    /// Minimum splash damage fraction at the outer blast edge when `use_distance_falloff` is `true` (`0.0..=1.0`).
    pub falloff_edge_scale: f32,
}

impl Default for GrenadeArchetypeSpec {
    fn default() -> Self {
        Self {
            base: GrenadeSpec::default(),
            payload: GrenadePayload::Standard,
            use_distance_falloff: false,
            falloff_edge_scale: GRENADE_AOE_EDGE_FALLOFF,
        }
    }
}

impl GrenadeArchetypeSpec {
    /// Returns a finite, bounds-clamped copy of this archetype spec (`UNVERIFIED`).
    pub fn sanitized(self) -> Self {
        let mut base = self.base.sanitized();
        let payload = self.payload.sanitized();
        if let GrenadePayload::ElementalNova { element, .. } = payload {
            base.element = damage_element_to_vfx(element);
        }
        let edge = if self.falloff_edge_scale.is_finite() {
            self.falloff_edge_scale.clamp(0.0, 1.0)
        } else {
            GRENADE_AOE_EDGE_FALLOFF
        };
        Self {
            base,
            payload,
            use_distance_falloff: self.use_distance_falloff,
            falloff_edge_scale: edge,
        }
    }

    pub fn with_delivery(mut self, delivery: GrenadeDelivery) -> Self {
        self.base.delivery = delivery;
        self
    }

    pub fn with_payload(mut self, payload: GrenadePayload) -> Self {
        self.payload = payload;
        self
    }

    pub fn with_distance_falloff(mut self, enabled: bool, edge_scale: f32) -> Self {
        self.use_distance_falloff = enabled;
        self.falloff_edge_scale = edge_scale;
        self
    }

    /// Builds a complete, sanitized [`GrenadeArchetypeSpec`] from a grenade mod name/hint and base stats
    /// (`UNVERIFIED` host stand-in).
    ///
    /// Classifies payload via [`GrenadeArchetype::from_mod_name_or_hint`]; applies any explicit delivery keyword via
    /// [`GrenadeDelivery::parse_mod_name_or_hint`] (otherwise preserves `base.delivery`, clearing legacy
    /// `GrenadeDelivery::Mirv` aliasing when the classified archetype is [`GrenadeArchetype::BouncingBetty`]).
    pub fn from_mod_name_and_spec(name: &str, mut base: GrenadeSpec) -> Self {
        let archetype = GrenadeArchetype::from_mod_name_or_hint(name);
        if let Some(delivery) = GrenadeDelivery::parse_mod_name_or_hint(name) {
            base.delivery = delivery;
        } else if archetype == GrenadeArchetype::BouncingBetty && base.delivery == GrenadeDelivery::Mirv {
            base.delivery = GrenadeDelivery::Lobbed;
        }
        let payload = archetype.default_payload_with_hint(name, &base);
        Self {
            base,
            payload,
            use_distance_falloff: false,
            falloff_edge_scale: GRENADE_AOE_EDGE_FALLOFF,
        }
        .sanitized()
    }
}

/// Unified actionable gameplay & VFX signal emitted by [`GrenadePool::step_with_signals`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GrenadeSignal {
    /// Emitted `~0.65 s` (or configured `pull_lead_time_s`) before Singularity detonation so enemies visibly yank
    /// inward right before the blast (`UNVERIFIED`).
    SingularityPull {
        center_uu: [f32; 3],
        radius_uu: f32,
        pull_strength: f32,
    },
    /// Emitted on Transfusion detonation/hit so the host spawns `child_count` homing crimson health trails back to
    /// the thrower carrying `heal_amount` total healing (`UNVERIFIED`).
    TransfusionTrail {
        origin_uu: [f32; 3],
        heal_amount: f32,
        child_count: u8,
    },
    /// Emitted on Elemental Nova / Area-of-Effect grenade detonation (`UNVERIFIED`).
    NovaBurst {
        center_uu: [f32; 3],
        radius_uu: f32,
        element: DamageElement,
        damage: f32,
    },
    /// Emitted on each radial pulse of a deployed upright spinning Bouncing Betty mine (`UNVERIFIED`).
    BouncingBettyPulse {
        center_uu: [f32; 3],
        radius_uu: f32,
        element: DamageElement,
        damage: f32,
        spin_yaw_rad: f32,
    },
}

/// One indexed target hit by a deployed Bouncing Betty radial pulse (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrenadePulseTargetHit {
    pub target_index: usize,
    pub distance_uu: f32,
    pub damage: f32,
    pub momentum_uu_s: [f32; 3],
    pub element: DamageElement,
}

/// Detailed Bouncing Betty pulse burst record emitted by [`GrenadePool::step_with_signals`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct BouncingBettyPulseSignal {
    pub grenade_id: u64,
    pub center_uu: [f32; 3],
    pub radius_uu: f32,
    pub element: DamageElement,
    pub damage: f32,
    pub spin_yaw_rad: f32,
    pub pulse_index: u8,
    pub pulses_remaining: u8,
    pub target_hits: Vec<GrenadePulseTargetHit>,
}

/// 3D render visual descriptor for one live grenade returned by [`GrenadePool::active_grenade_visuals`] so `drawer.rs`
/// can render tumbling 3D grenade canisters & upright spinning Bouncing Betty mines (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveGrenadeVisual {
    pub id: u64,
    pub pos_uu: [f32; 3],
    pub vel_uu_s: [f32; 3],
    /// Euler orientation `[pitch_rad, yaw_rad, roll_rad]` in radians (tumbles in flight; upright `[0, spin_yaw_rad, 0]`
    /// while a deployed Bouncing Betty is spinning).
    pub orientation_rad: [f32; 3],
    pub archetype: GrenadeArchetype,
    pub delivery: GrenadeDelivery,
    pub element: VfxElement,
    pub is_child: bool,
    pub landed: bool,
    /// True while a deployed Bouncing Betty mine has popped upright and is spinning & pulsing in place.
    pub is_spinning_betty: bool,
    pub fuse_remaining_s: f32,
    pub age_s: f32,
}

/// Inward pull velocity impulse emitted for one target by a `Singularity` grenade before detonation (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SingularityPullImpulse {
    pub target_index: usize,
    pub impulse_uu_s: [f32; 3],
}

/// Pre-detonation singularity pull event emitted by [`GrenadePool::step_with_signals`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct SingularityPullSignal {
    pub grenade_id: u64,
    pub origin: [f32; 3],
    pub pull_radius_uu: f32,
    pub target_impulses: Vec<SingularityPullImpulse>,
}

/// Healing-orb spawn signal emitted on `Transfusion` grenade detonation (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransfusionSpawnSignal {
    pub grenade_id: u64,
    pub origin: [f32; 3],
    pub orb_count: u8,
    pub heal_per_orb: f32,
    pub blast_radius_uu: f32,
}

/// Elemental nova burst signal emitted on `ElementalNova` grenade detonation (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalNovaSignal {
    pub grenade_id: u64,
    pub origin: [f32; 3],
    pub element: DamageElement,
    pub nova_radius_uu: f32,
    pub damage: f32,
    pub status_dps: f32,
    pub status_duration_s: f32,
}

/// Combined output of [`GrenadePool::step_with_signals`] and [`GrenadePool::step_with_signals_for_pawns`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GrenadeStepReport {
    pub detonations: Vec<GrenadeDetonationEvent>,
    pub singularity_pulls: Vec<SingularityPullSignal>,
    pub transfusion_spawns: Vec<TransfusionSpawnSignal>,
    pub elemental_novas: Vec<ElementalNovaSignal>,
    pub spawned_child_count: usize,
    /// Unified actionable signals (`SingularityPull`, `TransfusionTrail`, `NovaBurst`, `BouncingBettyPulse`;
    /// `UNVERIFIED` host stand-in).
    pub signals: Vec<GrenadeSignal>,
    /// Detailed per-pulse records with indexed radial damage & momentum for deployed Bouncing Betty mines (`UNVERIFIED`).
    pub bouncing_betty_pulses: Vec<BouncingBettyPulseSignal>,
    /// Full [`SplashHitEvent`] list populated by [`GrenadePool::step_with_signals_for_pawns`] (`UNVERIFIED`).
    pub splash_hits: Vec<SplashHitEvent>,
}

/// Configuration of a thrown grenade (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrenadeSpec {
    pub damage: f32,
    pub blast_radius_uu: f32,
    pub fuse_time_s: f32,
    pub element: VfxElement,
    pub delivery: GrenadeDelivery,
    pub child_count: u8,
}

impl Default for GrenadeSpec {
    fn default() -> Self {
        Self {
            damage: 120.0,
            blast_radius_uu: 380.0,
            fuse_time_s: GRENADE_CONTACT_FUSE_S,
            element: VfxElement::Explosive,
            delivery: GrenadeDelivery::Lobbed,
            child_count: 4,
        }
    }
}

impl GrenadeSpec {
    /// Returns a finite, non-negative, bounds-clamped copy of this grenade spec (`UNVERIFIED` host guard).
    pub fn sanitized(self) -> Self {
        Self {
            damage: if self.damage.is_finite() && self.damage > 0.0 { self.damage } else { 0.0 },
            blast_radius_uu: if self.blast_radius_uu.is_finite() && self.blast_radius_uu > 0.0 {
                self.blast_radius_uu.clamp(0.0, MAX_SPLASH_RADIUS_UU as f32)
            } else {
                0.0
            },
            fuse_time_s: if self.fuse_time_s.is_finite() {
                self.fuse_time_s.clamp(0.0, 15.0)
            } else {
                1.0
            },
            element: self.element,
            delivery: self.delivery,
            child_count: self.child_count,
        }
    }
}

/// One live thrown grenade simulated by [`GrenadePool`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveGrenade {
    pub id: u64,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub fuse_remaining_s: f32,
    pub spec: GrenadeSpec,
    pub is_child: bool,
    pub landed: bool,
    pub bounce_count: u8,
    /// True once first world/target contact has armed the `spec.fuse_time_s` (`1.8 s`) contact fuse
    /// (once-only gate; `docs/verification/WEAPON_PROJECTILES.md:515`).
    contact_fuse_armed: bool,
    /// Deferred Longbow look ray `(origin, unit_dir)` resolved against the first `step` trace callback when
    /// [`GrenadePool::throw_grenade`] was called without an immediate world trace.
    longbow_ray: Option<([f32; 3], [f32; 3])>,
    /// Optional grenade payload archetype (`Standard`, `Mirv`, `BouncingBetty`, `Singularity`, `Transfusion`,
    /// `ElementalNova`).
    payload: GrenadePayload,
    /// True once a `Singularity` grenade has emitted its pre-blast inward pull impulse signal.
    singularity_pulled: bool,
    /// Elapsed lifetime in seconds (`UNVERIFIED` host stand-in).
    age_s: f32,
    /// Euler orientation `[pitch_rad, yaw_rad, roll_rad]` in radians (`UNVERIFIED` host stand-in).
    orientation_rad: [f32; 3],
    /// True once a `BouncingBetty` mine's initial fuse has expired and it popped upright to spin & pulse (`UNVERIFIED`).
    betty_active: bool,
    /// Remaining radial pulses for an active `BouncingBetty` mine (`UNVERIFIED`).
    betty_pulses_remaining: u8,
    /// Number of radial pulses emitted so far by an active `BouncingBetty` mine (`UNVERIFIED`).
    betty_pulses_emitted: u8,
    /// Countdown timer to the next `BouncingBetty` radial pulse, seconds (`UNVERIFIED`).
    betty_pulse_timer_s: f32,
    /// Whether distance falloff is enabled for splash evaluation (`UNVERIFIED`).
    use_distance_falloff: bool,
    /// Outer edge splash scale when `use_distance_falloff` is true (`UNVERIFIED`).
    falloff_edge_scale: f32,
}

impl ActiveGrenade {
    /// True once first contact has armed the stock frag contact fuse (or immediately for timed/Longbow/MIRV/Homing grenades).
    pub const fn contact_fuse_armed(&self) -> bool {
        self.contact_fuse_armed
    }

    /// Configured payload archetype for this active grenade (`UNVERIFIED` host stand-in).
    pub const fn payload(&self) -> GrenadePayload {
        self.payload
    }

    /// High-level archetype of this active grenade (honouring legacy `GrenadeDelivery::Mirv` when payload is
    /// `Standard`; `UNVERIFIED` host stand-in).
    pub const fn archetype(&self) -> GrenadeArchetype {
        match self.payload {
            GrenadePayload::Standard => match self.spec.delivery {
                GrenadeDelivery::Mirv => GrenadeArchetype::Mirv,
                _ => GrenadeArchetype::Standard,
            },
            other => GrenadeArchetype::from_payload(other),
        }
    }

    /// Current Euler orientation `[pitch_rad, yaw_rad, roll_rad]` in radians (`UNVERIFIED` host stand-in).
    pub const fn orientation_rad(&self) -> [f32; 3] {
        self.orientation_rad
    }

    /// Elapsed lifetime in seconds (`UNVERIFIED` host stand-in).
    pub const fn age_s(&self) -> f32 {
        self.age_s
    }

    /// True while a deployed `BouncingBetty` grenade has popped upright and is actively spinning & pulsing (`UNVERIFIED`).
    pub const fn is_spinning_betty(&self) -> bool {
        self.betty_active
    }

    /// Remaining radial pulses on a deployed `BouncingBetty` grenade (`0` when not spinning; `UNVERIFIED`).
    pub const fn betty_pulses_remaining(&self) -> u8 {
        self.betty_pulses_remaining
    }
}

/// Detonation event emitted when an [`ActiveGrenade`]'s fuse expires (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrenadeDetonationEvent {
    pub pos: [f32; 3],
    pub blast_radius_uu: f32,
    pub damage: f32,
    pub element: VfxElement,
    pub shake_intensity: f32,
    pub is_child: bool,
}

fn is_finite_f3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn dot_f3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn len_f3(v: [f32; 3]) -> f32 {
    let sq = f64::from(v[0]) * f64::from(v[0]) + f64::from(v[1]) * f64::from(v[1]) + f64::from(v[2]) * f64::from(v[2]);
    if sq.is_finite() && sq >= 0.0 {
        sqrt_f64(sq) as f32
    } else {
        0.0
    }
}

fn normalize_f3(v: [f32; 3]) -> Option<[f32; 3]> {
    if !is_finite_f3(v) {
        return None;
    }
    let l = len_f3(v);
    if !(l.is_finite() && l > 1e-6) {
        return None;
    }
    let out = [v[0] / l, v[1] / l, v[2] / l];
    is_finite_f3(out).then_some(out)
}

fn clamp_grenade_vel_f3(v: [f32; 3]) -> [f32; 3] {
    if !is_finite_f3(v) {
        return [0.0, 0.0, 0.0];
    }
    let speed = len_f3(v);
    if !speed.is_finite() {
        return [0.0, 0.0, 0.0];
    }
    if speed > GRENADE_MAX_SPEED_UU_S {
        let s = GRENADE_MAX_SPEED_UU_S / speed;
        [v[0] * s, v[1] * s, v[2] * s]
    } else {
        v
    }
}

fn wrap_angle_tau_f32(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let wrapped = angle % std::f32::consts::TAU;
    if wrapped < 0.0 {
        wrapped + std::f32::consts::TAU
    } else {
        wrapped
    }
}

fn yaw_from_xy_f32(x: f32, y: f32) -> f32 {
    if !(x.is_finite() && y.is_finite()) {
        return 0.0;
    }
    if x * x + y * y <= 1e-8 {
        return 0.0;
    }
    wrap_angle_tau_f32(atan2_f64(f64::from(y), f64::from(x)) as f32)
}

fn grenade_element_status_spec(element: DamageElement, base_damage: f32) -> Option<StatusEffectSpec> {
    if !element.has_status_effect() {
        return None;
    }
    let duration_s = default_status_duration_s(element);
    if duration_s <= 0.0 {
        return None;
    }
    let dps = if element == DamageElement::Slag {
        0.0
    } else if base_damage.is_finite() && base_damage > 0.0 {
        f64::from(base_damage) * 0.25
    } else {
        0.0
    };
    Some(StatusEffectSpec {
        element,
        dps,
        duration_s,
        base_chance: 0.45,
    })
}

/// Computes an inward Singularity pull velocity impulse `(vx, vy, vz)` uu/s for a target at `target_pos`
/// relative to a singularity center at `origin` (`UNVERIFIED` host stand-in).
///
/// Returns `None` if any coordinate/parameter is non-finite, `pull_radius_uu <= 0`, or the target lies outside
/// `pull_radius_uu`. Targets closer to the outer edge receive stronger horizontal pull toward the center plus a
/// modest upward lift so grounded pawns unstick cleanly.
pub fn compute_singularity_pull_impulse(
    origin: [f32; 3],
    target_pos: [f32; 3],
    pull_radius_uu: f32,
    max_impulse_uu_s: f32,
) -> Option<[f32; 3]> {
    if !(is_finite_f3(origin)
        && is_finite_f3(target_pos)
        && pull_radius_uu.is_finite()
        && pull_radius_uu > 0.0
        && max_impulse_uu_s.is_finite()
        && max_impulse_uu_s > 0.0)
    {
        return None;
    }
    let to_center = [
        origin[0] - target_pos[0],
        origin[1] - target_pos[1],
        origin[2] - target_pos[2],
    ];
    let dist = len_f3(to_center);
    if !dist.is_finite() || dist > pull_radius_uu {
        return None;
    }
    if dist <= 1e-3 {
        return Some([0.0, 0.0, (max_impulse_uu_s * 0.25).min(300.0)]);
    }
    let dir = normalize_f3(to_center)?;
    // Stronger pull when clearly inside the radius, gently tapering near the edge (0.35..=1.0).
    let radial_frac = (1.0 - dist / pull_radius_uu).clamp(0.0, 1.0);
    let mag = max_impulse_uu_s * (0.35 + 0.65 * radial_frac);
    let lift_z = (max_impulse_uu_s * 0.22).min(260.0);
    let out = clamp_grenade_vel_f3([dir[0] * mag, dir[1] * mag, dir[2] * mag + lift_z]);
    is_finite_f3(out).then_some(out)
}

/// Earliest entry intersection of segment `prev -> next` with a sphere `(center, radius)`, returning
/// `(t in [0, 1], hit_pos, outward_normal)` only when velocity enters the sphere (`dot(seg, normal) < 0`).
fn segment_sphere_bounce_hit(
    prev: [f32; 3],
    next: [f32; 3],
    center: [f32; 3],
    radius: f32,
) -> Option<(f32, [f32; 3], [f32; 3])> {
    if !(is_finite_f3(prev) && is_finite_f3(next) && is_finite_f3(center) && radius.is_finite() && radius > 0.0) {
        return None;
    }
    let dx = f64::from(next[0]) - f64::from(prev[0]);
    let dy = f64::from(next[1]) - f64::from(prev[1]);
    let dz = f64::from(next[2]) - f64::from(prev[2]);
    let a = dx * dx + dy * dy + dz * dz;
    if !a.is_finite() || a <= 1e-12 {
        return None;
    }
    let mx = f64::from(prev[0]) - f64::from(center[0]);
    let my = f64::from(prev[1]) - f64::from(center[1]);
    let mz = f64::from(prev[2]) - f64::from(center[2]);
    let b = mx * dx + my * dy + mz * dz;
    let r = f64::from(radius);
    let c = mx * mx + my * my + mz * mz - r * r;
    if c > 0.0 && b > 0.0 {
        return None;
    }
    let disc = b * b - a * c;
    if !disc.is_finite() || disc < 0.0 {
        return None;
    }
    let t = if c <= 0.0 {
        // Already inside sphere: only trigger if still moving toward center.
        if b < 0.0 { 0.0 } else { return None; }
    } else {
        (-b - sqrt_f64(disc)) / a
    };
    if !t.is_finite() || !(0.0..=1.0).contains(&t) {
        return None;
    }
    let hit_pos = [
        (f64::from(prev[0]) + dx * t) as f32,
        (f64::from(prev[1]) + dy * t) as f32,
        (f64::from(prev[2]) + dz * t) as f32,
    ];
    let raw_n = [
        hit_pos[0] - center[0],
        hit_pos[1] - center[1],
        hit_pos[2] - center[2],
    ];
    let n = normalize_f3(raw_n)
        .or_else(|| normalize_f3([-(dx as f32), -(dy as f32), -(dz as f32)]))?;
    let seg_f = [dx as f32, dy as f32, dz as f32];
    if dot_f3(seg_f, n) >= 0.0 {
        return None;
    }
    Some((t as f32, hit_pos, n))
}

fn arm_contact_fuse(g: &mut ActiveGrenade) {
    if !g.contact_fuse_armed {
        g.contact_fuse_armed = true;
        // First contact starts the contact fuse (`1.8 s` stock frag); earlier of spawn/contact timers wins.
        g.fuse_remaining_s = g.fuse_remaining_s.min(g.spec.fuse_time_s);
    }
}

fn detonation_shake_intensity(blast_radius_uu: f32, is_child: bool) -> f32 {
    let base = if blast_radius_uu.is_finite() && blast_radius_uu > 0.0 {
        (blast_radius_uu / 400.0).clamp(0.35, 1.5)
    } else {
        0.35
    };
    if is_child {
        (base * 0.6).clamp(0.2, 0.9)
    } else {
        base
    }
}

/// Bounded ballistic grenade simulation pool (`MAX_ACTIVE_GRENADES = 24`; `UNVERIFIED` host stand-in).
#[derive(Debug, Clone)]
pub struct GrenadePool {
    next_id: u64,
    grenades: Vec<ActiveGrenade>,
    floor_z: f32,
    /// When `true`, grenade detonations and Bouncing Betty pulses also damage `owner_pawn` at
    /// [`DEFAULT_GRENADE_SELF_DAMAGE_SCALE`] (`1.0`, `WillowProjectile.bCauseRadiusDamageToInstigator`; default
    /// `false` for backwards compatibility with existing host tests).
    allow_instigator_self_damage: bool,
}

impl Default for GrenadePool {
    fn default() -> Self {
        Self::new()
    }
}

impl GrenadePool {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            grenades: Vec::new(),
            floor_z: 0.0,
            allow_instigator_self_damage: false,
        }
    }

    /// Enables or disables grenade splash self-damage against `owner_pawn` (`DEFAULT_GRENADE_SELF_DAMAGE_SCALE = 1.0`).
    pub fn with_instigator_self_damage(mut self, allow: bool) -> Self {
        self.allow_instigator_self_damage = allow;
        self
    }

    /// Sets whether grenades in this pool may damage their own `owner_pawn`.
    pub fn set_allow_instigator_self_damage(&mut self, allow: bool) {
        self.allow_instigator_self_damage = allow;
    }

    /// True when grenade splash self-damage against `owner_pawn` is enabled on this pool.
    pub const fn allow_instigator_self_damage(&self) -> bool {
        self.allow_instigator_self_damage
    }

    /// Configures the fallback floor plane Z coordinate used when no world trace hits (host stand-in, UNVERIFIED).
    pub fn with_floor_z(mut self, floor_z: f32) -> Self {
        if floor_z.is_finite() {
            self.floor_z = floor_z;
        }
        self
    }

    /// Updates the fallback floor plane Z coordinate (ignores non-finite values).
    pub fn set_floor_z(&mut self, floor_z: f32) {
        if floor_z.is_finite() {
            self.floor_z = floor_z;
        }
    }

    pub fn floor_z(&self) -> f32 {
        self.floor_z
    }

    pub fn active(&self) -> &[ActiveGrenade] {
        &self.grenades
    }

    pub fn len(&self) -> usize {
        self.grenades.len()
    }

    /// Number of currently active child sub-grenades (`is_child == true`) in the pool.
    pub fn active_child_count(&self) -> usize {
        self.grenades.iter().filter(|g| g.is_child).count()
    }

    pub fn is_empty(&self) -> bool {
        self.grenades.is_empty()
    }

    pub fn clear(&mut self) {
        self.grenades.clear();
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    fn push_bounded(&mut self, grenade: ActiveGrenade) -> u64 {
        let id = grenade.id;
        if grenade.is_child && self.active_child_count() >= MAX_ACTIVE_CHILD_GRENADES {
            if let Some(idx) = self.grenades.iter().position(|g| g.is_child) {
                self.grenades.remove(idx);
            }
        }
        if self.grenades.len() >= MAX_ACTIVE_GRENADES {
            self.grenades.remove(0);
        }
        self.grenades.push(grenade);
        id
    }

    /// Throws a grenade from `origin` along `dir` using `spec` (stock frag ballistics confirmed live in
    /// `docs/verification/WEAPON_PROJECTILES.md:455-485,514-547`).
    ///
    /// - `Lobbed`: launches at `1700 uu/s` forward + `270 uu/s` upward under `-800 uu/s^2` gravity, with a
    ///   `6.0 s` max spawn timer and once-only `spec.fuse_time_s` (`1.8 s`) contact fuse armed on first hit.
    /// - `Standard`: overhand throw (`1450 uu/s` forward + `220 uu/s` upward) with contact fuse (`UNVERIFIED`).
    /// - `Rubberized`: energetic high-restitution bounce delivery (`UNVERIFIED`).
    /// - `Mirv`: launches on the same ballistic arc with an immediate `spec.fuse_time_s` timer.
    /// - `Longbow`: teleports instantly along `dir` up to `2400 uu` (and resolves against the first hit on the next
    ///   [`GrenadePool::step`] trace callback, or immediately via [`GrenadePool::throw_grenade_with_trace`]).
    /// - `Homing`: launches forward and steers smoothly toward the nearest live target passed to [`GrenadePool::step`].
    pub fn throw_grenade(&mut self, origin: [f32; 3], dir: [f32; 3], spec: GrenadeSpec) -> Option<u64> {
        self.throw_archetype(
            origin,
            dir,
            GrenadeArchetypeSpec {
                base: spec,
                payload: GrenadePayload::Standard,
                use_distance_falloff: false,
                falloff_edge_scale: GRENADE_AOE_EDGE_FALLOFF,
            },
        )
    }

    /// Throws a grenade using a full delivery + payload [`GrenadeArchetypeSpec`] (`UNVERIFIED` host stand-in).
    pub fn throw_archetype(
        &mut self,
        origin: [f32; 3],
        dir: [f32; 3],
        archetype: GrenadeArchetypeSpec,
    ) -> Option<u64> {
        if !is_finite_f3(origin) {
            return None;
        }
        let unit_dir = normalize_f3(dir)?;
        let clean = archetype.sanitized();
        let spec = clean.base;
        let payload = clean.payload;
        let id = self.alloc_id();

        let (pos, raw_vel, landed, longbow_ray, fuse_remaining_s, contact_fuse_armed) = match spec.delivery {
            GrenadeDelivery::Lobbed => (
                origin,
                [
                    unit_dir[0] * GRENADE_LOB_FORWARD_SPEED_UU_S,
                    unit_dir[1] * GRENADE_LOB_FORWARD_SPEED_UU_S,
                    unit_dir[2] * GRENADE_LOB_FORWARD_SPEED_UU_S + GRENADE_LOB_UP_SPEED_UU_S,
                ],
                false,
                None,
                GRENADE_MAX_SPAWN_FUSE_S,
                false,
            ),
            GrenadeDelivery::Standard => (
                origin,
                [
                    unit_dir[0] * GRENADE_STANDARD_FORWARD_SPEED_UU_S,
                    unit_dir[1] * GRENADE_STANDARD_FORWARD_SPEED_UU_S,
                    unit_dir[2] * GRENADE_STANDARD_FORWARD_SPEED_UU_S + GRENADE_STANDARD_UP_SPEED_UU_S,
                ],
                false,
                None,
                GRENADE_MAX_SPAWN_FUSE_S,
                false,
            ),
            GrenadeDelivery::Rubberized => (
                origin,
                [
                    unit_dir[0] * GRENADE_STANDARD_FORWARD_SPEED_UU_S,
                    unit_dir[1] * GRENADE_STANDARD_FORWARD_SPEED_UU_S,
                    unit_dir[2] * GRENADE_STANDARD_FORWARD_SPEED_UU_S + GRENADE_STANDARD_UP_SPEED_UU_S,
                ],
                false,
                None,
                spec.fuse_time_s.max(0.25),
                true,
            ),
            GrenadeDelivery::Mirv => (
                origin,
                [
                    unit_dir[0] * GRENADE_LOB_FORWARD_SPEED_UU_S,
                    unit_dir[1] * GRENADE_LOB_FORWARD_SPEED_UU_S,
                    unit_dir[2] * GRENADE_LOB_FORWARD_SPEED_UU_S + GRENADE_LOB_UP_SPEED_UU_S,
                ],
                false,
                None,
                spec.fuse_time_s,
                true,
            ),
            GrenadeDelivery::Longbow => {
                let end = [
                    origin[0] + unit_dir[0] * GRENADE_LONGBOW_RANGE_UU,
                    origin[1] + unit_dir[1] * GRENADE_LONGBOW_RANGE_UU,
                    origin[2] + unit_dir[2] * GRENADE_LONGBOW_RANGE_UU,
                ];
                (end, [0.0, 0.0, 0.0], true, Some((origin, unit_dir)), spec.fuse_time_s, true)
            }
            GrenadeDelivery::Homing => (
                origin,
                [
                    unit_dir[0] * GRENADE_HOMING_SPEED_UU_S,
                    unit_dir[1] * GRENADE_HOMING_SPEED_UU_S,
                    unit_dir[2] * GRENADE_HOMING_SPEED_UU_S + 80.0,
                ],
                false,
                None,
                spec.fuse_time_s,
                true,
            ),
        };

        let vel = clamp_grenade_vel_f3(raw_vel);
        if !is_finite_f3(pos) || !is_finite_f3(vel) {
            return None;
        }
        let init_yaw = yaw_from_xy_f32(unit_dir[0], unit_dir[1]);

        Some(self.push_bounded(ActiveGrenade {
            id,
            pos,
            vel,
            fuse_remaining_s,
            spec,
            is_child: false,
            landed,
            bounce_count: 0,
            contact_fuse_armed,
            longbow_ray,
            payload,
            singularity_pulled: false,
            age_s: 0.0,
            orientation_rad: [0.0, init_yaw, 0.0],
            betty_active: false,
            betty_pulses_remaining: 0,
            betty_pulses_emitted: 0,
            betty_pulse_timer_s: 0.0,
            use_distance_falloff: clean.use_distance_falloff,
            falloff_edge_scale: clean.falloff_edge_scale,
        }))
    }

    /// Throws a grenade and immediately resolves a `Longbow` teleport ray against `trace_fn` (`UNVERIFIED`).
    pub fn throw_grenade_with_trace<F>(
        &mut self,
        origin: [f32; 3],
        dir: [f32; 3],
        spec: GrenadeSpec,
        trace_fn: F,
    ) -> Option<u64>
    where
        F: Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])>,
    {
        self.throw_archetype_with_trace(
            origin,
            dir,
            GrenadeArchetypeSpec {
                base: spec,
                payload: GrenadePayload::Standard,
                use_distance_falloff: false,
                falloff_edge_scale: GRENADE_AOE_EDGE_FALLOFF,
            },
            trace_fn,
        )
    }

    /// Throws a [`GrenadeArchetypeSpec`] and immediately resolves a `Longbow` teleport ray against `trace_fn`
    /// (`UNVERIFIED`).
    pub fn throw_archetype_with_trace<F>(
        &mut self,
        origin: [f32; 3],
        dir: [f32; 3],
        archetype: GrenadeArchetypeSpec,
        trace_fn: F,
    ) -> Option<u64>
    where
        F: Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])>,
    {
        let id = self.throw_archetype(origin, dir, archetype)?;
        if let Some(g) = self.grenades.iter_mut().find(|g| g.id == id)
            && let Some((ray_origin, ray_dir)) = g.longbow_ray.take()
        {
            Self::resolve_longbow_position(g, ray_origin, ray_dir, &trace_fn);
        }
        Some(id)
    }

    /// Classifies a grenade mod by name/hint via [`GrenadeArchetypeSpec::from_mod_name_and_spec`] and throws it
    /// with immediate `Longbow` ray resolution (`UNVERIFIED` host stand-in).
    pub fn throw_mod_with_trace<F>(
        &mut self,
        origin: [f32; 3],
        dir: [f32; 3],
        mod_name_or_hint: &str,
        base: GrenadeSpec,
        trace_fn: F,
    ) -> Option<u64>
    where
        F: Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])>,
    {
        let archetype = GrenadeArchetypeSpec::from_mod_name_and_spec(mod_name_or_hint, base);
        self.throw_archetype_with_trace(origin, dir, archetype, trace_fn)
    }

    fn resolve_longbow_position<F>(
        g: &mut ActiveGrenade,
        ray_origin: [f32; 3],
        ray_dir: [f32; 3],
        trace_fn: &F,
    ) where
        F: Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])>,
    {
        let ray_end = [
            ray_origin[0] + ray_dir[0] * GRENADE_LONGBOW_RANGE_UU,
            ray_origin[1] + ray_dir[1] * GRENADE_LONGBOW_RANGE_UU,
            ray_origin[2] + ray_dir[2] * GRENADE_LONGBOW_RANGE_UU,
        ];
        if let Some((hit_pos, hit_normal)) = trace_fn(ray_origin, ray_end)
            && is_finite_f3(hit_pos)
        {
            let n = normalize_f3(hit_normal).unwrap_or([-ray_dir[0], -ray_dir[1], -ray_dir[2]]);
            g.pos = [hit_pos[0] + n[0] * 2.0, hit_pos[1] + n[1] * 2.0, hit_pos[2] + n[2] * 2.0];
        } else {
            g.pos = ray_end;
        }
        g.vel = [0.0, 0.0, 0.0];
        g.landed = true;
    }

    /// Advances all active grenades by `dt` seconds with NaN/Inf/dt guards, optional homing target positions, and
    /// an optional world geometry trace callback `trace_fn(from, to) -> Option<(hit_pos, hit_normal)>`.
    ///
    /// Returns every [`GrenadeDetonationEvent`] triggered during this step (including MIRV child detonations and
    /// Bouncing Betty radial pulses).
    pub fn step<F>(
        &mut self,
        dt: f32,
        target_positions: &[[f32; 3]],
        trace_fn: F,
    ) -> Vec<GrenadeDetonationEvent>
    where
        F: Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])>,
    {
        self.step_with_signals(dt, target_positions, trace_fn).detonations
    }

    /// Advances all active grenades by `dt` seconds and returns detonations together with unified [`GrenadeSignal`]
    /// entries (`SingularityPull`, `TransfusionTrail`, `NovaBurst`, `BouncingBettyPulse`), per-archetype structured
    /// records, and MIRV child spawn count (`UNVERIFIED` host stand-in).
    pub fn step_with_signals<F>(
        &mut self,
        dt: f32,
        target_positions: &[[f32; 3]],
        trace_fn: F,
    ) -> GrenadeStepReport
    where
        F: Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])>,
    {
        self.step_with_signals_impl(dt, target_positions, None, &trace_fn)
    }

    /// Advances all active grenades against [`PawnTarget`]s (excluding `owner_pawn`), returning all signals plus
    /// populated [`SplashHitEvent`]s (elemental damage, radial momentum, and status) for every detonation and
    /// deployed Bouncing Betty radial pulse (`UNVERIFIED` host stand-in).
    pub fn step_with_signals_for_pawns<F>(
        &mut self,
        dt: f32,
        pawn_targets: &[PawnTarget],
        owner_pawn: Option<ObjRef>,
        trace_fn: F,
    ) -> GrenadeStepReport
    where
        F: Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])>,
    {
        let target_positions: Vec<[f32; 3]> = pawn_targets
            .iter()
            .map(|t| {
                if owner_pawn == Some(t.pawn) || !is_finite(t.location) {
                    [f32::NAN; 3]
                } else {
                    [t.location[0] as f32, t.location[1] as f32, t.location[2] as f32]
                }
            })
            .collect();
        self.step_with_signals_impl(dt, &target_positions, Some((pawn_targets, owner_pawn)), &trace_fn)
    }

    fn step_with_signals_impl<F>(
        &mut self,
        dt: f32,
        target_positions: &[[f32; 3]],
        pawn_targets: Option<(&[PawnTarget], Option<ObjRef>)>,
        trace_fn: &F,
    ) -> GrenadeStepReport
    where
        F: Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])>,
    {
        let mut report = GrenadeStepReport::default();
        if !(dt.is_finite() && dt > 0.0) || self.grenades.is_empty() {
            return report;
        }

        let mut remaining = dt.min(GRENADE_MAX_STEP_DT_S);
        let mut substeps = 0u32;
        while remaining > 1e-6 && substeps < 600 && !self.grenades.is_empty() {
            let step_dt = remaining.min(GRENADE_MAX_SUBSTEP_S);
            remaining -= step_dt;
            substeps += 1;
            self.step_substep_impl(step_dt, target_positions, pawn_targets, trace_fn, &mut report);
        }

        report
    }

    fn step_substep_impl<F>(
        &mut self,
        step_dt: f32,
        target_positions: &[[f32; 3]],
        pawn_targets: Option<(&[PawnTarget], Option<ObjRef>)>,
        trace_fn: &F,
        report: &mut GrenadeStepReport,
    ) where
        F: Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])>,
    {
        let current = std::mem::take(&mut self.grenades);
        let mut survivors = Vec::with_capacity(current.len());
        let mut mirv_spawns: Vec<([f32; 3], GrenadeSpec, u8, bool, f32)> = Vec::new();

        for mut g in current {
            if !is_finite_f3(g.pos) || !is_finite_f3(g.vel) || !g.fuse_remaining_s.is_finite() {
                continue;
            }
            g.vel = clamp_grenade_vel_f3(g.vel);
            g.age_s += step_dt;

            // Deployed Bouncing Betty spin-mine phase: spins upright in place emitting radial elemental pulses
            // (`6` pulses @ `0.4 s` cadence = `2.4 s` default; `UNVERIFIED` host stand-in).
            if g.betty_active {
                let (pulse_interval_s, pulse_radius_uu, pulse_momentum_uu_s) = match g.payload {
                    GrenadePayload::BouncingBetty {
                        pulse_interval_s,
                        pulse_radius_uu,
                        pulse_momentum_uu_s,
                        ..
                    } => (pulse_interval_s, pulse_radius_uu, pulse_momentum_uu_s),
                    _ => (
                        GRENADE_BOUNCING_BETTY_PULSE_INTERVAL_S,
                        g.spec.blast_radius_uu.max(GRENADE_BOUNCING_BETTY_DEFAULT_RADIUS_UU),
                        GRENADE_BOUNCING_BETTY_DEFAULT_MOMENTUM_UU_S,
                    ),
                };
                g.landed = true;
                g.vel = [0.0, 0.0, 0.0];
                g.orientation_rad = [
                    0.0,
                    wrap_angle_tau_f32(g.orientation_rad[1] + GRENADE_BOUNCING_BETTY_SPIN_RATE_RAD_S * step_dt),
                    0.0,
                ];
                g.betty_pulse_timer_s -= step_dt;
                g.fuse_remaining_s = (g.fuse_remaining_s - step_dt).max(0.0);

                if g.betty_pulse_timer_s <= 1e-4 {
                    let pulse_elem = vfx_element_to_damage(g.spec.element);
                    let spin_yaw_rad = g.orientation_rad[1];
                    let pulse_index = g.betty_pulses_emitted;
                    g.betty_pulses_remaining = g.betty_pulses_remaining.saturating_sub(1);
                    g.betty_pulses_emitted = g.betty_pulses_emitted.saturating_add(1);

                    let det_ev = GrenadeDetonationEvent {
                        pos: g.pos,
                        blast_radius_uu: pulse_radius_uu,
                        damage: g.spec.damage,
                        element: g.spec.element,
                        shake_intensity: detonation_shake_intensity(pulse_radius_uu, true),
                        is_child: g.is_child,
                    };
                    report.detonations.push(det_ev);

                    let mut target_hits = Vec::new();
                    for (target_index, &tpos) in target_positions.iter().enumerate() {
                        if !is_finite_f3(tpos) {
                            continue;
                        }
                        let dmg = grenade_aoe_damage_with_falloff(
                            &det_ev,
                            tpos,
                            !g.use_distance_falloff,
                            g.falloff_edge_scale,
                        );
                        if dmg > 0.0 {
                            let delta = [tpos[0] - g.pos[0], tpos[1] - g.pos[1], tpos[2] - g.pos[2]];
                            let dist = len_f3(delta);
                            let dir = normalize_f3(delta).unwrap_or([0.0, 0.0, 1.0]);
                            let dmg_scale = if g.spec.damage > 0.0 {
                                (dmg / g.spec.damage).clamp(0.0, 1.0)
                            } else {
                                1.0
                            };
                            let mom_mag = pulse_momentum_uu_s * dmg_scale;
                            let momentum_uu_s =
                                clamp_grenade_vel_f3([dir[0] * mom_mag, dir[1] * mom_mag, dir[2] * mom_mag]);
                            target_hits.push(GrenadePulseTargetHit {
                                target_index,
                                distance_uu: dist,
                                damage: dmg,
                                momentum_uu_s,
                                element: pulse_elem,
                            });
                        }
                    }

                    report.signals.push(GrenadeSignal::BouncingBettyPulse {
                        center_uu: g.pos,
                        radius_uu: pulse_radius_uu,
                        element: pulse_elem,
                        damage: g.spec.damage,
                        spin_yaw_rad,
                    });
                    report.bouncing_betty_pulses.push(BouncingBettyPulseSignal {
                        grenade_id: g.id,
                        center_uu: g.pos,
                        radius_uu: pulse_radius_uu,
                        element: pulse_elem,
                        damage: g.spec.damage,
                        spin_yaw_rad,
                        pulse_index,
                        pulses_remaining: g.betty_pulses_remaining,
                        target_hits,
                    });

                    if let Some((pawns, owner)) = pawn_targets {
                        let splash_spec = SplashSpec {
                            radius: f64::from(pulse_radius_uu),
                            damage_scale: 1.0,
                            full_damage: !g.use_distance_falloff,
                            falloff: EXPLOSIVE_FALLOFF,
                            momentum: f64::from(pulse_momentum_uu_s),
                            element: pulse_elem,
                        };
                        evaluate_splash(
                            g.id,
                            ProjectileKind::ThrownWeapon,
                            [f64::from(g.pos[0]), f64::from(g.pos[1]), f64::from(g.pos[2])],
                            &splash_spec,
                            f64::from(g.spec.damage),
                            grenade_element_status_spec(pulse_elem, g.spec.damage),
                            owner,
                            self.allow_instigator_self_damage,
                            DEFAULT_GRENADE_SELF_DAMAGE_SCALE,
                            pawns,
                            &mut report.splash_hits,
                        );
                    }

                    if g.betty_pulses_remaining > 0 {
                        g.betty_pulse_timer_s = (g.betty_pulse_timer_s + pulse_interval_s).max(1e-3);
                        survivors.push(g);
                    }
                } else {
                    survivors.push(g);
                }
                continue;
            }

            // Resolve deferred Longbow look-ray teleport against the world trace callback on first step.
            if let Some((ray_origin, ray_dir)) = g.longbow_ray.take() {
                Self::resolve_longbow_position(&mut g, ray_origin, ray_dir, trace_fn);
            }

            let mut detonate_immediately = false;
            if !g.landed {
                let prev_vel = g.vel;
                match g.spec.delivery {
                    GrenadeDelivery::Homing => {
                        let nearest = target_positions
                            .iter()
                            .copied()
                            .filter(|p| is_finite_f3(*p))
                            .min_by(|a, b| {
                                let da = len_f3([a[0] - g.pos[0], a[1] - g.pos[1], a[2] - g.pos[2]]);
                                let db = len_f3([b[0] - g.pos[0], b[1] - g.pos[1], b[2] - g.pos[2]]);
                                da.total_cmp(&db)
                            });
                        if let Some(target) = nearest {
                            let delta = [target[0] - g.pos[0], target[1] - g.pos[1], target[2] - g.pos[2]];
                            let dist = len_f3(delta);
                            if dist > 16.0 {
                                if let Some(desired_dir) = normalize_f3(delta) {
                                    let cur_dir = normalize_f3(g.vel).unwrap_or(desired_dir);
                                    let alpha = (GRENADE_HOMING_TURN_RATE_RAD_S * step_dt).clamp(0.0, 1.0);
                                    let blended = [
                                        cur_dir[0] + (desired_dir[0] - cur_dir[0]) * alpha,
                                        cur_dir[1] + (desired_dir[1] - cur_dir[1]) * alpha,
                                        cur_dir[2] + (desired_dir[2] - cur_dir[2]) * alpha,
                                    ];
                                    let steer_dir = normalize_f3(blended).unwrap_or(desired_dir);
                                    g.vel = [
                                        steer_dir[0] * GRENADE_HOMING_SPEED_UU_S,
                                        steer_dir[1] * GRENADE_HOMING_SPEED_UU_S,
                                        steer_dir[2] * GRENADE_HOMING_SPEED_UU_S,
                                    ];
                                }
                            } else {
                                // Hover gently right on the target until fuse detonates.
                                g.vel = [g.vel[0] * 0.5, g.vel[1] * 0.5, g.vel[2] * 0.5];
                            }
                        } else {
                            g.vel[2] += GRENADE_GRAVITY_UU_S2 * 0.25 * step_dt;
                        }
                    }
                    GrenadeDelivery::Lobbed
                    | GrenadeDelivery::Mirv
                    | GrenadeDelivery::Standard
                    | GrenadeDelivery::Rubberized => {
                        g.vel[2] += GRENADE_GRAVITY_UU_S2 * step_dt;
                    }
                    GrenadeDelivery::Longbow => {}
                }
                g.vel = clamp_grenade_vel_f3(g.vel);

                // Exact trapezoidal displacement for ballistic gravity arcs keeps 60/144/240 Hz parabolic flight
                // consistent (`UNVERIFIED` host integrator).
                let step_vel = match g.spec.delivery {
                    GrenadeDelivery::Lobbed
                    | GrenadeDelivery::Mirv
                    | GrenadeDelivery::Standard
                    | GrenadeDelivery::Rubberized => [
                        0.5 * (prev_vel[0] + g.vel[0]),
                        0.5 * (prev_vel[1] + g.vel[1]),
                        0.5 * (prev_vel[2] + g.vel[2]),
                    ],
                    GrenadeDelivery::Homing | GrenadeDelivery::Longbow => g.vel,
                };
                let prev = g.pos;
                let next = [
                    prev[0] + step_vel[0] * step_dt,
                    prev[1] + step_vel[1] * step_dt,
                    prev[2] + step_vel[2] * step_dt,
                ];
                if !is_finite_f3(next) {
                    continue;
                }

                // Check damageable target bounce first for ballistic grenades (0.20 restitution, no direct damage;
                // `WEAPON_PROJECTILES.md:515,521`; Rubberized detonates on enemy contact, UNVERIFIED).
                let is_rubberized = g.spec.delivery == GrenadeDelivery::Rubberized;
                let target_hit = if matches!(
                    g.spec.delivery,
                    GrenadeDelivery::Lobbed
                        | GrenadeDelivery::Mirv
                        | GrenadeDelivery::Standard
                        | GrenadeDelivery::Rubberized
                ) {
                    let mut best: Option<(f32, [f32; 3], [f32; 3])> = None;
                    for &tpos in target_positions {
                        if let Some(hit) = segment_sphere_bounce_hit(prev, next, tpos, GRENADE_TARGET_HIT_RADIUS_UU)
                            && best.is_none_or(|(bt, _, _)| hit.0 < bt)
                        {
                            best = Some(hit);
                        }
                    }
                    best
                } else {
                    None
                };

                let world_hit = trace_fn(prev, next).filter(|(hit_pos, _)| is_finite_f3(*hit_pos));
                let use_target_hit = match (target_hit, world_hit) {
                    (Some((_, th_pos, _)), Some((wh_pos, _))) => {
                        let td = len_f3([th_pos[0] - prev[0], th_pos[1] - prev[1], th_pos[2] - prev[2]]);
                        let wd = len_f3([wh_pos[0] - prev[0], wh_pos[1] - prev[1], wh_pos[2] - prev[2]]);
                        td <= wd
                    }
                    (Some(_), None) => true,
                    (None, _) => false,
                };

                let (restitution, friction) = if is_rubberized {
                    (GRENADE_RUBBERIZED_BOUNCE_RESTITUTION, GRENADE_RUBBERIZED_BOUNCE_FRICTION)
                } else {
                    (GRENADE_BOUNCE_RESTITUTION, GRENADE_BOUNCE_FRICTION)
                };

                if use_target_hit && let Some((_, hit_pos, n)) = target_hit {
                    if is_rubberized {
                        g.pos = hit_pos;
                        g.vel = [0.0, 0.0, 0.0];
                        g.bounce_count = g.bounce_count.saturating_add(1);
                        detonate_immediately = true;
                    } else {
                        let vn = dot_f3(g.vel, n);
                        if vn < 0.0 {
                            let reflected = [
                                g.vel[0] - 2.0 * n[0] * vn,
                                g.vel[1] - 2.0 * n[1] * vn,
                                g.vel[2] - 2.0 * n[2] * vn,
                            ];
                            g.vel = clamp_grenade_vel_f3([
                                reflected[0] * GRENADE_TARGET_BOUNCE_RESTITUTION,
                                reflected[1] * GRENADE_TARGET_BOUNCE_RESTITUTION,
                                reflected[2] * GRENADE_TARGET_BOUNCE_RESTITUTION,
                            ]);
                        }
                        g.pos = [hit_pos[0] + n[0], hit_pos[1] + n[1], hit_pos[2] + n[2]];
                        g.bounce_count = g.bounce_count.saturating_add(1);
                        arm_contact_fuse(&mut g);
                    }
                } else if let Some((hit_pos, hit_normal)) = world_hit {
                    let n = normalize_f3(hit_normal).unwrap_or([0.0, 0.0, 1.0]);
                    let vn = dot_f3(g.vel, n);
                    if vn < 0.0 {
                        let vt = [
                            g.vel[0] - n[0] * vn,
                            g.vel[1] - n[1] * vn,
                            g.vel[2] - n[2] * vn,
                        ];
                        g.vel = clamp_grenade_vel_f3([
                            vt[0] * friction - n[0] * vn * restitution,
                            vt[1] * friction - n[1] * vn * restitution,
                            vt[2] * friction - n[2] * vn * restitution,
                        ]);
                    }
                    g.pos = [hit_pos[0] + n[0], hit_pos[1] + n[1], hit_pos[2] + n[2]];
                    g.bounce_count = g.bounce_count.saturating_add(1);
                    arm_contact_fuse(&mut g);
                    if is_rubberized && g.bounce_count < GRENADE_RUBBERIZED_MAX_BOUNCES && n[2] > 0.5 {
                        if g.vel[2] < GRENADE_RUBBERIZED_MIN_HOP_Z_UU_S {
                            g.vel[2] = GRENADE_RUBBERIZED_MIN_HOP_Z_UU_S;
                        }
                    } else if len_f3(g.vel) < GRENADE_AT_REST_SPEED_THRESHOLD_UU_S && n[2] > 0.5 {
                        g.vel = [0.0, 0.0, 0.0];
                        g.landed = true;
                    }
                } else if g.vel[2] < 0.0 && prev[2] >= self.floor_z - 1.0 && next[2] <= self.floor_z + 1e-3 {
                    g.pos = [next[0], next[1], self.floor_z];
                    g.vel[0] *= friction;
                    g.vel[1] *= friction;
                    g.vel[2] = -g.vel[2] * restitution;
                    g.vel = clamp_grenade_vel_f3(g.vel);
                    g.bounce_count = g.bounce_count.saturating_add(1);
                    arm_contact_fuse(&mut g);
                    if is_rubberized && g.bounce_count < GRENADE_RUBBERIZED_MAX_BOUNCES {
                        if g.vel[2] < GRENADE_RUBBERIZED_MIN_HOP_Z_UU_S {
                            g.vel[2] = GRENADE_RUBBERIZED_MIN_HOP_Z_UU_S;
                        }
                    } else {
                        let horiz_sq = g.vel[0] * g.vel[0] + g.vel[1] * g.vel[1];
                        let rest_sq = GRENADE_AT_REST_SPEED_THRESHOLD_UU_S * GRENADE_AT_REST_SPEED_THRESHOLD_UU_S;
                        if g.vel[2] < GRENADE_AT_REST_SPEED_THRESHOLD_UU_S && horiz_sq < rest_sq {
                            g.vel = [0.0, 0.0, 0.0];
                            g.landed = true;
                        }
                    }
                } else {
                    g.pos = next;
                }

                // Tumble airborne/bouncing grenades smoothly so `active_grenade_visuals` provides live 3D orientation.
                if !g.landed {
                    let speed = len_f3(g.vel);
                    let tumble_scale = (speed / 900.0).clamp(0.25, 2.0);
                    g.orientation_rad[0] =
                        wrap_angle_tau_f32(g.orientation_rad[0] + GRENADE_TUMBLE_PITCH_RAD_S * tumble_scale * step_dt);
                    if g.vel[0] * g.vel[0] + g.vel[1] * g.vel[1] > 1.0 {
                        g.orientation_rad[1] = yaw_from_xy_f32(g.vel[0], g.vel[1]);
                    }
                    g.orientation_rad[2] =
                        wrap_angle_tau_f32(g.orientation_rad[2] + GRENADE_TUMBLE_ROLL_RAD_S * tumble_scale * step_dt);
                }
            }

            if detonate_immediately {
                g.fuse_remaining_s = 0.0;
            } else {
                g.fuse_remaining_s -= step_dt;
            }

            // Emit pre-blast Singularity pull impulse once when fuse crosses `pull_lead_time_s` (always before blast!).
            if !g.is_child
                && !g.singularity_pulled
                && let GrenadePayload::Singularity {
                    pull_radius_uu,
                    pull_impulse_uu_s,
                    pull_lead_time_s,
                } = g.payload
                && g.fuse_remaining_s <= pull_lead_time_s + 1e-4
            {
                g.singularity_pulled = true;
                let mut target_impulses = Vec::new();
                for (target_index, &tpos) in target_positions.iter().enumerate() {
                    if let Some(impulse_uu_s) =
                        compute_singularity_pull_impulse(g.pos, tpos, pull_radius_uu, pull_impulse_uu_s)
                    {
                        target_impulses.push(SingularityPullImpulse {
                            target_index,
                            impulse_uu_s,
                        });
                    }
                }
                report.singularity_pulls.push(SingularityPullSignal {
                    grenade_id: g.id,
                    origin: g.pos,
                    pull_radius_uu,
                    target_impulses,
                });
                report.signals.push(GrenadeSignal::SingularityPull {
                    center_uu: g.pos,
                    radius_uu: pull_radius_uu,
                    pull_strength: pull_impulse_uu_s,
                });
            }

            // Small numeric margin (0.1 ms) so whole-step f32 fuses (e.g. 2.0 s at 60 Hz) never detonate 1 tick late.
            if g.fuse_remaining_s <= 1e-4 {
                // Bouncing Betty transitions from ballistic fuse expiry into upright spinning pulse phase (`+48 uu` pop).
                if !g.is_child
                    && let GrenadePayload::BouncingBetty {
                        pulse_count,
                        pulse_interval_s,
                        pop_height_uu,
                        ..
                    } = g.payload
                {
                    let pop_top = [g.pos[0], g.pos[1], g.pos[2] + pop_height_uu];
                    let pop_z = if pop_height_uu > 0.0
                        && let Some((hit_pos, _)) = trace_fn(g.pos, pop_top)
                        && is_finite_f3(hit_pos)
                    {
                        (hit_pos[2] - 4.0).max(g.pos[2])
                    } else {
                        pop_top[2]
                    };
                    let pulses = pulse_count.clamp(1, MAX_BOUNCING_BETTY_PULSES);
                    g.pos[2] = pop_z;
                    g.vel = [0.0, 0.0, 0.0];
                    g.landed = true;
                    g.orientation_rad = [0.0, 0.0, 0.0];
                    g.betty_active = true;
                    g.betty_pulses_remaining = pulses;
                    g.betty_pulses_emitted = 0;
                    g.betty_pulse_timer_s = pulse_interval_s;
                    g.fuse_remaining_s = f32::from(pulses) * pulse_interval_s;
                    survivors.push(g);
                    continue;
                }

                report.detonations.push(GrenadeDetonationEvent {
                    pos: g.pos,
                    blast_radius_uu: g.spec.blast_radius_uu,
                    damage: g.spec.damage,
                    element: g.spec.element,
                    shake_intensity: detonation_shake_intensity(g.spec.blast_radius_uu, g.is_child),
                    is_child: g.is_child,
                });

                if let Some((pawns, owner)) = pawn_targets {
                    let (splash_radius, splash_elem, splash_status) = match g.payload {
                        GrenadePayload::ElementalNova {
                            element,
                            nova_radius_uu,
                            status_dps,
                            status_duration_s,
                        } if !g.is_child => (
                            nova_radius_uu.max(g.spec.blast_radius_uu),
                            element,
                            Some(StatusEffectSpec {
                                element,
                                dps: f64::from(status_dps),
                                duration_s: f64::from(status_duration_s),
                                base_chance: 1.0,
                            }),
                        ),
                        _ => {
                            let elem = vfx_element_to_damage(g.spec.element);
                            (
                                g.spec.blast_radius_uu,
                                elem,
                                grenade_element_status_spec(elem, g.spec.damage),
                            )
                        }
                    };
                    let splash_spec = SplashSpec {
                        radius: f64::from(splash_radius),
                        damage_scale: 1.0,
                        full_damage: !g.use_distance_falloff,
                        falloff: EXPLOSIVE_FALLOFF,
                        momentum: 0.0,
                        element: splash_elem,
                    };
                    evaluate_splash(
                        g.id,
                        ProjectileKind::ThrownWeapon,
                        [f64::from(g.pos[0]), f64::from(g.pos[1]), f64::from(g.pos[2])],
                        &splash_spec,
                        f64::from(g.spec.damage),
                        splash_status,
                        owner,
                        self.allow_instigator_self_damage,
                        DEFAULT_GRENADE_SELF_DAMAGE_SCALE,
                        pawns,
                        &mut report.splash_hits,
                    );
                }

                if !g.is_child {
                    match g.payload {
                        GrenadePayload::Mirv { child_count } => {
                            mirv_spawns.push((
                                g.pos,
                                g.spec,
                                child_count.clamp(1, MAX_GRENADE_CHILDREN),
                                g.use_distance_falloff,
                                g.falloff_edge_scale,
                            ));
                        }
                        GrenadePayload::Transfusion {
                            orb_count,
                            heal_per_orb,
                        } => {
                            let clamped_orbs = orb_count.clamp(1, MAX_TRANSFUSION_ORBS);
                            let total_heal = if heal_per_orb.is_finite() && heal_per_orb > 0.0 {
                                heal_per_orb * f32::from(clamped_orbs)
                            } else {
                                0.0
                            };
                            report.transfusion_spawns.push(TransfusionSpawnSignal {
                                grenade_id: g.id,
                                origin: g.pos,
                                orb_count: clamped_orbs,
                                heal_per_orb,
                                blast_radius_uu: g.spec.blast_radius_uu,
                            });
                            report.signals.push(GrenadeSignal::TransfusionTrail {
                                origin_uu: g.pos,
                                heal_amount: total_heal,
                                child_count: clamped_orbs,
                            });
                        }
                        GrenadePayload::ElementalNova {
                            element,
                            nova_radius_uu,
                            status_dps,
                            status_duration_s,
                        } => {
                            report.elemental_novas.push(ElementalNovaSignal {
                                grenade_id: g.id,
                                origin: g.pos,
                                element,
                                nova_radius_uu,
                                damage: g.spec.damage,
                                status_dps,
                                status_duration_s,
                            });
                            report.signals.push(GrenadeSignal::NovaBurst {
                                center_uu: g.pos,
                                radius_uu: nova_radius_uu,
                                element,
                                damage: g.spec.damage,
                            });
                        }
                        GrenadePayload::BouncingBetty { .. } => {}
                        GrenadePayload::Standard | GrenadePayload::Singularity { .. } => {
                            if g.spec.delivery == GrenadeDelivery::Mirv {
                                mirv_spawns.push((
                                    g.pos,
                                    g.spec,
                                    g.spec.child_count.clamp(2, 6),
                                    g.use_distance_falloff,
                                    g.falloff_edge_scale,
                                ));
                            }
                        }
                    }
                }
            } else {
                survivors.push(g);
            }
        }

        self.grenades = survivors;

        for (origin, parent_spec, child_count, use_distance_falloff, falloff_edge_scale) in mirv_spawns {
            let count = child_count.min(MAX_GRENADE_CHILDREN);
            let child_spec = GrenadeSpec {
                damage: parent_spec.damage * GRENADE_MIRV_CHILD_DAMAGE_SCALE,
                blast_radius_uu: parent_spec.blast_radius_uu * GRENADE_MIRV_CHILD_RADIUS_SCALE,
                fuse_time_s: GRENADE_MIRV_CHILD_FUSE_S,
                element: parent_spec.element,
                delivery: GrenadeDelivery::Lobbed,
                child_count: 0,
            }
            .sanitized();
            for i in 0..count {
                if self.active_child_count() >= MAX_ACTIVE_CHILD_GRENADES {
                    break;
                }
                let theta = (2.0 * std::f64::consts::PI) * f64::from(i) / f64::from(count);
                let cx = cos_f64(theta) as f32;
                let cy = sin_f64(theta) as f32;
                let cid = self.alloc_id();
                self.push_bounded(ActiveGrenade {
                    id: cid,
                    pos: [origin[0], origin[1], origin[2] + 8.0],
                    vel: clamp_grenade_vel_f3([
                        cx * GRENADE_MIRV_CHILD_OUTWARD_SPEED_UU_S,
                        cy * GRENADE_MIRV_CHILD_OUTWARD_SPEED_UU_S,
                        GRENADE_MIRV_CHILD_UP_SPEED_UU_S,
                    ]),
                    fuse_remaining_s: GRENADE_MIRV_CHILD_FUSE_S,
                    spec: child_spec,
                    is_child: true,
                    landed: false,
                    bounce_count: 0,
                    contact_fuse_armed: true,
                    longbow_ray: None,
                    payload: GrenadePayload::Standard,
                    singularity_pulled: false,
                    age_s: 0.0,
                    orientation_rad: [0.0, wrap_angle_tau_f32(theta as f32), 0.0],
                    betty_active: false,
                    betty_pulses_remaining: 0,
                    betty_pulses_emitted: 0,
                    betty_pulse_timer_s: 0.0,
                    use_distance_falloff,
                    falloff_edge_scale,
                });
                report.spawned_child_count += 1;
            }
        }
    }

    /// Lightweight render samples `(pos, element, is_child)` for all currently active grenades.
    pub fn active_render_positions(&self) -> Vec<([f32; 3], VfxElement, bool)> {
        self.grenades
            .iter()
            .map(|g| (g.pos, g.spec.element, g.is_child))
            .collect()
    }

    /// Detailed 3D visual descriptors `(pos, vel, orientation, archetype, spinning state)` for all currently active
    /// grenades so `drawer.rs` can render 3D tumbling grenade canisters & upright spinning Bouncing Betty mines
    /// (`UNVERIFIED` host stand-in).
    pub fn active_grenade_visuals(&self) -> Vec<ActiveGrenadeVisual> {
        self.grenades
            .iter()
            .map(|g| ActiveGrenadeVisual {
                id: g.id,
                pos_uu: g.pos,
                vel_uu_s: g.vel,
                orientation_rad: g.orientation_rad,
                archetype: g.archetype(),
                delivery: g.spec.delivery,
                element: g.spec.element,
                is_child: g.is_child,
                landed: g.landed,
                is_spinning_betty: g.betty_active,
                fuse_remaining_s: g.fuse_remaining_s,
                age_s: g.age_s,
            })
            .collect()
    }

    /// Throws a boss bouncing/timed **Bonus Package / MIRV** grenade (e.g. Bewm in `SouthernShelf_P`) with an
    /// explicit ballistic launch velocity `initial_velocity_uu_s`, armed fuse timer `fuse_time_s`, and MIRV child
    /// cluster split on detonation (`UNVERIFIED` host stand-in).
    pub fn throw_boss_bonus_package(
        &mut self,
        origin: [f32; 3],
        initial_velocity_uu_s: [f32; 3],
        damage: f32,
        blast_radius_uu: f32,
        fuse_time_s: f32,
        child_count: u8,
    ) -> Option<u64> {
        if !is_finite_f3(origin) || !is_finite_f3(initial_velocity_uu_s) {
            return None;
        }
        let vel = clamp_grenade_vel_f3(initial_velocity_uu_s);
        let clamped_children = child_count.clamp(1, MAX_GRENADE_CHILDREN);
        let spec = GrenadeSpec {
            damage: if damage.is_finite() && damage > 0.0 { damage } else { 80.0 },
            blast_radius_uu: if blast_radius_uu.is_finite() && blast_radius_uu > 0.0 {
                blast_radius_uu.clamp(64.0, 1200.0)
            } else {
                340.0
            },
            fuse_time_s: if fuse_time_s.is_finite() && fuse_time_s > 0.0 {
                fuse_time_s.clamp(0.25, 10.0)
            } else {
                1.65
            },
            element: VfxElement::Explosive,
            delivery: GrenadeDelivery::Lobbed,
            child_count: clamped_children,
        }
        .sanitized();
        let id = self.alloc_id();
        let init_yaw = yaw_from_xy_f32(vel[0], vel[1]);
        Some(self.push_bounded(ActiveGrenade {
            id,
            pos: origin,
            vel,
            fuse_remaining_s: spec.fuse_time_s,
            spec,
            is_child: false,
            landed: false,
            bounce_count: 0,
            contact_fuse_armed: true,
            longbow_ray: None,
            payload: GrenadePayload::Mirv {
                child_count: clamped_children,
            },
            singularity_pulled: false,
            age_s: 0.0,
            orientation_rad: [0.0, init_yaw, 0.0],
            betty_active: false,
            betty_pulses_remaining: 0,
            betty_pulses_emitted: 0,
            betty_pulse_timer_s: 0.0,
            use_distance_falloff: false,
            falloff_edge_scale: GRENADE_AOE_EDGE_FALLOFF,
        }))
    }

    /// Bridges a boss grenade [`crate::ai::EnemyProjectileShot`] (e.g. Bewm's
    /// [`crate::ai::EnemyProjectileKind::BonusPackageGrenade`]) directly into [`GrenadePool`] (`UNVERIFIED`).
    pub fn spawn_from_enemy_shot(&mut self, shot: &crate::ai::EnemyProjectileShot) -> Option<u64> {
        if shot.projectile_kind != crate::ai::EnemyProjectileKind::BonusPackageGrenade {
            return None;
        }
        let child_count = if shot.mirv_child_count > 0 {
            shot.mirv_child_count
        } else {
            crate::ai::BEWM_GRENADE_MIRV_CHILDREN
        };
        self.throw_boss_bonus_package(
            shot.origin,
            shot.initial_velocity,
            shot.damage,
            shot.blast_radius_uu,
            shot.fuse_time_sec,
            child_count,
        )
    }

    /// Returns active HUD/world warning descriptors (position, remaining fuse, blast radius, and urgency in
    /// `0.0..=1.0`) for every live grenade in the pool so incoming boss/MIRV grenades display clear fuse warnings
    /// (`UNVERIFIED` host stand-in).
    pub fn active_warning_indicators(&self) -> Vec<GrenadeWarningIndicator> {
        self.grenades
            .iter()
            .map(|g| {
                let total_fuse = g.spec.fuse_time_s.max(0.25);
                let rem = if g.fuse_remaining_s.is_finite() {
                    g.fuse_remaining_s.max(0.0)
                } else {
                    0.0
                };
                let urgency = (1.0 - (rem / total_fuse)).clamp(0.0, 1.0);
                GrenadeWarningIndicator {
                    id: g.id,
                    pos_uu: g.pos,
                    fuse_remaining_s: rem,
                    blast_radius_uu: g.spec.blast_radius_uu,
                    urgency_0_to_1: urgency,
                    is_mirv_parent: !g.is_child && g.archetype() == GrenadeArchetype::Mirv,
                    is_child: g.is_child,
                }
            })
            .collect()
    }
}

/// Active fuse warning indicator emitted by [`GrenadePool::active_warning_indicators`] for HUD/world grenade
/// danger markers (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrenadeWarningIndicator {
    pub id: u64,
    pub pos_uu: [f32; 3],
    pub fuse_remaining_s: f32,
    pub blast_radius_uu: f32,
    /// Normalized countdown urgency in `0.0..=1.0` (`0.0` just thrown, `1.0` imminent detonation).
    pub urgency_0_to_1: f32,
    pub is_mirv_parent: bool,
    pub is_child: bool,
}

/// Computes radial splash damage for a [`GrenadeDetonationEvent`] against `target_pos`:
/// honours [`GRENADE_DISABLE_RADIUS_DAMAGE_FALLOFF`] (`bDisableRadiusDamageFalloff = true`, live-confirmed
/// `bFullDamage = true` across `0..=blast_radius_uu` in `docs/verification/WEAPON_PROJECTILES.md:518,525`),
/// returning `0.0` outside `blast_radius_uu` or on non-finite inputs.
pub fn grenade_aoe_damage(detonation: &GrenadeDetonationEvent, target_pos: [f32; 3]) -> f32 {
    grenade_aoe_damage_with_falloff(
        detonation,
        target_pos,
        GRENADE_DISABLE_RADIUS_DAMAGE_FALLOFF,
        GRENADE_AOE_EDGE_FALLOFF,
    )
}

/// Computes radial splash damage for a [`GrenadeDetonationEvent`] against `target_pos` with explicit
/// distance-falloff control (`UNVERIFIED` host stand-in when `disable_falloff == false`).
///
/// - When `disable_falloff` is `true`, deals full `detonation.damage` inside `0..=blast_radius_uu`.
/// - When `disable_falloff` is `false`, linearly interpolates from `1.0` at center down to
///   `edge_falloff_scale.clamp(0.0, 1.0)` at `blast_radius_uu`.
/// - Returns `0.0` outside `blast_radius_uu` or on any NaN/Inf/non-positive input.
pub fn grenade_aoe_damage_with_falloff(
    detonation: &GrenadeDetonationEvent,
    target_pos: [f32; 3],
    disable_falloff: bool,
    edge_falloff_scale: f32,
) -> f32 {
    if !(detonation.damage.is_finite()
        && detonation.damage > 0.0
        && detonation.blast_radius_uu.is_finite()
        && detonation.blast_radius_uu > 0.0
        && is_finite_f3(detonation.pos)
        && is_finite_f3(target_pos))
    {
        return 0.0;
    }
    let delta = [
        target_pos[0] - detonation.pos[0],
        target_pos[1] - detonation.pos[1],
        target_pos[2] - detonation.pos[2],
    ];
    let dist = len_f3(delta);
    if !dist.is_finite() || dist > detonation.blast_radius_uu {
        return 0.0;
    }
    let dmg = if disable_falloff {
        detonation.damage
    } else {
        let edge = if edge_falloff_scale.is_finite() {
            edge_falloff_scale.clamp(0.0, 1.0)
        } else {
            GRENADE_AOE_EDGE_FALLOFF
        };
        let t = (dist / detonation.blast_radius_uu).clamp(0.0, 1.0);
        let scale = 1.0 - t * (1.0 - edge);
        detonation.damage * scale
    };
    if dmg.is_finite() && dmg > 0.0 { dmg } else { 0.0 }
}

/// Evaluates rocket / explosive splash damage at `distance_uu` within `blast_radius_uu` using BL2's
/// `CalcRadiusDamageScale` (`ow_combat::firing::radius_damage_scale`, defaulting to [`EXPLOSIVE_FALLOFF`];
/// `WEAPON_PROJECTILES.md:66-67`, host wrapper `UNVERIFIED`). Returns `0.0` outside radius or on NaN/Inf.
pub fn rocket_splash_damage_falloff(
    base_damage: f64,
    distance_uu: f64,
    blast_radius_uu: f64,
    full_damage: bool,
    falloff: Option<Falloff>,
) -> f64 {
    if !(base_damage.is_finite()
        && base_damage > 0.0
        && distance_uu.is_finite()
        && distance_uu >= 0.0
        && blast_radius_uu.is_finite()
        && blast_radius_uu > 0.0)
    {
        return 0.0;
    }
    let bands = falloff.unwrap_or(EXPLOSIVE_FALLOFF);
    let scale = radius_damage_scale(distance_uu, blast_radius_uu, &bands, full_damage);
    if scale.is_finite() && scale > 0.0 {
        let out = base_damage * scale;
        if out.is_finite() && out > 0.0 { out } else { 0.0 }
    } else {
        0.0
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 17 #2: Residual elemental hazard pools (fire patch, acid puddle, electric field, slag slick)
// ---------------------------------------------------------------------------------------------------------------
//
// AI-assisted (Antigravity / remote zuhuPC worker).
// All pool lifetimes, radii, tick intervals, and damage values below are **UNVERIFIED** host stand-in tunings.

/// Hard cap on simultaneously active residual elemental hazard pools (**UNVERIFIED** host bound).
pub const MAX_ACTIVE_HAZARD_POOLS: usize = 128;

/// Maximum `dt` accepted by [`ElementalHazardField::step`] before clamping (**UNVERIFIED** hitch guard).
pub const MAX_HAZARD_POOL_STEP_DT_S: f64 = 10.0;

/// Maximum tick events emitted by a single hazard pool in a single step (**UNVERIFIED** host bound).
pub const MAX_HAZARD_POOL_TICKS_PER_STEP: u32 = 32;

/// Residual surface hazard pool left behind by elemental barrels or ordnance (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementalHazardKind {
    FirePatch,
    AcidPuddle,
    ElectricField,
    SlagSlick,
}

impl ElementalHazardKind {
    /// All four residual hazard archetypes in canonical order.
    pub const ALL: [Self; 4] = [
        Self::FirePatch,
        Self::AcidPuddle,
        Self::ElectricField,
        Self::SlagSlick,
    ];

    /// Maps a [`DamageElement`] to its residual ground hazard pool (`Normal` / `Explosive` leave no pool).
    pub const fn from_damage_element(elem: DamageElement) -> Option<Self> {
        match elem {
            DamageElement::Fire => Some(Self::FirePatch),
            DamageElement::Corrosive => Some(Self::AcidPuddle),
            DamageElement::Shock => Some(Self::ElectricField),
            DamageElement::Slag => Some(Self::SlagSlick),
            DamageElement::Normal | DamageElement::Explosive => None,
        }
    }

    /// Corresponding [`DamageElement`].
    pub const fn damage_element(self) -> DamageElement {
        match self {
            Self::FirePatch => DamageElement::Fire,
            Self::AcidPuddle => DamageElement::Corrosive,
            Self::ElectricField => DamageElement::Shock,
            Self::SlagSlick => DamageElement::Slag,
        }
    }

    /// Human-readable canonical label for HUD and diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::FirePatch => "Fire Patch",
            Self::AcidPuddle => "Acid Puddle",
            Self::ElectricField => "Electric Field",
            Self::SlagSlick => "Slag Slick",
        }
    }

    /// Default pool lifetime in seconds (**UNVERIFIED** host tuning).
    pub const fn default_duration_s(self) -> f64 {
        match self {
            Self::FirePatch => 6.0,
            Self::AcidPuddle => 7.0,
            Self::ElectricField => 4.5,
            Self::SlagSlick => 8.0,
        }
    }

    /// Default tick cadence in seconds (**UNVERIFIED** host tuning; aligned near DOT `0.33 s` clock).
    pub const fn default_tick_interval_s(self) -> f64 {
        match self {
            Self::FirePatch => 0.35,
            Self::AcidPuddle => 0.40,
            Self::ElectricField => 0.30,
            Self::SlagSlick => 0.50,
        }
    }

    /// Default pool radius in uu (**UNVERIFIED** host tuning).
    pub const fn default_radius_uu(self) -> f64 {
        match self {
            Self::FirePatch => 210.0,
            Self::AcidPuddle => 195.0,
            Self::ElectricField => 225.0,
            Self::SlagSlick => 220.0,
        }
    }

    /// Default damage per tick (**UNVERIFIED** host tuning).
    pub const fn default_damage_per_tick(self) -> f64 {
        match self {
            Self::FirePatch => 16.0,
            Self::AcidPuddle => 15.0,
            Self::ElectricField => 18.0,
            Self::SlagSlick => 6.0,
        }
    }
}

/// One active lingering elemental hazard pool (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalHazardPool {
    pub id: u64,
    pub kind: ElementalHazardKind,
    pub origin: V3,
    pub radius_uu: f64,
    pub damage_per_tick: f64,
    pub tick_interval_s: f64,
    pub remaining_s: f64,
    pub max_lifetime_s: f64,
    pub tick_accum_s: f64,
    pub total_ticks_emitted: u32,
    pub source_id: Option<u64>,
}

impl ElementalHazardPool {
    /// Creates a validated hazard pool, returning `None` if any numeric argument is non-finite or non-positive.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: u64,
        kind: ElementalHazardKind,
        origin: V3,
        radius_uu: f64,
        damage_per_tick: f64,
        tick_interval_s: f64,
        lifetime_s: f64,
        source_id: Option<u64>,
    ) -> Option<Self> {
        if !(is_finite(origin)
            && radius_uu.is_finite()
            && radius_uu > 0.0
            && damage_per_tick.is_finite()
            && damage_per_tick >= 0.0
            && tick_interval_s.is_finite()
            && tick_interval_s > 0.0
            && lifetime_s.is_finite()
            && lifetime_s > 0.0)
        {
            return None;
        }
        Some(Self {
            id,
            kind,
            origin,
            radius_uu,
            damage_per_tick,
            tick_interval_s,
            remaining_s: lifetime_s,
            max_lifetime_s: lifetime_s,
            tick_accum_s: 0.0,
            total_ticks_emitted: 0,
            source_id,
        })
    }

    /// Creates a hazard pool from a [`DamageElement`] using default **UNVERIFIED** tick cadence when `elem` spawns
    /// a residual pool.
    pub fn from_element(
        id: u64,
        elem: DamageElement,
        origin: V3,
        radius_uu: f64,
        damage_per_tick: f64,
        lifetime_s: f64,
        source_id: Option<u64>,
    ) -> Option<Self> {
        let kind = ElementalHazardKind::from_damage_element(elem)?;
        Self::new(
            id,
            kind,
            origin,
            radius_uu,
            damage_per_tick,
            kind.default_tick_interval_s(),
            lifetime_s,
            source_id,
        )
    }

    pub const fn element(&self) -> DamageElement {
        self.kind.damage_element()
    }

    pub fn is_expired(&self) -> bool {
        !(self.remaining_s.is_finite() && self.remaining_s > 0.0)
    }

    /// Normalized remaining lifetime in `0.0..=1.0` for visual fadeout.
    pub fn life_fraction(&self) -> f64 {
        if !(self.max_lifetime_s.is_finite() && self.max_lifetime_s > 0.0 && self.remaining_s.is_finite()) {
            return 0.0;
        }
        (self.remaining_s / self.max_lifetime_s).clamp(0.0, 1.0)
    }

    /// True when `point` lies horizontally inside `radius_uu` and vertically within `vertical_half_height_uu`.
    pub fn contains_point(&self, point: V3, vertical_half_height_uu: f64) -> bool {
        if !(is_finite(point)
            && is_finite(self.origin)
            && self.radius_uu.is_finite()
            && self.radius_uu > 0.0
            && vertical_half_height_uu.is_finite()
            && vertical_half_height_uu >= 0.0)
        {
            return false;
        }
        let dz = (point[2] - self.origin[2]).abs();
        if dz > vertical_half_height_uu {
            return false;
        }
        let dx = point[0] - self.origin[0];
        let dy = point[1] - self.origin[1];
        let horiz_sq = dx * dx + dy * dy;
        horiz_sq.is_finite() && horiz_sq <= self.radius_uu * self.radius_uu
    }
}

/// One periodic tick event emitted by an active [`ElementalHazardPool`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HazardPoolTickEvent {
    pub pool_id: u64,
    pub kind: ElementalHazardKind,
    pub element: DamageElement,
    pub origin: V3,
    pub radius_uu: f64,
    pub damage: f64,
    pub tick_index: u32,
}

/// Bounded, `Send + Sync` simulation container managing residual elemental hazard pools
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ElementalHazardField {
    pools: Vec<ElementalHazardPool>,
    next_id: u64,
}

impl ElementalHazardField {
    pub const fn new() -> Self {
        Self {
            pools: Vec::new(),
            next_id: 1,
        }
    }

    pub fn active(&self) -> &[ElementalHazardPool] {
        &self.pools
    }

    pub fn active_count(&self) -> usize {
        self.pools.len()
    }

    pub fn clear(&mut self) {
        self.pools.clear();
    }

    /// Spawns a new [`ElementalHazardPool`], evicting the soonest-to-expire pool when at
    /// [`MAX_ACTIVE_HAZARD_POOLS`]. Returns `None` if any parameter is non-finite or non-positive.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        &mut self,
        kind: ElementalHazardKind,
        origin: V3,
        radius_uu: f64,
        damage_per_tick: f64,
        tick_interval_s: f64,
        lifetime_s: f64,
        source_id: Option<u64>,
    ) -> Option<u64> {
        let id = if self.next_id == 0 { 1 } else { self.next_id };
        let pool = ElementalHazardPool::new(
            id,
            kind,
            origin,
            radius_uu,
            damage_per_tick,
            tick_interval_s,
            lifetime_s,
            source_id,
        )?;
        self.next_id = id.saturating_add(1);
        if self.pools.len() >= MAX_ACTIVE_HAZARD_POOLS {
            let mut evict_idx = 0usize;
            for (i, p) in self.pools.iter().enumerate().skip(1) {
                if p.remaining_s < self.pools[evict_idx].remaining_s {
                    evict_idx = i;
                }
            }
            self.pools.swap_remove(evict_idx);
        }
        self.pools.push(pool);
        Some(id)
    }

    /// Convenience helper spawning a default-tuned pool from a [`DamageElement`] (`Normal` / `Explosive` return `None`).
    pub fn spawn_from_element(&mut self, elem: DamageElement, origin: V3, source_id: Option<u64>) -> Option<u64> {
        let kind = ElementalHazardKind::from_damage_element(elem)?;
        self.spawn(
            kind,
            origin,
            kind.default_radius_uu(),
            kind.default_damage_per_tick(),
            kind.default_tick_interval_s(),
            kind.default_duration_s(),
            source_id,
        )
    }

    /// Advances all active pools by `dt_s` seconds (NaN/Inf/`<= 0.0` are safe no-ops), returning all tick events
    /// emitted during this step and pruning expired pools.
    pub fn step(&mut self, dt_s: f64) -> Vec<HazardPoolTickEvent> {
        if !(dt_s.is_finite() && dt_s > 0.0) {
            return Vec::new();
        }
        let step = dt_s.min(MAX_HAZARD_POOL_STEP_DT_S);
        let mut events = Vec::new();

        for pool in &mut self.pools {
            if pool.is_expired() || !(pool.tick_interval_s.is_finite() && pool.tick_interval_s > 0.0) {
                pool.remaining_s = 0.0;
                continue;
            }
            let effective_dt = step.min(pool.remaining_s);
            pool.tick_accum_s += effective_dt;
            pool.remaining_s = (pool.remaining_s - step).max(0.0);

            let mut emitted_this_step = 0u32;
            while pool.tick_accum_s + 1e-9 >= pool.tick_interval_s
                && emitted_this_step < MAX_HAZARD_POOL_TICKS_PER_STEP
            {
                pool.tick_accum_s = (pool.tick_accum_s - pool.tick_interval_s).max(0.0);
                pool.total_ticks_emitted = pool.total_ticks_emitted.saturating_add(1);
                emitted_this_step = emitted_this_step.saturating_add(1);
                events.push(HazardPoolTickEvent {
                    pool_id: pool.id,
                    kind: pool.kind,
                    element: pool.element(),
                    origin: pool.origin,
                    radius_uu: pool.radius_uu,
                    damage: pool.damage_per_tick,
                    tick_index: pool.total_ticks_emitted,
                });
            }
            if pool.remaining_s <= 1e-9 {
                pool.remaining_s = 0.0;
            }
        }

        self.pools.retain(|p| !p.is_expired());
        events
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 26 Single-Hop Ricochet Redirect & Elemental Splash Bounds (ALL UNVERIFIED host helpers)
// ---------------------------------------------------------------------------------------------------------------

/// Maximum ricochet hops allowed for single-hop ballistic redirection (`UNVERIFIED` host guardrail).
pub const MAX_RICOCHET_HOPS: u8 = 1;
/// Speed retention factor on redirected ricochet rounds (`0.70`, matching `skill_effects::BULLET_REFLECTION_SPEED_SCALE`;
/// `UNVERIFIED` host curve).
pub const RICOCHET_REFLECTION_SPEED_SCALE: f64 = 0.70;
/// Minimum non-zero distance (uu) between impact origin and ricochet destination (`UNVERIFIED` numeric guard).
const MIN_RICOCHET_DISTANCE_UU: f64 = 1e-3;

/// Directed single-hop ricochet trajectory returned by [`compute_ricochet_redirect`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RicochetRedirect {
    pub origin: V3,
    pub target_pos: V3,
    pub direction: V3,
    pub velocity: V3,
    pub speed_uu_s: f64,
    pub distance_uu: f64,
    pub hops_used: u8,
}

/// Computes a bounded single-hop ricochet redirect from `hit_pos` toward `target_pos` at `speed_uu_s`.
///
/// Returns `None` when any coordinate or speed is non-finite, `speed_uu_s <= 0.0`, or `hit_pos` and
/// `target_pos` coincide (`distance <= 1e-3 uu`). Speed is capped at [`MAX_PROJECTILE_SPEED_UU_S`]
/// (**UNVERIFIED** host helper).
pub fn compute_ricochet_redirect(hit_pos: V3, target_pos: V3, speed_uu_s: f64) -> Option<RicochetRedirect> {
    if !(is_finite(hit_pos) && is_finite(target_pos) && speed_uu_s.is_finite() && speed_uu_s > 0.0) {
        return None;
    }
    let delta = sub(target_pos, hit_pos);
    let dist = length(delta);
    if !dist.is_finite() || dist <= MIN_RICOCHET_DISTANCE_UU {
        return None;
    }
    let dir = normalize(delta)?;
    let clamped_speed = speed_uu_s.min(MAX_PROJECTILE_SPEED_UU_S);
    let velocity = scale(dir, clamped_speed);
    if !is_finite(velocity) {
        return None;
    }
    Some(RicochetRedirect {
        origin: hit_pos,
        target_pos,
        direction: dir,
        velocity,
        speed_uu_s: clamped_speed,
        distance_uu: dist,
        hops_used: MAX_RICOCHET_HOPS,
    })
}

/// Selects the nearest eligible ricochet victim excluding `victim`, enforcing the single-hop cap
/// (`hops_used < MAX_RICOCHET_HOPS`), `max_radius_uu`, and finite/non-zero distance guards (**UNVERIFIED**).
pub fn select_ricochet_redirect_excluding_victim(
    hit_pos: V3,
    victim: ObjRef,
    candidates: &[(ObjRef, V3)],
    speed_uu_s: f64,
    max_radius_uu: f64,
    hops_used: u8,
) -> Option<(ObjRef, RicochetRedirect)> {
    if hops_used >= MAX_RICOCHET_HOPS {
        return None;
    }
    if !(is_finite(hit_pos)
        && speed_uu_s.is_finite()
        && speed_uu_s > 0.0
        && max_radius_uu.is_finite()
        && max_radius_uu > 0.0)
    {
        return None;
    }
    let radius_cap = max_radius_uu.min(100_000.0);
    let mut best: Option<(ObjRef, RicochetRedirect)> = None;
    for &(cand_id, cand_pos) in candidates {
        if cand_id == victim || !is_finite(cand_pos) {
            continue;
        }
        let Some(redirect) = compute_ricochet_redirect(hit_pos, cand_pos, speed_uu_s) else {
            continue;
        };
        if redirect.distance_uu > radius_cap {
            continue;
        }
        let replace = match best {
            None => true,
            Some((best_id, best_r)) => {
                redirect.distance_uu < best_r.distance_uu
                    || ((redirect.distance_uu - best_r.distance_uu).abs() <= 1e-6 && cand_id < best_id)
            }
        };
        if replace {
            best = Some((cand_id, redirect));
        }
    }
    best
}

/// Computes bounded, finite, non-negative elemental splash damage at distance `dist_uu` from impact
/// using `radius_uu` (clamped to [`MAX_SPLASH_RADIUS_UU`]) and `splash_scale` (**UNVERIFIED** host guard).
pub fn clamp_elemental_splash_damage(
    base_damage: f64,
    radius_uu: f64,
    dist_uu: f64,
    splash_scale: f64,
    falloff: &Falloff,
    full_damage: bool,
) -> f64 {
    if !(base_damage.is_finite()
        && base_damage > 0.0
        && radius_uu.is_finite()
        && radius_uu > 0.0
        && dist_uu.is_finite()
        && dist_uu >= 0.0
        && splash_scale.is_finite()
        && splash_scale > 0.0)
    {
        return 0.0;
    }
    let clamped_radius = radius_uu.min(MAX_SPLASH_RADIUS_UU);
    let scale_factor = radius_damage_scale(dist_uu, clamped_radius, falloff, full_damage);
    if !(scale_factor.is_finite() && scale_factor > 0.0) {
        return 0.0;
    }
    let out = base_damage * splash_scale * scale_factor;
    if out.is_finite() && out >= 0.0 { out } else { 0.0 }
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<RicochetRedirect>();
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movement::collide::Brush;
    use ow_combat::firing::{Pattern, PatternLine};
    use ow_core::ParityMode;
    use ow_object::heap::{ObjectSpace, Origin};

    fn synth_obj_refs(count: usize) -> Vec<ObjRef> {
        let mut space = ObjectSpace::new();
        let cls = space.classes.define("Test.DummyPawn", None, Vec::new()).unwrap();
        (0..count)
            .map(|i| space.alloc(cls, &format!("Pawn{i}"), None, Origin::Runtime).unwrap())
            .collect()
    }

    fn wall_brush_at_x(x_front: f64, source: u32) -> Brush {
        let pts = [
            [x_front, -500.0, -500.0],
            [x_front + 50.0, -500.0, -500.0],
            [x_front, 500.0, -500.0],
            [x_front + 50.0, 500.0, -500.0],
            [x_front, -500.0, 500.0],
            [x_front + 50.0, -500.0, 500.0],
            [x_front, 500.0, 500.0],
            [x_front + 50.0, 500.0, 500.0],
        ];
        Brush::from_hull(&pts, &[], source).unwrap()
    }

    #[test]
    fn pattern_and_spread_generate_distinct_pellet_fan() {
        let mut world = ProjectileWorld::new();
        let collision = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(42, ParityMode::Off);
        let mut pattern_index = 0;

        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.fire_kind = WeaponFireKind::LightBullet;
        profile.speed_uu_s = 20_000.0;
        profile.pattern = Pattern {
            lines: vec![
                PatternLine { start_pitch: 0, start_yaw: -455, end_pitch: 0, end_yaw: -455, start_only: true },
                PatternLine { start_pitch: 0, start_yaw: 0, end_pitch: 0, end_yaw: 0, start_only: true },
                PatternLine { start_pitch: 0, start_yaw: 455, end_pitch: 0, end_yaw: 455, start_only: true },
            ],
            fire_randomly: false,
            scale_by_spread: false,
            base_pattern_spread: 1.0,
            min_pattern_scale: 0.0,
        };

        let report = world.spawn_shot(
            &profile,
            [0.0, 0.0, 0.0],
            Rotator::default(),
            3,
            1.5,
            25.0,
            None,
            &mut pattern_index,
            &mut rng,
            &collision,
            &[],
        );

        assert_eq!(report.spawned_ids.len(), 3);
        assert_eq!(report.pellet_directions.len(), 3);
        assert_eq!(pattern_index, 0); // 3 lines advanced 3 times wraps to 0
        // Left pellet points -Y, right pellet points +Y in UE3 rotator frame (Yaw -455 vs +455).
        assert!(report.pellet_directions[0][1] < report.pellet_directions[2][1]);
        assert_eq!(world.len(), 3);
    }

    #[test]
    fn negative_air_friction_gyrojet_accelerates_per_live_formula() {
        // WEAPON_PROJECTILES.md:59: gyrojet AirFriction = -10.0 grows speed by (1 + 10 * dt) per frame.
        let mut world = ProjectileWorld::new();
        let collision = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(7, ParityMode::Off);
        let mut pat_idx = 0;

        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.fire_kind = WeaponFireKind::LightBullet;
        profile.speed_uu_s = 1000.0;
        profile.air_friction = -10.0;
        profile.max_lifetime_s = 5.0;

        world.spawn_shot(
            &profile,
            [0.0, 0.0, 0.0],
            Rotator::default(),
            1,
            0.0,
            32.19,
            None,
            &mut pat_idx,
            &mut rng,
            &collision,
            &[],
        );

        let dt = 1.0 / 60.0;
        let mut expected_speed = 1000.0;
        for _ in 0..30 {
            let step = world.step(dt, &collision, &[], &mut rng);
            expected_speed *= 1.0 + 10.0 * dt;
            assert_eq!(step.render_samples.len(), 1);
            let actual_speed = length(step.render_samples[0].vel);
            assert!(
                (actual_speed - expected_speed).abs() < 1e-6,
                "expected {expected_speed}, got {actual_speed}"
            );
        }
        assert!(expected_speed > 100_000.0 || expected_speed > 10_000.0);

        // Verify safety cap clamps runaway velocity without NaN/Inf.
        for _ in 0..60 {
            world.step(dt, &collision, &[], &mut rng);
        }
        let final_speed = length(world.active()[0].vel);
        assert!(final_speed.is_finite());
        assert!((final_speed - MAX_PROJECTILE_SPEED_UU_S).abs() < 1e-6);
    }

    #[test]
    fn rocket_flight_and_explode_splash_falloff() {
        let mut world = ProjectileWorld::new();
        let collision = CollisionWorld::new(vec![wall_brush_at_x(500.0, 1)]);
        let mut rng = GameRng::from_world_seed(99, ParityMode::Off);
        let mut pat_idx = 0;

        // Place two pawns near the wall impact at x=500:
        // - pawn A at distance ~60 (within 0.3 * 200 = 60 -> scale 1.0)
        // - pawn B at distance ~160 (0.8 of radius 200 -> linear falloff in [0.3, 0.9] -> 0.6 + 0.4*(1 - 0.5/0.6))
        // - pawn C at distance 300 (outside radius 200 -> no splash)
        let refs = synth_obj_refs(3);
        let (pawn_a, pawn_b, pawn_c) = (refs[0], refs[1], refs[2]);
        let targets = vec![
            PawnTarget::cylinder(pawn_a, [500.0, 50.0, 0.0], 20.0, 40.0),
            PawnTarget::cylinder(pawn_b, [500.0, 160.0, 0.0], 20.0, 40.0),
            PawnTarget::cylinder(pawn_c, [500.0, 300.0, 0.0], 20.0, 40.0),
        ];

        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.fire_kind = WeaponFireKind::RocketProjectile;
        profile.speed_uu_s = 7800.0; // WEAPON_PROJECTILES.md:60
        profile.impact_splash = Some(SplashSpec {
            radius: 200.0,
            damage_scale: 1.0,
            full_damage: false,
            falloff: EXPLOSIVE_FALLOFF,
            momentum: 10_000.0,
            element: DamageElement::Explosive,
        });

        world.spawn_shot(
            &profile,
            [0.0, 0.0, 0.0],
            Rotator::default(),
            1,
            0.0,
            285.84,
            None,
            &mut pat_idx,
            &mut rng,
            &collision,
            &targets,
        );

        let mut all_splashes = Vec::new();
        let mut explosions = Vec::new();
        for _ in 0..10 {
            let rep = world.step(1.0 / 60.0, &collision, &targets, &mut rng);
            all_splashes.extend(rep.splash_hits);
            explosions.extend(rep.explosions);
            if !explosions.is_empty() {
                break;
            }
        }
        assert_eq!(explosions.len(), 1);
        assert!(world.is_empty());
        assert_eq!(all_splashes.len(), 2, "only pawns A and B are inside radius 200");
        assert_eq!(all_splashes[0].target, pawn_a);
        assert!((all_splashes[0].radius_scale - 1.0).abs() < 1e-6);
        assert!((all_splashes[0].damage - 285.84).abs() < 1e-4);

        assert_eq!(all_splashes[1].target, pawn_b);
        let expected_scale_b = radius_damage_scale(all_splashes[1].distance, 200.0, &EXPLOSIVE_FALLOFF, false);
        assert!((all_splashes[1].radius_scale - expected_scale_b).abs() < 1e-6);
        assert!(all_splashes[1].radius_scale > 0.6 && all_splashes[1].radius_scale < 1.0);
    }

    #[test]
    fn wide_trace_extent_hits_offset_target_that_line_ray_misses() {
        let collision = CollisionWorld::new(Vec::new());
        let pawn = synth_obj_refs(1)[0];
        // Target radius 20 at y = 40 (edge is at y = 20). A line ray at y = 0 misses by 20 uu;
        // a TraceExtent of 24 uu overlaps by 4 uu and hits (WEAPON_PROJECTILES.md:77, section 5).
        let targets = vec![PawnTarget::cylinder(pawn, [300.0, 40.0, 0.0], 20.0, 50.0)];

        let miss = sweep_segment_world_and_pawns(&collision, &targets, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 1000.0, 0.0, None);
        assert!(miss.is_none(), "zero-extent line ray should miss offset pawn");

        let hit = sweep_segment_world_and_pawns(&collision, &targets, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 1000.0, 24.0, None);
        assert!(matches!(hit, Some(TraceTarget::Pawn(ph)) if ph.pawn == pawn));
    }

    #[test]
    fn bounce_and_mid_flight_split_primitives() {
        // 1. Bounce off wall at x = 100.
        let mut world = ProjectileWorld::new();
        let collision = CollisionWorld::new(vec![wall_brush_at_x(100.0, 1)]);
        let mut rng = GameRng::from_world_seed(5, ParityMode::Off);
        let mut pat_idx = 0;

        let mut bounce_prof = WeaponFiringProfile::default_hitscan();
        bounce_prof.fire_kind = WeaponFireKind::LightBullet;
        bounce_prof.speed_uu_s = 1200.0;
        bounce_prof.max_bounces = 1;

        world.spawn_shot(
            &bounce_prof,
            [0.0, 0.0, 0.0],
            Rotator::default(),
            1,
            0.0,
            10.0,
            None,
            &mut pat_idx,
            &mut rng,
            &collision,
            &[],
        );

        let rep = world.step(0.1, &collision, &[], &mut rng); // travels 120 uu -> hits wall at x=100
        assert_eq!(rep.bounced_ids.len(), 1);
        assert_eq!(world.len(), 1);
        assert!(world.active()[0].vel[0] < 0.0, "velocity X should reflect backward after wall bounce");
        assert_eq!(world.active()[0].bounces_done, 1);

        // 2. Mid-flight split after 0.1 s into 3 children with 12-degree spread.
        world.clear();
        let empty = CollisionWorld::new(Vec::new());
        let mut split_prof = WeaponFiringProfile::default_hitscan();
        split_prof.fire_kind = WeaponFireKind::LightBullet;
        split_prof.speed_uu_s = 1000.0;
        split_prof.split_after_s = Some((0.1, 3, 12.0));

        world.spawn_shot(
            &split_prof,
            [0.0, 0.0, 0.0],
            Rotator::default(),
            1,
            0.0,
            50.0,
            None,
            &mut pat_idx,
            &mut rng,
            &empty,
            &[],
        );
        let r1 = world.step(0.05, &empty, &[], &mut rng);
        assert!(r1.split_parent_ids.is_empty());
        assert_eq!(world.len(), 1);

        let r2 = world.step(0.06, &empty, &[], &mut rng);
        assert_eq!(r2.split_parent_ids.len(), 1);
        assert_eq!(world.len(), 3);
        assert!(world.active().iter().all(|c| c.kind == ProjectileKind::SplitChild));
        // Outer children fan out in opposite Y directions.
        assert!(world.active()[0].vel[1] * world.active()[2].vel[1] < 0.0);
    }

    #[test]
    fn tediore_reload_throw_matches_live_damage_split_and_gravity_arc() {
        // WEAPON_PROJECTILES.md:61,73:
        // card = 25.891, rounds_left = 10 => total = 258.91; direct = 129.455; splash = 129.455 in radius 120;
        // vz drops by 0.85 * 1000 * dt per step.
        let mut world = ProjectileWorld::new();
        let collision = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(3, ParityMode::Off);
        let spec = TedioreThrowSpec::default_enabled();
        let refs = synth_obj_refs(2);
        let (target_pawn, bystander) = (refs[0], refs[1]);

        let id = world
            .spawn_tediore_throw(
                &spec,
                [0.0, 0.0, 100.0],
                [1.0, 0.0, 0.0],
                25.891,
                10,
                DamageElement::Normal,
                None,
                None,
            )
            .expect("tediore throw spawned");
        assert_eq!(world.len(), 1);

        // Step once with no obstacles to check parabolic gravity slope (-850 uu/s^2).
        let dt = 0.1;
        let _ = world.step(dt, &collision, &[], &mut rng);
        assert!((world.active()[0].vel[2] - (-85.0)).abs() < 1e-6);

        // Place target pawn right ahead and a bystander 107.284 uu from impact (WEAPON_PROJECTILES.md:67,73).
        let next_x = world.active()[0].pos[0] + 60.0;
        let next_z = world.active()[0].pos[2];
        let targets = vec![
            PawnTarget::cylinder(target_pawn, [next_x, 0.0, next_z], 20.0, 60.0),
            PawnTarget::cylinder(bystander, [next_x - 20.0, 107.284, next_z], 10.0, 60.0),
        ];
        let rep = world.step(0.1, &collision, &targets, &mut rng);
        assert_eq!(rep.direct_hits.len(), 1);
        assert_eq!(rep.direct_hits[0].projectile_id, id);
        assert!((rep.direct_hits[0].damage - 129.455).abs() < 1e-4);

        let bystander_splash = rep
            .splash_hits
            .iter()
            .find(|s| s.target == bystander)
            .expect("bystander should take explosive splash");
        // Live check: CalcRadiusDamageScale(107.284, 120) = 0.603976 => 129.455 * 0.603976 = 78.188.
        assert!((bystander_splash.radius_scale - 0.603976).abs() < 0.01);
        assert!((bystander_splash.damage - 78.19).abs() < 0.5);
    }

    #[test]
    fn elemental_dot_033_clock_slag_bonus_and_stacking_rules() {
        let mut tracker = TargetStatusTracker::new();
        let target = synth_obj_refs(1)[0];

        // 1. Slag doubles non-slag incoming damage, not slag itself.
        assert!((tracker.slag_damage_multiplier(target, DamageElement::Fire) - 1.0).abs() < 1e-9);
        tracker.apply(
            target,
            StatusEffectSpec { element: DamageElement::Slag, dps: 0.0, duration_s: 8.0, base_chance: 1.0 },
            Some(1),
        );
        assert!(tracker.is_slagged(target));
        assert!((tracker.slag_damage_multiplier(target, DamageElement::Fire) - 2.0).abs() < 1e-9);
        assert!((tracker.slag_damage_multiplier(target, DamageElement::Slag) - 1.0).abs() < 1e-9);

        // 2. Shock refreshes its single entry (keeps clock, restarts duration).
        tracker.apply(
            target,
            StatusEffectSpec { element: DamageElement::Shock, dps: 100.0, duration_s: 2.0, base_chance: 1.0 },
            Some(2),
        );
        let _ = tracker.step(0.20); // below 0.33 s -> no tick yet, clock_s == 0.20
        assert_eq!(tracker.active_effects(target).iter().filter(|e| e.element == DamageElement::Shock).count(), 1);
        tracker.apply(
            target,
            StatusEffectSpec { element: DamageElement::Shock, dps: 100.0, duration_s: 2.0, base_chance: 1.0 },
            Some(2),
        );
        let shock_entries: Vec<_> = tracker
            .active_effects(target)
            .iter()
            .filter(|e| e.element == DamageElement::Shock)
            .collect();
        assert_eq!(shock_entries.len(), 1, "shock must refresh single entry");
        assert!((shock_entries[0].remaining_s - 2.0).abs() < 1e-9);
        assert!((shock_entries[0].clock_s - 0.20).abs() < 1e-9, "shock refresh preserves DOT clock");

        // Next 0.15 s pushes clock to 0.35 >= 0.33 -> deals 100 * 0.35 = 35.0 damage (`WEAPON_PROJECTILES.md:69`).
        let ticks = tracker.step(0.15);
        assert_eq!(ticks.len(), 1);
        assert_eq!(ticks[0].element, DamageElement::Shock);
        assert!((ticks[0].damage - 35.0).abs() < 1e-6);

        // 3. Fire and Corrosive run parallel stacks.
        for _ in 0..3 {
            tracker.apply(
                target,
                StatusEffectSpec { element: DamageElement::Fire, dps: 50.0, duration_s: 1.0, base_chance: 1.0 },
                Some(3),
            );
        }
        let fire_count = tracker.active_effects(target).iter().filter(|e| e.element == DamageElement::Fire).count();
        assert_eq!(fire_count, 3, "fire stacks in parallel");

        // Verify surface multipliers match live flesh values (`WEAPON_PROJECTILES.md:102`).
        assert!((element_surface_multiplier(DamageElement::Fire, TargetSurface::Flesh) - 1.5).abs() < 1e-9);
        assert!((element_surface_multiplier(DamageElement::Corrosive, TargetSurface::Flesh) - 0.9).abs() < 1e-9);
        assert!((element_surface_multiplier(DamageElement::Shock, TargetSurface::Shield) - 2.0).abs() < 1e-9);

        // Coarse dt >= 2 * DOT_PERIOD must not double-pay total DOT damage.
        let mut coarse_tracker = TargetStatusTracker::new();
        coarse_tracker.apply(
            target,
            StatusEffectSpec { element: DamageElement::Fire, dps: 100.0, duration_s: 1.0, base_chance: 1.0 },
            Some(9),
        );
        let coarse_ticks = coarse_tracker.step(1.0);
        let total_dmg: f64 = coarse_ticks.iter().map(|t| t.damage).sum();
        assert!((total_dmg - 100.0).abs() < 1e-6, "coarse 1.0s DOT should total ~100, got {total_dmg}");
    }

    #[test]
    fn split_projectile_hits_wall_on_split_tick_and_positive_drag_never_reverses() {
        // Wall at x = 50..100 directly along the projectile path on its split tick (t = 0.05 -> x = 100).
        let wall = wall_brush_at_x(50.0, 1);
        let col = CollisionWorld::new(vec![wall]);
        let mut world = ProjectileWorld::new();
        let mut rng = GameRng::from_world_seed(77, ParityMode::Off);

        let mut prof = WeaponFiringProfile::default_hitscan();
        prof.fire_kind = WeaponFireKind::LightBullet;
        prof.speed_uu_s = 2_000.0;
        prof.split_after_s = Some((0.04, 3, 20.0));
        let mut pattern_idx = 0;
        world.spawn_shot(
            &prof,
            [0.0, 0.0, 0.0],
            Rotator::default(),
            1,
            0.0,
            25.0,
            None,
            &mut pattern_idx,
            &mut rng,
            &col,
            &[],
        );

        // Step dt = 0.05 (past split_after_s = 0.04 and through wall at x = 50): must hit wall, NOT tunnel & split.
        let rep = world.step(0.05, &col, &[], &mut rng);
        assert_eq!(rep.direct_hits.len(), 1, "projectile must hit wall on split tick instead of tunneling");
        assert!(rep.split_parent_ids.is_empty(), "impacted projectile must not split behind wall");
        assert_eq!(world.len(), 0);

        // Positive drag with air_friction * dt > 1.0 must stop velocity at 0, never reverse it.
        let mut drag_prof = WeaponFiringProfile::default_hitscan();
        drag_prof.fire_kind = WeaponFireKind::LightBullet;
        drag_prof.speed_uu_s = 1_000.0;
        drag_prof.air_friction = 100.0;
        let empty = CollisionWorld::new(Vec::new());
        world.spawn_shot(
            &drag_prof,
            [0.0, 0.0, 0.0],
            Rotator::default(),
            1,
            0.0,
            10.0,
            None,
            &mut pattern_idx,
            &mut rng,
            &empty,
            &[],
        );
        let drag_rep = world.step(0.05, &empty, &[], &mut rng);
        assert_eq!(drag_rep.render_samples.len(), 1);
        assert!(drag_rep.render_samples[0].vel[0] >= 0.0, "positive air friction must not reverse velocity");
    }

    #[test]
    fn lobbed_grenade_arcs_bounces_with_restitution_and_friction_then_detonates() {
        let mut pool = GrenadePool::new().with_floor_z(0.0);
        let spec = GrenadeSpec {
            damage: 250.0,
            blast_radius_uu: 400.0,
            fuse_time_s: GRENADE_CONTACT_FUSE_S,
            element: VfxElement::Explosive,
            delivery: GrenadeDelivery::Lobbed,
            child_count: 0,
        };
        let id = pool
            .throw_grenade([0.0, 0.0, 120.0], [1.0, 0.0, 0.0], spec)
            .expect("lobbed grenade spawned");
        assert_eq!(pool.len(), 1);
        assert_eq!(pool.active()[0].id, id);
        assert!((pool.active()[0].vel[0] - 1700.0).abs() < 1e-3);
        assert!((pool.active()[0].vel[2] - 270.0).abs() < 1e-3);
        assert!(!pool.active()[0].contact_fuse_armed());
        assert!((pool.active()[0].fuse_remaining_s - GRENADE_MAX_SPAWN_FUSE_S).abs() < 1e-4);

        // Step through arc until first floor bounce arms the 1.8 s contact fuse, then through detonation.
        let mut bounced = false;
        let mut pre_bounce_vx = GRENADE_LOB_FORWARD_SPEED_UU_S;
        let mut pre_bounce_vz = 0.0f32;
        let mut bounce_tick = 0u32;
        let mut detonate_tick = 0u32;
        let mut events = Vec::new();
        let dt = 1.0 / 60.0;
        for tick in 1..=240u32 {
            let prev_bounces = pool.active().first().map_or(0, |g| g.bounce_count);
            if let Some(g) = pool.active().first()
                && prev_bounces == 0
            {
                pre_bounce_vx = g.vel[0];
                pre_bounce_vz = g.vel[2] + GRENADE_GRAVITY_UU_S2 * dt;
            }
            let step_evs = pool.step(dt, &[], |_, _| None);
            if !step_evs.is_empty() && detonate_tick == 0 {
                detonate_tick = tick;
            }
            events.extend(step_evs);
            if let Some(g) = pool.active().first()
                && g.bounce_count > prev_bounces
                && !bounced
            {
                bounced = true;
                bounce_tick = tick;
                assert!(g.contact_fuse_armed());
                assert!((g.vel[0] - pre_bounce_vx * GRENADE_BOUNCE_FRICTION).abs() < 1e-1);
                assert!((g.vel[2] - (-pre_bounce_vz * 0.40)).abs() < 1e-1);
                assert!((g.fuse_remaining_s - (GRENADE_CONTACT_FUSE_S - dt)).abs() < 1e-3);
            }
        }
        assert!(bounced, "lobbed grenade must bounce off floor_z");
        assert_eq!(events.len(), 1, "lobbed grenade must detonate once when 1.8 s contact fuse expires");
        let contact_to_det_s = ((detonate_tick - bounce_tick) as f32) * dt;
        assert!(
            (contact_to_det_s - GRENADE_CONTACT_FUSE_S).abs() <= dt + 1e-3,
            "expected detonation ~1.8 s after first contact, got {contact_to_det_s}"
        );
        assert!(!events[0].is_child);
        assert_eq!(events[0].element, VfxElement::Explosive);
        assert!((events[0].damage - 250.0).abs() < 1e-4);
        assert!(pool.is_empty());
    }

    #[test]
    fn live_confirmed_frag_ballistics_world_target_bounce_and_contact_vs_spawn_fuse() {
        // 1. Exact live-confirmed trajectory constants (WEAPON_PROJECTILES.md:455-485,514-547).
        assert_eq!(GRENADE_LOB_FORWARD_SPEED_UU_S, 1700.0);
        assert_eq!(GRENADE_LOB_UP_SPEED_UU_S, 270.0);
        assert_eq!(GRENADE_GRAVITY_UU_S2, -800.0);
        assert_eq!(GRENADE_BOUNCE_RESTITUTION, 0.40);
        assert_eq!(GRENADE_TARGET_BOUNCE_RESTITUTION, 0.20);
        assert_eq!(GRENADE_CONTACT_FUSE_S, 1.8);
        assert_eq!(GRENADE_MAX_SPAWN_FUSE_S, 6.0);
        assert!(GRENADE_DISABLE_RADIUS_DAMAGE_FALLOFF);

        // Verify -800 uu/s^2 gravity slope over 0.1 s in free flight.
        let mut sky_pool = GrenadePool::new().with_floor_z(-100_000.0);
        sky_pool
            .throw_grenade([0.0, 0.0, 200.0], [1.0, 0.0, 0.0], GrenadeSpec::default())
            .expect("frag spawned");
        let _ = sky_pool.step(0.1, &[], |_, _| None);
        let g_air = &sky_pool.active()[0];
        assert!((g_air.vel[0] - 1700.0).abs() < 1e-3);
        assert!((g_air.vel[2] - (270.0 - 80.0)).abs() < 1e-3);
        assert!(!g_air.contact_fuse_armed());

        // Without any contact, open-sky frag detonates at the 6.0 s max spawn fuse.
        assert!(sky_pool.step(5.8, &[], |_, _| None).is_empty());
        assert_eq!(sky_pool.len(), 1);
        let sky_det = sky_pool.step(0.15, &[], |_, _| None);
        assert_eq!(sky_det.len(), 1);
        assert!(sky_pool.is_empty());

        // 2. Target/damageable bounce at 0.20 restitution arms the 1.8 s contact fuse once;
        //    subsequent world bounce at 0.40 does NOT reset the fuse.
        let mut target_pool = GrenadePool::new().with_floor_z(0.0);
        target_pool
            .throw_grenade([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], GrenadeSpec::default())
            .expect("target frag spawned");
        // Place target directly ahead on the grenade's arc at x = 120.
        let target_pos = [[120.0, 0.0, 110.0]];
        let dt = 0.01f32;
        let mut hit_target = false;
        let mut elapsed = 0.0f32;
        let mut first_contact_time = 0.0f32;
        let mut dets = Vec::new();
        for _ in 0..220 {
            let pre_speed = target_pool.active().first().map_or(0.0, |g| {
                len_f3([g.vel[0], g.vel[1], g.vel[2] + GRENADE_GRAVITY_UU_S2 * dt])
            });
            let prev_bounces = target_pool.active().first().map_or(0, |g| g.bounce_count);
            elapsed += dt;
            dets.extend(target_pool.step(dt, &target_pos, |_, _| None));
            if !hit_target
                && let Some(g) = target_pool.active().first()
                && g.bounce_count > prev_bounces
            {
                hit_target = true;
                first_contact_time = elapsed;
                let post_speed = len_f3(g.vel);
                assert!(
                    (post_speed - pre_speed * GRENADE_TARGET_BOUNCE_RESTITUTION).abs() < 5.0,
                    "target bounce must scale speed by 0.20 (pre={pre_speed}, post={post_speed})"
                );
                assert!(g.contact_fuse_armed());
                assert!((g.fuse_remaining_s - (GRENADE_CONTACT_FUSE_S - dt)).abs() < 1e-3);
            }
            if !dets.is_empty() {
                break;
            }
        }
        assert!(hit_target, "grenade must bounce off damageable target");
        assert_eq!(dets.len(), 1, "grenade must detonate 1.8 s after first contact");
        assert!(
            ((elapsed - first_contact_time) - GRENADE_CONTACT_FUSE_S).abs() <= dt + 1e-3,
            "subsequent floor bounces must not reset the once-only 1.8 s contact fuse"
        );

        // 3. Earlier timer wins: late contact at t = 5.0 s leaves 1.0 s (not 1.8 s).
        let mut late_pool = GrenadePool::new().with_floor_z(-100_000.0);
        late_pool
            .throw_grenade([0.0, 0.0, 200.0], [1.0, 0.0, 0.0], GrenadeSpec::default())
            .expect("late frag spawned");
        assert!(late_pool.step(5.0, &[], |_, _| None).is_empty());
        // Now inject a wall hit at t = 5.01 s -> remaining spawn fuse (~0.99 s) < 1.8 s, so 6.0 s timer wins.
        let _ = late_pool.step(0.01, &[], |_from, to| Some((to, [-1.0, 0.0, 0.0])));
        assert!(late_pool.active()[0].contact_fuse_armed());
        assert!(late_pool.active()[0].fuse_remaining_s < 1.05);
        let late_det = late_pool.step(1.05, &[], |_, _| None);
        assert_eq!(late_det.len(), 1);
    }

    #[test]
    fn longbow_grenade_teleports_to_ray_hit_or_max_range_and_fuses_on_impact() {
        let mut pool = GrenadePool::new();
        let spec = GrenadeSpec {
            damage: 300.0,
            blast_radius_uu: 350.0,
            fuse_time_s: 0.4,
            element: VfxElement::Shock,
            delivery: GrenadeDelivery::Longbow,
            child_count: 0,
        };

        // Case 1: world trace hits wall at x = 600.
        pool.throw_grenade([0.0, 0.0, 80.0], [1.0, 0.0, 0.0], spec).expect("longbow spawned");
        let early = pool.step(0.1, &[], |_from, _to| Some(([600.0, 0.0, 80.0], [-1.0, 0.0, 0.0])));
        assert!(early.is_empty());
        assert_eq!(pool.len(), 1);
        assert!((pool.active()[0].pos[0] - 598.0).abs() < 1e-2, "longbow snaps right in front of hit wall");
        assert!(pool.active()[0].landed);
        let dets = pool.step(0.35, &[], |_, _| None);
        assert_eq!(dets.len(), 1);
        assert!((dets[0].pos[0] - 598.0).abs() < 1e-2);
        assert_eq!(dets[0].element, VfxElement::Shock);

        // Case 2: open sky teleports to max 2400 uu immediately.
        pool.throw_grenade([10.0, 0.0, 50.0], [1.0, 0.0, 0.0], spec).expect("longbow sky spawned");
        assert!((pool.active()[0].pos[0] - (10.0 + GRENADE_LONGBOW_RANGE_UU)).abs() < 1e-2);
    }

    #[test]
    fn homing_grenade_steers_toward_nearest_live_target() {
        let mut pool = GrenadePool::new();
        let spec = GrenadeSpec {
            damage: 180.0,
            blast_radius_uu: 300.0,
            fuse_time_s: 2.0,
            element: VfxElement::Corrosive,
            delivery: GrenadeDelivery::Homing,
            child_count: 0,
        };
        // Launch along +X while nearest target sits off to the right (+Y).
        pool.throw_grenade([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], spec).expect("homing spawned");
        let targets = [[400.0, 400.0, 100.0], [2000.0, -2000.0, 100.0]];
        for _ in 0..30 {
            let _ = pool.step(1.0 / 60.0, &targets, |_, _| None);
        }
        assert_eq!(pool.len(), 1);
        let g = &pool.active()[0];
        assert!(g.pos[1] > 40.0, "homing grenade should steer toward +Y target, got y={}", g.pos[1]);
        assert!(g.vel[1] > 100.0, "homing velocity should bend toward target, got vy={}", g.vel[1]);
    }

    #[test]
    fn mirv_grenade_spawns_clamped_child_ring_with_045s_fuse_and_06x_damage() {
        let mut pool = GrenadePool::new().with_floor_z(0.0);
        let spec = GrenadeSpec {
            damage: 200.0,
            blast_radius_uu: 360.0,
            fuse_time_s: 0.2,
            element: VfxElement::Fire,
            delivery: GrenadeDelivery::Mirv,
            child_count: 10, // clamped to 6
        };
        pool.throw_grenade([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], spec).expect("mirv spawned");

        // Primary detonation spawns 6 children with 0.45s fuse and 0.6x damage (120.0).
        let primary = pool.step(0.20, &[], |_, _| None);
        assert_eq!(primary.len(), 1);
        assert!(!primary[0].is_child);
        assert!((primary[0].damage - 200.0).abs() < 1e-4);
        assert_eq!(pool.len(), 6, "MIRV child_count=10 must clamp to 6 children");
        let render = pool.active_render_positions();
        assert_eq!(render.len(), 6);
        assert!(render.iter().all(|(_, elem, is_child)| *elem == VfxElement::Fire && *is_child));
        assert!(pool.active().iter().all(|c| (c.fuse_remaining_s - GRENADE_MIRV_CHILD_FUSE_S).abs() < 1e-4));

        // After 0.45s all 6 children detonate with is_child = true and 0.6x damage, spawning no grandchildren.
        let children = pool.step(0.46, &[], |_, _| None);
        assert_eq!(children.len(), 6);
        assert!(children.iter().all(|e| e.is_child && (e.damage - 120.0).abs() < 1e-4));
        assert!(pool.is_empty());

        // Minimum clamp: child_count = 0 clamps to 2 children.
        let mut min_spec = spec;
        min_spec.child_count = 0;
        pool.throw_grenade([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], min_spec);
        let _ = pool.step(0.20, &[], |_, _| None);
        assert_eq!(pool.len(), 2, "MIRV child_count=0 must clamp to 2 children");
    }

    #[test]
    fn grenade_pool_bounds_active_count_and_guards_nan_inf_and_aoe_falloff() {
        let mut pool = GrenadePool::new();
        let spec = GrenadeSpec::default();
        // Rejects non-finite origin/dir or zero dir.
        assert!(pool.throw_grenade([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], spec).is_none());
        assert!(pool.throw_grenade([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], spec).is_none());
        assert!(pool.throw_grenade([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], spec).is_none());

        // Bounded capacity caps at MAX_ACTIVE_GRENADES (24).
        for i in 0..40 {
            pool.throw_grenade([i as f32, 0.0, 80.0], [1.0, 0.0, 0.0], spec);
        }
        assert_eq!(pool.len(), MAX_ACTIVE_GRENADES);

        // Non-finite or non-positive dt is a safe no-op.
        assert!(pool.step(f32::NAN, &[], |_, _| None).is_empty());
        assert!(pool.step(f32::INFINITY, &[], |_, _| None).is_empty());
        assert!(pool.step(-0.1, &[], |_, _| None).is_empty());
        assert!(pool.step(0.0, &[], |_, _| None).is_empty());
        assert_eq!(pool.len(), MAX_ACTIVE_GRENADES);

        // Stock frag has `bDisableRadiusDamageFalloff = true` (`WEAPON_PROJECTILES.md:518,525`):
        // full damage across [0, blast_radius_uu], 0.0 outside or on NaN.
        let det = GrenadeDetonationEvent {
            pos: [100.0, 200.0, 50.0],
            blast_radius_uu: 400.0,
            damage: 200.0,
            element: VfxElement::Slag,
            shake_intensity: 1.0,
            is_child: false,
        };
        assert!((grenade_aoe_damage(&det, [100.0, 200.0, 50.0]) - 200.0).abs() < 1e-4);
        assert!((grenade_aoe_damage(&det, [300.0, 200.0, 50.0]) - 200.0).abs() < 1e-4);
        assert!((grenade_aoe_damage(&det, [500.0, 200.0, 50.0]) - 200.0).abs() < 1e-4);
        assert_eq!(grenade_aoe_damage(&det, [501.0, 200.0, 50.0]), 0.0);
        assert_eq!(grenade_aoe_damage(&det, [f32::NAN, 200.0, 50.0]), 0.0);
    }

    #[test]
    fn standard_and_rubberized_deliveries_bounce_and_detonate_cleanly() {
        // Standard delivery arcs, bounces on floor, arms contact fuse, and detonates.
        let mut std_pool = GrenadePool::new().with_floor_z(0.0);
        let std_spec = GrenadeArchetypeSpec::default().with_delivery(GrenadeDelivery::Standard);
        std_pool
            .throw_archetype([0.0, 0.0, 80.0], [1.0, 0.0, 0.0], std_spec)
            .expect("standard thrown");
        let early = std_pool.step_with_signals(0.8, &[], |_, _| None);
        assert!(early.detonations.is_empty());
        assert_eq!(std_pool.len(), 1);
        assert!(std_pool.active()[0].bounce_count >= 1);
        assert!(std_pool.active()[0].contact_fuse_armed());
        let final_rep = std_pool.step_with_signals(2.0, &[], |_, _| None);
        assert_eq!(final_rep.detonations.len(), 1);

        // Rubberized delivery keeps hopping with high restitution and detonates on target contact.
        let mut rub_pool = GrenadePool::new().with_floor_z(0.0);
        let mut rub_spec = GrenadeArchetypeSpec::default().with_delivery(GrenadeDelivery::Rubberized);
        rub_spec.base.fuse_time_s = 4.0;
        rub_pool
            .throw_archetype([0.0, 0.0, 50.0], [1.0, 0.0, -0.35], rub_spec)
            .expect("rubberized thrown");
        let hop = rub_pool.step_with_signals(0.5, &[], |_, _| None);
        assert!(hop.detonations.is_empty());
        assert_eq!(rub_pool.len(), 1);
        assert!(rub_pool.active()[0].bounce_count >= 1);
        assert!(!rub_pool.active()[0].landed, "rubberized grenade must stay lively across early bounces");

        // Rubberized target contact triggers immediate detonation.
        let mut contact_pool = GrenadePool::new().with_floor_z(0.0);
        contact_pool
            .throw_archetype([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], rub_spec)
            .expect("rubberized thrown");
        let contact = contact_pool.step_with_signals(0.25, &[[200.0, 0.0, 115.0]], |_, _| None);
        assert_eq!(contact.detonations.len(), 1, "rubberized grenade must detonate on target contact");
        assert!(contact_pool.is_empty());
    }

    #[test]
    fn singularity_emits_pull_impulse_before_detonation() {
        let mut pool = GrenadePool::new().with_floor_z(0.0);
        let mut spec = GrenadeArchetypeSpec::default()
            .with_delivery(GrenadeDelivery::Longbow)
            .with_payload(GrenadePayload::Singularity {
                pull_radius_uu: 500.0,
                pull_impulse_uu_s: 800.0,
                pull_lead_time_s: 0.5,
            });
        spec.base.fuse_time_s = 1.0;
        pool.throw_archetype_with_trace([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], spec, |_, _| {
            Some(([400.0, 0.0, 100.0], [-1.0, 0.0, 0.0]))
        })
        .expect("longbow singularity thrown");

        let targets = [[600.0, 0.0, 100.0], [1500.0, 0.0, 100.0], [f32::NAN, 0.0, 0.0]];

        // Step 0.3 s -> fuse at 0.7 s (> 0.5 s lead): no pull, no blast yet.
        let r1 = pool.step_with_signals(0.3, &targets, |_, _| None);
        assert!(r1.singularity_pulls.is_empty());
        assert!(r1.detonations.is_empty());

        // Step 0.3 s -> fuse at 0.4 s (<= 0.5 s lead): emits pull signal for target 0 only, NO blast yet.
        let r2 = pool.step_with_signals(0.3, &targets, |_, _| None);
        assert_eq!(r2.singularity_pulls.len(), 1);
        assert!(r2.detonations.is_empty(), "singularity pull must fire before blast");
        let pull = &r2.singularity_pulls[0];
        assert_eq!(pull.target_impulses.len(), 1);
        assert_eq!(pull.target_impulses[0].target_index, 0);
        assert!(
            pull.target_impulses[0].impulse_uu_s[0] < -200.0,
            "target at x=600 must be pulled toward singularity at x~398: {:?}",
            pull.target_impulses[0].impulse_uu_s
        );

        // Step remaining 0.5 s -> blast detonates once, no duplicate pull signal.
        let r3 = pool.step_with_signals(0.5, &targets, |_, _| None);
        assert!(r3.singularity_pulls.is_empty());
        assert_eq!(r3.detonations.len(), 1);
    }

    #[test]
    fn transfusion_and_elemental_nova_payloads_emit_bounded_signals() {
        let mut pool = GrenadePool::new().with_floor_z(0.0);

        // Transfusion caps orb count at MAX_TRANSFUSION_ORBS.
        let mut trans = GrenadeArchetypeSpec::default()
            .with_delivery(GrenadeDelivery::Longbow)
            .with_payload(GrenadePayload::Transfusion {
                orb_count: 99,
                heal_per_orb: 75.0,
            });
        trans.base.fuse_time_s = 0.2;
        pool.throw_archetype([0.0, 0.0, 80.0], [1.0, 0.0, 0.0], trans);
        let r_trans = pool.step_with_signals(0.25, &[], |_, _| None);
        assert_eq!(r_trans.detonations.len(), 1);
        assert_eq!(r_trans.transfusion_spawns.len(), 1);
        assert_eq!(r_trans.transfusion_spawns[0].orb_count, MAX_TRANSFUSION_ORBS);
        assert!((r_trans.transfusion_spawns[0].heal_per_orb - 75.0).abs() < 1e-4);

        // ElementalNova across all 4 BL2 elements (Fire, Shock, Corrosive, Slag).
        for elem in [
            DamageElement::Fire,
            DamageElement::Shock,
            DamageElement::Corrosive,
            DamageElement::Slag,
        ] {
            let mut nova = GrenadeArchetypeSpec::default()
                .with_delivery(GrenadeDelivery::Longbow)
                .with_payload(GrenadePayload::ElementalNova {
                    element: elem,
                    nova_radius_uu: 450.0,
                    status_dps: 60.0,
                    status_duration_s: 5.0,
                });
            nova.base.fuse_time_s = 0.1;
            pool.throw_archetype([0.0, 0.0, 80.0], [1.0, 0.0, 0.0], nova);
            let r_nova = pool.step_with_signals(0.15, &[], |_, _| None);
            assert_eq!(r_nova.elemental_novas.len(), 1);
            assert_eq!(r_nova.elemental_novas[0].element, elem);
            assert!((r_nova.elemental_novas[0].nova_radius_uu - 450.0).abs() < 1e-4);
            if elem == DamageElement::Slag {
                assert_eq!(r_nova.elemental_novas[0].status_dps, 0.0);
            } else {
                assert!((r_nova.elemental_novas[0].status_dps - 60.0).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn mirv_payload_respects_strict_child_cap_and_distance_falloff_splash() {
        let mut pool = GrenadePool::new().with_floor_z(0.0);
        let mut mirv = GrenadeArchetypeSpec::default()
            .with_delivery(GrenadeDelivery::Longbow)
            .with_payload(GrenadePayload::Mirv { child_count: 50 });
        mirv.base.fuse_time_s = 0.1;

        // Throw 4 MIRVs simultaneously: 4 * 8 = 32 requested children, must cap strictly at MAX_ACTIVE_CHILD_GRENADES (16).
        for i in 0..4 {
            pool.throw_archetype([i as f32 * 50.0, 0.0, 80.0], [1.0, 0.0, 0.0], mirv);
        }
        let rep = pool.step_with_signals(0.15, &[], |_, _| None);
        assert_eq!(rep.detonations.len(), 4);
        assert!(
            pool.active_child_count() <= MAX_ACTIVE_CHILD_GRENADES,
            "active child count {} exceeded cap {}",
            pool.active_child_count(),
            MAX_ACTIVE_CHILD_GRENADES
        );
        assert_eq!(rep.spawned_child_count, MAX_ACTIVE_CHILD_GRENADES);

        // Explicit distance-falloff splash damage: full at center, linearly interpolated to edge_scale at radius, 0 outside.
        let det = GrenadeDetonationEvent {
            pos: [0.0, 0.0, 0.0],
            blast_radius_uu: 400.0,
            damage: 200.0,
            element: VfxElement::Explosive,
            shake_intensity: 1.0,
            is_child: false,
        };
        assert!((grenade_aoe_damage_with_falloff(&det, [0.0, 0.0, 0.0], false, 0.35) - 200.0).abs() < 1e-4);
        let mid = grenade_aoe_damage_with_falloff(&det, [200.0, 0.0, 0.0], false, 0.35);
        assert!((mid - 135.0).abs() < 1e-3, "expected 135.0 midpoint splash, got {mid}");
        let edge = grenade_aoe_damage_with_falloff(&det, [400.0, 0.0, 0.0], false, 0.35);
        assert!((edge - 70.0).abs() < 1e-3, "expected 70.0 edge splash, got {edge}");
        assert_eq!(grenade_aoe_damage_with_falloff(&det, [401.0, 0.0, 0.0], false, 0.35), 0.0);
        assert_eq!(grenade_aoe_damage_with_falloff(&det, [f32::INFINITY, 0.0, 0.0], false, 0.35), 0.0);

        // Rocket splash falloff helper using EXPLOSIVE_FALLOFF bands (0.3 / 0.9 / 0.6).
        assert!((rocket_splash_damage_falloff(300.0, 0.0, 250.0, false, None) - 300.0).abs() < 1e-6);
        assert!((rocket_splash_damage_falloff(300.0, 225.0, 250.0, false, None) - 180.0).abs() < 1e-6);
        assert!((rocket_splash_damage_falloff(300.0, 225.0, 250.0, true, None) - 300.0).abs() < 1e-6);
        assert_eq!(rocket_splash_damage_falloff(300.0, 260.0, 250.0, false, None), 0.0);
        assert_eq!(rocket_splash_damage_falloff(f64::NAN, 10.0, 250.0, false, None), 0.0);
    }

    #[test]
    fn torgue_gyrojet_acceleration_and_splash() {
        // Synthetic Torgue Pistol gyrojet: LightBullet, speed=800 uu/s, AirFriction=-8.0, splash radius=90 uu.
        let mut prof = WeaponFiringProfile::default_hitscan();
        prof.fire_kind = WeaponFireKind::LightBullet;
        prof.speed_uu_s = 800.0;
        prof.air_friction = -8.0;
        prof.element = DamageElement::Explosive;
        prof.impact_splash = Some(SplashSpec {
            radius: 90.0,
            damage_scale: 1.0,
            full_damage: true,
            falloff: EXPLOSIVE_FALLOFF,
            momentum: 1000.0,
            element: DamageElement::Explosive,
        });

        let mut pw = ProjectileWorld::new();
        let cw = CollisionWorld::new(Vec::new());
        let target_pawn = synth_obj_refs(1)[0];
        let targets = [PawnTarget {
            pawn: target_pawn,
            location: [600.0, 0.0, 50.0],
            shape: Shape::Cylinder { radius: 34.0, half_height: 88.0 },
            head_zone_fraction: 0.25,
            head_bone: Some("Head".to_string()),
        }];
        let mut rng = GameRng::from_world_seed(42, ParityMode::Off);
        let mut pat = 0;

        let spawned = pw.spawn_shot(&prof, [0.0, 0.0, 50.0], Rotator::default(), 1, 0.0, 100.0, None, &mut pat, &mut rng, &cw, &targets);
        assert_eq!(spawned.spawned_ids.len(), 1);
        let mut prev_speed = pw.active()[0].vel[0];
        assert!((prev_speed - 800.0).abs() < 1e-6);

        let dt = 1.0 / 60.0;
        let mut saw_direct = false;
        let mut saw_splash = false;
        let mut flight_ticks = 0u32;
        for _ in 0..120 {
            let rep = pw.step(dt, &cw, &targets, &mut rng);
            if !rep.direct_hits.is_empty() || !rep.splash_hits.is_empty() {
                saw_direct = rep.direct_hits.iter().any(|h| h.target == Some(target_pawn));
                saw_splash = rep.splash_hits.iter().any(|h| h.target == target_pawn && (h.damage - 100.0).abs() < 1e-6);
                break;
            }
            let cur_speed = pw.active()[0].vel[0];
            assert!(
                cur_speed > prev_speed * (1.0 + 7.99 * dt),
                "gyrojet speed must accelerate each tick with AirFriction=-8 (prev={prev_speed}, cur={cur_speed})"
            );
            prev_speed = cur_speed;
            flight_ticks += 1;
        }
        assert!(flight_ticks >= 5, "gyrojet should fly multiple ticks before impact");
        assert!(saw_direct, "gyrojet must deliver direct hit on impact");
        assert!(saw_splash, "gyrojet must trigger splash hit on impact");
    }

    #[test]
    fn bouncing_betty_pops_upright_spins_six_pulses_with_elemental_damage_momentum_and_despawns() {
        let mut pool = GrenadePool::new().with_floor_z(0.0);
        let mut spec = GrenadeArchetypeSpec::default()
            .with_delivery(GrenadeDelivery::Longbow)
            .with_payload(GrenadePayload::bouncing_betty_default());
        spec.base.damage = 180.0;
        spec.base.blast_radius_uu = 360.0;
        spec.base.fuse_time_s = 0.5;
        spec.base.element = VfxElement::Corrosive;

        let id = pool
            .throw_archetype_with_trace([0.0, 0.0, 20.0], [1.0, 0.0, 0.0], spec, |_, _| {
                Some(([402.0, 0.0, 20.0], [-1.0, 0.0, 0.0]))
            })
            .expect("bouncing betty thrown");
        assert_eq!(pool.len(), 1);
        assert_eq!(pool.active()[0].id, id);
        assert_eq!(pool.active()[0].archetype(), GrenadeArchetype::BouncingBetty);
        assert!(!pool.active()[0].is_spinning_betty());
        let pre_pop_z = pool.active()[0].pos[2];

        let refs = synth_obj_refs(3);
        let (owner_pawn, near_enemy, far_enemy) = (refs[0], refs[1], refs[2]);
        let pawns = [
            PawnTarget::cylinder(owner_pawn, [420.0, 0.0, 68.0], 20.0, 44.0),
            PawnTarget::cylinder(near_enemy, [520.0, 0.0, 68.0], 20.0, 44.0),
            PawnTarget::cylinder(far_enemy, [1200.0, 0.0, 68.0], 20.0, 44.0),
        ];

        // Before fuse expiry (0.45 s < 0.50 s): still not popped, no pulses or detonations.
        let r_pre = pool.step_with_signals_for_pawns(0.45, &pawns, Some(owner_pawn), |_, _| None);
        assert!(r_pre.detonations.is_empty());
        assert!(r_pre.signals.is_empty());
        assert!(r_pre.bouncing_betty_pulses.is_empty());
        assert!(r_pre.splash_hits.is_empty());
        assert!(!pool.active()[0].is_spinning_betty());

        // Cross fuse expiry (0.05 s -> t = 0.50 s): pops upright by +48 uu and enters spinning phase cleanly.
        let r_pop = pool.step_with_signals_for_pawns(0.05, &pawns, Some(owner_pawn), |_, _| None);
        assert!(r_pop.detonations.is_empty(), "popping upright should start spin phase, not despawn");
        assert_eq!(pool.len(), 1);
        let g = &pool.active()[0];
        assert!(g.is_spinning_betty());
        assert_eq!(g.betty_pulses_remaining(), GRENADE_BOUNCING_BETTY_DEFAULT_PULSES);
        assert!(
            (g.pos[2] - (pre_pop_z + GRENADE_BOUNCING_BETTY_POP_HEIGHT_UU)).abs() < 1e-3,
            "expected +48 uu upright pop, got z={}",
            g.pos[2]
        );
        assert_eq!(g.orientation_rad()[0], 0.0);
        assert_eq!(g.orientation_rad()[2], 0.0);

        // Step at 60 Hz over 2.5 s: verify 6 radial pulses at ~0.4 s cadence = 2.4 s, then clean despawn.
        let dt = 1.0 / 60.0;
        let mut elapsed = 0.0f32;
        let mut pulse_times = Vec::new();
        let mut pulse_yaws = Vec::new();
        let mut total_detonations = 0usize;
        let mut total_pulse_records = 0usize;
        let mut total_splash_hits = 0usize;
        for _ in 0..160 {
            elapsed += dt;
            let rep = pool.step_with_signals_for_pawns(dt, &pawns, Some(owner_pawn), |_, _| None);
            total_detonations += rep.detonations.len();
            total_pulse_records += rep.bouncing_betty_pulses.len();
            total_splash_hits += rep.splash_hits.len();
            for sig in &rep.signals {
                if let GrenadeSignal::BouncingBettyPulse {
                    center_uu,
                    radius_uu,
                    element,
                    damage,
                    spin_yaw_rad,
                } = *sig
                {
                    assert!((center_uu[2] - (pre_pop_z + 48.0)).abs() < 1e-3);
                    assert!((radius_uu - 360.0).abs() < 1e-3);
                    assert_eq!(element, DamageElement::Corrosive);
                    assert!((damage - 180.0).abs() < 1e-3);
                    assert!((0.0..std::f32::consts::TAU).contains(&spin_yaw_rad));
                    pulse_times.push(elapsed);
                    pulse_yaws.push(spin_yaw_rad);
                }
            }
            for rec in &rep.bouncing_betty_pulses {
                assert_eq!(rec.element, DamageElement::Corrosive);
                assert_eq!(rec.target_hits.len(), 1, "only near_enemy is in range (owner excluded)");
                assert_eq!(rec.target_hits[0].target_index, 1);
                assert!((rec.target_hits[0].damage - 180.0).abs() < 1e-3);
                assert!(rec.target_hits[0].momentum_uu_s[0] > 500.0, "radial momentum pushes +X");
            }
            for sh in &rep.splash_hits {
                assert_eq!(sh.target, near_enemy);
                assert_eq!(sh.element, DamageElement::Corrosive);
                assert!((sh.damage - 180.0).abs() < 1e-3);
                assert!(sh.momentum[0] > 500.0);
                assert!(sh.status.is_some());
            }
        }
        assert_eq!(pulse_times.len(), 6, "Bouncing Betty must emit exactly 6 radial pulses");
        assert_eq!(total_detonations, 6);
        assert_eq!(total_pulse_records, 6);
        assert_eq!(total_splash_hits, 6);
        assert!(pool.is_empty(), "Bouncing Betty must despawn cleanly after final pulse");
        for i in 0..6 {
            let expected_t = (i as f32 + 1.0) * GRENADE_BOUNCING_BETTY_PULSE_INTERVAL_S;
            assert!(
                (pulse_times[i] - expected_t).abs() <= dt + 1e-3,
                "pulse {i} fired at {} instead of ~{expected_t}",
                pulse_times[i]
            );
        }
        // All 6 pulses occur at distinct spin yaw orientations.
        for i in 0..pulse_yaws.len() {
            for j in (i + 1)..pulse_yaws.len() {
                assert!(
                    (pulse_yaws[i] - pulse_yaws[j]).abs() > 0.05,
                    "pulses {i} and {j} should have distinct spin yaws"
                );
            }
        }

        // Ceiling clamp during pop + coarse single dt=3.0 step emits all 6 pulses and despawns cleanly.
        let mut coarse_pool = GrenadePool::new();
        spec.base.fuse_time_s = 0.2;
        coarse_pool.throw_archetype_with_trace([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], spec, |_, _| {
            Some(([100.0, 0.0, 10.0], [0.0, 0.0, 1.0]))
        });
        let ceiling_z = 34.0;
        let coarse_rep = coarse_pool.step_with_signals(3.0, &[], |from, to| {
            if to[2] > ceiling_z && from[2] < ceiling_z {
                Some(([from[0], from[1], ceiling_z], [0.0, 0.0, -1.0]))
            } else {
                None
            }
        });
        assert_eq!(coarse_rep.bouncing_betty_pulses.len(), 6);
        assert!(coarse_rep.bouncing_betty_pulses[0].center_uu[2] <= ceiling_z);
        assert!(coarse_pool.is_empty());

        // Sanitization clamps invalid BouncingBetty fields cleanly.
        let dirty = GrenadePayload::BouncingBetty {
            pulse_count: 0,
            pulse_interval_s: f32::NAN,
            pop_height_uu: -10.0,
            pulse_radius_uu: f32::INFINITY,
            pulse_momentum_uu_s: f32::NAN,
        }
        .sanitized();
        assert_eq!(
            dirty,
            GrenadePayload::BouncingBetty {
                pulse_count: 1,
                pulse_interval_s: GRENADE_BOUNCING_BETTY_PULSE_INTERVAL_S,
                pop_height_uu: GRENADE_BOUNCING_BETTY_POP_HEIGHT_UU,
                pulse_radius_uu: GRENADE_BOUNCING_BETTY_DEFAULT_RADIUS_UU,
                pulse_momentum_uu_s: GRENADE_BOUNCING_BETTY_DEFAULT_MOMENTUM_UU_S,
            }
        );
    }

    #[test]
    fn grenade_archetype_from_mod_name_or_hint_classifies_all_archetypes_and_deliveries() {
        // Bouncing Betty variants (never aliased to MIRV!).
        for name in [
            "Bouncing Betty",
            "Lobbed Bouncing Bonny",
            "Longbow Bouncing",
            "Grenade_BouncingBetty",
            "Betty",
            "BONNY",
        ] {
            assert_eq!(
                GrenadeArchetype::from_mod_name_or_hint(name),
                GrenadeArchetype::BouncingBetty,
                "failed to classify {name} as BouncingBetty"
            );
        }

        // Singularity / Quasar.
        for name in ["Lobbed Singularity", "Longbow Quasar", "Homing Singularity"] {
            assert_eq!(
                GrenadeArchetype::from_mod_name_or_hint(name),
                GrenadeArchetype::Singularity,
                "failed to classify {name} as Singularity"
            );
        }

        // Transfusion / Leech.
        for name in ["Homing Transfusion", "Sticky Homing Leech", "Lobbed Leech"] {
            assert_eq!(
                GrenadeArchetype::from_mod_name_or_hint(name),
                GrenadeArchetype::Transfusion,
                "failed to classify {name} as Transfusion"
            );
        }

        // MIRV / Bonus Package / Cluster.
        for name in ["Lobbed MIRV", "Homing Bonus Package", "Cluster Grenade", "Payload_Bonus_Package"] {
            assert_eq!(
                GrenadeArchetype::from_mod_name_or_hint(name),
                GrenadeArchetype::Mirv,
                "failed to classify {name} as Mirv"
            );
        }

        // Nova / AoE / Tesla / Cloud / Storm Front.
        for name in [
            "Fire Nova",
            "AoE Grenade",
            "Area of Effect",
            "Lobbed Tesla",
            "Corrosive Cloud",
            "Longbow Storm Front",
            "GD_GrenadeMods.Payload.Payload_AreaEffect",
        ] {
            assert_eq!(
                GrenadeArchetype::from_mod_name_or_hint(name),
                GrenadeArchetype::AreaOfEffect,
                "failed to classify {name} as AreaOfEffect"
            );
            assert_eq!(GrenadeArchetype::from_mod_name_or_hint(name), GrenadeArchetype::NOVA);
        }

        // Default -> Standard.
        for name in ["", "   ", "Standard Frag", "Rubberized Explosive", "Lobbed Grenade"] {
            assert_eq!(
                GrenadeArchetype::from_mod_name_or_hint(name),
                GrenadeArchetype::Standard,
                "failed to classify {name} as Standard"
            );
        }

        // Delivery parsing never aliases Bouncing Betty to Mirv.
        assert_eq!(GrenadeDelivery::from_mod_name_or_hint("Bouncing Betty"), GrenadeDelivery::Lobbed);
        assert_eq!(GrenadeDelivery::from_mod_name_or_hint("Longbow Bouncing Betty"), GrenadeDelivery::Longbow);
        assert_eq!(GrenadeDelivery::from_mod_name_or_hint("Homing Transfusion"), GrenadeDelivery::Homing);
        assert_eq!(GrenadeDelivery::from_mod_name_or_hint("Rubberized Quasar"), GrenadeDelivery::Rubberized);

        // `from_mod_name_and_spec` clears legacy Mirv delivery aliasing on Bouncing Betty and maps Storm Front to Shock Nova.
        let mut legacy_betty = GrenadeSpec::default();
        legacy_betty.delivery = GrenadeDelivery::Mirv;
        let built_betty = GrenadeArchetypeSpec::from_mod_name_and_spec("Bouncing Betty", legacy_betty);
        assert_eq!(built_betty.base.delivery, GrenadeDelivery::Lobbed);
        assert!(matches!(built_betty.payload, GrenadePayload::BouncingBetty { .. }));

        let storm = GrenadeArchetypeSpec::from_mod_name_and_spec("Longbow Storm Front", GrenadeSpec::default());
        assert_eq!(storm.base.delivery, GrenadeDelivery::Longbow);
        assert_eq!(storm.base.element, VfxElement::Shock);
        assert!(matches!(
            storm.payload,
            GrenadePayload::ElementalNova { element: DamageElement::Shock, .. }
        ));

        // `throw_mod_with_trace` spawns the classified archetype end to end.
        let mut pool = GrenadePool::new();
        pool.throw_mod_with_trace(
            [0.0, 0.0, 50.0],
            [1.0, 0.0, 0.0],
            "Longbow Bouncing Bonny",
            GrenadeSpec::default(),
            |_, _| Some(([300.0, 0.0, 50.0], [-1.0, 0.0, 0.0])),
        )
        .expect("mod grenade thrown");
        assert_eq!(pool.active()[0].archetype(), GrenadeArchetype::BouncingBetty);
        assert_eq!(pool.active()[0].spec.delivery, GrenadeDelivery::Longbow);
    }

    #[test]
    fn step_with_signals_emits_singularity_065s_lead_transfusion_trail_and_nova_burst() {
        // 1. Default Singularity emits `GrenadeSignal::SingularityPull` ~0.65 s before detonation.
        assert!((GRENADE_SINGULARITY_DEFAULT_LEAD_S - 0.65).abs() < 1e-6);
        let mut pool = GrenadePool::new().with_floor_z(0.0);
        let mut sing = GrenadeArchetypeSpec::default()
            .with_delivery(GrenadeDelivery::Longbow)
            .with_payload(GrenadePayload::singularity_default());
        sing.base.fuse_time_s = 1.5;
        pool.throw_archetype_with_trace([0.0, 0.0, 80.0], [1.0, 0.0, 0.0], sing, |_, _| {
            Some(([302.0, 0.0, 80.0], [-1.0, 0.0, 0.0]))
        })
        .expect("singularity thrown");

        let enemies = [[450.0, 0.0, 80.0]];
        // After 0.80 s -> 0.70 s remaining (> 0.65 s lead): no pull signal yet.
        let s1 = pool.step_with_signals(0.80, &enemies, |_, _| None);
        assert!(s1.signals.is_empty());
        assert!(s1.detonations.is_empty());

        // Next 0.10 s -> 0.60 s remaining (<= 0.65 s lead): emits `SingularityPull` before detonation!
        let s2 = pool.step_with_signals(0.10, &enemies, |_, _| None);
        assert!(s2.detonations.is_empty(), "SingularityPull must fire ~0.65 s before blast");
        assert_eq!(s2.signals.len(), 1);
        match s2.signals[0] {
            GrenadeSignal::SingularityPull {
                center_uu,
                radius_uu,
                pull_strength,
            } => {
                assert!((center_uu[0] - 300.0).abs() < 1e-2);
                assert!((radius_uu - GRENADE_SINGULARITY_DEFAULT_RADIUS_UU).abs() < 1e-3);
                assert!((pull_strength - GRENADE_SINGULARITY_DEFAULT_IMPULSE_UU_S).abs() < 1e-3);
            }
            other => panic!("expected SingularityPull signal, got {other:?}"),
        }

        // Remaining 0.65 s -> detonation occurs cleanly with no duplicate pull signal.
        let s3 = pool.step_with_signals(0.65, &enemies, |_, _| None);
        assert_eq!(s3.detonations.len(), 1);
        assert!(s3.signals.is_empty());

        // 2. Transfusion emits `GrenadeSignal::TransfusionTrail` with total heal and child_count.
        let mut trans = GrenadeArchetypeSpec::default()
            .with_delivery(GrenadeDelivery::Longbow)
            .with_payload(GrenadePayload::Transfusion {
                orb_count: 5,
                heal_per_orb: 40.0,
            });
        trans.base.fuse_time_s = 0.2;
        pool.throw_archetype_with_trace([0.0, 0.0, 60.0], [1.0, 0.0, 0.0], trans, |_, _| {
            Some(([202.0, 0.0, 60.0], [-1.0, 0.0, 0.0]))
        })
        .expect("transfusion thrown");
        let rt = pool.step_with_signals(0.25, &enemies, |_, _| None);
        assert_eq!(rt.detonations.len(), 1);
        assert_eq!(rt.signals.len(), 1);
        assert_eq!(
            rt.signals[0],
            GrenadeSignal::TransfusionTrail {
                origin_uu: [200.0, 0.0, 60.0],
                heal_amount: 200.0,
                child_count: 5,
            }
        );

        // 3. ElementalNova emits `GrenadeSignal::NovaBurst`.
        let mut nova = GrenadeArchetypeSpec::default()
            .with_delivery(GrenadeDelivery::Longbow)
            .with_payload(GrenadePayload::ElementalNova {
                element: DamageElement::Shock,
                nova_radius_uu: 480.0,
                status_dps: 70.0,
                status_duration_s: 2.0,
            });
        nova.base.damage = 310.0;
        nova.base.fuse_time_s = 0.15;
        pool.throw_archetype_with_trace([0.0, 0.0, 60.0], [1.0, 0.0, 0.0], nova, |_, _| {
            Some(([152.0, 0.0, 60.0], [-1.0, 0.0, 0.0]))
        })
        .expect("nova thrown");
        let rn = pool.step_with_signals(0.20, &[], |_, _| None);
        assert_eq!(rn.detonations.len(), 1);
        assert_eq!(rn.signals.len(), 1);
        assert_eq!(
            rn.signals[0],
            GrenadeSignal::NovaBurst {
                center_uu: [150.0, 0.0, 60.0],
                radius_uu: 480.0,
                element: DamageElement::Shock,
                damage: 310.0,
            }
        );
    }

    #[test]
    fn active_grenade_visuals_reports_tumbling_orientation_archetype_and_spinning_betty() {
        let mut pool = GrenadePool::new().with_floor_z(-1000.0);

        // 1. Lobbed Standard grenade tumbles through air.
        let std_id = pool
            .throw_grenade([0.0, 0.0, 120.0], [1.0, 0.5, 0.0], GrenadeSpec::default())
            .expect("standard thrown");

        // 2. Longbow Bouncing Betty deploys upright and spins.
        let mut betty_spec = GrenadeArchetypeSpec::default()
            .with_delivery(GrenadeDelivery::Longbow)
            .with_payload(GrenadePayload::bouncing_betty_default());
        betty_spec.base.fuse_time_s = 0.1;
        let betty_id = pool
            .throw_archetype_with_trace([0.0, 0.0, 50.0], [1.0, 0.0, 0.0], betty_spec, |_, _| {
                Some(([250.0, 0.0, 50.0], [-1.0, 0.0, 0.0]))
            })
            .expect("betty thrown");

        // 3. Legacy `GrenadeDelivery::Mirv` reports `GrenadeArchetype::Mirv`.
        let mut mirv_spec = GrenadeSpec::default();
        mirv_spec.delivery = GrenadeDelivery::Mirv;
        mirv_spec.fuse_time_s = 2.0;
        let mirv_id = pool
            .throw_grenade([0.0, 0.0, 120.0], [0.0, 1.0, 0.0], mirv_spec)
            .expect("mirv thrown");

        let v0 = pool.active_grenade_visuals();
        assert_eq!(v0.len(), 3);
        let std_v0 = v0.iter().find(|v| v.id == std_id).unwrap();
        assert_eq!(std_v0.archetype, GrenadeArchetype::Standard);
        assert!(!std_v0.is_spinning_betty);
        let mirv_v0 = v0.iter().find(|v| v.id == mirv_id).unwrap();
        assert_eq!(mirv_v0.archetype, GrenadeArchetype::Mirv);

        // Step 0.15 s -> Standard tumbles, Bouncing Betty pops upright and starts spinning.
        let _ = pool.step_with_signals(0.15, &[], |_, _| None);
        let v1 = pool.active_grenade_visuals();
        let std_v1 = v1.iter().find(|v| v.id == std_id).unwrap();
        assert!(std_v1.orientation_rad[0] > 0.1, "flying grenade must tumble in pitch");
        assert!(std_v1.orientation_rad[2] > 0.1, "flying grenade must tumble in roll");
        assert!(std_v1.age_s >= 0.14);

        let betty_v1 = v1.iter().find(|v| v.id == betty_id).unwrap();
        assert_eq!(betty_v1.archetype, GrenadeArchetype::BouncingBetty);
        assert!(betty_v1.is_spinning_betty);
        assert_eq!(betty_v1.orientation_rad[0], 0.0);
        assert_eq!(betty_v1.orientation_rad[2], 0.0);
        assert!((betty_v1.pos_uu[2] - 98.0).abs() < 1e-2, "betty should sit at 50 + 48 = 98 uu");

        // Another 0.05 s -> spinning Betty yaw advances cleanly.
        let _ = pool.step_with_signals(0.05, &[], |_, _| None);
        let v2 = pool.active_grenade_visuals();
        let betty_v2 = v2.iter().find(|v| v.id == betty_id).unwrap();
        assert!(betty_v2.is_spinning_betty);
        assert!(
            (betty_v2.orientation_rad[1] - betty_v1.orientation_rad[1]).abs() > 0.2,
            "spinning Bouncing Betty yaw must advance each tick"
        );
    }

    #[test]
    fn anatomical_crit_spheres_hit_detection_and_head_zone_fallback() {
        let refs = synth_obj_refs(3);
        let (loader_pawn, bullymong_pawn, bandit_pawn) = (refs[0], refs[1], refs[2]);
        let empty = CollisionWorld::new(Vec::new());

        // 1. Loader with interior central red eye + two protruding shoulder joint weakpoints.
        let loader = PawnCritTarget::from_target(
            PawnTarget::cylinder(loader_pawn, [500.0, 0.0, 50.0], 34.0, 80.0)
                .with_head_zone(0.25, Some("Eye".to_string())),
        )
        .with_crit_spheres(vec![
            ([500.0, 0.0, 60.0], 12.0),   // central eye (interior to cylinder)
            ([500.0, 44.0, 95.0], 12.0),  // left shoulder joint (protrudes past r=34)
            ([500.0, -44.0, 95.0], 12.0), // right shoulder joint (protrudes past r=34)
        ]);
        let loader_targets = [loader.clone()];

        // Center eye shot -> CRIT even though outer cylinder surface is at x = 466.
        let eye_hit = trace_against_targets(
            &empty,
            &loader_targets,
            [0.0, 0.0, 60.0],
            [1.0, 0.0, 0.0],
            1000.0,
            0.0,
            None,
        );
        match eye_hit {
            Some(TraceTarget::Pawn(ph)) => {
                assert_eq!(ph.pawn, loader_pawn);
                assert!(ph.is_crit, "Loader eye crit sphere must register crit");
                assert_eq!(ph.bone_name.as_deref(), Some("Eye"));
                assert!((ph.distance - 488.0).abs() < 1e-3);
            }
            other => panic!("expected Loader eye crit hit, got {other:?}"),
        }

        // Protruding shoulder joint shot at y=44 (outside cylinder radius 34) -> CRIT!
        let shoulder_hit = trace_against_targets(
            &empty,
            &loader_targets,
            [0.0, 44.0, 95.0],
            [1.0, 0.0, 0.0],
            1000.0,
            0.0,
            None,
        );
        match shoulder_hit {
            Some(TraceTarget::Pawn(ph)) => {
                assert_eq!(ph.pawn, loader_pawn);
                assert!(ph.is_crit, "Loader shoulder joint crit sphere must register crit");
            }
            other => panic!("expected Loader shoulder crit hit, got {other:?}"),
        }

        // Top-of-chassis shot at z=120 (inside old top-25% head_zone_fraction, but outside all crit_spheres) -> body hit (NOT crit!).
        let chassis_hit = trace_against_targets(
            &empty,
            &loader_targets,
            [0.0, 0.0, 120.0],
            [1.0, 0.0, 0.0],
            1000.0,
            0.0,
            None,
        );
        match chassis_hit {
            Some(TraceTarget::Pawn(ph)) => {
                assert_eq!(ph.pawn, loader_pawn);
                assert!(!ph.is_crit, "chassis outside anatomical crit_spheres must not crit");
                assert!(ph.bone_name.is_none());
            }
            other => panic!("expected Loader chassis body hit, got {other:?}"),
        }

        // Wall brush in front of Loader eye blocks the crit sphere cleanly.
        let walled = CollisionWorld::new(vec![wall_brush_at_x(300.0, 1)]);
        let blocked = trace_against_targets(
            &walled,
            &loader_targets,
            [0.0, 0.0, 60.0],
            [1.0, 0.0, 0.0],
            1000.0,
            0.0,
            None,
        );
        assert!(matches!(blocked, Some(TraceTarget::World(_))), "wall must occlude crit sphere");

        // 2. Flying `LightBullet` projectile hitting Bullymong face sphere via `ProjectileWorld::spawn_shot_with_crit` + `step_with_crit`.
        let bullymong = PawnCritTarget::from_target(
            PawnTarget::cylinder(bullymong_pawn, [400.0, 0.0, 60.0], 38.0, 75.0)
                .with_head_zone(0.25, Some("Face".to_string())),
        )
        .with_crit_spheres(vec![([368.0, 0.0, 82.0], 16.0)]);
        let bully_targets = [bullymong];

        let mut pw = ProjectileWorld::new();
        let mut rng = GameRng::from_world_seed(11, ParityMode::Off);
        let mut pat = 0;
        let mut prof = WeaponFiringProfile::default_hitscan();
        prof.fire_kind = WeaponFireKind::LightBullet;
        prof.speed_uu_s = 12_000.0;

        pw.spawn_shot_with_crit(
            &prof,
            [0.0, 0.0, 82.0],
            Rotator::default(),
            1,
            0.0,
            100.0,
            None,
            &mut pat,
            &mut rng,
            &empty,
            &bully_targets,
        );
        let step_face = pw.step_with_crit(0.05, &empty, &bully_targets, &mut rng);
        assert_eq!(step_face.direct_hits.len(), 1);
        assert!(step_face.direct_hits[0].is_crit, "flying bullet hitting Bullymong face must crit");
        assert_eq!(step_face.direct_hits[0].bone_name.as_deref(), Some("Face"));

        // Lower torso flying bullet misses face sphere -> body hit, non-crit.
        pw.spawn_shot_with_crit(
            &prof,
            [0.0, 0.0, 30.0],
            Rotator::default(),
            1,
            0.0,
            100.0,
            None,
            &mut pat,
            &mut rng,
            &empty,
            &bully_targets,
        );
        let step_torso = pw.step_with_crit(0.05, &empty, &bully_targets, &mut rng);
        assert_eq!(step_torso.direct_hits.len(), 1);
        assert!(!step_torso.direct_hits[0].is_crit, "torso hit below Bullymong face must not crit");

        // 3. Empty `crit_spheres` falls back cleanly to `head_zone_fraction` (top 25% crits, mid-torso does not).
        let bandit = PawnCritTarget::from_target(PawnTarget::cylinder(bandit_pawn, [300.0, 0.0, 50.0], 24.0, 80.0));
        assert!(bandit.crit_spheres.is_empty());
        let bandit_targets = [bandit];

        let bandit_head = trace_against_targets(
            &empty,
            &bandit_targets,
            [0.0, 0.0, 120.0],
            [1.0, 0.0, 0.0],
            1000.0,
            0.0,
            None,
        );
        assert!(matches!(bandit_head, Some(TraceTarget::Pawn(ph)) if ph.is_crit));

        let bandit_chest = trace_against_targets(
            &empty,
            &bandit_targets,
            [0.0, 0.0, 50.0],
            [1.0, 0.0, 0.0],
            1000.0,
            0.0,
            None,
        );
        assert!(matches!(bandit_chest, Some(TraceTarget::Pawn(ph)) if !ph.is_crit));

        // 4. NaN / non-positive radius spheres are safely ignored without false crits or NaN hits.
        assert!(
            ray_intersect_crit_spheres(
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                1000.0,
                &[([f32::NAN, 0.0, 0.0], 20.0), ([100.0, 0.0, 0.0], -5.0), ([100.0, 0.0, 0.0], 0.0)],
                0.0,
            )
            .is_none()
        );
    }

    #[test]
    fn p5_10_rocket_splash_self_damage_knockback_and_tediore_half_self_scale() {
        let refs = synth_obj_refs(2);
        let (owner, enemy) = (refs[0], refs[1]);
        let wall = CollisionWorld::new(vec![wall_brush_at_x(100.0, 1)]);
        // Owner stands 50 uu from wall (at x=50), enemy also 50 uu from wall impact along +Y (at x=100, y=50).
        let targets = [
            PawnTarget::cylinder(owner, [50.0, 0.0, 60.0], 30.0, 60.0),
            PawnTarget::cylinder(enemy, [100.0, 50.0, 60.0], 30.0, 60.0),
        ];

        let mut rocket_prof = WeaponFiringProfile::default_hitscan();
        rocket_prof.fire_kind = WeaponFireKind::RocketProjectile;
        rocket_prof.speed_uu_s = COOKED_BANDIT_MALIWAN_ROCKET_SPEED_UU_S;
        rocket_prof.gravity_scale = 0.0;
        rocket_prof.element = DamageElement::Explosive;
        rocket_prof.impact_splash = Some(SplashSpec {
            radius: 300.0,
            damage_scale: 1.0,
            full_damage: false,
            falloff: EXPLOSIVE_FALLOFF,
            momentum: COOKED_ROCKET_SPLASH_MOMENTUM,
            element: DamageElement::Explosive,
        });

        // 1. Default `ProjectileWorld::new()` preserves legacy owner exclusion.
        let mut pw_legacy = ProjectileWorld::new();
        assert!(!pw_legacy.allow_instigator_self_damage());
        let mut rng = GameRng::from_world_seed(51010, ParityMode::Off);
        let mut pat = 0;
        pw_legacy.spawn_shot(
            &rocket_prof,
            [60.0, 0.0, 60.0],
            Rotator::default(),
            1,
            0.0,
            500.0,
            Some(owner),
            &mut pat,
            &mut rng,
            &wall,
            &targets,
        );
        let rep_legacy = pw_legacy.step(0.05, &wall, &targets, &mut rng);
        assert!(
            rep_legacy.splash_hits.iter().all(|h| h.target != owner),
            "default ProjectileWorld must keep owner excluded"
        );

        // 2. With `allow_instigator_self_damage(true)` (`WillowProjectile.bCauseRadiusDamageToInstigator`),
        // rocket damages owner at `DEFAULT_ROCKET_SELF_DAMAGE_SCALE = 1.0` and imparts full radial knockback.
        let mut pw_self = ProjectileWorld::new().with_instigator_self_damage(true);
        pw_self.spawn_shot(
            &rocket_prof,
            [60.0, 0.0, 60.0],
            Rotator::default(),
            1,
            0.0,
            500.0,
            Some(owner),
            &mut pat,
            &mut rng,
            &wall,
            &targets,
        );
        let rep_self = pw_self.step(0.05, &wall, &targets, &mut rng);
        let owner_hit = rep_self
            .splash_hits
            .iter()
            .find(|h| h.target == owner)
            .expect("rocket must self-damage owner when enabled");
        let enemy_hit = rep_self
            .splash_hits
            .iter()
            .find(|h| h.target == enemy)
            .expect("rocket must also damage enemy");
        // Both are 50 uu from impact (inside 0.3 * 300 = 90 uu max-damage core) -> scale = 1.0.
        assert!((owner_hit.damage - 500.0).abs() < 1e-6);
        assert!((enemy_hit.damage - 500.0).abs() < 1e-6);
        // Owner knockback points away from wall along -X with full COOKED_ROCKET_SPLASH_MOMENTUM (10,000).
        assert!(owner_hit.momentum[0] < -9_999.0, "expected -X knockback, got {:?}", owner_hit.momentum);

        // Rocket-jump impulse helper (`Pawn.TakeDamage`: momentum / mass = 10,000 / 100 = 100 uu/s upward).
        let rj = rocket_jump_velocity_impulse(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 60.0],
            &rocket_prof.impact_splash.unwrap(),
            100.0,
        );
        assert!((rj[2] - 100.0).abs() < 1e-6 && rj[0].abs() < 1e-9 && rj[1].abs() < 1e-9);

        // 3. Tediore reload throw self-damage uses `DEFAULT_TEDIORE_SELF_DAMAGE_SCALE = 0.5` (`Startup.upk`),
        // so owner takes 50% of enemy splash damage at identical distance!
        let tediore_spec = TedioreThrowSpec {
            enabled: true,
            speed: 2_700.0,
            gravity_scale: 0.0,
            splash_radius: 160.0,
            direct_fraction: 0.5,
            splash_fraction: 0.5,
            upward_velocity_bonus: 0.0,
            full_damage: true,
        };
        let tid = pw_self
            .spawn_tediore_throw(
                &tediore_spec,
                [60.0, 0.0, 60.0],
                [1.0, 0.0, 0.0],
                100.0,
                4,
                DamageElement::Explosive,
                None,
                Some(owner),
            )
            .expect("tediore throw spawns");
        let rep_ted = pw_self.step(0.05, &wall, &targets, &mut rng);
        let ted_owner = rep_ted.splash_hits.iter().find(|h| h.target == owner).expect("tediore self-splash");
        let ted_enemy = rep_ted.splash_hits.iter().find(|h| h.target == enemy).expect("tediore enemy splash");
        // Total = 400 -> 50% splash = 200 -> enemy takes 200, owner takes 200 * 0.5 = 100.
        assert!((ted_enemy.damage - 200.0).abs() < 1e-6, "enemy expected 200, got {}", ted_enemy.damage);
        assert!((ted_owner.damage - 100.0).abs() < 1e-6, "owner expected 100 (0.5x), got {}", ted_owner.damage);
        assert_eq!(ted_owner.projectile_id, tid);

        // Per-projectile override: Gunerang `0.2` self-damage scale & `cause_self_damage = false`.
        let tid2 = pw_self
            .spawn_tediore_throw(
                &tediore_spec,
                [60.0, 0.0, 60.0],
                [1.0, 0.0, 0.0],
                100.0,
                4,
                DamageElement::Explosive,
                None,
                Some(owner),
            )
            .unwrap();
        assert!(pw_self.set_projectile_self_damage(tid2, true, 0.2));
        let rep_gunerang = pw_self.step(0.05, &wall, &targets, &mut rng);
        let gunerang_owner = rep_gunerang.splash_hits.iter().find(|h| h.target == owner).unwrap();
        assert!((gunerang_owner.damage - 40.0).abs() < 1e-6, "Gunerang 0.2x self-damage expected 40");
    }

    #[test]
    fn p5_10_torgue_gyrojets_rocket_accel_and_cylinder_adjusted_splash() {
        let empty = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(51011, ParityMode::Off);
        let mut pat = 0;

        // 1. All 3 Torgue gyrojet families (`WEAPON_PROJECTILES.md:59` live AR/SG + cooked `Startup.upk` Pistol):
        // vel *= (1 - AirFriction * dt), zero gravity drop.
        let cases = [
            ("AR", COOKED_TORGUE_AR_GYROJET_SPEED_UU_S, COOKED_TORGUE_AR_AIR_FRICTION),
            ("Pistol", COOKED_TORGUE_PISTOL_GYROJET_SPEED_UU_S, COOKED_TORGUE_PISTOL_AIR_FRICTION),
            ("Shotgun", COOKED_TORGUE_SHOTGUN_GYROJET_SPEED_UU_S, COOKED_TORGUE_SHOTGUN_AIR_FRICTION),
        ];
        for (label, speed, air_friction) in cases {
            let mut prof = WeaponFiringProfile::default_hitscan();
            prof.fire_kind = WeaponFireKind::LightBullet;
            prof.speed_uu_s = speed;
            prof.air_friction = air_friction;
            prof.gravity_scale = 0.0;
            let mut pw = ProjectileWorld::new();
            let id = pw
                .spawn_shot(&prof, [0.0, 0.0, 100.0], Rotator::default(), 1, 0.0, 50.0, None, &mut pat, &mut rng, &empty, &[])
                .spawned_ids[0];
            let dt = 0.02;
            pw.step(dt, &empty, &[], &mut rng);
            let p = pw.active().iter().find(|p| p.id == id).unwrap();
            let expected_vx = speed * (1.0 - air_friction * dt);
            assert!(
                (p.vel[0] - expected_vx).abs() < 1e-6 && (p.pos[2] - 100.0).abs() < 1e-9,
                "Torgue {label} expected vx={expected_vx}, got {:?} at z={}",
                p.vel,
                p.pos[2]
            );
        }

        // 2. `WillowProjectile.SetVelocityAndAcceleration` (`AccelRate` along launch velocity, flat `PHYS_Projectile`).
        let (vel, accel) = rocket_launch_velocity_and_accel([1.0, 0.0, 0.0], 2_000.0, 0.0, 4_000.0).unwrap();
        assert!((vel[0] - 2_000.0).abs() < 1e-9 && (accel[0] - 4_000.0).abs() < 1e-9);
        let mut r_prof = WeaponFiringProfile::default_hitscan();
        r_prof.fire_kind = WeaponFireKind::RocketProjectile;
        r_prof.speed_uu_s = COOKED_TORGUE_ROCKET_SPEED_UU_S;
        r_prof.gravity_scale = 0.0;
        let mut pw = ProjectileWorld::new();
        let rid = pw
            .spawn_shot(&r_prof, [0.0, 0.0, 100.0], Rotator::default(), 1, 0.0, 100.0, None, &mut pat, &mut rng, &empty, &[])
            .spawned_ids[0];
        assert!(pw.set_projectile_forward_accel_rate(rid, 2_000.0));
        pw.step(0.1, &empty, &[], &mut rng);
        let r = pw.active().iter().find(|p| p.id == rid).unwrap();
        assert!((r.vel[0] - (COOKED_TORGUE_ROCKET_SPEED_UU_S + 200.0)).abs() < 1e-6);
        assert!((r.pos[2] - 100.0).abs() < 1e-9, "PHYS_Projectile rocket must not fall");

        // 3. `Engine.Actor.TakeRadiusDamage` cylinder-adjusted splash (`WEAPON_PROJECTILES.md:526`:
        // 500 uu blast reaches pawn with 42 uu cylinder at 523 uu center distance -> adj = 481 <= 500).
        let center_only = radius_damage_scale(523.0, 500.0, &EXPLOSIVE_FALLOFF, true);
        let cyl_adj = radius_damage_scale_to_cylinder(523.0, 42.0, 500.0, &EXPLOSIVE_FALLOFF, true);
        assert_eq!(center_only, 0.0);
        assert!((cyl_adj - 1.0).abs() < 1e-9, "cylinder-edge hit at 523 - 42 = 481 <= 500 must register");
    }

    #[test]
    fn p5_10_slag_splash_has_no_status_chance_falloff_while_fire_falls_off() {
        let wall = CollisionWorld::new(vec![wall_brush_at_x(100.0, 1)]);
        let enemy = synth_obj_refs(1)[0];
        // Enemy is 180 uu from wall impact along +Y with 20 uu cylinder radius; blast radius = 200 uu.
        // Fire status_radius_scale = 1 - (180 - 20) / 200 = 0.20; Slag (`bNoStatusEffectChanceFalloff = True`) = 1.0.
        let targets = [PawnTarget::cylinder(enemy, [100.0, 180.0, 60.0], 20.0, 60.0)];

        let run_elem = |elem: DamageElement| {
            let mut prof = WeaponFiringProfile::default_hitscan();
            prof.fire_kind = WeaponFireKind::RocketProjectile;
            prof.speed_uu_s = 3_000.0;
            prof.element = elem;
            prof.status = Some(StatusEffectSpec {
                element: elem,
                dps: if elem == DamageElement::Slag { 0.0 } else { 20.0 },
                duration_s: if elem == DamageElement::Slag { 8.0 } else { 5.0 },
                base_chance: 0.40,
            });
            prof.impact_splash = Some(SplashSpec {
                radius: 200.0,
                damage_scale: 1.0,
                full_damage: true,
                falloff: EXPLOSIVE_FALLOFF,
                momentum: 0.0,
                element: elem,
            });
            let mut pw = ProjectileWorld::new();
            let mut rng = GameRng::from_world_seed(51012, ParityMode::Off);
            let mut pat = 0;
            pw.spawn_shot(&prof, [60.0, 0.0, 60.0], Rotator::default(), 1, 0.0, 100.0, None, &mut pat, &mut rng, &wall, &targets);
            let rep = pw.step(0.05, &wall, &targets, &mut rng);
            assert_eq!(rep.splash_hits.len(), 1);
            rep.splash_hits[0].status_radius_scale
        };

        let fire_scale = run_elem(DamageElement::Fire);
        let slag_scale = run_elem(DamageElement::Slag);
        assert!((fire_scale - 0.20).abs() < 1e-6, "Fire splash status scale expected 0.20, got {fire_scale}");
        assert!((slag_scale - 1.0).abs() < 1e-9, "Slag splash must ignore status chance falloff, got {slag_scale}");
    }

    #[test]
    fn p5_10_grenade_throw_timer_contact_vs_spawn_fuse_and_self_damage() {
        // 1. Live-confirmed grenade release delay (`0.52 s`) & total lockout (`1.05 s`, `WEAPON_PROJECTILES.md:455-456`).
        let mut timer = GrenadeThrowTimer::new();
        assert!(!timer.is_active());
        assert!(timer.begin_throw());
        assert!(!timer.begin_throw(), "lockout must reject overlapping throw");

        let mut released_at_ms = None;
        let mut unlocked_at_ms = None;
        for step in 1..=120u32 {
            let released = timer.tick(0.01);
            if released {
                assert!(released_at_ms.is_none(), "release must fire once per throw");
                released_at_ms = Some(step * 10);
            }
            if !timer.is_active() && unlocked_at_ms.is_none() {
                unlocked_at_ms = Some(step * 10);
            }
        }
        assert_eq!(released_at_ms, Some(520), "grenade release expected at 0.52 s");
        assert_eq!(unlocked_at_ms, Some(1050), "grenade lockout expected to clear at 1.05 s");
        assert!(timer.begin_throw(), "new throw accepted after 1.05 s lockout");

        // 2. Contact fuse (`1.8 s` once-only) vs max spawn fuse (`6.0 s`):
        // A grenade falling through open air does not detonate at 1.8 s, but waits for 6.0 s max spawn fuse.
        let mut air_pool = GrenadePool::new().with_floor_z(-1_000_000.0);
        let frag_spec = GrenadeSpec::default();
        air_pool.throw_grenade([0.0, 0.0, 5000.0], [1.0, 0.0, 0.0], frag_spec);
        let det_early = air_pool.step(2.0, &[], |_, _| None);
        assert!(det_early.is_empty(), "uncontacted Lobbed frag must not detonate at 2.0 s");
        assert!(!air_pool.active()[0].contact_fuse_armed());
        let det_spawn = air_pool.step(4.1, &[], |_, _| None);
        assert_eq!(det_spawn.len(), 1, "uncontacted Lobbed frag must detonate by 6.0 s max spawn fuse");

        // 3. Grenade splash self-damage opt-in (`DEFAULT_GRENADE_SELF_DAMAGE_SCALE = 1.0`, script-read).
        let owner = synth_obj_refs(1)[0];
        let pawns = [PawnTarget::cylinder(owner, [0.0, 0.0, 60.0], 30.0, 60.0)];
        let mut self_pool = GrenadePool::new().with_instigator_self_damage(true).with_floor_z(0.0);
        let short_frag = GrenadeSpec {
            damage: 250.0,
            blast_radius_uu: 380.0,
            fuse_time_s: 0.1,
            element: VfxElement::Explosive,
            delivery: GrenadeDelivery::Longbow,
            child_count: 0,
        };
        self_pool.throw_grenade([0.0, 0.0, 60.0], [1.0, 0.0, 0.0], short_frag);
        let rep = self_pool.step_with_signals_for_pawns(0.2, &pawns, Some(owner), |o, _| Some((o, [0.0, 0.0, 1.0])));
        assert_eq!(rep.detonations.len(), 1);
        let self_hit = rep
            .splash_hits
            .iter()
            .find(|h| h.target == owner)
            .expect("grenade must damage owner when allow_instigator_self_damage is enabled");
        assert!((self_hit.damage - 250.0).abs() < 1e-4);
    }

    #[test]
    fn w6_12_torgue_gyrojet_emits_rocket_visual_samples_and_explosive_impact_while_keeping_direct_plus_splash() {
        // Synthetic Torgue explosive pistol profile (speed=800 uu/s, AirFriction=-8.0, Explosive + splash).
        let mut torgue_prof = WeaponFiringProfile::default_hitscan();
        torgue_prof.fire_kind = WeaponFireKind::LightBullet;
        torgue_prof.speed_uu_s = COOKED_TORGUE_PISTOL_GYROJET_SPEED_UU_S;
        torgue_prof.air_friction = COOKED_TORGUE_PISTOL_AIR_FRICTION;
        torgue_prof.element = DamageElement::Explosive;
        torgue_prof.impact_splash = Some(SplashSpec {
            radius: 120.0,
            damage_scale: 0.85,
            full_damage: false,
            falloff: EXPLOSIVE_FALLOFF,
            momentum: 180.0,
            element: DamageElement::Explosive,
        });
        assert!(is_torgue_gyrojet_profile(&torgue_prof));

        let mut pw = ProjectileWorld::new();
        let wall = CollisionWorld::new(vec![wall_brush_at_x(520.0, 1)]);
        let target_pawn = synth_obj_refs(1)[0];
        let targets = [PawnTarget::cylinder(target_pawn, [510.0, 25.0, 60.0], 24.0, 60.0)];
        let mut rng = GameRng::from_world_seed(61201, ParityMode::Off);
        let mut pat = 0;

        let muzzle = [0.0, 0.0, 60.0];
        let instigator = 1;
        let spread_deg = 0.0;
        let base_damage = 80.0;
        let spawned = pw.spawn_shot(
            &torgue_prof,
            muzzle,
            Rotator::default(),
            instigator,
            spread_deg,
            base_damage,
            None,
            &mut pat,
            &mut rng,
            &wall,
            &targets,
        );
        assert_eq!(spawned.spawned_ids.len(), 1);
        assert_eq!(pw.active()[0].kind, ProjectileKind::LightBullet);
        assert!(pw.active()[0].is_torgue_gyrojet());
        assert_eq!(pw.active()[0].visual_style(), ProjectileVisualStyle::TorgueGyrojet);

        // `active_visuals()` immediately publishes `ProjectileKind::Rocket` visual samples for Torgue gyrojets.
        let initial_vis = pw.active_visuals();
        assert_eq!(initial_vis.len(), 1);
        assert_eq!(initial_vis[0].kind, ProjectileKind::Rocket);
        assert_eq!(initial_vis[0].element, DamageElement::Explosive);
        assert_eq!(initial_vis[0].visual_style(), ProjectileVisualStyle::TorgueGyrojet);

        // Step across flight ticks: render_samples preserve Rocket visual kind, then impact delivers
        // direct + explosive splash + ExplosionVfxEvent.
        let dt = 1.0 / 60.0;
        let mut saw_flight_sample = false;
        let mut saw_explosion = false;
        let mut saw_direct = false;
        let mut saw_splash = false;
        for _ in 0..90 {
            let rep = pw.step(dt, &wall, &targets, &mut rng);
            if let Some(sample) = rep.render_samples.first() {
                saw_flight_sample = true;
                assert_eq!(sample.kind, ProjectileKind::Rocket);
                assert_eq!(sample.element, DamageElement::Explosive);
                assert_eq!(sample.visual_style(), ProjectileVisualStyle::TorgueGyrojet);
            }
            if !rep.explosions.is_empty() {
                saw_explosion = true;
                assert_eq!(rep.explosions[0].element, DamageElement::Explosive);
                assert_eq!(rep.explosions[0].kind, ProjectileKind::LightBullet);
                saw_direct = !rep.direct_hits.is_empty();
                saw_splash = !rep.splash_hits.is_empty();
                break;
            }
        }
        assert!(saw_flight_sample, "Torgue gyrojet must emit live Rocket visual samples in flight");
        assert!(saw_explosion, "Torgue gyrojet must emit explosive ExplosionVfxEvent on impact");
        assert!(saw_direct, "Torgue gyrojet must keep LightBullet direct hit semantics");
        assert!(saw_splash, "Torgue gyrojet must deliver explosive splash damage on impact");

        // Non-Torgue elemental LightBullet keeps `ProjectileKind::LightBullet` + `ElementalPlasma` visual style,
        // and kinetic LightBullet keeps `BulletTracer`.
        let mut shock_prof = WeaponFiringProfile::default_hitscan();
        shock_prof.fire_kind = WeaponFireKind::LightBullet;
        shock_prof.speed_uu_s = 4_000.0;
        shock_prof.element = DamageElement::Shock;
        assert!(!is_torgue_gyrojet_profile(&shock_prof));
        let mut kinetic_prof = WeaponFiringProfile::default_hitscan();
        kinetic_prof.fire_kind = WeaponFireKind::LightBullet;
        kinetic_prof.speed_uu_s = 12_000.0;
        assert!(!is_torgue_gyrojet_profile(&kinetic_prof));

        let empty = CollisionWorld::new(Vec::new());
        pw.spawn_shot(&shock_prof, [0.0, 0.0, 60.0], Rotator::default(), 1, 0.0, 40.0, None, &mut pat, &mut rng, &empty, &[]);
        pw.spawn_shot(&kinetic_prof, [0.0, 0.0, 60.0], Rotator::default(), 1, 0.0, 40.0, None, &mut pat, &mut rng, &empty, &[]);
        let vis = pw.active_visuals();
        assert_eq!(vis.len(), 2);
        assert_eq!(vis[0].kind, ProjectileKind::LightBullet);
        assert_eq!(vis[0].visual_style(), ProjectileVisualStyle::ElementalPlasma);
        assert_eq!(vis[1].kind, ProjectileKind::LightBullet);
        assert_eq!(vis[1].visual_style(), ProjectileVisualStyle::BulletTracer);
    }
}
