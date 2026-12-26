//! Wave 10 #2 Synthetic E2E Tests: All 10 Previously Unwired Maya Motion / Harmony / Cataclysm Skills
//! Live in `PlayWorld` (`play/combat.rs` + `skill_effects.rs`).
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Uses exclusively invented synthetic geometry, enemies, and skill allocations (`AGENTS.md` Rule 9).
//! Zero Gearbox payloads, zero verbatim dialogue, zero config-path literals.
//! Host-tuned combat/ricochet/radius/reflection constants remain **UNVERIFIED** against running
//! `Borderlands2.exe`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::units::Rotator;

use ow_host::ai::{ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind};
use ow_host::down::DownPhase;
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld, ProjectileDamageKind};
use ow_host::sim::Simulation;
use ow_host::skill_effects::{
    LiveMayaSkillModifiers, MayaSkillId, PhaselockActivationOutcome,
};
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
    location: [f64; 3],
    max_hp: f32,
) -> u64 {
    director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: scripted_id.to_string(),
                level_name: "SynthMayaArena_P".to_string(),
                location,
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::PsychoMelee,
                level: 10,
                max_hp_override: Some(max_hp),
                max_shield_override: Some(0.0),
                display_name_override: Some(scripted_id.to_string()),
                boss_id: None,
                encounter_tag: Some("wave10_maya_test".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn synthetic world enemy")
}

fn make_maya_world(director: WorldEncounterDirector, mods: LiveMayaSkillModifiers) -> PlayWorld {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(flat_arena(), standing_mover(), None, stats)
        .with_player_level(10)
        .with_host_health(500.0, 500.0)
        .with_world_encounters(director);
    sim.damage_host_shield(99_999.0);
    sim.apply_skill_modifiers(mods);
    // Sync target registry once so world enemies are addressable by apply_direct_hit.
    let _ = sim.step(&[], FRAME_60).expect("initial sync step");
    sim
}

fn maya_mods(ranks: &[(MayaSkillId, u8)]) -> LiveMayaSkillModifiers {
    LiveMayaSkillModifiers::from_maya_ranks(true, ranks)
}

// ================================================================================================
// 1. Harmony: Mind's Eye (Crit Damage +5%/rank, Melee Damage +6%/rank)
// ================================================================================================

#[test]
fn wave10_minds_eye_boosts_crit_and_melee_damage_at_rank_5() {
    // Baseline (rank 0): 100 base crit -> 2.0x = 200.0, melee mult = 1.0x.
    let mut dir0 = WorldEncounterDirector::new(Vec::new(), 10001).with_enemy_level(10);
    let e0 = spawn_enemy(&mut dir0, "me_target_0", [500.0, 0.0, 82.0], 2_000.0);
    let mut sim0 = make_maya_world(dir0, maya_mods(&[]));
    assert!((sim0.skill_runtime().live_melee_multiplier() - 1.0).abs() < 1e-5);
    assert!(sim0.apply_maya_direct_hit_to_world_enemy(e0, 100.0, DamageElement::Normal, true));
    let hp0 = sim0.world_encounters().expect("dir").enemy(e0).expect("e0").hp;
    assert!(
        (hp0 - (2_000.0 - 200.0)).abs() < 0.1,
        "rank 0 crit must deal exact 200.0, got remaining HP={hp0}"
    );

    // Rank 5: +25% crit damage (2.0 * 1.25 = 2.5x -> 250.0) and +30% melee (1.30x).
    let mut dir5 = WorldEncounterDirector::new(Vec::new(), 10002).with_enemy_level(10);
    let e5 = spawn_enemy(&mut dir5, "me_target_5", [500.0, 0.0, 82.0], 2_000.0);
    let mut sim5 = make_maya_world(dir5, maya_mods(&[(MayaSkillId::MindsEye, 5)]));
    assert!(
        (sim5.skill_runtime().live_melee_multiplier() - 1.30).abs() < 1e-5,
        "rank 5 Mind's Eye melee mult must be 1.30x, got {}",
        sim5.skill_runtime().live_melee_multiplier()
    );
    assert!(sim5.apply_maya_direct_hit_to_world_enemy(e5, 100.0, DamageElement::Normal, true));
    let hp5 = sim5.world_encounters().expect("dir").enemy(e5).expect("e5").hp;
    assert!(
        (hp5 - (2_000.0 - 250.0)).abs() < 0.1,
        "rank 5 Mind's Eye crit must deal exact 250.0 (2.0 * 1.25 * 100), got remaining HP={hp5}"
    );
}

// ================================================================================================
// 2. Harmony: Sustenance (Missing-Health Passive Regen While Alive Outside FFYL)
// ================================================================================================

#[test]
fn wave10_sustenance_regens_missing_health_while_alive_and_stops_at_full_or_ffyl() {
    // Rank 0: no regen over 1.0 s.
    let mut sim0 = make_maya_world(
        WorldEncounterDirector::new(Vec::new(), 10011).with_enemy_level(10),
        maya_mods(&[]),
    );
    sim0 = sim0.with_host_health(200.0, 500.0);
    for _ in 0..60 {
        let _ = sim0.step(&[], FRAME_60).expect("step");
    }
    assert!(
        (sim0.host_health() - 200.0).abs() < 0.05,
        "rank 0 Sustenance must not heal, got {}",
        sim0.host_health()
    );

    // Rank 5 (2%/s of missing HP): starting at 200/500 (300 missing) -> heals ~6.0 HP over 1.0 s.
    let mut sim5 = make_maya_world(
        WorldEncounterDirector::new(Vec::new(), 10012).with_enemy_level(10),
        maya_mods(&[(MayaSkillId::Sustenance, 5)]),
    );
    sim5 = sim5.with_host_health(200.0, 500.0);
    for _ in 0..60 {
        let _ = sim5.step(&[], FRAME_60).expect("step");
    }
    let gained = sim5.host_health() - 200.0;
    assert!(
        gained > 5.5 && gained < 6.5,
        "rank 5 Sustenance must regen ~5.94 HP over 1.0 s from 300 missing HP, gained {gained}"
    );

    // Full health -> stays at exact 500.0.
    let mut sim_full = make_maya_world(
        WorldEncounterDirector::new(Vec::new(), 10013).with_enemy_level(10),
        maya_mods(&[(MayaSkillId::Sustenance, 5)]),
    );
    for _ in 0..60 {
        let _ = sim_full.step(&[], FRAME_60).expect("step");
    }
    assert!((sim_full.host_health() - 500.0).abs() < 1e-3);

    // FFYL (downed) -> zero Sustenance regen (start below 50% HP gate so lethal hit enters FFYL).
    let mut sim_ffyl = make_maya_world(
        WorldEncounterDirector::new(Vec::new(), 10014).with_enemy_level(10),
        maya_mods(&[(MayaSkillId::Sustenance, 5)]),
    );
    sim_ffyl = sim_ffyl.with_host_health(200.0, 500.0);
    sim_ffyl.damage_host_shield(99_999.0);
    sim_ffyl.apply_incoming_enemy_hit_for_test(9_999.0, [200.0, 0.0, 82.0], "world_enemy_99", "world_encounter_melee");
    assert_eq!(sim_ffyl.host_down().phase(), DownPhase::Downed);
    let hp_down = sim_ffyl.host_health();
    for _ in 0..30 {
        let _ = sim_ffyl.step(&[], FRAME_60).expect("ffyl step");
    }
    assert_eq!(sim_ffyl.host_health(), hp_down, "Sustenance must not regen while in FFYL");
}

// ================================================================================================
// 3. Harmony: Life Tap (Kill-Skill Lifesteal)
// ================================================================================================

#[test]
fn wave10_life_tap_heals_on_damage_only_during_kill_skill_window() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 10021).with_enemy_level(10);
    let fodder = spawn_enemy(&mut dir, "lt_fodder", [400.0, 0.0, 82.0], 50.0);
    let tank = spawn_enemy(&mut dir, "lt_tank", [600.0, 0.0, 82.0], 5_000.0);
    let mut sim = make_maya_world(dir, maya_mods(&[(MayaSkillId::LifeTap, 5)]));
    sim = sim.with_host_health(200.0, 500.0);

    // Before any kill, Life Tap must NOT heal.
    assert!(sim.apply_maya_direct_hit_to_world_enemy(tank, 1000.0, DamageElement::Normal, false));
    assert!(
        (sim.host_health() - 200.0).abs() < 1e-3,
        "Life Tap must stay inactive before kill skill triggers, got {}",
        sim.host_health()
    );

    // Kill fodder -> activates Maya kill-skill window (7.0 s solo).
    assert!(sim.apply_maya_direct_hit_to_world_enemy(fodder, 100.0, DamageElement::Normal, false));
    assert!(sim.skill_runtime().is_kill_skill_active());
    let hp_before = sim.host_health();

    // Deal 1000 damage -> rank 5 Life Tap (6.0%) heals 60.0 HP!
    assert!(sim.apply_maya_direct_hit_to_world_enemy(tank, 1000.0, DamageElement::Normal, false));
    let healed = sim.host_health() - hp_before;
    assert!(
        (healed - 60.0).abs() < 0.5,
        "rank 5 Life Tap must heal exact 60.0 HP from 1000 dmg dealt, healed {healed}"
    );

    // After kill skills expire -> zero lifesteal again.
    sim.skill_runtime_mut().clear_kill_skills();
    let hp_after_expire = sim.host_health();
    assert!(sim.apply_maya_direct_hit_to_world_enemy(tank, 1000.0, DamageElement::Normal, false));
    assert!(
        (sim.host_health() - hp_after_expire).abs() < 1e-3,
        "Life Tap must stop healing after kill-skill expiry"
    );
}

