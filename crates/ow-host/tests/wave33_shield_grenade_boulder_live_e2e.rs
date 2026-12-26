//! Wave 33 Live Combat Wiring E2E Tests (`play/combat.rs`):
//! - 6 Shield Archetypes (`#1480` `ShieldArchetype`: `Amp`, `Nova` with armed-after-recharge guard,
//!   `Spike` non-recursive melee retaliation, `Booster` pickup spawn, `Turtle` max-HP penalty,
//!   `TedioreFastRecharge` delay multiplier).
//! - 5 Grenade Delivery Modes (`#1480` `GrenadeDeliveryKind`: `Lobbed`, `Longbow` instant raycast
//!   teleport, `Rubberized` damped bounce, `Homing` target steering, `Mirv` bounded `<= 10` child
//!   split & detonation).
//! - Live Shootable Bullymong Boulders (`spawn_counterplay_boulder` + mid-air shoot-down ray
//!   interception with shatter VFX/audio & zero player impact), Skag Open-Mouth Crits
//!   (`skag_mouth_crit_multiplier`), and automatic Squad Cover Assignment on encounter ticks.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Pure-CPU tests (zero `wgpu::Instance`/`request_device`), invented synthetic fixtures only
//! (`AGENTS.md` Rule 9), zero Gearbox payloads. Host combat tunings remain **UNVERIFIED**.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::units::Rotator;

use ow_host::ai::{
    BoulderMaterial, BoulderSpawnSpec, CoverSurfaceKind, ScriptedEnemySpawn, SkagTier,
    WorldEncounterDirector, WorldEnemyKind,
};
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::projectiles::{
    GrenadeDelivery, GrenadeDeliveryKind, MAX_MIRV_CHILD_COUNT,
};
use ow_host::sim::Simulation;
use ow_host::stats::{ShieldArchetype, StatElement, TEDIORE_FAST_RECHARGE_DELAY_MULT};
use ow_host::vfx::VfxElement;
use ow_host::weapon_firing_data::DamageElement;

const FRAME_60: Duration = Duration::from_micros(16_667);

fn box_brush(lo: V3, hi: V3, source: u32) -> Brush {
    let pts: Vec<V3> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    Brush::from_hull(&pts, &[], source).expect("valid synthetic floor brush")
}

fn flat_arena() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-10_000.0, -10_000.0, -200.0],
        [10_000.0, 10_000.0, 0.0],
        0,
    )])
}

fn standing_mover() -> Mover {
    Mover::spawn(MovementParams::maya(), [0.0, 0.0, 82.0], Rotator::new(0, 0, 0))
}

