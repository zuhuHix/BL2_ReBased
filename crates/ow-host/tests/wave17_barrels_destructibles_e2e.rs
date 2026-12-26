//! End-to-end tests for Wave 17 #2: elemental barrel chain-reactions, residual elemental hazard pools,
//! and destructible Bullymong / Ice / Skag piles.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! All tested values are synthetic; host barrel/hazard/pile tunings remain `UNVERIFIED` in the running game.

use ow_host::interact::{
    BARREL_CHAIN_DELAY_MAX_S, BARREL_CHAIN_DELAY_MIN_S, BARREL_DEFAULT_LEAK_FUSE_S, BARREL_MAX_CHAIN_DEPTH,
    BarrelBlastDescriptor, BarrelFieldState, BarrelLifecycleState, DestructiblePileKind, DestructiblePileState,
    ElementalBarrel, ElementalBarrelKind, MAX_BARREL_FIELD_COUNT, MAX_DESTRUCTIBLE_PILES, PileLootDropKind,
    PileSmashSource, barrel_chain_delay_s,
};
use ow_host::projectiles::{
    ElementalHazardField, ElementalHazardKind, ElementalHazardPool, HazardPoolTickEvent, MAX_ACTIVE_HAZARD_POOLS,
};
use ow_host::weapon_firing_data::DamageElement;

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn types_are_send_and_sync() {
    assert_send_sync::<ElementalBarrelKind>();
    assert_send_sync::<BarrelBlastDescriptor>();
    assert_send_sync::<BarrelLifecycleState>();
    assert_send_sync::<ElementalBarrel>();
    assert_send_sync::<BarrelFieldState>();
    assert_send_sync::<DestructiblePileKind>();
    assert_send_sync::<PileSmashSource>();
    assert_send_sync::<PileLootDropKind>();
    assert_send_sync::<DestructiblePileState>();
    assert_send_sync::<ElementalHazardKind>();
    assert_send_sync::<ElementalHazardPool>();
    assert_send_sync::<HazardPoolTickEvent>();
    assert_send_sync::<ElementalHazardField>();
}

#[test]
fn barrel_grazing_leaks_and_hisses_before_detonation() {
    let mut field = BarrelFieldState::new();
    let id = field
        .spawn_barrel(ElementalBarrelKind::Incendiary, [0.0, 0.0, 0.0])
        .expect("spawn barrel");
    assert_eq!(field.intact_count(), 1);

    // Light graze transitions Intact -> Leaking without immediate detonation.
    let immediate = field.apply_hit(id, 10.0, false);
    assert!(immediate.is_empty());
    let barrel = field.get(id).expect("barrel present");
    assert_eq!(
        barrel.state,
        BarrelLifecycleState::Leaking {
            fuse_remaining_s: BARREL_DEFAULT_LEAK_FUSE_S
        }
    );

    // Half-fuse tick keeps it leaking.
    let mid = field.tick(1.0);
    assert!(mid.is_empty());
    assert!(field.get(id).expect("barrel").state.is_leaking());

    // Final tick detonates cleanly and emits a Fire blast descriptor.
    let blasts = field.tick(1.05);
    assert_eq!(blasts.len(), 1);
    assert_eq!(blasts[0].barrel_id, id);
    assert_eq!(blasts[0].kind, ElementalBarrelKind::Incendiary);
    assert_eq!(blasts[0].element, DamageElement::Fire);
    assert!(blasts[0].spawns_hazard_pool);
    assert!(blasts[0].damage_at_distance(0.0) > 0.0);
    assert_eq!(blasts[0].damage_at_distance(blasts[0].radius_uu + 10.0), 0.0);
    assert_eq!(field.detonated_count(), 1);

    // One-shot idempotency: hitting or ticking again never re-detonates.
    assert!(field.apply_hit(id, 999.0, true).is_empty());
    assert!(field.tick(5.0).is_empty());
}

