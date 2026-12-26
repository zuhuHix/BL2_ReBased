//! Wave 11 #8 E2E Verification: Hardened `LevelCollisionProvider` (`world/physics_collision.rs`)
//! exercised directly through `ow_world::world::physics::WorldCollisionProvider`.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! - Synthetic geometry only (`AGENTS.md` Rule 9).
//! - Walkable threshold (`normal_z >= 0.70`) and sweep clamps remain `UNVERIFIED` host tunings.

use std::sync::{Arc, RwLock};

use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_assets::movement::level::LevelCollision;
use ow_core::DetMap;
use ow_core::num::sqrt_f64;
use ow_world::world::physics::{DEFAULT_WALKABLE_FLOOR_Z, WorldCollisionProvider};

use ow_host::world::LevelCollisionProvider;

fn make_box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic box brush")
}

/// Builds a synthetic wedge whose sloped top face runs from `z = z0` at `x = x0` to `z = z1` at `x = x1`.
fn make_ramp_brush(x0: f64, x1: f64, y0: f64, y1: f64, z_base: f64, z0: f64, z1: f64, source: u32) -> Brush {
    let pts = [
        [x0, y0, z_base],
        [x1, y0, z_base],
        [x0, y1, z_base],
        [x1, y1, z_base],
        [x0, y0, z0],
        [x1, y0, z1],
        [x0, y1, z0],
        [x1, y1, z1],
    ];
    Brush::from_hull(&pts, &[], source).expect("synthetic ramp brush")
}

fn normal_len(n: [f32; 3]) -> f32 {
    sqrt_f64(f64::from(n[0] * n[0] + n[1] * n[1] + n[2] * n[2])) as f32
}

#[test]
fn capsule_sweep_hits_vertical_wall_with_clamped_fraction_and_unit_normal() {
    let cw = CollisionWorld::new(vec![
        make_box_brush([-500.0, -500.0, -100.0], [500.0, 500.0, 0.0], 1),
        make_box_brush([100.0, -200.0, 0.0], [160.0, 200.0, 300.0], 2),
    ]);
    let provider: Arc<dyn WorldCollisionProvider> =
        Arc::new(LevelCollisionProvider::from_collision_world(cw));

    let hit = provider.sweep_capsule([0.0, 0.0, 100.0], [250.0, 0.0, 0.0], 42.0, 80.0);
    assert!(hit.hit);
    assert!(!hit.start_penetrating);
    assert!((0.0..=1.0).contains(&hit.fraction));
    assert!(hit.fraction < 0.5);
    assert!((hit.end[0] - 58.0).abs() < 0.5, "expected wall stop near x=58, got {:?}", hit.end);
    let len = normal_len(hit.normal);
    assert!((len - 1.0).abs() < 1e-4, "expected unit normal, got {:?}", hit.normal);
    assert!(hit.normal[0] < -0.95, "expected -X wall normal, got {:?}", hit.normal);

    // Unobstructed sweep reports fraction == 1.0 and zero normal.
    let clear = provider.sweep_capsule([0.0, 0.0, 100.0], [-150.0, 0.0, 0.0], 42.0, 80.0);
    assert!(!clear.hit);
    assert!(!clear.start_penetrating);
    assert_eq!(clear.fraction, 1.0);
    assert_eq!(clear.normal, [0.0, 0.0, 0.0]);
    assert!((clear.end[0] - (-150.0)).abs() < 1e-3);
}

#[test]
fn zero_length_sweep_degenerates_cleanly_to_overlap_check() {
    let cw = CollisionWorld::new(vec![make_box_brush([0.0, -100.0, 0.0], [100.0, 100.0, 200.0], 1)]);
    let provider: Arc<dyn WorldCollisionProvider> =
        Arc::new(LevelCollisionProvider::from_collision_world(cw));

    // Outside solid brush: no hit, fraction == 1.0, exact start returned.
    let outside = provider.sweep_capsule([-200.0, 0.0, 100.0], [0.0, 0.0, 0.0], 42.0, 80.0);
    assert!(!outside.hit);
    assert!(!outside.start_penetrating);
    assert_eq!(outside.fraction, 1.0);
    assert_eq!(outside.end, [-200.0, 0.0, 100.0]);
    assert_eq!(outside.normal, [0.0, 0.0, 0.0]);

    // Inside solid brush: hit == true, start_penetrating == true, fraction == 0.0, zero normal.
    let inside = provider.sweep_capsule([50.0, 0.0, 100.0], [0.0, 0.0, 0.0], 42.0, 80.0);
    assert!(inside.hit);
    assert!(inside.start_penetrating);
    assert_eq!(inside.fraction, 0.0);
    assert_eq!(inside.end, [50.0, 0.0, 100.0]);
    assert_eq!(inside.normal, [0.0, 0.0, 0.0]);
}

