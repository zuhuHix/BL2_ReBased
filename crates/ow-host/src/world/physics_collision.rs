//! `ow-host` 3D collision adapter bridging `ow_assets::movement::level::LevelCollision` / `CollisionWorld`
//! onto `ow_world::world::physics::WorldCollisionProvider` (`ParityMode::Off` only; UNVERIFIED host adapter).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use ow_assets::movement::collide::{CollisionWorld, Hit, SKIN, Shape};
use ow_assets::movement::level::LevelCollision;
use ow_core::DetMap;
use ow_core::num::sqrt_f64;
use ow_world::world::World;
use ow_world::world::physics::{
    CapsuleSweepHit, DEFAULT_WALKABLE_FLOOR_Z, FloorTraceHit, WorldCollisionProvider,
    install_world_collision_provider,
};

/// Maximum upward probe lift (uu) applied by [`LevelCollisionProvider::find_floor`] when an origin starts
/// flush with or slightly embedded in a floor plane (e.g. a cooked map spawn resting directly at
/// `floor_z + half_height` without [`SKIN`] clearance; `UNVERIFIED` host tuning).
pub const FLOOR_PENETRATION_LIFT_MAX_UU: f64 = 16.0;

/// Maximum single-sweep or floor-probe displacement magnitude (uu) accepted before clamping
/// (`UNVERIFIED` host safety bound preventing huge BVH traversal boxes and float overflow).
pub const MAX_SWEEP_DISTANCE_UU: f64 = 65_536.0;

/// Minimum valid capsule radius or half-height (uu) accepted before rejecting a degenerate/zero-extent
/// capsule (`UNVERIFIED` host safety bound).
pub const MIN_CAPSULE_EXTENT_UU: f32 = 1e-3;

/// Maximum valid capsule radius or half-height (uu) accepted before rejecting an overflow-prone capsule
/// (`UNVERIFIED` host safety bound).
pub const MAX_CAPSULE_EXTENT_UU: f32 = 16_384.0;

/// Steep wall / stair-riser normal-Z snap threshold (`|n.z| < STEEP_WALL_Z_SNAP` with non-zero XY snaps
/// cleanly to `0.0` so vertical risers never trigger false slope/walkable checks; `UNVERIFIED` host guard).
pub const STEEP_WALL_Z_SNAP: f64 = 1e-4;

/// Maximum stair step-up lift height (uu) accepted by [`LevelCollisionProvider::sweep_step_up`]
/// (`UNVERIFIED` host safety bound).
pub const MAX_STEP_UP_HEIGHT_UU: f32 = 128.0;

const LIFT_PROBE_STEPS_UU: [f64; 4] = [1.0, 4.0, 8.0, FLOOR_PENETRATION_LIFT_MAX_UU];

/// Result of a stair/ramp capsule step-up sweep via [`LevelCollisionProvider::sweep_step_up`]
/// (`UNVERIFIED` host helper).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepUpSweepResult {
    /// Final resting capsule center after direct sweep, ramp slide, or stair step-up.
    pub end: [f32; 3],
    /// Sanitized unit surface normal of the blocking/supporting hit, or `[0.0; 3]` when clear.
    pub normal: [f32; 3],
    /// True when the motion encountered geometry (wall, ramp, or landing stair tread).
    pub hit: bool,
    /// True when a stair step-up succeeded onto a higher walkable tread.
    pub stepped_up: bool,
    /// True when remaining horizontal motion slid smoothly along a walkable ramp plane.
    pub slid_ramp: bool,
    /// True when the sweep started penetrating solid geometry.
    pub start_penetrating: bool,
}

/// Thread-safe (`Send + Sync`) [`WorldCollisionProvider`] backed by `ow_assets`'s [`LevelCollision`],
/// supporting static terrain/BSP/mesh hulls plus live dynamic blocking volume and moving-door toggles
/// (`UNVERIFIED` host adapter).
#[derive(Debug, Clone)]
pub struct LevelCollisionProvider {
    collision: Arc<RwLock<LevelCollision>>,
    walkable_floor_z: f32,
}

