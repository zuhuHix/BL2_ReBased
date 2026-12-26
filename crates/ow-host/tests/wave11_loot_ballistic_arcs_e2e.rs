//! Wave 11 #5 synthetic E2E verification for collision-aware ballistic loot drop arcs
//! (`crates/ow-host/src/loot.rs` + `crates/ow-host/src/play/world_impl_b.rs`).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). AGENTS.md rule 9: synthetic fixtures only.

use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_host::loadout::{GestaltParts, LoadoutSlot, WeaponFamily};
use ow_host::loot::{
    AUTO_PICKUP_RADIUS_UU, AUTO_PICKUP_SETTLE_SEC, BossLootPoolKind, LOOT_COLLISION_RADIUS_UU,
    LOOT_REST_Z_OFFSET_UU, LootPickupKind, LootWorldState, MAX_ACTIVE_GROUND_PICKUPS,
    PERCHED_CONTAINER_REVEAL_FRACTION, StaticPickupFlavor,
};
use ow_host::weapon::WeaponStats;

fn box_brush(min: [f64; 3], max: [f64; 3], source: u32) -> Brush {
    let verts = vec![
        [min[0], min[1], min[2]],
        [max[0], min[1], min[2]],
        [max[0], max[1], min[2]],
        [min[0], max[1], min[2]],
        [min[0], min[1], max[2]],
        [max[0], min[1], max[2]],
        [max[0], max[1], max[2]],
        [min[0], max[1], max[2]],
    ];
    let tris: [[u32; 3]; 12] = [
        [0, 3, 2], [0, 2, 1], // -Z
        [4, 5, 6], [4, 6, 7], // +Z
        [0, 1, 5], [0, 5, 4], // -Y
        [2, 3, 7], [2, 7, 6], // +Y
        [1, 2, 6], [1, 6, 5], // +X
        [3, 0, 4], [3, 4, 7], // -X
    ];
    Brush::from_hull(&verts, &tris, source).expect("valid synthetic box brush")
}

fn synthetic_cliff_arena(half_xy: f64, floor_z: f64, wall_height: f64) -> CollisionWorld {
    let thick = 24.0;
    let outer = half_xy + thick;
    let top_z = floor_z + wall_height;
    CollisionWorld::new(vec![
        box_brush([-outer, -outer, floor_z - thick], [outer, outer, floor_z], 1),
        box_brush([half_xy, -outer, floor_z - thick], [outer, outer, top_z], 2),
        box_brush([-outer, -outer, floor_z - thick], [-half_xy, outer, top_z], 3),
        box_brush([-outer, half_xy, floor_z - thick], [outer, outer, top_z], 4),
        box_brush([-outer, -outer, floor_z - thick], [outer, -half_xy, top_z], 5),
    ])
}

fn synthetic_weapon(title: &str, rarity: &str, family: WeaponFamily) -> LoadoutSlot {
    let mut stats = WeaponStats::new(38.0, 0.18, Some(1.0), Some(5000.0));
    stats.clip_size = Some(14);
    stats.initial_clip = Some(14);
    LoadoutSlot::new(title, "Dahl", family, rarity, 6, stats, GestaltParts::default())
}

#[test]
fn ballistic_drop_bounces_off_vertical_wall_and_settles_on_walkable_floor() {
    let half_xy = 150.0_f64;
    let floor_z = 20.0_f64;
    let arena = synthetic_cliff_arena(half_xy, floor_z, 260.0);
    let mut state = LootWorldState::empty().with_seed(0x5731_3135_0001);

    let id = state.spawn_pickup_ballistic(
        [110.0, 0.0, (floor_z + 28.0) as f32],
        [460.0, 0.0, 210.0],
        (floor_z as f32) + LOOT_REST_Z_OFFSET_UU,
        LootPickupKind::Weapon {
            slot: Box::new(synthetic_weapon("Cliff Bounce Repeater", "Rare", WeaponFamily::Pistol)),
        },
        None,
        None,
    );

    let mut bounced = false;
    let mut reflected = false;
    for _ in 0..180 {
        state.step_with_collision(1.0 / 60.0, Some(&arena));
        let p = state.pickups().iter().find(|p| p.id == id).expect("pickup alive");
        assert!(
            f64::from(p.position[0]) <= half_xy - LOOT_COLLISION_RADIUS_UU + 0.25,
            "drop clipped behind +X wall at x={}: {:?}",
            half_xy,
            p.position
        );
        if let Some(flight) = p.ballistic {
            if flight.wall_bounces >= 1 {
                bounced = true;
            }
            if flight.velocity[0] < -20.0 {
                reflected = true;
            }
        }
    }

    assert!(bounced, "expected wall bounce against vertical cliff wall");
    assert!(reflected, "expected negative reflected X velocity after wall bounce");

    let settled = state.pickups().iter().find(|p| p.id == id).expect("pickup alive");
    assert!(!settled.is_airborne(), "pickup must settle cleanly on floor");
    let expected_z = (floor_z as f32) + LOOT_REST_Z_OFFSET_UU;
    assert!(
        (settled.position[2] - expected_z).abs() < 0.35,
        "expected floor z={expected_z}, got {:?}",
        settled.position
    );
}