#[test]
fn find_floor_distinguishes_walkable_ramp_from_steep_cliff_and_lifted_spawn() {
    // Walkable ramp: rise 50 over run 100 => normal_z = 100 / sqrt(12500) ~= 0.894 >= 0.70.
    let walkable_ramp = make_ramp_brush(0.0, 100.0, -200.0, 200.0, -50.0, 0.0, 50.0, 1);
    // Steep cliff: rise 200 over run 100 => normal_z = 100 / sqrt(50000) ~= 0.447 < 0.70.
    let steep_cliff = make_ramp_brush(300.0, 400.0, -200.0, 200.0, -50.0, 0.0, 200.0, 2);
    // Flat floor slab at Z = 0 for embedded spawn lift test.
    let flat_floor = make_box_brush([-400.0, -200.0, -50.0], [-100.0, 200.0, 0.0], 3);

    let cw = CollisionWorld::new(vec![walkable_ramp, steep_cliff, flat_floor]);
    let provider = LevelCollisionProvider::from_collision_world(cw);
    assert_eq!(DEFAULT_WALKABLE_FLOOR_Z, 0.7);

    let dyn_provider: Arc<dyn WorldCollisionProvider> = Arc::new(provider);

    let ramp_hit = dyn_provider
        .find_floor([50.0, 0.0, 200.0], 20.0, 80.0, 300.0)
        .expect("walkable ramp floor hit");
    assert!(ramp_hit.walkable, "expected ramp to be walkable, normal={:?}", ramp_hit.normal);
    assert!(ramp_hit.normal[2] >= 0.70);
    assert!((normal_len(ramp_hit.normal) - 1.0).abs() < 1e-4);

    let cliff_hit = dyn_provider
        .find_floor([350.0, 0.0, 300.0], 20.0, 80.0, 400.0)
        .expect("steep cliff floor hit");
    assert!(!cliff_hit.walkable, "expected steep cliff to be non-walkable, normal={:?}", cliff_hit.normal);
    assert!(cliff_hit.normal[2] < 0.70);
    assert!((normal_len(cliff_hit.normal) - 1.0).abs() < 1e-4);

    // Embedded spawn resting slightly below floor_z + half_height recovers via bounded lift probe.
    let embedded_hit = dyn_provider
        .find_floor([-250.0, 0.0, 78.0], 20.0, 80.0, 100.0)
        .expect("embedded spawn must recover floor hit");
    assert!(embedded_hit.walkable);
    assert!((embedded_hit.floor_z - 0.03125).abs() < 0.1, "floor_z={}", embedded_hit.floor_z);
}

#[test]
fn encroaches_world_and_poisoned_rwlock_recovery() {
    let cw = CollisionWorld::new(vec![make_box_brush([-50.0, -50.0, -50.0], [50.0, 50.0, 50.0], 7)]);
    let shared = Arc::new(RwLock::new(LevelCollision::from_world(cw, DetMap::new())));

    // Deliberately poison the RwLock on a throwaway thread.
    let poison_handle = Arc::clone(&shared);
    let _ = std::thread::spawn(move || {
        let _guard = poison_handle.write().expect("acquire write lock");
        panic!("intentional test panic to poison RwLock");
    })
    .join();
    assert!(shared.is_poisoned());

    let provider: Arc<dyn WorldCollisionProvider> = Arc::new(LevelCollisionProvider::new(shared));
    assert!(provider.encroaches_world([0.0, 0.0, 0.0], 42.0, 80.0));
    assert!(!provider.encroaches_world([300.0, 0.0, 0.0], 42.0, 80.0));
    let hit = provider.sweep_capsule([200.0, 0.0, 0.0], [-250.0, 0.0, 0.0], 42.0, 80.0);
    assert!(hit.hit);
}

#[test]
fn nan_inf_zero_and_negative_capsule_inputs_return_safe_no_hit_or_false() {
    let cw = CollisionWorld::new(vec![make_box_brush([-100.0, -100.0, -50.0], [100.0, 100.0, 50.0], 1)]);
    let provider: Arc<dyn WorldCollisionProvider> =
        Arc::new(LevelCollisionProvider::from_collision_world(cw));

    let bad_vecs = [
        [f32::NAN, 0.0, 0.0],
        [0.0, f32::INFINITY, 0.0],
        [0.0, 0.0, f32::NEG_INFINITY],
    ];
    for v in bad_vecs {
        let h1 = provider.sweep_capsule(v, [10.0, 0.0, 0.0], 42.0, 80.0);
        assert!(!h1.hit);
        assert_eq!(h1.fraction, 1.0);
        assert!(h1.end.iter().all(|c| c.is_finite()));
        assert_eq!(h1.normal, [0.0, 0.0, 0.0]);

        let h2 = provider.sweep_capsule([0.0, 0.0, 200.0], v, 42.0, 80.0);
        assert!(!h2.hit);
        assert_eq!(h2.fraction, 1.0);
        assert_eq!(h2.end, [0.0, 0.0, 200.0]);

        assert!(provider.find_floor(v, 42.0, 80.0, 100.0).is_none());
        assert!(!provider.encroaches_world(v, 42.0, 80.0));
    }

    let bad_caps = [
        (0.0, 80.0),
        (42.0, 0.0),
        (-42.0, 80.0),
        (42.0, -80.0),
        (f32::NAN, 80.0),
        (42.0, f32::NAN),
        (f32::INFINITY, 80.0),
        (42.0, f32::NEG_INFINITY),
    ];
    for (r, h) in bad_caps {
        let sweep = provider.sweep_capsule([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], r, h);
        assert!(!sweep.hit, "invalid capsule ({r}, {h}) must return safe no-hit");
        assert_eq!(sweep.fraction, 1.0);
        assert_eq!(sweep.normal, [0.0, 0.0, 0.0]);
        assert!(provider.find_floor([0.0, 0.0, 200.0], r, h, 300.0).is_none());
        assert!(!provider.encroaches_world([0.0, 0.0, 0.0], r, h));
    }

    // Invalid max_drop values return None cleanly.
    for bad_drop in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(provider.find_floor([0.0, 0.0, 200.0], 42.0, 80.0, bad_drop).is_none());
    }
}