impl LevelCollisionProvider {
    /// Wraps a shared [`LevelCollision`] handle so live collision toggles and transforms are immediately
    /// visible to `ow-world`'s 3D `physWalking`, `physFalling`, and `physNavMeshWalking`.
    pub fn new(collision: Arc<RwLock<LevelCollision>>) -> Self {
        Self {
            collision,
            walkable_floor_z: DEFAULT_WALKABLE_FLOOR_Z,
        }
    }

    /// Wraps an owned [`LevelCollision`] in a fresh `Arc<RwLock<_>>`.
    pub fn from_level_collision(collision: LevelCollision) -> Self {
        Self::new(Arc::new(RwLock::new(collision)))
    }

    /// Wraps a standalone [`CollisionWorld`] (for example synthetic test geometry) as a [`LevelCollisionProvider`].
    pub fn from_collision_world(world: CollisionWorld) -> Self {
        Self::from_level_collision(LevelCollision::from_world(world, DetMap::new()))
    }

    /// Overrides the default `walkable` normal-Z threshold reported on [`FloorTraceHit::walkable`] (`UNVERIFIED`).
    pub fn with_walkable_floor_z(mut self, walkable_floor_z: f32) -> Self {
        if walkable_floor_z.is_finite() {
            self.walkable_floor_z = walkable_floor_z.clamp(0.0, 1.0);
        }
        self
    }

    /// Shared access to the underlying [`LevelCollision`] for dynamic volume toggles and moving door updates.
    pub fn collision(&self) -> &Arc<RwLock<LevelCollision>> {
        &self.collision
    }

    fn read_guard(&self) -> RwLockReadGuard<'_, LevelCollision> {
        match self.collision.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn write_guard(&self) -> RwLockWriteGuard<'_, LevelCollision> {
        match self.collision.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Enables or disables collision for brush source tag `source` on the backing [`LevelCollision`].
    pub fn set_source_enabled(&self, source: u32, enabled: bool) {
        let mut guard = self.write_guard();
        guard.set_source_enabled(source, enabled);
    }

    /// Enables or disables a cooked `DynamicBlockingVolume` by actor path or leaf name.
    pub fn set_dynamic_blocking_volume_enabled(&self, actor_path: &str, enabled: bool) -> bool {
        let mut guard = self.write_guard();
        guard.set_dynamic_blocking_volume_enabled(actor_path, enabled)
    }