fn spawn_enemy(
    director: &mut WorldEncounterDirector,
    scripted_id: &str,
    archetype: WorldEnemyKind,
    location: [f64; 3],
    max_hp: f32,
) -> u64 {
    director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: scripted_id.to_string(),
                level_name: "SynthWave33Arena_P".to_string(),
                location,
                yaw_deg: 180.0,
                archetype,
                level: 10,
                max_hp_override: Some(max_hp),
                max_shield_override: Some(0.0),
                display_name_override: Some(scripted_id.to_string()),
                boss_id: None,
                encounter_tag: Some("wave33_live_e2e".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn synthetic world enemy")
}

fn make_world(director: WorldEncounterDirector) -> PlayWorld {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(flat_arena(), standing_mover(), None, stats)
        .with_player_level(10)
        .with_host_health(500.0, 500.0)
        .with_host_shield(200.0, 200.0, 2.0, 100.0)
        .with_world_encounters(director);
    let _ = sim.step(&[], FRAME_60).expect("initial sync step");
    sim
}

// ================================================================================================
// 1. Amp Shield LIVE: Full-Shield Bonus + Self-Drain, Zero Sub-Full Proc, NaN Safety
// ================================================================================================

#[test]
fn wave33_amp_shield_live_full_bonus_drain_and_no_subfull_proc() {
    let dir = WorldEncounterDirector::new(Vec::new(), 33001).with_enemy_level(10);
    let mut sim = make_world(dir);
    sim.set_live_shield_archetype(ShieldArchetype::Amp {
        amp_damage: 150.0,
        amp_drain: 60.0,
    });

    // Full shield (200/200): grants +150 Amp bonus -> 250.0 total and drains shield to 140.0.
    let first_shot = sim.apply_live_amp_shot_damage(100.0);
    assert!(
        (first_shot - 250.0).abs() < 1e-3,
        "Full-shield Amp shot must deal 100 + 150 = 250, got {first_shot}"
    );
    assert!(
        (sim.host_shield() - 140.0).abs() < 1e-3,
        "Full-shield Amp shot must drain shield from 200 to 140, got {}",
        sim.host_shield()
    );

    // Sub-full shield (140/200): grants ZERO Amp bonus and ZERO drain (no duplicate proc).
    let second_shot = sim.apply_live_amp_shot_damage(100.0);
    assert!(
        (second_shot - 100.0).abs() < 1e-3,
        "Sub-full Amp shot must deal exact 100.0, got {second_shot}"
    );
    assert!(
        (sim.host_shield() - 140.0).abs() < 1e-3,
        "Sub-full Amp shot must not drain shield further, got {}",
        sim.host_shield()
    );

    // Non-finite base damage guard: returns 0.0 safely without corrupting shield.
    let nan_shot = sim.apply_live_amp_shot_damage(f32::NAN);
    assert_eq!(nan_shot, 0.0);
    assert!(sim.host_shield().is_finite());
}

// ================================================================================================
// 2. Nova Shield LIVE: Single Burst on Break + Strict Armed-After-Full-Recharge Guard
// ================================================================================================

#[test]
fn wave33_nova_shield_live_single_burst_and_full_recharge_rearm() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 33002).with_enemy_level(10);
    let near_enemy = spawn_enemy(
        &mut dir,
        "nova_near",
        WorldEnemyKind::PsychoMelee,
        [200.0, 0.0, 82.0],
        2_000.0,
    );
    let far_enemy = spawn_enemy(
        &mut dir,
        "nova_far",
        WorldEnemyKind::PsychoMelee,
        [2_500.0, 0.0, 82.0],
        2_000.0,
    );

    let mut sim = make_world(dir).with_host_shield(100.0, 100.0, 0.10, 200.0);
    sim.set_live_shield_archetype(ShieldArchetype::Nova {
        element: StatElement::Shock,
        nova_damage: 300.0,
        nova_radius_uu: 600.0,
        armed: true,
    });

    // Break shield from 100 -> 0 via incoming enemy hit: Nova fires ONCE!
    sim.apply_incoming_enemy_hit_for_test(
        100.0,
        [200.0, 0.0, 82.0],
        &format!("world_enemy_{near_enemy}"),
        "world_encounter_projectile",
    );
    assert!((sim.host_shield() - 0.0).abs() < 1e-3);
    let hp_after_first = sim.world_encounters().expect("dir").enemy(near_enemy).expect("near").hp;
    assert!(
        hp_after_first < 1_750.0,
        "First Nova break must damage near enemy by ~300, got HP={hp_after_first}"
    );
    let far_hp = sim.world_encounters().expect("dir").enemy(far_enemy).expect("far").hp;
    assert!(
        (far_hp - 2_000.0).abs() < 1e-3,
        "Out-of-radius enemy must stay untouched by Nova, got HP={far_hp}"
    );

    // Partial recharge (50/100) + step -> Nova MUST stay disarmed!
    sim = sim.with_host_shield(50.0, 100.0, 0.10, 200.0);
    assert!(!sim.sync_shield_archetype_recharge());
    sim.apply_incoming_enemy_hit_for_test(
        50.0,
        [200.0, 0.0, 82.0],
        &format!("world_enemy_{near_enemy}"),
        "world_encounter_projectile",
    );
    let hp_after_partial_break = sim
        .world_encounters()
        .expect("dir")
        .enemy(near_enemy)
        .expect("near")
        .hp;
    assert!(
        (hp_after_partial_break - hp_after_first).abs() < 1e-3,
        "Breaking a partially recharged Nova shield must NEVER re-fire Nova! before={hp_after_first} after={hp_after_partial_break}"
    );

    // Step long enough for shield delay (0.10 s) + full recharge (0.50 s) -> Nova auto-rearms!
    for _ in 0..60 {
        let _ = sim.step(&[], FRAME_60).expect("recharge step");
    }
    assert!(
        (sim.host_shield() - 100.0).abs() < 1e-2,
        "Shield must reach full 100.0 after recharge steps, got {}",
        sim.host_shield()
    );

    // Break shield from full 100 -> 0 again: Nova fires a SECOND time!
    sim.apply_incoming_enemy_hit_for_test(
        100.0,
        [200.0, 0.0, 82.0],
        &format!("world_enemy_{near_enemy}"),
        "world_encounter_projectile",
    );
    let hp_after_second = sim
        .world_encounters()
        .expect("dir")
        .enemy(near_enemy)
        .expect("near")
        .hp;
    assert!(
        hp_after_second < hp_after_first - 200.0,
        "Re-armed Nova must fire again after full recharge! first={hp_after_first} second={hp_after_second}"
    );
}

