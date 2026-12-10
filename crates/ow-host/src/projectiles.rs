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

use ow_combat::firing::{
    DOT_PERIOD, Falloff, Offset, dot_advance, dot_finish, pattern_offset, radius_damage_scale, radius_status_scale,
    spread_offset,
};
use ow_core::DetMap;
use ow_core::num::sqrt_f64;
use ow_core::rand::{CrtStream, GameRng, frand_f32};
use ow_core::units::Rotator;
use ow_object::ids::ObjRef;

use crate::movement::collide::{CollisionWorld, Shape};
use crate::movement::geom::{V3, add, dot, is_finite, length, normalize, scale, sub};
use crate::weapon::{MAX_HOST_PELLETS, PawnShotHit, PawnTarget, TraceTarget, apply_spread_to_aim, ray_intersect_shape};
use crate::weapon_firing_data::{
    DamageElement, SplashSpec, StatusEffectSpec, TedioreThrowSpec, WeaponFireKind, WeaponFiringProfile,
};

/// Hard cap on simultaneously simulated projectiles in [`ProjectileWorld`] (host memory/CPU bound, UNVERIFIED).
pub const MAX_ACTIVE_PROJECTILES: usize = 512;

/// Hard cap on simultaneously active elemental status effects per target pawn (host bound, UNVERIFIED).
pub const MAX_ACTIVE_EFFECTS_PER_TARGET: usize = 16;

/// Finite velocity safety cap in uu/s for accelerating negative-`AirFriction` projectiles (live gyrojets reached
/// `120_000 uu/s` uncapped in `WEAPON_PROJECTILES.md:59`; cap is a host numeric guard, UNVERIFIED).
pub const MAX_PROJECTILE_SPEED_UU_S: f64 = 250_000.0;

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

/// Point-ray collision shape (zero extent).
const POINT_RAY: Shape = Shape::Cylinder { radius: 0.0, half_height: 0.0 };