    /// Sweeps a vertical capsule across stairs and ramps with steep-slope rejection and headroom checks
    /// (`UNVERIFIED` host helper).
    ///
    /// - Degenerate/zero-extent capsules and non-finite `start`, `delta`, or `max_step_height` return a safe
    ///   no-op at `sanitize_v3(start)` without panicking.
    /// - Hitting a walkable ramp (`normal[2] >= walkable_floor_z`) projects the remaining horizontal displacement
    ///   up the ramp plane so capsules glide smoothly onto inclines.
    /// - Hitting a non-walkable riser (`normal[2] < walkable_floor_z`) attempts a bounded up -> forward -> down
    ///   stair step-up up to `max_step_height` (clamped to `[0.0, MAX_STEP_UP_HEIGHT_UU]`), accepting the step
    ///   only when the landing surface is walkable and makes horizontal progress beyond the direct hit.
    pub fn sweep_step_up(
        &self,
        start: [f32; 3],
        delta: [f32; 3],
        radius: f32,
        half_height: f32,
        max_step_height: f32,
    ) -> StepUpSweepResult {
        if make_capsule(radius, half_height).is_none() || !finite_v3(start) || !finite_v3(delta) {
            return StepUpSweepResult {
                end: sanitize_v3(start),
                normal: [0.0, 0.0, 0.0],
                hit: false,
                stepped_up: false,
                slid_ramp: false,
                start_penetrating: false,
            };
        }
        let step_h = if max_step_height.is_finite() && max_step_height > 0.0 {
            max_step_height.min(MAX_STEP_UP_HEIGHT_UU)
        } else {
            0.0
        };

        let Some(clamped_d) = clamp_delta_f64(delta) else {
            return StepUpSweepResult {
                end: sanitize_v3(start),
                normal: [0.0, 0.0, 0.0],
                hit: false,
                stepped_up: false,
                slid_ramp: false,
                start_penetrating: false,
            };
        };
        let clamped_delta = to_f32_vec(clamped_d);
        let direct = self.sweep_capsule(start, clamped_delta, radius, half_height);
        if !direct.hit || direct.start_penetrating {
            return StepUpSweepResult {
                end: direct.end,
                normal: direct.normal,
                hit: direct.hit,
                stepped_up: false,
                slid_ramp: false,
                start_penetrating: direct.start_penetrating,
            };
        }

        let rem_frac = (1.0 - direct.fraction).clamp(0.0, 1.0);
        let rem_xy = [clamped_delta[0] * rem_frac, clamped_delta[1] * rem_frac];
        let rem_xy_sq = f64::from(rem_xy[0]) * f64::from(rem_xy[0]) + f64::from(rem_xy[1]) * f64::from(rem_xy[1]);

        // 1. Walkable ramp hit: project remaining horizontal motion onto the ramp plane (`dot(move, n) == 0`).
        if direct.normal[2] >= self.walkable_floor_z && direct.normal[2] > 0.0 && rem_xy_sq > 1e-12 {
            let nz = f64::from(direct.normal[2]);
            let ramp_dz = -(f64::from(rem_xy[0]) * f64::from(direct.normal[0])
                + f64::from(rem_xy[1]) * f64::from(direct.normal[1]))
                / nz;
            let ramp_delta = [rem_xy[0], rem_xy[1], ramp_dz as f32];
            if ramp_dz.is_finite() && finite_v3(ramp_delta) {
                let slide = self.sweep_capsule(direct.end, ramp_delta, radius, half_height);
                if !slide.start_penetrating {
                    return StepUpSweepResult {
                        end: slide.end,
                        normal: if slide.hit { slide.normal } else { direct.normal },
                        hit: true,
                        stepped_up: false,
                        slid_ramp: true,
                        start_penetrating: false,
                    };
                }
            }
        }

        // 2. Non-walkable riser hit: attempt bounded up -> forward -> down stair step-up.
        if step_h > 0.0 && rem_xy_sq > 1e-12 {
            let up = self.sweep_capsule(direct.end, [0.0, 0.0, step_h], radius, half_height);
            let lifted_z = up.end[2] - direct.end[2];
            if !up.start_penetrating && lifted_z.is_finite() && lifted_z > 1e-3 {
                let fwd = self.sweep_capsule(up.end, [rem_xy[0], rem_xy[1], 0.0], radius, half_height);
                let direct_dx = f64::from(direct.end[0]) - f64::from(start[0]);
                let direct_dy = f64::from(direct.end[1]) - f64::from(start[1]);
                let step_dx = f64::from(fwd.end[0]) - f64::from(start[0]);
                let step_dy = f64::from(fwd.end[1]) - f64::from(start[1]);
                let made_progress =
                    step_dx * step_dx + step_dy * step_dy > direct_dx * direct_dx + direct_dy * direct_dy + 1e-6;
                if !fwd.start_penetrating && made_progress {
                    let drop = -(lifted_z + SKIN as f32);
                    let down = self.sweep_capsule(fwd.end, [0.0, 0.0, drop], radius, half_height);
                    if down.hit
                        && !down.start_penetrating
                        && down.normal[2] > 0.0
                        && down.normal[2] >= self.walkable_floor_z
                    {
                        return StepUpSweepResult {
                            end: down.end,
                            normal: down.normal,
                            hit: true,
                            stepped_up: true,
                            slid_ramp: false,
                            start_penetrating: false,
                        };
                    }
                }
            }
        }

        StepUpSweepResult {
            end: direct.end,
            normal: direct.normal,
            hit: true,
            stepped_up: false,
            slid_ramp: false,
            start_penetrating: false,
        }
    }
}