// ================================================================================================
// 3. Spike, Booster, Turtle & TedioreFastRecharge Shield Archetypes LIVE
// ================================================================================================

#[test]
fn wave33_spike_booster_turtle_and_tediore_shields_live() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 33003).with_enemy_level(10);
    let melee_attacker = spawn_enemy(
        &mut dir,
        "spike_psycho",
        WorldEnemyKind::PsychoMelee,
        [120.0, 0.0, 82.0],
        1_000.0,
    );
    let mut sim = make_world(dir).with_host_shield(200.0, 200.0, 4.0, 50.0);

    // --- Spike: melee retaliation while shield > 0, zero on ranged or depleted shield ---
    sim.set_live_shield_archetype(ShieldArchetype::Spike {
        element: StatElement::Corrosive,
        spike_damage: 125.0,
    });
    sim.apply_incoming_enemy_hit_for_test(
        40.0,
        [120.0, 0.0, 82.0],
        &format!("world_enemy_{melee_attacker}"),
        "world_encounter_melee",
    );
    let hp_after_spike = sim
        .world_encounters()
        .expect("dir")
        .enemy(melee_attacker)
        .expect("attacker")
        .hp;
    assert!(
        hp_after_spike < 1_000.0,
        "Spike shield must retaliate against melee attacker while shield > 0, got HP={hp_after_spike}"
    );

    // Ranged hit must NOT trigger Spike melee retaliation.
    sim.apply_incoming_enemy_hit_for_test(
        20.0,
        [120.0, 0.0, 82.0],
        &format!("world_enemy_{melee_attacker}"),
        "world_encounter_projectile",
    );
    let hp_after_ranged = sim
        .world_encounters()
        .expect("dir")
        .enemy(melee_attacker)
        .expect("attacker")
        .hp;
    assert!(
        (hp_after_ranged - hp_after_spike).abs() < 1e-3,
        "Ranged hit must not trigger Spike melee retaliation"
    );

    // --- Booster: non-breaking shield hit spawns booster pickup ---
    sim.set_live_shield_archetype(ShieldArchetype::Booster {
        drop_chance: 1.0,
        restore_frac: 0.25,
    });
    assert_eq!(sim.wave33_booster_pickups_spawned(), 0);
    sim.apply_incoming_enemy_hit_for_test(
        20.0,
        [120.0, 0.0, 82.0],
        &format!("world_enemy_{melee_attacker}"),
        "world_encounter_projectile",
    );
    assert_eq!(
        sim.wave33_booster_pickups_spawned(),
        1,
        "Booster shield with 100% chance must spawn pickup on non-breaking shield hit"
    );
    assert!(
        (sim.wave33_last_booster_restore() - 50.0).abs() < 1e-3,
        "Booster restore must be 25% of 200 max shield = 50.0, got {}",
        sim.wave33_last_booster_restore()
    );

    // --- Turtle: applies max-HP penalty (>= 1.0) without double-subtracting & restores cleanly ---
    sim.set_live_shield_archetype(ShieldArchetype::Turtle {
        max_hp_penalty: 150.0,
    });
    assert!(
        (sim.host_health() - 350.0).abs() < 1e-3,
        "Turtle -150 penalty on 500 HP must clamp health/max to 350.0, got {}",
        sim.host_health()
    );
    sim.set_live_shield_archetype(ShieldArchetype::Turtle {
        max_hp_penalty: 99_999.0,
    });
    assert!(
        (sim.host_health() - 1.0).abs() < 1e-3,
        "Huge Turtle penalty must clamp strictly >= 1.0, got {}",
        sim.host_health()
    );
    sim.set_live_shield_archetype(ShieldArchetype::TedioreFastRecharge);
    assert!(
        (sim.host_max_health_live() - 500.0).abs() < 1e-3,
        "Switching away from Turtle must restore base max HP 500.0, got {}",
        sim.host_max_health_live()
    );

    // --- TedioreFastRecharge: 0.55x recharge delay multiplier ---
    let eff_delay = sim.effective_shield_recharge_delay();
    let expected = 4.0 * TEDIORE_FAST_RECHARGE_DELAY_MULT;
    assert!(
        (eff_delay - expected).abs() < 1e-3,
        "TedioreFastRecharge must scale 4.0 s delay by {TEDIORE_FAST_RECHARGE_DELAY_MULT} -> {expected}, got {eff_delay}"
    );
}