// ================================================================================================
// 4. Harmony: Recompense (Health Damage Reflect With No Recursion)
// ================================================================================================

#[test]
fn wave10_recompense_reflects_health_damage_without_recursion_and_ignores_shield_hits() {
    // Rank 0: zero reflect.
    let mut dir0 = WorldEncounterDirector::new(Vec::new(), 10031).with_enemy_level(10);
    let e0 = spawn_enemy(&mut dir0, "rc_attacker_0", [150.0, 0.0, 82.0], 1_000.0);
    let mut sim0 = make_maya_world(dir0, maya_mods(&[]));
    let id0 = format!("world_enemy_{e0}");
    sim0.apply_incoming_enemy_hit_for_test(40.0, [150.0, 0.0, 82.0], &id0, "world_encounter_melee");
    let hp0 = sim0.world_encounters().expect("dir").enemy(e0).expect("e0").hp;
    assert!((hp0 - 1_000.0).abs() < 1e-3, "rank 0 must not reflect, attacker HP={hp0}");

    // Rank 5 (50% chance): hit repeatedly with health damage; verify at least one exact 40.0 reflect
    // occurs AND attacker never loses more than the reflected health damage (zero recursion!).
    let mut dir5 = WorldEncounterDirector::new(Vec::new(), 10032).with_enemy_level(10);
    let e5 = spawn_enemy(&mut dir5, "rc_attacker_5", [150.0, 0.0, 82.0], 5_000.0);
    let mut sim5 = make_maya_world(dir5, maya_mods(&[(MayaSkillId::Recompense, 5)]));
    let id5 = format!("world_enemy_{e5}");
    let mut reflected_hits = 0usize;
    let mut total_reflected = 0.0_f32;
    for _ in 0..10 {
        sim5 = sim5.with_host_health(500.0, 500.0);
        let before = sim5.world_encounters().expect("dir").enemy(e5).expect("e5").hp;
        sim5.apply_incoming_enemy_hit_for_test(40.0, [150.0, 0.0, 82.0], &id5, "world_encounter_melee");
        let after = sim5.world_encounters().expect("dir").enemy(e5).expect("e5").hp;
        let delta = before - after;
        if delta > 0.0 {
            assert!(
                (delta - 40.0).abs() < 0.1,
                "each Recompense reflection must equal exact 40.0 health damage (no recursion!), got {delta}"
            );
            reflected_hits += 1;
            total_reflected += delta;
        }
    }
    assert!(reflected_hits >= 1, "rank 5 Recompense (50% chance over 10 hits) must reflect at least once");
    assert!(total_reflected > 0.0);

    // Shield-only hit -> zero Recompense reflection!
    let mut sim_sh = make_maya_world(
        {
            let mut d = WorldEncounterDirector::new(Vec::new(), 10033).with_enemy_level(10);
            let _ = spawn_enemy(&mut d, "rc_shield_attacker", [150.0, 0.0, 82.0], 1_000.0);
            d
        },
        maya_mods(&[(MayaSkillId::Recompense, 5)]),
    );
    let sh_eid = *sim_sh.world_encounters().expect("dir").enemies().keys().next().expect("eid");
    sim_sh = sim_sh.with_host_shield(500.0, 500.0, 4.0, 25.0);
    let sh_id = format!("world_enemy_{sh_eid}");
    for _ in 0..8 {
        sim_sh.apply_incoming_enemy_hit_for_test(20.0, [150.0, 0.0, 82.0], &sh_id, "world_encounter_melee");
    }
    let sh_attacker_hp = sim_sh.world_encounters().expect("dir").enemy(sh_eid).expect("e").hp;
    assert!(
        (sh_attacker_hp - 1_000.0).abs() < 1e-3,
        "shield-only hits must never trigger Recompense reflection, attacker HP={sh_attacker_hp}"
    );
}