/// Category of a simulated projectile in [`ProjectileWorld`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectileKind {
    LightBullet,
    Rocket,
    ThrownWeapon,
    SplitChild,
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

    for target in targets {
        if owner_pawn == Some(target.pawn) || !is_finite(target.location) {
            continue;
        }
        let expanded = expand_shape(target.shape, ext);
        if let Some((d, point, normal)) = ray_intersect_shape(origin, dir, best_dist, target.location, expanded)
            && d < best_dist
        {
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
/// `spec.radius` (excluding `owner_pawn`).
#[allow(clippy::too_many_arguments)]
fn evaluate_splash(
    projectile_id: u64,
    kind: ProjectileKind,
    origin: V3,
    spec: &SplashSpec,
    base_splash_damage: f64,
    status: Option<StatusEffectSpec>,
    owner_pawn: Option<ObjRef>,
    targets: &[PawnTarget],
    out_hits: &mut Vec<SplashHitEvent>,
) {
    if !(spec.radius.is_finite() && spec.radius > 0.0 && base_splash_damage.is_finite() && base_splash_damage >= 0.0) {
        return;
    }
    for target in targets {
        if owner_pawn == Some(target.pawn) || !is_finite(target.location) {
            continue;
        }
        let delta = sub(target.location, origin);
        let dist = length(delta);
        let scale_dmg = radius_damage_scale(dist, spec.radius, &spec.falloff, spec.full_damage);
        if scale_dmg <= 0.0 {
            continue;
        }
        let damage = base_splash_damage * scale_dmg;
        let dir = normalize(delta).unwrap_or([0.0, 0.0, 1.0]);
        let mom_mag = if spec.momentum.is_finite() { spec.momentum * scale_dmg } else { 0.0 };
        let momentum = scale(dir, mom_mag);
        let status_r_scale = radius_status_scale(dist, target_cylinder_radius(target.shape), spec.radius);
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
}

impl ProjectileWorld {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            projectiles: Vec::new(),
        }
    }

    pub fn active(&self) -> &[ActiveProjectile] {
        &self.projectiles
    }

    pub fn len(&self) -> usize {
        self.projectiles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.projectiles.is_empty()
    }

    pub fn clear(&mut self) {
        self.projectiles.clear();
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
            profile.max_range_uu
        } else {
            crate::weapon_firing_data::DEFAULT_MAX_RANGE_UU
        };
        let lifetime = if profile.max_lifetime_s.is_finite() && profile.max_lifetime_s > 0.0 {
            profile.max_lifetime_s
        } else {
            crate::weapon_firing_data::DEFAULT_PROJECTILE_LIFETIME_S
        };

        report.pellet_directions.reserve(count);

        for pellet_index in 0..count {
            let offset = sample_pellet_offset(&profile.pattern, spread_degrees, pattern_index, rng);
            let dir = apply_spread_to_aim(view, offset);
            report.pellet_directions.push(dir);

            match profile.fire_kind {
                WeaponFireKind::InstantHit | WeaponFireKind::Beam => {
                    let id = self.alloc_id();
                    let hit = sweep_segment_world_and_pawns(
                        collision,
                        pawn_targets,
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
                            if let Some(spec) = profile.impact_splash {
                                evaluate_splash(
                                    id,
                                    ProjectileKind::LightBullet,
                                    ph.point,
                                    &spec,
                                    damage * spec.damage_scale,
                                    profile.status,
                                    owner_pawn,
                                    pawn_targets,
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
                            if let Some(spec) = profile.impact_splash {
                                evaluate_splash(
                                    id,
                                    ProjectileKind::LightBullet,
                                    wh.point,
                                    &spec,
                                    damage * spec.damage_scale,
                                    profile.status,
                                    owner_pawn,
                                    pawn_targets,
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
                        air_friction: if profile.air_friction.is_finite() { profile.air_friction } else { 0.0 },
                        gravity_uu_s2: if profile.gravity_scale.is_finite() {
                            profile.gravity_scale * GRAVITY_BASE_UU_S2
                        } else {
                            0.0
                        },
                        trace_extent_uu: if profile.trace_extent_uu.is_finite() && profile.trace_extent_uu > 0.0 {
                            profile.trace_extent_uu
                        } else {
                            0.0
                        },
                        damage,
                        element: profile.element,
                        splash: profile.impact_splash,
                        status: profile.status,
                        max_bounces: profile.max_bounces,
                        bounces_done: 0,
                        age_s: 0.0,
                        max_lifetime_s: lifetime,
                        split_after_s: profile.split_after_s,
                        owner_pawn,
                        splash_damage_override: None,
                        splash_only: kind == ProjectileKind::Rocket && profile.impact_splash.is_some(),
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
        if !spec.enabled || rounds_left <= 0 || !is_finite(origin) || !(card_damage.is_finite() && card_damage >= 0.0) {
            return None;
        }
        let dir = normalize(direction)?;
        let speed = if spec.speed.is_finite() && spec.speed > 0.0 {
            spec.speed.min(MAX_PROJECTILE_SPEED_UU_S)
        } else {
            crate::weapon_firing_data::DEFAULT_TEDIORE_THROW_SPEED_UU_S
        };
        let total_damage = card_damage * f64::from(rounds_left);
        let direct_frac = if spec.direct_fraction.is_finite() {
            spec.direct_fraction.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let splash_frac = if spec.splash_fraction.is_finite() {
            spec.splash_fraction.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let direct_damage = total_damage * direct_frac;
        let splash_damage = total_damage * splash_frac;
        let splash_radius = if spec.splash_radius.is_finite() && spec.splash_radius > 0.0 {
            spec.splash_radius
        } else {
            crate::weapon_firing_data::DEFAULT_TEDIORE_SPLASH_RADIUS_UU
        };
        let throw_element = if element == DamageElement::Normal {
            DamageElement::Explosive
        } else {
            element
        };
        let id = self.alloc_id();
        let proj = ActiveProjectile {
            id,
            kind: ProjectileKind::ThrownWeapon,
            pos: origin,
            prev_pos: origin,
            vel: scale(dir, speed),
            air_friction: 0.0,
            gravity_uu_s2: if spec.gravity_scale.is_finite() {
                spec.gravity_scale * GRAVITY_BASE_UU_S2
            } else {
                crate::weapon_firing_data::DEFAULT_TEDIORE_GRAVITY_SCALE * GRAVITY_BASE_UU_S2
            },
            trace_extent_uu: 0.0,
            damage: direct_damage,
            element: throw_element,
            splash: Some(SplashSpec {
                radius: splash_radius,
                damage_scale: 1.0,
                full_damage: false,
                falloff: EXPLOSIVE_FALLOFF,
                momentum: 0.0,
                element: throw_element,
            }),
            status,
            max_bounces: 0,
            bounces_done: 0,
            age_s: 0.0,
            max_lifetime_s: 6.0,
            split_after_s: None,
            owner_pawn,
            splash_damage_override: Some(splash_damage),
            splash_only: false,
        };
        Some(self.push_bounded(proj))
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
        let mut report = ProjectileStepReport::default();
        if !(dt.is_finite() && dt > 0.0) {
            return report;
        }

        let current = std::mem::take(&mut self.projectiles);
        let mut survivors = Vec::with_capacity(current.len());
        let mut spawned_children: Vec<ActiveProjectile> = Vec::new();

        for mut p in current {
            p.prev_pos = p.pos;

            // 1. AirFriction (`WEAPON_PROJECTILES.md:59`, confirmed live): vel *= (1 - F * dt), clamped to finite cap.
            // Positive drag clamps at 0.0 so a large dt hitch never reverses projectile direction.
            let raw_drag = 1.0 - p.air_friction * dt;
            let drag = if p.air_friction > 0.0 { raw_drag.max(0.0) } else { raw_drag };
            if drag.is_finite() {
                p.vel = scale(p.vel, drag);
            }
            // 2. Gravity (`WEAPON_PROJECTILES.md:61`, confirmed live for Tediore throws; 0 for bullets/rockets).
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

            let next_pos = add(p.prev_pos, scale(p.vel, dt));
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
                sweep_segment_world_and_pawns(
                    collision_world,
                    pawn_targets,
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
                            evaluate_splash(
                                p.id,
                                p.kind,
                                wh.point,
                                &spec,
                                splash_dmg,
                                p.status,
                                p.owner_pawn,
                                pawn_targets,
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
                            evaluate_splash(
                                p.id,
                                p.kind,
                                ph.point,
                                &spec,
                                splash_dmg,
                                p.status,
                                p.owner_pawn,
                                pawn_targets,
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
                let speed_now = length(p.vel).max(1.0);
                let (fwd, right, up) = basis_from_forward(p.vel);
                let half_rad = (spread_deg.max(0.0) * 0.5).to_radians();
                for i in 0..n {
                    let frac = if n > 1 {
                        (i as f64) / ((n - 1) as f64) * 2.0 - 1.0
                    } else {
                        0.0
                    };
                    let yaw_angle = frac * half_rad;
                    let jitter = if spread_deg > 0.0 {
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
                        trace_extent_uu: p.trace_extent_uu,
                        damage: p.damage,
                        element: p.element,
                        splash: p.splash,
                        status: p.status,
                        max_bounces: p.max_bounces.saturating_sub(p.bounces_done),
                        bounces_done: 0,
                        age_s: 0.0,
                        max_lifetime_s: (p.max_lifetime_s - p.age_s).max(0.5),
                        split_after_s: None,
                        owner_pawn: p.owner_pawn,
                        splash_damage_override: p.splash_damage_override,
                        splash_only: p.splash_only,
                    });
                }
                report.split_parent_ids.push(p.id);
                continue;
            }

            // 5. Lifetime expiry.
            if p.age_s >= p.max_lifetime_s {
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

fn render_sample_of(p: &ActiveProjectile) -> ProjectileRenderSample {
    ProjectileRenderSample {
        id: p.id,
        kind: p.kind,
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
}