fn finite_v3(v: [f32; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

fn finite_v3_f64(v: [f64; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

fn sanitize_v3(v: [f32; 3]) -> [f32; 3] {
    if finite_v3(v) { v } else { [0.0, 0.0, 0.0] }
}

fn safe_no_hit(end: [f32; 3]) -> CapsuleSweepHit {
    CapsuleSweepHit {
        fraction: 1.0,
        end: sanitize_v3(end),
        normal: [0.0, 0.0, 0.0],
        hit: false,
        start_penetrating: false,
    }
}

fn sanitize_fraction(fraction: f64) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// Normalizes a surface normal to unit length, rejecting zero/non-finite normals and snapping near-vertical
/// wall/riser Z noise (`|n.z| < STEEP_WALL_Z_SNAP` with non-zero XY) cleanly to `0.0` (`UNVERIFIED` host guard).
pub fn sanitize_surface_normal(n: [f64; 3]) -> ([f32; 3], bool) {
    if !finite_v3_f64(n) {
        return ([0.0, 0.0, 0.0], false);
    }
    let len_sq = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
    if !len_sq.is_finite() || len_sq <= 1e-24 {
        return ([0.0, 0.0, 0.0], false);
    }
    let inv_len = 1.0 / sqrt_f64(len_sq);
    if !inv_len.is_finite() {
        return ([0.0, 0.0, 0.0], false);
    }
    let mut nx = n[0] * inv_len;
    let mut ny = n[1] * inv_len;
    let mut nz = n[2] * inv_len;
    // Steep wall / vertical stair-riser guard: snap tiny Z dust to 0.0 and renormalize XY.
    if nz.abs() < STEEP_WALL_Z_SNAP {
        let xy_sq = nx * nx + ny * ny;
        if xy_sq > 1e-24 && xy_sq.is_finite() {
            let inv_xy = 1.0 / sqrt_f64(xy_sq);
            if inv_xy.is_finite() {
                nx *= inv_xy;
                ny *= inv_xy;
                nz = 0.0;
            }
        }
    }
    let out = [
        (nx as f32).clamp(-1.0, 1.0),
        (ny as f32).clamp(-1.0, 1.0),
        (nz as f32).clamp(-1.0, 1.0),
    ];
    if finite_v3(out) {
        (out, true)
    } else {
        ([0.0, 0.0, 0.0], false)
    }
}

fn normalize_finite_normal(n: [f64; 3]) -> ([f32; 3], bool) {
    sanitize_surface_normal(n)
}

fn clamp_delta_f64(delta: [f32; 3]) -> Option<[f64; 3]> {
    if !finite_v3(delta) {
        return None;
    }
    let d = [f64::from(delta[0]), f64::from(delta[1]), f64::from(delta[2])];
    let max_sq = MAX_SWEEP_DISTANCE_UU * MAX_SWEEP_DISTANCE_UU;
    let len_sq = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    if !len_sq.is_finite() {
        return None;
    }
    if len_sq > max_sq {
        let scale = MAX_SWEEP_DISTANCE_UU / sqrt_f64(len_sq);
        if !scale.is_finite() {
            return None;
        }
        return Some([d[0] * scale, d[1] * scale, d[2] * scale]);
    }
    Some(d)
}

fn make_capsule(radius: f32, half_height: f32) -> Option<(Shape, f64)> {
    if !(radius.is_finite()
        && half_height.is_finite()
        && radius >= MIN_CAPSULE_EXTENT_UU
        && half_height >= MIN_CAPSULE_EXTENT_UU
        && radius <= MAX_CAPSULE_EXTENT_UU
        && half_height <= MAX_CAPSULE_EXTENT_UU)
    {
        return None;
    }
    let r = f64::from(radius);
    // Capsule support along +/-Z is `radius + (half_height - radius).max(0.0) = half_height.max(radius)`
    // (`UNVERIFIED` host guard ensuring floor_z matches geometric capsule bottom even when half_height < radius).
    let effective_half_h = f64::from(half_height).max(r);
    Some((
        Shape::Capsule {
            radius: r,
            half_height: effective_half_h,
        },
        effective_half_h,
    ))
}

fn to_f32_vec(v: [f64; 3]) -> [f32; 3] {
    [v[0] as f32, v[1] as f32, v[2] as f32]
}

fn build_floor_hit(hit: Hit, half_h_f64: f64, walkable_floor_z: f32) -> Option<FloorTraceHit> {
    if !finite_v3_f64(hit.end) {
        return None;
    }
    let floor_z = (hit.end[2] - half_h_f64) as f32;
    if !floor_z.is_finite() {
        return None;
    }
    let (normal, has_normal) = sanitize_surface_normal(hit.normal);
    // Downward/vertical normals (`normal[2] <= 0.0`) or degenerate normals are never walkable (`UNVERIFIED`).
    let walkable = has_normal && normal[2] > 0.0 && normal[2] >= walkable_floor_z;
    Some(FloorTraceHit {
        floor_z,
        normal,
        walkable,
    })
}

impl WorldCollisionProvider for LevelCollisionProvider {
    fn sweep_capsule(
        &self,
        start: [f32; 3],
        delta: [f32; 3],
        radius: f32,
        half_height: f32,
    ) -> CapsuleSweepHit {
        let Some((shape, _)) = make_capsule(radius, half_height) else {
            return safe_no_hit(start);
        };
        if !finite_v3(start) {
            return safe_no_hit([0.0, 0.0, 0.0]);
        }
        let Some(d) = clamp_delta_f64(delta) else {
            return safe_no_hit(start);
        };
        let s = [f64::from(start[0]), f64::from(start[1]), f64::from(start[2])];
        let d_len_sq = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        if d_len_sq == 0.0 {
            let guard = self.read_guard();
            let solid = guard.trace(&shape, s, s).start_solid;
            return CapsuleSweepHit {
                fraction: if solid { 0.0 } else { 1.0 },
                end: start,
                normal: [0.0, 0.0, 0.0],
                hit: solid,
                start_penetrating: solid,
            };
        }
        let e = [s[0] + d[0], s[1] + d[1], s[2] + d[2]];
        if !e.iter().all(|&c| c.is_finite() && c.abs() <= f64::from(f32::MAX)) {
            return safe_no_hit(start);
        }
        let guard = self.read_guard();
        let hit = guard.trace(&shape, s, e);
        let safe_end = if finite_v3_f64(hit.end) {
            let end_f32 = to_f32_vec(hit.end);
            if finite_v3(end_f32) { end_f32 } else { start }
        } else {
            start
        };
        if !hit.blocked() {
            return CapsuleSweepHit {
                fraction: 1.0,
                end: safe_end,
                normal: [0.0, 0.0, 0.0],
                hit: false,
                start_penetrating: hit.start_solid,
            };
        }
        let (normal, _) = normalize_finite_normal(hit.normal);
        CapsuleSweepHit {
            fraction: sanitize_fraction(hit.fraction),
            end: safe_end,
            normal,
            hit: true,
            start_penetrating: hit.start_solid,
        }
    }

    fn find_floor(
        &self,
        origin: [f32; 3],
        radius: f32,
        half_height: f32,
        max_drop: f32,
    ) -> Option<FloorTraceHit> {
        let (shape, half_h_f64) = make_capsule(radius, half_height)?;
        if !finite_v3(origin) || !max_drop.is_finite() || max_drop < 0.0 {
            return None;
        }
        let probe_dist = (f64::from(max_drop) + 2.0 * SKIN).min(MAX_SWEEP_DISTANCE_UU);
        let start = [f64::from(origin[0]), f64::from(origin[1]), f64::from(origin[2])];
        let end_z = start[2] - probe_dist;
        if !end_z.is_finite() {
            return None;
        }
        let end = [start[0], start[1], end_z];

        let guard = self.read_guard();
        let hit = guard.trace(&shape, start, end);
        if !hit.start_solid {
            if !hit.blocked() {
                return None;
            }
            return build_floor_hit(hit, half_h_f64, self.walkable_floor_z);
        }

        // Origin started flush or slightly embedded (common at cooked PlayerStarts): probe upward by bounded
        // increments to find clear headroom, then trace downward to locate the exact supporting surface.
        for lift in LIFT_PROBE_STEPS_UU {
            let lifted_z = start[2] + lift;
            if !lifted_z.is_finite() {
                break;
            }
            let lifted = [start[0], start[1], lifted_z];
            if guard.trace(&shape, lifted, lifted).start_solid {
                continue;
            }
            let down = guard.trace(&shape, lifted, end);
            if !down.start_solid && down.blocked() {
                return build_floor_hit(down, half_h_f64, self.walkable_floor_z);
            }
            break;
        }
        None
    }

    fn encroaches_world(&self, center: [f32; 3], radius: f32, half_height: f32) -> bool {
        let Some((shape, _)) = make_capsule(radius, half_height) else {
            return false;
        };
        if !finite_v3(center) {
            return false;
        }
        let c = [f64::from(center[0]), f64::from(center[1]), f64::from(center[2])];
        let guard = self.read_guard();
        guard.trace(&shape, c, c).start_solid
    }
}

/// Installs a [`LevelCollisionProvider`] wrapping `collision` onto `world`'s VM so live `Pawn.physWalking`,
/// `Pawn.physFalling`, and `GearboxPawn.physNavMeshWalking` execute 3D collision against any cooked map
/// (`ParityMode::Off` only; no-op in `ParityMode::Reference`; `UNVERIFIED` host adapter).
pub fn install_level_collision_provider(
    world: &mut World,
    collision: Arc<RwLock<LevelCollision>>,
) -> Result<Arc<LevelCollisionProvider>, String> {
    let provider = Arc::new(LevelCollisionProvider::new(collision));
    let dyn_provider: Arc<dyn WorldCollisionProvider> = provider.clone();
    install_world_collision_provider(&mut world.vm, dyn_provider).map_err(|e| e.to_string())?;
    Ok(provider)
}

const _: fn() = || {
    fn is_send_sync<T: Send + Sync>() {}
    is_send_sync::<LevelCollisionProvider>();
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_and_normalize_helpers_handle_edge_values() {
        assert_eq!(sanitize_fraction(f64::NAN), 0.0);
        assert_eq!(sanitize_fraction(f64::INFINITY), 0.0);
        assert_eq!(sanitize_fraction(-0.25), 0.0);
        assert_eq!(sanitize_fraction(1.75), 1.0);
        assert!((sanitize_fraction(0.4) - 0.4).abs() < 1e-6);

        let (n_zero, ok_zero) = normalize_finite_normal([0.0, 0.0, 0.0]);
        assert!(!ok_zero);
        assert_eq!(n_zero, [0.0, 0.0, 0.0]);

        let (n_nan, ok_nan) = normalize_finite_normal([f64::NAN, 0.0, 1.0]);
        assert!(!ok_nan);
        assert_eq!(n_nan, [0.0, 0.0, 0.0]);

        let (n_scaled, ok_scaled) = normalize_finite_normal([0.0, 3.0, 4.0]);
        assert!(ok_scaled);
        assert!((n_scaled[1] - 0.6).abs() < 1e-6);
        assert!((n_scaled[2] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn clamp_delta_and_make_capsule_guard_invalid_inputs() {
        assert!(make_capsule(0.0, 80.0).is_none());
        assert!(make_capsule(42.0, 0.0).is_none());
        assert!(make_capsule(-1.0, 80.0).is_none());
        assert!(make_capsule(f32::NAN, 80.0).is_none());
        assert!(make_capsule(42.0, f32::INFINITY).is_none());
        assert!(make_capsule(42.0, 80.0).is_some());

        assert!(clamp_delta_f64([f32::NAN, 0.0, 0.0]).is_none());
        assert!(clamp_delta_f64([0.0, f32::NEG_INFINITY, 0.0]).is_none());

        let clamped = clamp_delta_f64([200_000.0, 0.0, 0.0]);
        assert!(clamped.is_some());
        if let Some(v) = clamped {
            assert!((v[0] - MAX_SWEEP_DISTANCE_UU).abs() < 1e-3);
            assert_eq!(v[1], 0.0);
            assert_eq!(v[2], 0.0);
        }
    }
}