// ================================================================================================
// 5. Cataclysm: Reaper (+8%/rank Gun Damage vs Targets Strictly Above 50% Health)
// ================================================================================================

#[test]
fn wave10_reaper_applies_exact_40pct_bonus_above_half_hp_and_zero_at_or_below_half() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 10041).with_enemy_level(10);
    let eid = spawn_enemy(&mut dir, "reaper_bandit", [500.0, 0.0, 82.0], 1_000.0);
    let mut sim = make_maya_world(dir, maya_mods(&[(MayaSkillId::Reaper, 5)]));

    // At 1000/1000 (100% > 50%): 100 * 1.40 = 140.0 damage -> 860.0 remaining.
    assert!(sim.apply_maya_direct_hit_to_world_enemy(eid, 100.0, DamageElement::Normal, false));
    let hp1 = sim.world_encounters().expect("dir").enemy(eid).expect("e").hp;
    assert!(
        (hp1 - 860.0).abs() < 0.1,
        "Reaper rank 5 at 100% HP must deal 140.0 (remaining 860.0), got {hp1}"
    );

    // Drop enemy to exact 500/1000 (50.0%, NOT > 50%).
    let _ = sim.world_encounters_mut().expect("dir").apply_damage(eid, 360.0, None);
    let _ = sim.step(&[], FRAME_60).expect("sync hp to registry");
    let hp_mid = sim.world_encounters().expect("dir").enemy(eid).expect("e").hp;
    assert!((hp_mid - 500.0).abs() < 0.1);

    // At exact 50%: 100 * 1.00 = 100.0 damage -> 400.0 remaining.
    assert!(sim.apply_maya_direct_hit_to_world_enemy(eid, 100.0, DamageElement::Normal, false));
    let hp2 = sim.world_encounters().expect("dir").enemy(eid).expect("e").hp;
    assert!(
        (hp2 - 400.0).abs() < 0.1,
        "Reaper at exact 50% HP must deal baseline 100.0 (remaining 400.0), got {hp2}"
    );
}