// ================================================================================================
// 4. 5 Grenade Delivery Modes LIVE (Longbow, MIRV <= 10 Cap, Homing, Rubberized, Lobbed)
// ================================================================================================

#[test]
fn wave33_five_grenade_delivery_modes_live_in_playworld() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 33004).with_enemy_level(10);
    let target_id = spawn_enemy(
        &mut dir,
        "grenade_target",
        WorldEnemyKind::PsychoMelee,
        [800.0, 0.0, 82.0],
        2_000.0,
    );
    let mut sim = make_world(dir);
    sim.set_grenade_count(10, 10);

    // 1) Longbow: instant raycast teleport straight to aimed enemy at x=800 + detonation damage!
    sim.set_live_grenade_delivery_kind(GrenadeDeliveryKind::Longbow);
    let longbow_id = sim
        .throw_live_grenade_with_delivery(
            GrenadeDeliveryKind::Longbow,
            250.0,
            300.0,
            0.05,
            VfxElement::Explosive,
        )
        .expect("Longbow throw succeeds");
    let placed = sim
        .grenade_pool()
        .active()
        .iter()
        .find(|g| g.id == longbow_id)
        .expect("Longbow grenade active");
    assert!(
        (placed.pos[0] - 800.0).abs() < 25.0,
        "Longbow must instantly teleport near aimed enemy x=800, got pos={:?}",
        placed.pos
    );
    for _ in 0..10 {
        let _ = sim.step(&[], FRAME_60).expect("step longbow");
    }
    let hp_after_longbow = sim
        .world_encounters()
        .expect("dir")
        .enemy(target_id)
        .expect("target")
        .hp;
    assert!(
        hp_after_longbow < 2_000.0,
        "Longbow detonation must damage aimed enemy, got HP={hp_after_longbow}"
    );

    // 2) MIRV: excessive child_count=99 clamped strictly <= MAX_MIRV_CHILD_COUNT (10) & splits!
    let mirv_id = sim
        .throw_live_grenade_with_delivery(
            GrenadeDeliveryKind::Mirv {
                child_count: 99,
                child_spread_uu: 150.0,
            },
            200.0,
            260.0,
            0.05,
            VfxElement::Fire,
        )
        .expect("MIRV throw succeeds");
    let mirv_g = sim
        .grenade_pool()
        .active()
        .iter()
        .find(|g| g.id == mirv_id)
        .expect("MIRV parent active");
    assert!(
        mirv_g.spec.child_count <= MAX_MIRV_CHILD_COUNT && mirv_g.spec.child_count > 0,
        "MIRV child_count must be clamped to 1..={MAX_MIRV_CHILD_COUNT}, got {}",
        mirv_g.spec.child_count
    );
    let mut saw_children = false;
    for _ in 0..12 {
        let _ = sim.step(&[], FRAME_60).expect("step mirv");
        let child_cnt = sim.grenade_pool().active().iter().filter(|g| g.is_child).count();
        if child_cnt > 0 {
            assert!(
                child_cnt <= usize::from(MAX_MIRV_CHILD_COUNT),
                "Spawned MIRV children must never exceed {MAX_MIRV_CHILD_COUNT}, got {child_cnt}"
            );
            saw_children = true;
            break;
        }
    }
    assert!(saw_children, "MIRV parent detonation must spawn bounded child sub-grenades");

    // 3) Homing: steers cleanly toward nearest live enemy + live throw!
    let steered = sim.eval_live_homing_grenade_steer(
        [100.0, 0.0, 82.0],
        [0.0, 600.0, 0.0],
        600.0,
        8.0,
        0.1,
    );
    assert!(
        steered[0] > 0.0 && steered.iter().all(|c| c.is_finite()),
        "Homing steer must bend velocity toward enemy at +X, got {steered:?}"
    );
    let homing_id = sim
        .throw_live_grenade_with_delivery(
            GrenadeDeliveryKind::Homing,
            180.0,
            240.0,
            0.5,
            VfxElement::Shock,
        )
        .expect("Homing throw succeeds");
    assert!(sim
        .grenade_pool()
        .active()
        .iter()
        .any(|g| g.id == homing_id && g.spec.delivery == GrenadeDelivery::Homing));

    // 4) Rubberized: damped bounce reflection + NaN guard + live throw!
    let bounced = PlayWorld::eval_live_rubberized_grenade_bounce(
        [200.0, 0.0, -400.0],
        [0.0, 0.0, 1.0],
        0.75,
    );
    assert!(
        bounced[2] > 0.0 && bounced.iter().all(|c| c.is_finite()),
        "Rubberized bounce off floor normal must invert Z upward, got {bounced:?}"
    );
    assert_eq!(
        PlayWorld::eval_live_rubberized_grenade_bounce([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], 0.8),
        [0.0, 0.0, 0.0]
    );
    let rub_id = sim
        .throw_live_grenade_with_delivery(
            GrenadeDeliveryKind::Rubberized,
            150.0,
            220.0,
            0.8,
            VfxElement::Corrosive,
        )
        .expect("Rubberized throw succeeds");
    assert!(sim
        .grenade_pool()
        .active()
        .iter()
        .any(|g| g.id == rub_id && g.spec.delivery == GrenadeDelivery::Rubberized));

    // 5) Lobbed + non-finite damage rejection!
    assert!(
        sim.throw_live_grenade_with_delivery(
            GrenadeDeliveryKind::Lobbed,
            f32::NAN,
            200.0,
            1.0,
            VfxElement::Explosive,
        )
        .is_none(),
        "NaN grenade damage must be rejected safely"
    );
    let lob_id = sim
        .throw_live_grenade_with_delivery(
            GrenadeDeliveryKind::Lobbed,
            150.0,
            220.0,
            1.0,
            VfxElement::Explosive,
        )
        .expect("Lobbed throw succeeds");
    assert!(sim
        .grenade_pool()
        .active()
        .iter()
        .any(|g| g.id == lob_id && g.spec.delivery == GrenadeDelivery::Lobbed));
}