#[test]
fn staggered_three_barrel_chain_reaction_is_cycle_safe_and_bounded() {
    let mut field = BarrelFieldState::new();
    // Place 3 mutually overlapping barrels in a triangle so a naive implementation would recurse infinitely.
    let b1 = field
        .spawn_barrel(ElementalBarrelKind::Explosive, [0.0, 0.0, 0.0])
        .expect("b1");
    let b2 = field
        .spawn_barrel(ElementalBarrelKind::Shock, [160.0, 0.0, 0.0])
        .expect("b2");
    let b3 = field
        .spawn_barrel(ElementalBarrelKind::Corrosive, [80.0, 140.0, 0.0])
        .expect("b3");

    // Heavy/crit hit immediately detonates b1 and ignites b2 & b3 with staggered [0.18, 0.30] s fuses.
    let first = field.apply_hit(b1, 20.0, true);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].barrel_id, b1);
    assert_eq!(first[0].element, DamageElement::Explosive);
    assert!(!first[0].spawns_hazard_pool);

    for other in [b2, b3] {
        let state = field.get(other).expect("other barrel").state;
        match state {
            BarrelLifecycleState::Leaking { fuse_remaining_s } => {
                assert!(
                    fuse_remaining_s >= BARREL_CHAIN_DELAY_MIN_S - 1e-5
                        && fuse_remaining_s <= BARREL_CHAIN_DELAY_MAX_S + 1e-5,
                    "chain fuse {fuse_remaining_s} outside [{BARREL_CHAIN_DELAY_MIN_S}, {BARREL_CHAIN_DELAY_MAX_S}]"
                );
            }
            _ => panic!("expected Leaking state after chain ignition, got {state:?}"),
        }
        assert_eq!(field.get(other).expect("other").ignited_by, Some(b1));
        assert_eq!(field.get(other).expect("other").chain_depth, 1);
    }

    // Just before min chain delay: neither b2 nor b3 has detonated yet.
    assert!(field.tick(0.10).is_empty());

    // Advance past max chain delay: both detonate cleanly, total = 3 detonations, zero infinite loops.
    let chained = field.tick(0.30);
    assert_eq!(chained.len(), 2);
    let ids: Vec<u64> = chained.iter().map(|b| b.barrel_id).collect();
    assert_eq!(ids, vec![b2, b3]);
    assert_eq!(field.detonated_count(), 3);
    assert!(field.tick(10.0).is_empty());

    // Also verify chain-depth cap halts propagation cleanly.
    let mut deep_field = BarrelFieldState::new();
    let mut root = ElementalBarrel::new(1, ElementalBarrelKind::Slag, [0.0, 0.0, 0.0]);
    root.chain_depth = BARREL_MAX_CHAIN_DEPTH;
    let neighbor = ElementalBarrel::new(2, ElementalBarrelKind::Slag, [50.0, 0.0, 0.0]);
    assert!(deep_field.insert_barrel(root));
    assert!(deep_field.insert_barrel(neighbor));
    let root_blast = deep_field.apply_hit(1, 500.0, true);
    assert_eq!(root_blast.len(), 1);
    assert!(
        deep_field.get(2).expect("neighbor").state.is_intact(),
        "barrel at BARREL_MAX_CHAIN_DEPTH must not propagate further"
    );

    // Delay helper clamps nicely for edge/invalid distances.
    let d0 = barrel_chain_delay_s(0.0, 300.0);
    let d1 = barrel_chain_delay_s(300.0, 300.0);
    assert!((d0 - BARREL_CHAIN_DELAY_MIN_S).abs() < 1e-6);
    assert!((d1 - BARREL_CHAIN_DELAY_MAX_S).abs() < 1e-6);
    assert_eq!(barrel_chain_delay_s(f32::NAN, 300.0), BARREL_CHAIN_DELAY_MAX_S);
}