#[test]
fn container_closed_lid_beam_suppression_and_auto_pickup_settle_delay() {
    let mut state = LootWorldState::empty().with_seed(0x5731_3135_0002);

    // 1. Perched chest drop stays beam-suppressed and non-interactive while lid is closed.
    let perched_id = state.spawn_perched_container_pickup(
        [0.0, 0.0, 32.0],
        0.0,
        0.0,
        LootPickupKind::Weapon {
            slot: Box::new(synthetic_weapon("Chest Carbine", "Epic", WeaponFamily::AssaultRifle)),
        },
        None,
        77,
        "Weapon_01",
        0.0,
    );
    assert!(
        state.loot_beams().is_empty(),
        "closed container drop must not emit a beam sticking through the lid"
    );
    assert!(
        state
            .pickups()
            .iter()
            .find(|p| p.id == perched_id)
            .is_some_and(|p| p.suppress_beam && p.non_interactive)
    );

    // Opening past PERCHED_CONTAINER_REVEAL_FRACTION reveals beam & interaction.
    let revealed = state.sync_cabinet_pickup_readiness(perched_id, PERCHED_CONTAINER_REVEAL_FRACTION);
    assert!(revealed, "pickup should become ready at reveal threshold");
    assert_eq!(state.loot_beams().len(), 1, "revealed chest item must emit its rarity beam");

    // 2. Ballistic auto-pickup consumable must respect AUTO_PICKUP_SETTLE_SEC = 0.55 s.
    let cash_id = state.spawn_pickup_ballistic(
        [10.0, 0.0, 24.0],
        [0.0, 0.0, 120.0],
        LOOT_REST_Z_OFFSET_UU,
        LootPickupKind::Cash { amount: 25 },
        Some(StaticPickupFlavor::CashStack),
        None,
    );
    assert!(
        (AUTO_PICKUP_SETTLE_SEC - 0.55).abs() < 1e-4,
        "AUTO_PICKUP_SETTLE_SEC invariant must stay 0.55 s"
    );

    // Advance to 0.40 s (< 0.55 s): must NOT auto-collect.
    state.step_with_collision(0.40, None);
    let early = state.collect_auto_pickups([10.0, 0.0, 0.0], AUTO_PICKUP_RADIUS_UU, |_| true);
    assert!(early.is_empty(), "auto-pickup must not vanish before AUTO_PICKUP_SETTLE_SEC");
    assert!(state.pickups().iter().any(|p| p.id == cash_id));

    // Advance past 0.55 s (total 0.65 s): MUST auto-collect cleanly.
    state.step_with_collision(0.25, None);
    let collected = state.collect_auto_pickups([10.0, 0.0, 0.0], AUTO_PICKUP_RADIUS_UU, |_| true);
    assert_eq!(collected.len(), 1, "settled consumable must auto-collect after 0.55 s");
    assert_eq!(collected[0].id, cash_id);
}

#[test]
fn multi_item_boss_fountain_spreads_radially_without_stacking_and_settles() {
    let floor_z = 0.0_f64;
    let arena = synthetic_cliff_arena(450.0, floor_z, 300.0);
    let mut state = LootWorldState::empty().with_seed(0x5731_3135_0003);

    let ids = state.spawn_boss_pool_loot(
        BossLootPoolKind::BoomBewm,
        [0.0, 0.0, floor_z as f32],
        0.25,
        8,
    );
    assert!(ids.len() >= 5, "boss fountain should spawn multiple drops");

    for _ in 0..220 {
        state.step_with_collision(1.0 / 60.0, Some(&arena));
    }

    assert!(
        state.pickups().iter().all(|p| !p.is_airborne()),
        "all boss fountain drops must settle"
    );

    let mut quadrants = [false; 4];
    let positions: Vec<[f32; 3]> = state.pickups().iter().map(|p| p.position).collect();
    let expected_z = (floor_z as f32) + LOOT_REST_Z_OFFSET_UU;
    for pos in &positions {
        assert!(pos.iter().all(|c| c.is_finite()));
        assert!(
            (pos[2] - expected_z).abs() < 0.35,
            "expected boss drop floor z={expected_z}, got {pos:?}"
        );
        let q = usize::from(pos[0] >= 0.0) + 2 * usize::from(pos[1] >= 0.0);
        quadrants[q] = true;
    }
    let populated_quadrants = quadrants.iter().filter(|&&q| q).count();
    assert!(
        populated_quadrants >= 3,
        "boss fountain must fan across multiple quadrants, got {quadrants:?}"
    );

    let mut min_dist = f64::INFINITY;
    for i in 0..positions.len() {
        for j in (i + 1)..positions.len() {
            let dx = f64::from(positions[i][0] - positions[j][0]);
            let dy = f64::from(positions[i][1] - positions[j][1]);
            let dist = ow_core::num::sqrt_f64(dx * dx + dy * dy);
            if dist < min_dist {
                min_dist = dist;
            }
        }
    }
    assert!(
        min_dist >= 12.0,
        "boss fountain drops must not stack identically (min_dist={min_dist})"
    );
}

