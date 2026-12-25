//! `ow-host` 3D collision adapter bridging `ow_assets::movement::level::LevelCollision` / `CollisionWorld`
//! onto `ow_world::world::physics::WorldCollisionProvider` (`ParityMode::Off` only; UNVERIFIED host adapter).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::sync::{Arc, RwLock};

use ow_assets::movement::collide::{CollisionWorld, SKIN, Shape};
use ow_assets::movement::level::LevelCollision;
use ow_core::DetMap;
use ow_world::world::World;
use ow_world::world::physics::{
    CapsuleSweepHit, DEFAULT_WALKABLE_FLOOR_Z, FloorTraceHit, WorldCollisionProvider,
    install_world_collision_provider,
};

/// Maximum upward probe lift (uu) applied by [`LevelCollisionProvider::find_floor`] when an origin starts
/// flush with or slightly embedded in a floor plane (e.g. a cooked map spawn resting directly at
/// `floor_z + half_height` without [`SKIN`] clearance; `UNVERIFIED` host tuning).
pub const FLOOR_PENETRATION_LIFT_MAX_UU: f64 = 16.0;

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

    /// Enables or disables collision for brush source tag `source` on the backing [`LevelCollision`].
    pub fn set_source_enabled(&self, source: u32, enabled: bool) {
        let mut guard = match self.collision.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.set_source_enabled(source, enabled);
    }

    /// Enables or disables a cooked `DynamicBlockingVolume` by actor path or leaf name.
    pub fn set_dynamic_blocking_volume_enabled(&self, actor_path: &str, enabled: bool) -> bool {
        let mut guard = match self.collision.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.set_dynamic_blocking_volume_enabled(actor_path, enabled)
    }
}

fn finite_v3(v: [f32; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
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

impl WorldCollisionProvider for LevelCollisionProvider {
    fn sweep_capsule(
        &self,
        start: [f32; 3],
        delta: [f32; 3],
        radius: f32,
        half_height: f32,
    ) -> CapsuleSweepHit {
        let Some(shape) = make_capsule(radius, half_height) else {
            return CapsuleSweepHit {
                fraction: 0.0,
                end: start,
                normal: [0.0, 0.0, 0.0],
                hit: true,
                start_penetrating: false,
            };
        };
        if !finite_v3(start) || !finite_v3(delta) {
            return CapsuleSweepHit {
                fraction: 0.0,
                end: if finite_v3(start) { start } else { [0.0, 0.0, 0.0] },
                normal: [0.0, 0.0, 0.0],
                hit: true,
                start_penetrating: false,
            };
        }
        let s = [f64::from(start[0]), f64::from(start[1]), f64::from(start[2])];
        let e = [
            s[0] + f64::from(delta[0]),
            s[1] + f64::from(delta[1]),
            s[2] + f64::from(delta[2]),
        ];
        let guard = match self.collision.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let hit = guard.trace(&shape, s, e);
        CapsuleSweepHit {
            fraction: hit.fraction.clamp(0.0, 1.0) as f32,
            end: to_f32_vec(hit.end),
            normal: to_f32_vec(hit.normal),
            hit: hit.blocked(),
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
        let probe_dist = f64::from(max_drop) + 2.0 * SKIN;
        let start = [f64::from(origin[0]), f64::from(origin[1]), f64::from(origin[2])];
        let end = [start[0], start[1], start[2] - probe_dist];

        let guard = match self.collision.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let hit = guard.trace(&shape, start, end);
        if !hit.start_solid {
            if !hit.blocked() {
                return None;
            }
            let floor_z = (hit.end[2] - half_h_f64) as f32;
            if !floor_z.is_finite() {
                return None;
            }
            return Some(FloorTraceHit {
                floor_z,
                normal: to_f32_vec(hit.normal),
                walkable: hit.normal[2] >= f64::from(self.walkable_floor_z),
            });
        }

        // Origin started flush or slightly embedded (common at cooked PlayerStarts): probe upward by bounded
        // increments to find clear headroom, then trace downward to locate the exact supporting surface.
        for lift in LIFT_PROBE_STEPS_UU {
            let lifted = [start[0], start[1], start[2] + lift];
            if guard.trace(&shape, lifted, lifted).start_solid {
                continue;
            }
            let down = guard.trace(&shape, lifted, end);
            if !down.start_solid && down.blocked() {
                let floor_z = (down.end[2] - half_h_f64) as f32;
                if floor_z.is_finite() {
                    return Some(FloorTraceHit {
                        floor_z,
                        normal: to_f32_vec(down.normal),
                        walkable: down.normal[2] >= f64::from(self.walkable_floor_z),
                    });
                }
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
        let guard = match self.collision.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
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