// ================================================================================================
// 5. Shootable Bullymong Boulders LIVE: Mid-Air Shatter Before Player Impact
// ================================================================================================

#[test]
fn wave33_shootable_bullymong_boulder_shatters_midair_before_player_impact() {
    let dir = WorldEncounterDirector::new(Vec::new(), 33005).with_enemy_level(10);
    let mut sim = make_world(dir);
    let hp_before = sim.host_health();
    let sh_before = sim.host_shield();

    // Spawn a Knuckle Dragger / Bullymong boulder flying directly toward the player's eye.
    let bid = sim
        .spawn_counterplay_boulder(BoulderSpawnSpec {
            attacker_id: 901,
            material: BoulderMaterial::Ice,
            start_pos: [600.0, 0.0, 140.0],
            initial_velocity: [-800.0, 0.0, 0.0],
            gravity_uu_s2: 0.0,
            flight_time_sec: 1.5,
            hitbox_radius_uu: 48.0,
            hp: 30.0,
            impact_damage: 95.0,
            blast_radius_uu: 180.0,
        })
        .expect("spawn counterplay boulder");
    assert!(bid > 0);
    assert_eq!(sim.active_counterplay_boulder_count(), 1);

    // Shoot the boulder mid-air along +X!
    let shatter = sim
        .try_intercept_counterplay_boulder_ray([0.0, 0.0, 140.0], [1.0, 0.0, 0.0], 2_000.0, 50.0)
        .expect("mid-air hitscan ray must intercept and shatter boulder");
    assert_eq!(shatter.boulder_id, bid);
    assert_eq!(sim.active_counterplay_boulder_count(), 0);
    assert_eq!(sim.total_counterplay_boulders_shattered(), 1);
    assert!(
        shatter.bonus_xp > 0,
        "Shattering a Bullymong boulder mid-air must award bonus XP"
    );

    // Step forward past the original impact time: player takes ZERO damage!
    for _ in 0..90 {
        let _ = sim.step(&[], FRAME_60).expect("step after boulder shatter");
    }
    assert!((sim.host_health() - hp_before).abs() < 1e-3);
    assert!((sim.host_shield() - sh_before).abs() < 1e-3);
}