#[test]
fn nan_inf_inputs_missing_collision_void_recovery_and_active_pickup_cap() {
    // 1. NaN/Inf velocity and spawn origin + missing collision world (None) settle cleanly.
    let mut state = LootWorldState::empty();
    let nan_id = state.spawn_pickup_ballistic(
        [f32::NAN, f32::INFINITY, 10.0],
        [f32::NEG_INFINITY, f32::NAN, f32::INFINITY],
        f32::NAN,
        LootPickupKind::Cash { amount: 10 },
        Some(StaticPickupFlavor::CashStack),
        None,
    );
    for _ in 0..90 {
        state.step_with_collision(1.0 / 60.0, None);
    }
    let p_nan = state.pickups().iter().find(|p| p.id == nan_id).expect("nan pickup");
    assert!(p_nan.position.iter().all(|c| c.is_finite()), "NaN/Inf must sanitize to finite pos");
    assert!(!p_nan.is_airborne(), "sanitized drop must settle deterministically");

    // 2. Empty collision world (no floor hit) triggers void-fall recovery back to spawn origin!
    let empty_world = CollisionWorld::new(Vec::new());
    let mut void_state = LootWorldState::empty();
    let spawn_origin = [220.0_f32, -140.0, 50.0];
    let safe_floor = 26.0_f32;
    let void_id = void_state.spawn_pickup_ballistic(
        spawn_origin,
        [180.0, 90.0, 0.0],
        safe_floor,
        LootPickupKind::Weapon {
            slot: Box::new(synthetic_weapon("Void Safe Pistol", "Common", WeaponFamily::Pistol)),
        },
        None,
        None,
    );
    for _ in 0..240 {
        void_state.step_with_collision(1.0 / 60.0, Some(&empty_world));
    }
    let recovered = void_state
        .pickups()
        .iter()
        .find(|p| p.id == void_id)
        .expect("void pickup recovered");
    assert!(!recovered.is_airborne(), "void drop must settle after recovery");
    assert!(
        (recovered.position[0] - spawn_origin[0]).abs() < 1e-3
            && (recovered.position[1] - spawn_origin[1]).abs() < 1e-3
            && (recovered.position[2] - safe_floor).abs() < 1e-3,
        "expected recovery to ({}, {}, {}), got {:?}",
        spawn_origin[0],
        spawn_origin[1],
        safe_floor,
        recovered.position
    );

    // 3. MAX_ACTIVE_GROUND_PICKUPS caps active ground pickups while preserving perched container items.
    let mut cap_state = LootWorldState::empty();
    let perched_id = cap_state.spawn_perched_container_pickup(
        [0.0, 0.0, 32.0],
        0.0,
        0.0,
        LootPickupKind::Weapon {
            slot: Box::new(synthetic_weapon("Protected Chest Gun", "Legendary", WeaponFamily::Smg)),
        },
        None,
        99,
        "Weapon_01",
        1.0,
    );
    for i in 0..(MAX_ACTIVE_GROUND_PICKUPS + 25) {
        cap_state.spawn_pickup_ballistic(
            [i as f32, 0.0, 20.0],
            [0.0, 0.0, 80.0],
            6.0,
            LootPickupKind::Cash { amount: (i + 1) as u32 },
            Some(StaticPickupFlavor::CashStack),
            None,
        );
    }
    let non_perched_count = cap_state.pickups().iter().filter(|p| !p.perched).count();
    assert_eq!(
        non_perched_count, MAX_ACTIVE_GROUND_PICKUPS,
        "active non-perched ground pickups must be capped at MAX_ACTIVE_GROUND_PICKUPS"
    );
    assert!(
        cap_state.pickups().iter().any(|p| p.id == perched_id && p.perched),
        "perched container item must never be evicted by the ground pickup cap"
    );
}