#[test]
fn barrel_field_bounds_and_nan_inf_zero_dt_safety() {
    let mut field = BarrelFieldState::new();
    // NaN/Inf positions are rejected.
    assert!(field.spawn_barrel(ElementalBarrelKind::Slag, [f32::NAN, 0.0, 0.0]).is_none());
    assert!(field.spawn_barrel(ElementalBarrelKind::Slag, [0.0, f32::INFINITY, 0.0]).is_none());

    // Bounded capacity respected.
    for i in 0..MAX_BARREL_FIELD_COUNT {
        assert!(field.spawn_barrel(ElementalBarrelKind::Incendiary, [i as f32, 0.0, 0.0]).is_some());
    }
    assert!(field.spawn_barrel(ElementalBarrelKind::Incendiary, [999.0, 0.0, 0.0]).is_none());

    // NaN/Inf/zero/negative hit damage & tick dt are safe no-ops.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -5.0] {
        assert!(field.apply_hit(1, bad, false).is_empty());
        assert!(field.tick(bad).is_empty());
    }
    assert_eq!(field.intact_count(), MAX_BARREL_FIELD_COUNT);

    // Object hint lossy parser.
    assert_eq!(
        ElementalBarrelKind::from_object_hint("WillowGame.FireBarrel_0"),
        Some(ElementalBarrelKind::Incendiary)
    );
    assert_eq!(
        ElementalBarrelKind::from_object_hint("Props.Acid_Barrel"),
        Some(ElementalBarrelKind::Corrosive)
    );
    assert_eq!(
        ElementalBarrelKind::from_object_hint("Props.ShockBarrel"),
        Some(ElementalBarrelKind::Shock)
    );
    assert_eq!(
        ElementalBarrelKind::from_object_hint("Props.SlagBarrel"),
        Some(ElementalBarrelKind::Slag)
    );
    assert_eq!(
        ElementalBarrelKind::from_object_hint("Props.ExplosiveBarrel"),
        Some(ElementalBarrelKind::Explosive)
    );
    assert_eq!(ElementalBarrelKind::from_object_hint("Props.Crate"), None);
}

#[test]
fn elemental_hazard_pools_tick_expire_and_guard_non_finite_inputs() {
    let mut hazards = ElementalHazardField::new();
    // Normal & Explosive do not spawn residual pools.
    assert!(hazards.spawn_from_element(DamageElement::Normal, [0.0, 0.0, 0.0], None).is_none());
    assert!(hazards.spawn_from_element(DamageElement::Explosive, [0.0, 0.0, 0.0], None).is_none());

    // Non-finite spawn rejected.
    assert!(
        hazards
            .spawn(
                ElementalHazardKind::FirePatch,
                [f64::NAN, 0.0, 0.0],
                200.0,
                15.0,
                0.35,
                2.0,
                None
            )
            .is_none()
    );

    // Spawn all four elemental hazard pool types.
    let fire_id = hazards
        .spawn(ElementalHazardKind::FirePatch, [0.0, 0.0, 0.0], 200.0, 20.0, 0.5, 1.6, Some(1))
        .expect("fire patch");
    let _acid_id = hazards
        .spawn_from_element(DamageElement::Corrosive, [300.0, 0.0, 0.0], Some(2))
        .expect("acid puddle");
    let _shock_id = hazards
        .spawn_from_element(DamageElement::Shock, [600.0, 0.0, 0.0], Some(3))
        .expect("electric field");
    let _slag_id = hazards
        .spawn_from_element(DamageElement::Slag, [900.0, 0.0, 0.0], Some(4))
        .expect("slag slick");
    assert_eq!(hazards.active_count(), 4);

    // Point containment check.
    let fire_pool = hazards.active().iter().find(|p| p.id == fire_id).expect("fire pool");
    assert!(fire_pool.contains_point([100.0, 0.0, 20.0], 64.0));
    assert!(!fire_pool.contains_point([250.0, 0.0, 0.0], 64.0));
    assert!(!fire_pool.contains_point([0.0, 0.0, 120.0], 64.0));

    // NaN / Inf / zero / negative dt are safe no-ops.
    for bad_dt in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
        assert!(hazards.step(bad_dt).is_empty());
    }

    // Step 0.55 s -> FirePatch emits tick #1.
    let ticks_1 = hazards.step(0.55);
    assert!(ticks_1.iter().any(|e| e.pool_id == fire_id && e.tick_index == 1 && (e.damage - 20.0).abs() < 1e-9));

    // Step 1.2 s more -> FirePatch (total 1.75 s > 1.6 s) emits remaining ticks and expires cleanly.
    let ticks_2 = hazards.step(1.2);
    assert!(ticks_2.iter().any(|e| e.pool_id == fire_id && e.tick_index == 2));
    assert!(hazards.active().iter().all(|p| p.id != fire_id), "expired fire patch must be pruned");

    // Step 10.0 s -> all remaining pools expire cleanly.
    let _ = hazards.step(10.0);
    assert_eq!(hazards.active_count(), 0);

    // Capacity bound evicts soonest-to-expire instead of growing unbounded.
    for i in 0..(MAX_ACTIVE_HAZARD_POOLS + 10) {
        assert!(
            hazards
                .spawn(
                    ElementalHazardKind::AcidPuddle,
                    [i as f64, 0.0, 0.0],
                    150.0,
                    10.0,
                    0.5,
                    5.0,
                    None
                )
                .is_some()
        );
    }
    assert_eq!(hazards.active_count(), MAX_ACTIVE_HAZARD_POOLS);
}