// ================================================================================================
// 6. Skag Open-Mouth Crits & Automatic Squad Cover Assignment LIVE
// ================================================================================================

#[test]
fn wave33_skag_open_mouth_crit_scaling_and_squad_cover_live() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 33006).with_enemy_level(10);
    let skag_closed = spawn_enemy(
        &mut dir,
        "skag_closed",
        WorldEnemyKind::SkagPup,
        [450.0, -100.0, 82.0],
        2_000.0,
    );
    let skag_open = spawn_enemy(
        &mut dir,
        "skag_open",
        WorldEnemyKind::SkagPup,
        [450.0, 100.0, 82.0],
        2_000.0,
    );
    let _marauder = spawn_enemy(
        &mut dir,
        "cover_marauder",
        WorldEnemyKind::MarauderRanged,
        [700.0, 0.0, 82.0],
        1_000.0,
    );

    let mut sim = make_world(dir);
    assert!(sim.register_skag_pack_member(skag_closed, SkagTier::Adult, 0.0).is_some());
    assert!(sim.register_skag_pack_member(skag_open, SkagTier::Adult, 0.0).is_some());

    // Register left/right flank cover points for automatic encounter-tick squad cover assignment.
    assert!(sim.register_squad_cover_point(1, [100.0, -500.0, 82.0], CoverSurfaceKind::LowCrate, true, 64.0));
    assert!(sim.register_squad_cover_point(2, [100.0, 500.0, 82.0], CoverSurfaceKind::LowCrate, true, 64.0));

    // Trigger lunge/roar on `skag_open` so its mouth opens (`skag_mouth_crit_multiplier > 1.0`).
    assert!(sim.request_skag_pack_lunge(skag_open).is_some());
    // Step a few frames so the open-mouth crit window peaks AND squad cover ticks run!
    for _ in 0..20 {
        let _ = sim.step(&[], FRAME_60).expect("step skag & cover");
    }

    let closed_mult = sim.skag_mouth_crit_multiplier(skag_closed);
    let open_mult = sim.skag_mouth_crit_multiplier(skag_open);
    assert!(
        (closed_mult - 1.0).abs() < 1e-3,
        "Closed-mouth Skag crit multiplier must be 1.0, got {closed_mult}"
    );
    assert!(
        open_mult > 1.0,
        "Lunging/roaring Skag open-mouth crit multiplier must exceed 1.0, got {open_mult}"
    );

    // Apply identical crit direct hits to both Skags -> open-mouth Skag takes strictly more damage!
    assert!(sim.apply_maya_direct_hit_to_world_enemy(skag_closed, 100.0, DamageElement::Normal, true));
    assert!(sim.apply_maya_direct_hit_to_world_enemy(skag_open, 100.0, DamageElement::Normal, true));
    let dmg_closed = 2_000.0
        - sim
            .world_encounters()
            .expect("dir")
            .enemy(skag_closed)
            .expect("closed")
            .hp;
    let dmg_open = 2_000.0
        - sim
            .world_encounters()
            .expect("dir")
            .enemy(skag_open)
            .expect("open")
            .hp;
    assert!(
        dmg_open > dmg_closed * 1.15,
        "Open-mouth Skag crit damage ({dmg_open}) must strictly exceed closed-mouth ({dmg_closed}) with mult={open_mult}"
    );

    // Squad cover planner must have automatically assigned at least one flank/cover slot during ticks!
    assert!(
        sim.active_squad_flank_count() >= 1,
        "Encounter tick must assign squad cover slots automatically, got {}",
        sim.active_squad_flank_count()
    );
}