// ================================================================================================
// 6. Cataclysm: Immolate (+10%/rank Bonus Fire Damage in Fight For Your Life)
// ================================================================================================

#[test]
fn wave10_immolate_adds_bonus_fire_damage_only_in_ffyl() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 10051).with_enemy_level(10);
    let eid = spawn_enemy(&mut dir, "immolate_bandit", [500.0, 0.0, 82.0], 2_000.0);
    let mut sim = make_maya_world(dir, maya_mods(&[(MayaSkillId::Immolate, 5)]));

    // While alive: 100.0 Kinetic hit -> exact 100.0 damage, zero Fire event.
    assert!(sim.apply_maya_direct_hit_to_world_enemy(eid, 100.0, DamageElement::Normal, false));
    let hp_alive = sim.world_encounters().expect("dir").enemy(eid).expect("e").hp;
    assert!(
        (hp_alive - 1_900.0).abs() < 0.1,
        "Immolate must NOT trigger while alive, remaining HP={hp_alive}"
    );
    assert!(
        !sim.projectile_damage_log()
            .iter()
            .any(|e| e.element == DamageElement::Fire && e.kind == ProjectileDamageKind::Direct)
    );

    // Enter FFYL (drop below 50% HP gate first so lethal hit downs Maya immediately).
    sim = sim.with_host_health(200.0, 500.0);
    sim.damage_host_shield(99_999.0);
    sim.apply_incoming_enemy_hit_for_test(9_999.0, [200.0, 0.0, 82.0], "world_enemy_77", "world_encounter_melee");
    assert_eq!(sim.host_down().phase(), DownPhase::Downed);

    // In FFYL: 100.0 Kinetic hit + 50.0 bonus Fire (50% * 1.5x Fire vs Flesh = 75.0) = 175.0 total!
    assert!(sim.apply_maya_direct_hit_to_world_enemy(eid, 100.0, DamageElement::Normal, false));
    let hp_ffyl = sim.world_encounters().expect("dir").enemy(eid).expect("e").hp;
    assert!(
        (hp_ffyl - (1_900.0 - 175.0)).abs() < 0.5,
        "Immolate rank 5 in FFYL must add +50 raw Fire (75.0 vs Flesh) for 175.0 total, got HP={hp_ffyl}"
    );
    assert!(
        sim.projectile_damage_log()
            .iter()
            .any(|e| e.element == DamageElement::Fire && e.damage > 70.0),
        "Immolate bonus must emit a Fire damage event"
    );
}

