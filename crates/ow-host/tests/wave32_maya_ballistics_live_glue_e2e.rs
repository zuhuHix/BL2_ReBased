//! Wave 32 Live-Glue E2E Tests: `#1458` Maya Mid/Capstone Ballistics (`ReaperDamageBonus`,
//! `ChainReactionRoll` + `select_ricochet_redirect_excluding_victim`, `LifeTapHealCalc`,
//! `BlightPhoenixAuraState`, `KineticReflectionState` across `0..=11` Class Mod boosted ranks)
//! wired LIVE into `PlayWorld` (`play/combat.rs`).
//!
//! AI-assisted (Antigravity / swarm worker w32-maya-glue).
//!
//! Pure-CPU tests (zero `wgpu::Instance`/`request_device`), invented synthetic fixtures only
//! (`AGENTS.md` Rule 9), zero Gearbox payloads. Host live-glue curves remain **UNVERIFIED**.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::units::Rotator;

use ow_host::ai::{
    ElementalDotKind, ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind,
};
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::Simulation;
use ow_host::skill_effects::{
    BULLET_REFLECTION_RADIUS_UU, LiveMayaSkillModifiers, MayaSkillId, PhaselockActivationOutcome,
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

fn spawn_enemy_with_kind(
    director: &mut WorldEncounterDirector,
    scripted_id: &str,
    archetype: WorldEnemyKind,
    location: [f64; 3],
    max_hp: f32,
    boss_id: Option<&str>,
) -> u64 {
    director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: scripted_id.to_string(),
                level_name: "SynthWave32Arena_P".to_string(),
                location,
                yaw_deg: 180.0,
                archetype,
                level: 10,
                max_hp_override: Some(max_hp),
                max_shield_override: Some(0.0),
                display_name_override: Some(scripted_id.to_string()),
                boss_id: boss_id.map(str::to_string),
                encounter_tag: Some("wave32_maya_glue_test".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn synthetic world enemy")
}

fn spawn_enemy(
    director: &mut WorldEncounterDirector,
    scripted_id: &str,
    location: [f64; 3],
    max_hp: f32,
) -> u64 {
    spawn_enemy_with_kind(
        director,
        scripted_id,
        WorldEnemyKind::PsychoMelee,
        location,
        max_hp,
        None,
    )
}

fn make_maya_world(director: WorldEncounterDirector, mods: LiveMayaSkillModifiers) -> PlayWorld {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(flat_arena(), standing_mover(), None, stats)
        .with_player_level(10)
        .with_host_health(500.0, 500.0)
        .with_world_encounters(director);
    sim.damage_host_shield(99_999.0);
    sim.apply_skill_modifiers(mods);
    let _ = sim.step(&[], FRAME_60).expect("initial sync step");
    sim
}

fn maya_mods(ranks: &[(MayaSkillId, u8)], com_bonuses: &[(&str, u8)]) -> LiveMayaSkillModifiers {
    let bonuses: Vec<(String, u8)> = com_bonuses
        .iter()
        .map(|(k, v)| ((*k).to_string(), *v))
        .collect();
    LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(true, ranks, &bonuses)
}

// ================================================================================================
// 1. ReaperDamageBonus LIVE in PlayWorld (0..=11 Class Mod Rank-Safe, > 50% HP Gate)
// ================================================================================================

#[test]
fn wave32_reaper_live_ranks_0_5_11_and_half_hp_threshold() {
    // Rank 0: zero bonus on 100% HP target -> exact 100.0 damage.
    let mut dir0 = WorldEncounterDirector::new(Vec::new(), 32001).with_enemy_level(10);
    let e0 = spawn_enemy(&mut dir0, "reaper_r0", [500.0, 0.0, 82.0], 1_000.0);
    let mut sim0 = make_maya_world(dir0, maya_mods(&[], &[]));
    assert!(sim0.apply_maya_direct_hit_to_world_enemy(e0, 100.0, DamageElement::Normal, false));
    let hp0 = sim0.world_encounters().expect("dir").enemy(e0).expect("e0").hp;
    assert!(
        (hp0 - 900.0).abs() < 0.05,
        "Reaper rank 0 must deal exact 100.0 (900.0 remaining), got {hp0}"
    );

    // Rank 5: +40% gun damage strictly above 50% HP -> 140.0, zero at exact 50% HP -> 100.0.
    let mut dir5 = WorldEncounterDirector::new(Vec::new(), 32002).with_enemy_level(10);
    let e5 = spawn_enemy(&mut dir5, "reaper_r5", [500.0, 0.0, 82.0], 1_000.0);
    let mut sim5 = make_maya_world(dir5, maya_mods(&[(MayaSkillId::Reaper, 5)], &[]));
    assert!(sim5.apply_maya_direct_hit_to_world_enemy(e5, 100.0, DamageElement::Normal, false));
    let hp5_hi = sim5.world_encounters().expect("dir").enemy(e5).expect("e5").hp;
    assert!(
        (hp5_hi - 860.0).abs() < 0.05,
        "Reaper 5/5 at 100% HP must deal exact 140.0 (860.0 remaining), got {hp5_hi}"
    );

    // Rank 11/5 (5 invested + 6 Class Mod): +88% gun damage strictly above 50% HP -> exact 188.0!
    // Proves single-pass application (zero double-proc: 1.88^2 = 3.5344 would be 353.44!).
    let mut dir11 = WorldEncounterDirector::new(Vec::new(), 32003).with_enemy_level(10);
    let e11 = spawn_enemy(&mut dir11, "reaper_r11", [500.0, 0.0, 82.0], 1_000.0);
    let mut sim11 = make_maya_world(
        dir11,
        maya_mods(&[(MayaSkillId::Reaper, 5)], &[("reaper", 6)]),
    );
    assert_eq!(sim11.live_skill_modifiers().effective_rank(MayaSkillId::Reaper), 11);
    assert!(sim11.apply_maya_direct_hit_to_world_enemy(e11, 100.0, DamageElement::Normal, false));
    let hp11_hi = sim11.world_encounters().expect("dir").enemy(e11).expect("e11").hp;
    assert!(
        (hp11_hi - 812.0).abs() < 0.05,
        "Reaper 11/5 at 100% HP must deal exact 188.0 (812.0 remaining, zero double-proc), got {hp11_hi}"
    );

    // Drop target to exact 500/1000 (50.0% HP) WITHOUT an extra step: live HP lookup must still
    // see exact 50.0% and turn Reaper completely OFF (exact 100.0 damage)!
    let _ = sim11
        .world_encounters_mut()
        .expect("dir")
        .apply_damage(e11, 312.0, None);
    let hp11_mid = sim11.world_encounters().expect("dir").enemy(e11).expect("e11").hp;
    assert!((hp11_mid - 500.0).abs() < 0.05);
    assert!(sim11.apply_maya_direct_hit_to_world_enemy(e11, 100.0, DamageElement::Normal, false));
    let hp11_at_50 = sim11.world_encounters().expect("dir").enemy(e11).expect("e11").hp;
    assert!(
        (hp11_at_50 - 400.0).abs() < 0.05,
        "Reaper 11/5 at exact 50% HP must deal exact 100.0 (400.0 remaining), got {hp11_at_50}"
    );

    // Below 50% HP (400/1000 = 40%): still exact 100.0.
    assert!(sim11.apply_maya_direct_hit_to_world_enemy(e11, 100.0, DamageElement::Normal, false));
    let hp11_lo = sim11.world_encounters().expect("dir").enemy(e11).expect("e11").hp;
    assert!(
        (hp11_lo - 300.0).abs() < 0.05,
        "Reaper 11/5 below 50% HP must deal exact 100.0 (300.0 remaining), got {hp11_lo}"
    );
}

// ================================================================================================
// 2. ChainReactionRoll + select_ricochet_redirect_excluding_victim LIVE in PlayWorld (0..=11)
// ================================================================================================

#[test]
fn wave32_chain_reaction_live_single_hop_no_self_hit_and_rank_11_boost() {
    // Rank 0: even while Phaselock is active, zero ricochets across 20 shots.
    let mut dir0 = WorldEncounterDirector::new(Vec::new(), 32011).with_enemy_level(10);
    let a0 = spawn_enemy(&mut dir0, "cr0_primary", [400.0, 0.0, 82.0], 5_000.0);
    let b0 = spawn_enemy(&mut dir0, "cr0_neighbor", [650.0, 0.0, 82.0], 5_000.0);
    let mut sim0 = make_maya_world(dir0, maya_mods(&[], &[]));
    assert!(matches!(
        sim0.activate_maya_phaselock_detailed(),
        PhaselockActivationOutcome::Lifted(_)
    ));
    for _ in 0..20 {
        assert!(sim0.apply_maya_direct_hit_to_world_enemy(a0, 100.0, DamageElement::Normal, false));
    }
    let b0_hp = sim0.world_encounters().expect("dir").enemy(b0).expect("b0").hp;
    assert!(
        (b0_hp - 5_000.0).abs() < 1e-3,
        "Chain Reaction rank 0 must stay silent while Phaselocked (neighbor HP={b0_hp})"
    );

    // Rank 11/5 (5 + 6 Class Mod -> 88% chance):
    // - Inactive Phaselock -> zero ricochets.
    // - Active Phaselock -> redirects strictly ONCE to distinct nearest neighbor `e2`, NEVER
    //   self-hitting `e1` (each shot deals exact 100.0 to `e1`), and NEVER chaining to `e3`!
    let mut dir11 = WorldEncounterDirector::new(Vec::new(), 32012).with_enemy_level(10);
    let e1 = spawn_enemy(&mut dir11, "cr11_primary", [400.0, 0.0, 82.0], 10_000.0);
    let e2 = spawn_enemy(&mut dir11, "cr11_nearest", [650.0, 0.0, 82.0], 10_000.0);
    let e3 = spawn_enemy(&mut dir11, "cr11_third", [900.0, 0.0, 82.0], 10_000.0);
    let e_far = spawn_enemy(
        &mut dir11,
        "cr11_out_of_range",
        [400.0 + f64::from(BULLET_REFLECTION_RADIUS_UU) + 500.0, 0.0, 82.0],
        10_000.0,
    );
    let mut sim11 = make_maya_world(
        dir11,
        maya_mods(&[(MayaSkillId::ChainReaction, 5)], &[("chain_reaction", 6)]),
    );
    assert_eq!(
        sim11.live_skill_modifiers().effective_rank(MayaSkillId::ChainReaction),
        11
    );

    // Without Phaselock: 10 shots -> e1 takes exact 1000.0, neighbors untouched.
    for _ in 0..10 {
        assert!(sim11.apply_maya_direct_hit_to_world_enemy(e1, 100.0, DamageElement::Normal, false));
    }
    let e1_before = sim11.world_encounters().expect("dir").enemy(e1).expect("e1").hp;
    assert!((e1_before - 9_000.0).abs() < 0.1);
    assert!((sim11.world_encounters().expect("dir").enemy(e2).expect("e2").hp - 10_000.0).abs() < 1e-3);

    // Activate Phaselock -> 20 shots at 88% ricochet chance!
    assert!(matches!(
        sim11.activate_maya_phaselock_detailed(),
        PhaselockActivationOutcome::Lifted(_)
    ));
    for _ in 0..20 {
        assert!(sim11.apply_maya_direct_hit_to_world_enemy(e1, 100.0, DamageElement::Normal, false));
    }
    let e1_after = sim11.world_encounters().expect("dir").enemy(e1).expect("e1").hp;
    let e2_after = sim11.world_encounters().expect("dir").enemy(e2).expect("e2").hp;
    let e3_after = sim11.world_encounters().expect("dir").enemy(e3).expect("e3").hp;
    let far_after = sim11.world_encounters().expect("dir").enemy(e_far).expect("far").hp;

    // Victim e1 must take exact 20 * 100.0 = 2000.0 (NEVER self-ricochet!).
    assert!(
        (e1_after - 7_000.0).abs() < 0.1,
        "Chain Reaction must NEVER self-hit victim e1 (expected 7000.0, got {e1_after})"
    );
    // At 88% chance across 20 shots, e2 must take multiple ricochet hits (well over 500 dmg).
    let e2_dmg = 10_000.0 - e2_after;
    assert!(
        e2_dmg >= 1_000.0,
        "Chain Reaction 11/5 (88% chance over 20 shots) must ricochet strongly onto nearest e2, dmg={e2_dmg}"
    );
    // Strictly 1-hop cap: e3 and out-of-range enemy must be 100% untouched!
    assert!(
        (e3_after - 10_000.0).abs() < 1e-3,
        "Chain Reaction must cap strictly at 1 hop so e3 stays untouched (hp={e3_after})"
    );
    assert!(
        (far_after - 10_000.0).abs() < 1e-3,
        "Out-of-radius enemy must never be hit by Chain Reaction (hp={far_after})"
    );

    // Solo victim test: when ONLY 1 enemy exists, Phaselock + Chain Reaction 11/5 must NEVER self-hit!
    let mut dir_solo = WorldEncounterDirector::new(Vec::new(), 32013).with_enemy_level(10);
    let solo = spawn_enemy(&mut dir_solo, "cr_solo", [400.0, 0.0, 82.0], 5_000.0);
    let mut sim_solo = make_maya_world(
        dir_solo,
        maya_mods(&[(MayaSkillId::ChainReaction, 5)], &[("chain_reaction", 6)]),
    );
    assert!(matches!(
        sim_solo.activate_maya_phaselock_detailed(),
        PhaselockActivationOutcome::Lifted(_)
    ));
    for _ in 0..10 {
        assert!(sim_solo.apply_maya_direct_hit_to_world_enemy(solo, 100.0, DamageElement::Normal, false));
    }
    let solo_hp = sim_solo.world_encounters().expect("dir").enemy(solo).expect("solo").hp;
    assert!(
        (solo_hp - 4_000.0).abs() < 0.1,
        "Solo victim must take exact 1000.0 across 10 shots with zero self-ricochet, got HP={solo_hp}"
    );
}

// ================================================================================================
// 3. LifeTapHealCalc LIVE in PlayWorld (0..=11 Class Mod Rank-Safe, Max-HP Clamping)
// ================================================================================================

#[test]
fn wave32_life_tap_live_ranks_0_5_11_clamped_and_zero_double_heal() {
    // Rank 0: zero heal even if another kill skill activates the kill-skill window.
    let mut dir0 = WorldEncounterDirector::new(Vec::new(), 32021).with_enemy_level(10);
    let t0 = spawn_enemy(&mut dir0, "lt_r0_tank", [500.0, 0.0, 82.0], 5_000.0);
    let mut sim0 = make_maya_world(dir0, maya_mods(&[(MayaSkillId::Inertia, 5)], &[]));
    sim0 = sim0.with_host_health(200.0, 500.0);
    assert!(sim0.trigger_maya_enemy_kill_for_test());
    assert!(sim0.apply_maya_direct_hit_to_world_enemy(t0, 1_000.0, DamageElement::Normal, false));
    assert!(
        (sim0.host_health() - 200.0).abs() < 1e-3,
        "Life Tap rank 0 must heal 0.0 even when kill-skill window is active, got {}",
        sim0.host_health()
    );

    // Rank 11/5 (5 invested + 6 Class Mod -> 13.2% lifesteal):
    let mut dir11 = WorldEncounterDirector::new(Vec::new(), 32022).with_enemy_level(10);
    let t11 = spawn_enemy(&mut dir11, "lt_r11_tank", [500.0, 0.0, 82.0], 10_000.0);
    let mut sim11 = make_maya_world(
        dir11,
        maya_mods(&[(MayaSkillId::LifeTap, 5)], &[("life_tap", 6)]),
    );
    assert_eq!(sim11.live_skill_modifiers().effective_rank(MayaSkillId::LifeTap), 11);
    sim11 = sim11.with_host_health(200.0, 500.0);

    // Kill-skill inactive -> zero heal.
    assert!(sim11.apply_maya_direct_hit_to_world_enemy(t11, 1_000.0, DamageElement::Normal, false));
    assert!((sim11.host_health() - 200.0).abs() < 1e-3);

    // Activate kill-skill -> 1000.0 damage heals exact 132.0 HP (200 -> 332, zero double-heal!).
    assert!(sim11.trigger_maya_enemy_kill_for_test());
    assert!(sim11.apply_maya_direct_hit_to_world_enemy(t11, 1_000.0, DamageElement::Normal, false));
    assert!(
        (sim11.host_health() - 332.0).abs() < 0.1,
        "Life Tap 11/5 must heal exact 132.0 HP from 1000 dmg (200 -> 332), got {}",
        sim11.host_health()
    );

    // Near max HP (480 / 500): dealing 1000 dmg must clamp strictly to 500.0 (no over-heal).
    sim11 = sim11.with_host_health(480.0, 500.0);
    assert!(sim11.apply_maya_direct_hit_to_world_enemy(t11, 1_000.0, DamageElement::Normal, false));
    assert!(
        sim11.host_health().is_finite() && (sim11.host_health() - 500.0).abs() < 1e-3,
        "Life Tap heal must clamp strictly to max_health 500.0, got {}",
        sim11.host_health()
    );

    // Clear kill skills -> zero heal again.
    sim11.skill_runtime_mut().clear_kill_skills();
    sim11 = sim11.with_host_health(250.0, 500.0);
    assert!(sim11.apply_maya_direct_hit_to_world_enemy(t11, 1_000.0, DamageElement::Normal, false));
    assert!(
        (sim11.host_health() - 250.0).abs() < 1e-3,
        "Life Tap must stop healing after kill-skill expiry, got {}",
        sim11.host_health()
    );
}

// ================================================================================================
// 4. BlightPhoenixAuraState LIVE in PlayWorld (0..=11, Zero Double-Tick, Flynt Fire Immunity)
// ================================================================================================

#[test]
fn wave32_blight_phoenix_live_ranks_0_5_11_single_tick_and_flynt_fire_immunity() {
    // Rank 0: completely silent even during active kill-skill window.
    let mut dir0 = WorldEncounterDirector::new(Vec::new(), 32031).with_enemy_level(10);
    let n0 = spawn_enemy(&mut dir0, "bp_r0_near", [200.0, 0.0, 82.0], 1_000.0);
    let mut sim0 = make_maya_world(dir0, maya_mods(&[(MayaSkillId::Inertia, 5)], &[]));
    assert!(sim0.trigger_maya_enemy_kill_for_test());
    for _ in 0..72 {
        let _ = sim0.step(&[], FRAME_60).expect("step");
    }
    assert_eq!(sim0.maya_blight_phoenix_aura_state().ticks_emitted, 0);
    assert!(
        (sim0.world_encounters().expect("dir").enemy(n0).expect("n0").hp - 1_000.0).abs() < 1e-3,
        "Blight Phoenix rank 0 must deal zero aura damage"
    );

    // Rank 5 vs Rank 11/5 (5 + 6 Class Mod):
    // Step 1.20 s (72 frames @ 60 Hz) -> strictly 2 ticks (at 0.5 s and 1.0 s, ZERO double-ticks!),
    // Fire + Corrosive bursts emitted, near enemy damaged, far enemy untouched, and 11/5 > 5/5!
    let mut dir5 = WorldEncounterDirector::new(Vec::new(), 32032).with_enemy_level(10);
    let near5 = spawn_enemy(&mut dir5, "bp_r5_near", [200.0, 0.0, 82.0], 5_000.0);
    let far5 = spawn_enemy(&mut dir5, "bp_r5_far", [2_500.0, 0.0, 82.0], 5_000.0);
    let mut sim5 = make_maya_world(dir5, maya_mods(&[(MayaSkillId::BlightPhoenix, 5)], &[]));
    assert!(sim5.trigger_maya_enemy_kill_for_test());
    for _ in 0..72 {
        let _ = sim5.step(&[], FRAME_60).expect("step");
    }
    assert_eq!(
        sim5.maya_blight_phoenix_aura_state().ticks_emitted,
        2,
        "1.2 s of 0.5 s Blight Phoenix must emit strictly 2 ticks (zero double-tick!)"
    );
    let dmg5 = 5_000.0 - sim5.world_encounters().expect("dir").enemy(near5).expect("near5").hp;
    let far5_hp = sim5.world_encounters().expect("dir").enemy(far5).expect("far5").hp;
    assert!(dmg5 > 0.0 && dmg5.is_finite());
    assert!((far5_hp - 5_000.0).abs() < 1e-3);

    let mut dir11 = WorldEncounterDirector::new(Vec::new(), 32033).with_enemy_level(10);
    let near11 = spawn_enemy(&mut dir11, "bp_r11_near", [200.0, 0.0, 82.0], 5_000.0);
    let mut sim11 = make_maya_world(
        dir11,
        maya_mods(&[(MayaSkillId::BlightPhoenix, 5)], &[("blight_phoenix", 6)]),
    );
    assert_eq!(
        sim11.live_skill_modifiers().effective_rank(MayaSkillId::BlightPhoenix),
        11
    );
    assert!(sim11.trigger_maya_enemy_kill_for_test());
    let mut saw_fire = false;
    let mut saw_corrosive = false;
    for _ in 0..72 {
        let snap = sim11.step(&[], FRAME_60).expect("step");
        for &(_, el, _) in &snap.elemental_bursts {
            if el == VfxElement::Fire {
                saw_fire = true;
            }
            if el == VfxElement::Corrosive {
                saw_corrosive = true;
            }
        }
    }
    assert_eq!(sim11.maya_blight_phoenix_aura_state().ticks_emitted, 2);
    assert!(saw_fire && saw_corrosive);
    let dmg11 = 5_000.0 - sim11.world_encounters().expect("dir").enemy(near11).expect("near11").hp;
    assert!(
        dmg11 > dmg5 * 1.8,
        "Blight Phoenix 11/5 ({dmg11}) must scale strongly above 5/5 ({dmg5})"
    );

    // Explicit kill-skill clear immediately halts Blight Phoenix ticks!
    let ticks_before_clear = sim11.maya_blight_phoenix_aura_state().ticks_emitted;
    sim11.skill_runtime_mut().clear_kill_skills();
    for _ in 0..60 {
        let _ = sim11.step(&[], FRAME_60).expect("step");
    }
    assert!(!sim11.maya_blight_phoenix_aura_state().active);
    assert_eq!(
        sim11.maya_blight_phoenix_aura_state().ticks_emitted,
        ticks_before_clear,
        "Clearing kill skills must immediately stop Blight Phoenix aura ticks"
    );

    // Captain Flynt Flame Cloak Fire Immunity:
    // Spawn Captain Flynt inside aura radius with active FlameCloakActive -> Fire half is 100%
    // resisted (zero Fire DoT attached!), while Corrosive half still deals finite damage!
    let mut dir_flynt = WorldEncounterDirector::new(Vec::new(), 32034).with_enemy_level(10);
    let flynt_id = spawn_enemy_with_kind(
        &mut dir_flynt,
        "bp_flynt",
        WorldEnemyKind::BossCaptainFlynt,
        [200.0, 0.0, 82.0],
        5_000.0,
        Some(ow_host::early_campaign::BOSS_ID_CAPTAIN_FLYNT),
    );
    let mut sim_flynt = make_maya_world(
        dir_flynt,
        maya_mods(&[(MayaSkillId::BlightPhoenix, 5)], &[("blight_phoenix", 6)]),
    );
    assert!(
        sim_flynt
            .world_encounters_mut()
            .is_some_and(|d| d.activate_flynt_flame_cloak(flynt_id)),
        "Captain Flynt must enter FlameCloakActive cleanly"
    );
    assert!(sim_flynt.trigger_maya_enemy_kill_for_test());
    for _ in 0..40 {
        let _ = sim_flynt.step(&[], FRAME_60).expect("flynt bp step");
    }
    let flynt = sim_flynt
        .world_encounters()
        .expect("dir")
        .enemy(flynt_id)
        .expect("flynt");
    assert!(
        flynt.hp.is_finite() && flynt.hp < 5_000.0,
        "Blight Phoenix Corrosive half must still damage Flame-Cloaked Flynt (hp={})",
        flynt.hp
    );
    assert!(
        !flynt.active_dots.iter().any(|d| d.kind == ElementalDotKind::Fire),
        "Flame-Cloaked Captain Flynt must resist Blight Phoenix Fire DoT completely: {:?}",
        flynt.active_dots
    );
    assert!(
        flynt.active_dots.iter().any(|d| d.kind == ElementalDotKind::Corrosive),
        "Blight Phoenix must still apply Corrosive DoT to Flame-Cloaked Flynt: {:?}",
        flynt.active_dots
    );
}

// ================================================================================================
// 5. KineticReflectionState LIVE in PlayWorld (0..=11, ZERO DOUBLE-DR, 100% Cap @ 10/5 & 11/5)
// ================================================================================================

#[test]
fn wave32_kinetic_reflection_live_zero_double_dr_and_ranks_0_5_10_11() {
    // Rank 0: full 100.0 bullet damage taken, shooter untouched.
    let mut dir0 = WorldEncounterDirector::new(Vec::new(), 32041).with_enemy_level(10);
    let s0 = spawn_enemy(&mut dir0, "kr_r0_shooter", [400.0, 0.0, 82.0], 1_000.0);
    let mut sim0 = make_maya_world(dir0, maya_mods(&[(MayaSkillId::Inertia, 5)], &[]));
    assert!(sim0.trigger_maya_enemy_kill_for_test());
    sim0.apply_incoming_enemy_hit_for_test(
        100.0,
        [400.0, 0.0, 82.0],
        &format!("world_enemy_{s0}"),
        "world_encounter_projectile",
    );
    assert!(
        (sim0.host_health() - 400.0).abs() < 0.05,
        "Kinetic Reflection rank 0 must take full 100.0 bullet damage, HP={}",
        sim0.host_health()
    );
    assert!((sim0.world_encounters().expect("dir").enemy(s0).expect("s0").hp - 1_000.0).abs() < 1e-3);

    // Rank 5 (50% DR, 1.0x deflect):
    // CRITICAL ZERO-DOUBLE-DR CHECK: 100.0 incoming bullet MUST deal EXACT 50.0 (NOT 25.0!!).
    let mut dir5 = WorldEncounterDirector::new(Vec::new(), 32042).with_enemy_level(10);
    let s5 = spawn_enemy(&mut dir5, "kr_r5_shooter", [400.0, 0.0, 82.0], 1_000.0);
    let mut sim5 = make_maya_world(dir5, maya_mods(&[(MayaSkillId::KineticReflection, 5)], &[]));
    assert!(sim5.trigger_maya_enemy_kill_for_test());
    sim5.apply_incoming_enemy_hit_for_test(
        100.0,
        [400.0, 0.0, 82.0],
        &format!("world_enemy_{s5}"),
        "world_encounter_projectile",
    );
    assert!(
        (sim5.host_health() - 450.0).abs() < 0.05,
        "Kinetic Reflection 5/5 MUST reduce 100.0 to exact 50.0 (HP 450.0; ZERO DOUBLE-DR!), got {}",
        sim5.host_health()
    );
    let s5_hp = sim5.world_encounters().expect("dir").enemy(s5).expect("s5").hp;
    assert!(
        (s5_hp - 900.0).abs() < 0.1,
        "Kinetic Reflection 5/5 must deflect exact 100.0 (1.0x) back to shooter (900.0 HP), got {s5_hp}"
    );

    // Melee hit during active Kinetic Reflection: ZERO DR, zero deflection!
    sim5.apply_incoming_enemy_hit_for_test(
        100.0,
        [150.0, 0.0, 82.0],
        &format!("world_enemy_{s5}"),
        "world_encounter_melee",
    );
    assert!(
        (sim5.host_health() - 350.0).abs() < 0.05,
        "Kinetic Reflection must NOT reduce melee damage (expected 350.0), got {}",
        sim5.host_health()
    );
    assert!(
        (sim5.world_encounters().expect("dir").enemy(s5).expect("s5").hp - 900.0).abs() < 0.1,
        "Kinetic Reflection must NOT deflect melee hits"
    );

    // Rank 10/5 (5 + 5 Class Mod -> 100% DR, 2.0x deflection):
    // Maya takes 0.0 bullet damage (zero negative damage!) and deflects exact 200.0!
    let mut dir10 = WorldEncounterDirector::new(Vec::new(), 32043).with_enemy_level(10);
    let s10 = spawn_enemy(&mut dir10, "kr_r10_shooter", [400.0, 0.0, 82.0], 1_000.0);
    let mut sim10 = make_maya_world(
        dir10,
        maya_mods(
            &[(MayaSkillId::KineticReflection, 5)],
            &[("kinetic_reflection", 5)],
        ),
    );
    assert_eq!(
        sim10
            .live_skill_modifiers()
            .effective_rank(MayaSkillId::KineticReflection),
        10
    );
    assert!(sim10.trigger_maya_enemy_kill_for_test());
    sim10.apply_incoming_enemy_hit_for_test(
        100.0,
        [400.0, 0.0, 82.0],
        &format!("world_enemy_{s10}"),
        "world_encounter_projectile",
    );
    assert!(
        (sim10.host_health() - 500.0).abs() < 1e-3,
        "Kinetic Reflection 10/5 must negate 100% of bullet damage cleanly (HP=500.0), got {}",
        sim10.host_health()
    );
    let s10_hp = sim10.world_encounters().expect("dir").enemy(s10).expect("s10").hp;
    assert!(
        (s10_hp - 800.0).abs() < 0.1,
        "Kinetic Reflection 10/5 must deflect exact 200.0 (2.0x) back to shooter (800.0 HP), got {s10_hp}"
    );

    // Rank 11/5 (5 + 6 Class Mod -> raw 110% DR clamped to 100% DR, 2.2x deflection):
    // Maya takes exact 0.0 damage (never heals or wraps negative!), attacker takes exact 220.0!
    let mut dir11 = WorldEncounterDirector::new(Vec::new(), 32044).with_enemy_level(10);
    let s11 = spawn_enemy(&mut dir11, "kr_r11_shooter", [400.0, 0.0, 82.0], 1_000.0);
    let mut sim11 = make_maya_world(
        dir11,
        maya_mods(
            &[(MayaSkillId::KineticReflection, 5)],
            &[("kinetic_reflection", 6)],
        ),
    );
    assert_eq!(
        sim11
            .live_skill_modifiers()
            .effective_rank(MayaSkillId::KineticReflection),
        11
    );
    assert!(sim11.trigger_maya_enemy_kill_for_test());
    sim11.apply_incoming_enemy_hit_for_test(
        100.0,
        [400.0, 0.0, 82.0],
        &format!("world_enemy_{s11}"),
        "world_encounter_projectile",
    );
    assert!(
        (sim11.host_health() - 500.0).abs() < 1e-3,
        "Kinetic Reflection 11/5 must clamp DR to 100% (HP stays 500.0), got {}",
        sim11.host_health()
    );
    let s11_hp = sim11.world_encounters().expect("dir").enemy(s11).expect("s11").hp;
    assert!(
        (s11_hp - 780.0).abs() < 0.1,
        "Kinetic Reflection 11/5 must deflect exact 220.0 (2.2x) back to shooter (780.0 HP), got {s11_hp}"
    );
}

// ================================================================================================
// 6. Combined All-5 Maya Mid/Capstone Ballistics Live PlayWorld Integration Smoke
// ================================================================================================

#[test]
fn wave32_all_five_maya_ballistics_coexist_cleanly_in_live_play_world() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 32051).with_enemy_level(10);
    let fodder = spawn_enemy(&mut dir, "combo_fodder", [300.0, 0.0, 82.0], 40.0);
    let primary = spawn_enemy(&mut dir, "combo_primary", [350.0, 0.0, 82.0], 5_000.0);
    let neighbor = spawn_enemy(&mut dir, "combo_neighbor", [450.0, 0.0, 82.0], 5_000.0);
    let mods = maya_mods(
        &[
            (MayaSkillId::Reaper, 5),
            (MayaSkillId::ChainReaction, 5),
            (MayaSkillId::LifeTap, 5),
            (MayaSkillId::BlightPhoenix, 5),
            (MayaSkillId::KineticReflection, 5),
        ],
        &[
            ("reaper", 3),
            ("chain_reaction", 6),
            ("life_tap", 3),
            ("blight_phoenix", 3),
            ("kinetic_reflection", 3),
        ],
    );
    let mut sim = make_maya_world(dir, mods);
    sim = sim.with_host_health(200.0, 500.0);

    // 1. Kill fodder -> triggers kill skills (Life Tap 8/5, Blight Phoenix 8/5, Kinetic Reflection 8/5).
    assert!(sim.apply_maya_direct_hit_to_world_enemy(fodder, 100.0, DamageElement::Normal, false));
    assert!(sim.skill_runtime().is_kill_skill_active());

    // 2. Phaselock primary -> activates Chain Reaction 11/5.
    assert!(matches!(
        sim.activate_maya_phaselock_detailed(),
        PhaselockActivationOutcome::Lifted(_)
    ));

    // 3. Shoot primary (above 50% HP): Reaper 8/5 (+64% -> 164 dmg/shot), Chain Reaction 11/5
    //    ricochets onto neighbor, Life Tap 8/5 (9.6% lifesteal) heals Maya!
    let hp_before_shots = sim.host_health();
    for _ in 0..8 {
        assert!(sim.apply_maya_direct_hit_to_world_enemy(
            primary,
            100.0,
            DamageElement::Normal,
            false
        ));
    }
    assert!(
        sim.host_health() > hp_before_shots && sim.host_health() <= 500.0,
        "Life Tap must heal Maya during combat without exceeding max HP (before={hp_before_shots}, after={})",
        sim.host_health()
    );
    let primary_hp = sim.world_encounters().expect("dir").enemy(primary).expect("p").hp;
    let neighbor_hp = sim.world_encounters().expect("dir").enemy(neighbor).expect("n").hp;
    assert!(
        (primary_hp - (5_000.0 - 8.0 * 164.0)).abs() < 0.5,
        "Primary must take exact 8 * 164.0 = 1312.0 Reaper 8/5 damage with zero self-ricochet (got HP={primary_hp})"
    );
    assert!(
        neighbor_hp < 5_000.0,
        "Chain Reaction 11/5 must ricochet onto neighbor (got HP={neighbor_hp})"
    );

    // 4. Incoming bullet from neighbor: Kinetic Reflection 8/5 (80% DR -> takes exact 20.0,
    //    deflects 1.6x = 160.0 back onto neighbor!).
    let hp_before_bullet = sim.host_health();
    let nb_before_bullet = sim.world_encounters().expect("dir").enemy(neighbor).expect("n").hp;
    sim.apply_incoming_enemy_hit_for_test(
        100.0,
        [450.0, 0.0, 82.0],
        &format!("world_enemy_{neighbor}"),
        "world_encounter_projectile",
    );
    // Note: deflected bullet damage (160.0) also triggers Life Tap 8/5 (9.6% * 160 = +15.36 HP)
    // BEFORE incoming 20.0 bullet damage is applied -> net delta = +15.36 - 20.0 = -4.64 HP
    // (strictly finite and strictly less than unmitigated -100.0 HP!).
    let nb_after_bullet = sim.world_encounters().expect("dir").enemy(neighbor).expect("n").hp;
    assert!(
        (nb_before_bullet - nb_after_bullet - 160.0).abs() < 0.2,
        "Kinetic Reflection 8/5 must deflect exact 160.0 onto neighbor (delta={})",
        nb_before_bullet - nb_after_bullet
    );
    assert!(
        sim.host_health().is_finite() && sim.host_health() > hp_before_bullet - 25.0,
        "Kinetic Reflection 8/5 must apply single-pass 80% DR (before={hp_before_bullet}, after={})",
        sim.host_health()
    );

    // 5. Step 0.6 s -> Blight Phoenix 8/5 emits 1 Fire + Corrosive aura tick on nearby enemies!
    let nb_before_bp = sim.world_encounters().expect("dir").enemy(neighbor).expect("n").hp;
    for _ in 0..36 {
        let _ = sim.step(&[], FRAME_60).expect("bp combo step");
    }
    assert_eq!(sim.maya_blight_phoenix_aura_state().ticks_emitted, 1);
    let nb_after_bp = sim.world_encounters().expect("dir").enemy(neighbor).expect("n").hp;
    assert!(
        nb_after_bp < nb_before_bp && nb_after_bp.is_finite(),
        "Blight Phoenix 8/5 must damage nearby enemies on its 0.5 s tick"
    );
}