#[test]
fn destructible_piles_smash_with_idempotency_and_bounded_loot_pops() {
    let mut piles = DestructiblePileState::new();
    let p_bully = piles
        .spawn_pile(DestructiblePileKind::BullymongPile, [10.0, 20.0, 0.0], 111)
        .expect("bullymong pile");
    let p_ice = piles
        .spawn_pile(DestructiblePileKind::IcePile, [50.0, 20.0, 0.0], 222)
        .expect("ice pile");
    let p_skag = piles
        .spawn_pile(DestructiblePileKind::SkagPile, [90.0, 20.0, 0.0], 333)
        .expect("skag pile");
    assert_eq!(piles.intact_count(), 3);

    // [E] interact smashes immediately and emits 1..=3 finite upward pops.
    let drops_bully = piles.smash(p_bully, PileSmashSource::Interact);
    assert!((1..=3).contains(&drops_bully.len()));
    for d in &drops_bully {
        assert_eq!(d.pile_id, p_bully);
        assert!(d.origin.iter().all(|v| v.is_finite()));
        assert!(d.velocity.iter().all(|v| v.is_finite()));
        assert!(d.velocity[2] > 0.0, "loot pop must launch upward");
    }
    // Idempotency: smashing again via any source NEVER double-drops.
    assert!(piles.smash(p_bully, PileSmashSource::Interact).is_empty());
    assert!(piles.smash(p_bully, PileSmashSource::Melee).is_empty());
    assert!(piles.smash(p_bully, PileSmashSource::WeaponHit { damage: 999.0 }).is_empty());

    // Melee smashes immediately.
    let drops_ice = piles.smash(p_ice, PileSmashSource::Melee);
    assert!((1..=3).contains(&drops_ice.len()));
    assert!(piles.smash(p_ice, PileSmashSource::Melee).is_empty());

    // WeaponHit ignores NaN/negative damage, chips HP down, and smashes cleanly on lethal hit.
    assert!(piles.smash(p_skag, PileSmashSource::WeaponHit { damage: f32::NAN }).is_empty());
    assert!(piles.smash(p_skag, PileSmashSource::WeaponHit { damage: -10.0 }).is_empty());
    assert!(piles.smash(p_skag, PileSmashSource::WeaponHit { damage: 5.0 }).is_empty());
    assert!(!piles.get(p_skag).expect("skag pile").smashed);
    let drops_skag = piles.smash(p_skag, PileSmashSource::WeaponHit { damage: 25.0 });
    assert!((1..=3).contains(&drops_skag.len()));
    assert!(piles.get(p_skag).expect("skag pile").smashed);
    assert!(piles.smash(p_skag, PileSmashSource::WeaponHit { damage: 50.0 }).is_empty());
    assert_eq!(piles.smashed_count(), 3);

    // Non-finite spawn rejected & max capacity respected.
    assert!(piles.spawn_pile(DestructiblePileKind::IcePile, [f32::NAN, 0.0, 0.0], 1).is_none());
    let mut full = DestructiblePileState::new();
    for i in 0..MAX_DESTRUCTIBLE_PILES {
        assert!(full.spawn_pile(DestructiblePileKind::SkagPile, [i as f32, 0.0, 0.0], i as u64).is_some());
    }
    assert!(full.spawn_pile(DestructiblePileKind::SkagPile, [1.0, 2.0, 3.0], 9999).is_none());
}