// ================================================================================================
// 7. Cataclysm: Chain Reaction (Phaselock Ricochet, Strictly 1-Hop Cap)
// ================================================================================================

#[test]
fn wave10_chain_reaction_ricochets_only_while_phaselocked_and_caps_at_one_hop() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 10061).with_enemy_level(10);
    let e1 = spawn_enemy(&mut dir, "cr_primary", [400.0, 0.0, 82.0], 5_000.0);
    let e2 = spawn_enemy(&mut dir, "cr_second", [650.0, 0.0, 82.0], 5_000.0);
    let e3 = spawn_enemy(&mut dir, "cr_third", [900.0, 0.0, 82.0], 5_000.0);
    let mut sim = make_maya_world(dir, maya_mods(&[(MayaSkillId::ChainReaction, 5)]));

    // Without Phaselock: 10 shots on e1 must NEVER ricochet onto e2 or e3.
    for _ in 0..10 {
        assert!(sim.apply_maya_direct_hit_to_world_enemy(e1, 100.0, DamageElement::Normal, false));
    }
    assert!((sim.world_encounters().expect("dir").enemy(e2).expect("e2").hp - 5_000.0).abs() < 1e-3);
    assert!((sim.world_encounters().expect("dir").enemy(e3).expect("e3").hp - 5_000.0).abs() < 1e-3);

    // Activate Phaselock on e1 -> fire shots until ricochet triggers (40%/shot across 20 shots).
    let outcome = sim.activate_maya_phaselock_detailed();
    assert!(matches!(outcome, PhaselockActivationOutcome::Lifted(_)));
    for _ in 0..20 {
        assert!(sim.apply_maya_direct_hit_to_world_enemy(e1, 100.0, DamageElement::Normal, false));
    }
    let hp2 = sim.world_encounters().expect("dir").enemy(e2).expect("e2").hp;
    let hp3 = sim.world_encounters().expect("dir").enemy(e3).expect("e3").hp;
    assert!(hp2 < 5_000.0, "Chain Reaction rank 5 must ricochet from e1 to nearby e2 while Phaselocked");
    assert!(
        (hp3 - 5_000.0).abs() < 1e-3,
        "Chain Reaction MUST be capped at 1 hop so e3 stays completely untouched (got hp3={hp3})"
    );
}

