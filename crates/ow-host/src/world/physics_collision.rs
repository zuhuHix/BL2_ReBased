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

const LIFT_PROBE_STEPS_UU: [f64; 4] = [1.0, 4.0, 8.0, FLOOR_PENETRATION_LIFT_MAX_UU];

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

fn normalize_finite_normal(n: [f64; 3]) -> ([f32; 3], bool) {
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
    let out = [
        (n[0] * inv_len) as f32,
        (n[1] * inv_len) as f32,
        (n[2] * inv_len) as f32,
    ];
    if finite_v3(out) {
        (out, true)
    } else {
        ([0.0, 0.0, 0.0], false)
    }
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

fn make_capsule(radius: f32, half_height: f32) -> Option<Shape> {
    if !(radius.is_finite() && half_height.is_finite() && radius > 0.0 && half_height > 0.0) {
        return None;
    }
    Some(Shape::Capsule {
        radius: f64::from(radius),
        half_height: f64::from(half_height),
    })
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
    let (normal, has_normal) = normalize_finite_normal(hit.normal);
    Some(FloorTraceHit {
        floor_z,
        normal,
        walkable: has_normal && normal[2] >= walkable_floor_z,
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
        let Some(shape) = make_capsule(radius, half_height) else {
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
        if !finite_v3_f64(e) {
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
        let shape = make_capsule(radius, half_height)?;
        if !finite_v3(origin) || !max_drop.is_finite() || max_drop < 0.0 {
            return None;
        }
        let half_h_f64 = f64::from(half_height);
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
        let Some(shape) = make_capsule(radius, half_height) else {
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