// ================================================================================================
// 8. Cataclysm: Blight Phoenix (Close-Range Fire + Corrosive Kill-Skill Aura)
// ================================================================================================

#[test]
fn wave10_blight_phoenix_damages_nearby_enemies_with_fire_and_corrosive_only_during_kill_skill() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 10071).with_enemy_level(10);
    let near = spawn_enemy(&mut dir, "bp_near", [200.0, 0.0, 82.0], 1_000.0);
    let far = spawn_enemy(&mut dir, "bp_far", [3_000.0, 0.0, 82.0], 1_000.0);
    let mut sim = make_maya_world(dir, maya_mods(&[(MayaSkillId::BlightPhoenix, 5)]));

    // Before kill-skill trigger: zero aura damage.
    for _ in 0..40 {
        let _ = sim.step(&[], FRAME_60).expect("step");
    }
    assert!((sim.world_encounters().expect("dir").enemy(near).expect("near").hp - 1_000.0).abs() < 1e-3);

    // Trigger kill skill and step 1.2 s -> at least 2 throttled 0.5 s pulses hit `near` (not `far`).
    assert!(sim.trigger_maya_enemy_kill_for_test());
    let mut saw_fire = false;
    let mut saw_corrosive = false;
    for _ in 0..72 {
        let snap = sim.step(&[], FRAME_60).expect("bp step");
        for &(_, elem, _) in &snap.elemental_bursts {
            if elem == VfxElement::Fire {
                saw_fire = true;
            }
            if elem == VfxElement::Corrosive {
                saw_corrosive = true;
            }
        }
    }
    let hp_near = sim.world_encounters().expect("dir").enemy(near).expect("near").hp;
    let hp_far = sim.world_encounters().expect("dir").enemy(far).expect("far").hp;
    assert!(hp_near < 1_000.0, "Blight Phoenix aura must damage nearby enemy within 512 uu (hp={hp_near})");
    assert!((hp_far - 1_000.0).abs() < 1e-3, "Blight Phoenix aura must NOT hit far enemy at 3000 uu (hp={hp_far})");
    assert!(saw_fire && saw_corrosive, "Blight Phoenix must emit both Fire and Corrosive VFX bursts");
}

// ================================================================================================
// 9. Motion: Kinetic Reflection (Kill-Skill Bullet DR + Deflection)
// ================================================================================================

#[test]
fn wave10_kinetic_reflection_reduces_bullet_damage_and_deflects_only_during_kill_skill() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 10081).with_enemy_level(10);
    let shooter = spawn_enemy(&mut dir, "kr_shooter", [400.0, 0.0, 82.0], 1_000.0);
    let mut sim = make_maya_world(dir, maya_mods(&[(MayaSkillId::KineticReflection, 5)]));
    let shooter_id = format!("world_enemy_{shooter}");

    // Inactive kill skill: full 100.0 bullet damage taken, shooter untouched.
    sim.apply_incoming_enemy_hit_for_test(100.0, [400.0, 0.0, 82.0], &shooter_id, "world_encounter_projectile");
    assert!(
        (sim.host_health() - 400.0).abs() < 0.1,
        "Kinetic Reflection inactive must take full 100 dmg, HP={}",
        sim.host_health()
    );
    assert!((sim.world_encounters().expect("dir").enemy(shooter).expect("s").hp - 1_000.0).abs() < 1e-3);

    // Active kill skill: rank 5 Kinetic Reflection grants 50% DR (takes 50.0 instead of 100.0)
    // and deflects damage back onto shooter!
    assert!(sim.trigger_maya_enemy_kill_for_test());
    sim.apply_incoming_enemy_hit_for_test(100.0, [400.0, 0.0, 82.0], &shooter_id, "world_encounter_projectile");
    assert!(
        (sim.host_health() - 350.0).abs() < 0.1,
        "Kinetic Reflection rank 5 must reduce 100 dmg to 50 dmg, HP={}",
        sim.host_health()
    );
    let shooter_hp = sim.world_encounters().expect("dir").enemy(shooter).expect("s").hp;
    assert!(
        shooter_hp < 1_000.0,
        "Kinetic Reflection rank 5 must deflect bullet damage back toward attacker, shooter HP={shooter_hp}"
    );
}

// ================================================================================================
// 10. Motion: Thoughtlock (Charm In Place, No Lift, Longer Duration/Cooldown, No Self-Damage)
// ================================================================================================

#[test]
fn wave10_thoughtlock_charms_in_place_without_lifting_and_suppresses_attacker_damage() {
    // Baseline Phaselock (no Thoughtlock): lifts enemy immobile with orb motion.
    let mut dir_std = WorldEncounterDirector::new(Vec::new(), 10091).with_enemy_level(10);
    let std_eid = spawn_enemy(&mut dir_std, "pl_std", [400.0, 0.0, 82.0], 1_000.0);
    let mut sim_std = make_maya_world(dir_std, maya_mods(&[]));
    let out_std = sim_std.activate_maya_phaselock_detailed();
    let PhaselockActivationOutcome::Lifted(std_plan) = out_std else {
        panic!("expected Lifted outcome for standard Phaselock, got {out_std:?}");
    };
    assert!(!std_plan.charms_target);
    assert!(sim_std.last_phaselock_orb_motion().is_some());
    assert!(
        sim_std.world_encounters().expect("dir").enemy(std_eid).expect("e").is_phaselocked(),
        "standard Phaselock must suspend enemy in WorldEncounterDirector"
    );

    // Thoughtlock rank 1: charms target in place (NO Z lift, +4 s duration, +3 s cooldown).
    let mut dir_tl = WorldEncounterDirector::new(Vec::new(), 10092).with_enemy_level(10);
    let tl_eid = spawn_enemy(&mut dir_tl, "pl_thoughtlock", [400.0, 0.0, 82.0], 1_000.0);
    let mut sim_tl = make_maya_world(dir_tl, maya_mods(&[(MayaSkillId::Thoughtlock, 1)]));
    let out_tl = sim_tl.activate_maya_phaselock_detailed();
    let PhaselockActivationOutcome::Lifted(tl_plan) = out_tl else {
        panic!("expected Lifted (charmed) outcome for Thoughtlock, got {out_tl:?}");
    };
    assert!(tl_plan.charms_target);
    assert!(
        (tl_plan.hold_duration_sec - (std_plan.hold_duration_sec + 4.0)).abs() < 0.05,
        "Thoughtlock must add +4.0 s duration (std={}, tl={})",
        std_plan.hold_duration_sec,
        tl_plan.hold_duration_sec
    );
    assert!(
        (tl_plan.cooldown_sec - (std_plan.cooldown_sec + 3.0)).abs() < 0.05,
        "Thoughtlock must add +3.0 s cooldown (std={}, tl={})",
        std_plan.cooldown_sec,
        tl_plan.cooldown_sec
    );
    assert!(sim_tl.skill_runtime().is_phaselock_charmed());
    assert!(
        sim_tl.last_phaselock_orb_motion().is_none(),
        "Thoughtlock must NOT create floating lift orb motion"
    );
    assert!(
        !sim_tl.world_encounters().expect("dir").enemy(tl_eid).expect("e").is_phaselocked(),
        "Thoughtlock must NOT suspend target immobile in WorldEncounterDirector"
    );

    // Charmed enemy treated as ally/distraction: deals ZERO damage to Maya while charmed.
    let tl_id = format!("world_enemy_{tl_eid}");
    sim_tl.apply_incoming_enemy_hit_for_test(120.0, [400.0, 0.0, 82.0], &tl_id, "world_encounter_melee");
    assert!(
        (sim_tl.host_health() - 500.0).abs() < 1e-3,
        "Thoughtlocked enemy must not damage Maya, HP={}",
        sim_tl.host_health()
    );
}
