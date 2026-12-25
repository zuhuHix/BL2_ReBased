//! Wave 8A #3 Synthetic E2E Tests: Elemental DoT Tick Audio/VFX + Silent `slag_mult * surf_mult` Bug Fix.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Uses exclusively invented synthetic geometry, enemies, and status effect specs (`AGENTS.md` Rule 9).
//! Zero Gearbox payloads, zero verbatim dialogue, zero config-path literals.
//! Host throttle intervals (`DOT_TICK_AUDIO_COOLDOWN_SEC`, `DOT_TICK_VFX_COOLDOWN_SEC`), subtle mix gains,
//! burst radii, and non-live elemental table cells remain **UNVERIFIED** against the running game.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::units::Rotator;

use ow_host::ai::{
    ActiveElementalDot, ElementalDotKind, ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind,
};
use ow_host::audio::cues::PlayAudioCue;
use ow_host::hud_movie::DamageNumberElement;
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld, ProjectileDamageKind};
use ow_host::projectiles::TargetSurface;
use ow_host::sim::Simulation;
use ow_host::skill_effects::{
    Bl2PlaythroughMode, DOT_TICK_AUDIO_COOLDOWN_SEC, DOT_TICK_VFX_COOLDOWN_SEC, ElementalDotFxKind,
    ElementalDotFxThrottler, eval_status_dot_tick_damage,
};
use ow_host::vfx::VfxElement;
use ow_host::weapon_firing_data::{DamageElement, StatusEffectSpec};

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
    archetype: WorldEnemyKind,
    max_hp: f32,
    max_shield: f32,
) -> u64 {
    director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: scripted_id.to_string(),
                level_name: "SynthArena_P".to_string(),
                location,
                yaw_deg: 180.0,
                archetype,
                level: 5,
                max_hp_override: Some(max_hp),
                max_shield_override: Some(max_shield),
                display_name_override: Some(scripted_id.to_string()),
                boss_id: None,
                encounter_tag: Some("wave8_dot_test".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn synthetic world enemy")
}

fn make_world_sim(director: WorldEncounterDirector) -> PlayWorld {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    PlayWorld::new(flat_arena(), standing_mover(), None, stats)
        .with_host_health(1_000.0, 1_000.0)
        .with_world_encounters(director)
}

fn status_spec(element: DamageElement, dps: f64, duration_s: f64) -> StatusEffectSpec {
    StatusEffectSpec {
        element,
        dps,
        duration_s,
        base_chance: 1.0,
    }
}

/// Steps `sim` until at least `target_ticks` `StatusDot` damage log entries have been recorded
/// (bounded by `max_steps`), returning the collected snapshots.
fn step_until_status_ticks(
    sim: &mut PlayWorld,
    target_ticks: usize,
    max_steps: usize,
) -> Vec<ow_host::sim::Snapshot> {
    let mut snaps = Vec::new();
    for _ in 0..max_steps {
        let snap = sim.step(&[], FRAME_60).expect("step PlayWorld");
        snaps.push(snap);
        let dot_count = sim
            .projectile_damage_log()
            .iter()
            .filter(|e| e.kind == ProjectileDamageKind::StatusDot)
            .count();
        if dot_count >= target_ticks {
            break;
        }
    }
    snaps
}

// ================================================================================================
// 1. Slagged Flesh Enemy Taking Fire DoT on `world_encounters` Receives `tick.damage * slag_mult * surf_mult`
// ================================================================================================

#[test]
fn wave8_slagged_flesh_world_enemy_fire_dot_applies_exact_slag_and_surface_multipliers() {
    // 1a. Slagged via PlayWorld::status_tracker ONLY (the exact bug where `apply_status_tick`
    //     computed `final_dmg = tick.damage * slag_mult * surf_mult` and then passed raw
    //     `tick.damage` to `damage_world_enemy`, silently dropping Slag 2.0x!).
    let mut dir = WorldEncounterDirector::new(Vec::new(), 8001).with_enemy_level(5);
    let eid = spawn_enemy(&mut dir, "flesh_bandit_tracker_slag", [450.0, 0.0, 82.0], WorldEnemyKind::PsychoMelee, 1_000.0, 0.0);
    let mut sim = make_world_sim(dir);

    assert!(sim.apply_status_effect_to_world_enemy(eid, status_spec(DamageElement::Slag, 0.0, 8.0), Some(1)));
    assert!(sim.apply_status_effect_to_world_enemy(eid, status_spec(DamageElement::Fire, 30.0, 4.0), Some(2)));

    // First 0.33 s DoT tick at 60 Hz fires on tick 20 (20/60 s) -> base tick.damage = 30.0 * 20/60 = 10.0.
    // Fire vs Flesh = 1.5x, Slag = 2.0x -> expected final_dmg = 10.0 * 2.0 * 1.5 = 30.0!
    let _ = step_until_status_ticks(&mut sim, 1, 40);
    let dot_ev = sim
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot && e.element == DamageElement::Fire)
        .expect("must record Fire StatusDot event");
    assert!(
        (dot_ev.damage - 30.0).abs() < 0.05,
        "Slagged Flesh Fire DoT must deal 10.0 * 2.0 * 1.5 = 30.0 (NOT raw 10.0 or unslagged 15.0), got {}",
        dot_ev.damage
    );
    let hp_after = sim.world_encounters().expect("dir").enemy(eid).expect("enemy").hp;
    assert!(
        (hp_after - (1_000.0 - 30.0)).abs() < 0.05,
        "world_encounters HP must drop by exact 30.0, remaining HP={hp_after}"
    );

    // 1b. Slagged in BOTH `status_tracker` AND `WorldEncounterDirector::active_dots`:
    //     MUST still deal exact 30.0 (2.0 * 1.5 = 3.0x), NEVER double-slagging (60.0 / 90.0)!
    let mut dir_both = WorldEncounterDirector::new(Vec::new(), 8002).with_enemy_level(5);
    let eid_both = spawn_enemy(&mut dir_both, "flesh_bandit_both_slag", [450.0, 0.0, 82.0], WorldEnemyKind::PsychoMelee, 1_000.0, 0.0);
    assert!(dir_both.apply_elemental_dot(
        eid_both,
        ActiveElementalDot {
            kind: ElementalDotKind::Slag,
            dps: 0.0,
            remaining_sec: 8.0,
        }
    ));
    let mut sim_both = make_world_sim(dir_both);
    assert!(sim_both.apply_status_effect_to_world_enemy(eid_both, status_spec(DamageElement::Slag, 0.0, 8.0), Some(1)));
    assert!(sim_both.apply_status_effect_to_world_enemy(eid_both, status_spec(DamageElement::Fire, 30.0, 4.0), Some(2)));
    let _ = step_until_status_ticks(&mut sim_both, 1, 40);
    let ev_both = sim_both
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot)
        .expect("Fire StatusDot event with dual slag");
    assert!(
        (ev_both.damage - 30.0).abs() < 0.05,
        "Dual-tracked Slag must never double-multiply (expected 30.0, got {})",
        ev_both.damage
    );

    // 1c. Slagged in `WorldEncounterDirector` ONLY (not in `status_tracker`):
    //     still applies exact 30.0!
    let mut dir_only = WorldEncounterDirector::new(Vec::new(), 8003).with_enemy_level(5);
    let eid_only = spawn_enemy(&mut dir_only, "flesh_bandit_dir_slag", [450.0, 0.0, 82.0], WorldEnemyKind::PsychoMelee, 1_000.0, 0.0);
    assert!(dir_only.apply_elemental_dot(
        eid_only,
        ActiveElementalDot {
            kind: ElementalDotKind::Slag,
            dps: 0.0,
            remaining_sec: 8.0,
        }
    ));
    let mut sim_only = make_world_sim(dir_only);
    assert!(sim_only.apply_status_effect_to_world_enemy(eid_only, status_spec(DamageElement::Fire, 30.0, 4.0), Some(2)));
    let _ = step_until_status_ticks(&mut sim_only, 1, 40);
    let ev_only = sim_only
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot)
        .expect("Fire StatusDot event with director slag");
    assert!(
        (ev_only.damage - 30.0).abs() < 0.05,
        "Director-tracked Slag must apply exact 30.0 (got {})",
        ev_only.damage
    );

    // 1d. Unslagged Flesh enemy taking Fire DoT receives exact 1.5x (10.0 * 1.5 = 15.0).
    let mut dir_unslag = WorldEncounterDirector::new(Vec::new(), 8004).with_enemy_level(5);
    let eid_unslag = spawn_enemy(&mut dir_unslag, "flesh_bandit_unslagged", [450.0, 0.0, 82.0], WorldEnemyKind::PsychoMelee, 1_000.0, 0.0);
    let mut sim_unslag = make_world_sim(dir_unslag);
    assert!(sim_unslag.apply_status_effect_to_world_enemy(eid_unslag, status_spec(DamageElement::Fire, 30.0, 4.0), Some(2)));
    let _ = step_until_status_ticks(&mut sim_unslag, 1, 40);
    let ev_unslag = sim_unslag
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot)
        .expect("unslagged Fire StatusDot");
    assert!(
        (ev_unslag.damage - 15.0).abs() < 0.05,
        "Unslagged Flesh Fire DoT must deal exact 15.0 (got {})",
        ev_unslag.damage
    );

    // 1e. UVHM mode: Slag 3.0x * Fire-vs-Flesh 1.75x = 5.25x -> 10.0 * 5.25 = 52.5!
    let mut dir_uvhm = WorldEncounterDirector::new(Vec::new(), 8005).with_enemy_level(5);
    let eid_uvhm = spawn_enemy(&mut dir_uvhm, "flesh_bandit_uvhm", [450.0, 0.0, 82.0], WorldEnemyKind::PsychoMelee, 1_000.0, 0.0);
    let mut sim_uvhm = make_world_sim(dir_uvhm);
    sim_uvhm.skill_runtime_mut().set_playthrough_mode(Bl2PlaythroughMode::Uvhm);
    assert!(sim_uvhm.apply_status_effect_to_world_enemy(eid_uvhm, status_spec(DamageElement::Slag, 0.0, 8.0), Some(1)));
    assert!(sim_uvhm.apply_status_effect_to_world_enemy(eid_uvhm, status_spec(DamageElement::Fire, 30.0, 4.0), Some(2)));
    let _ = step_until_status_ticks(&mut sim_uvhm, 1, 40);
    let ev_uvhm = sim_uvhm
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot)
        .expect("UVHM slagged Fire StatusDot");
    assert!(
        (ev_uvhm.damage - 52.5).abs() < 0.1,
        "UVHM Slagged Flesh Fire DoT must deal 10.0 * 3.0 * 1.75 = 52.5 (got {})",
        ev_uvhm.damage
    );
}

// ================================================================================================
// 2. Shock vs Shield (2.0x / 4.0x Slagged + Overflow) & Corrosive vs Armor (1.5x / 3.0x Slagged)
// ================================================================================================

#[test]
fn wave8_shock_vs_shield_and_corrosive_vs_armor_dot_multipliers_on_world_enemies() {
    // 2a. Shielded Marauder taking Shock DoT (unslagged -> 2.0x vs Shield: 10.0 * 2.0 = 20.0).
    let mut dir_sh = WorldEncounterDirector::new(Vec::new(), 8101).with_enemy_level(5);
    let marauder_id = spawn_enemy(&mut dir_sh, "shielded_marauder", [500.0, 0.0, 82.0], WorldEnemyKind::MarauderRanged, 500.0, 200.0);
    let mut sim_sh = make_world_sim(dir_sh);
    assert!(sim_sh.apply_status_effect_to_world_enemy(marauder_id, status_spec(DamageElement::Shock, 30.0, 2.0), Some(1)));
    let _ = step_until_status_ticks(&mut sim_sh, 1, 40);
    let ev_sh = sim_sh
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot && e.element == DamageElement::Shock)
        .expect("Shock StatusDot event");
    assert!(
        (ev_sh.damage - 20.0).abs() < 0.05,
        "Shock vs Shield DoT must deal 10.0 * 2.0 = 20.0 (got {})",
        ev_sh.damage
    );
    let m_after = sim_sh.world_encounters().expect("dir").enemy(marauder_id).expect("marauder");
    assert!((m_after.shield - (200.0 - 20.0)).abs() < 0.05, "shield={}", m_after.shield);
    assert!((m_after.hp - 500.0).abs() < 1e-3, "HP must stay untouched while shield holds");

    // 2b. Slagged Shielded Marauder taking Shock DoT -> 10.0 * 2.0 (Slag) * 2.0 (Shock vs Shield) = 40.0!
    let mut dir_sh_slag = WorldEncounterDirector::new(Vec::new(), 8102).with_enemy_level(5);
    let ms_id = spawn_enemy(&mut dir_sh_slag, "slagged_shield_marauder", [500.0, 0.0, 82.0], WorldEnemyKind::MarauderRanged, 500.0, 200.0);
    let mut sim_sh_slag = make_world_sim(dir_sh_slag);
    assert!(sim_sh_slag.apply_status_effect_to_world_enemy(ms_id, status_spec(DamageElement::Slag, 0.0, 8.0), Some(1)));
    assert!(sim_sh_slag.apply_status_effect_to_world_enemy(ms_id, status_spec(DamageElement::Shock, 30.0, 2.0), Some(2)));
    let _ = step_until_status_ticks(&mut sim_sh_slag, 1, 40);
    let ev_sh_slag = sim_sh_slag
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot)
        .expect("Slagged Shock StatusDot");
    assert!(
        (ev_sh_slag.damage - 40.0).abs() < 0.05,
        "Slagged Shock vs Shield must deal 10.0 * 2.0 * 2.0 = 40.0 (got {})",
        ev_sh_slag.damage
    );

    // 2c. Two-stage Shield-to-Flesh overflow: shield=10.0, Shock DoT tick=20.0 (60 DPS * 20/60 s):
    //     5.0 raw breaks the 10.0 shield (at 2.0x), remaining 15.0 raw deals 15.0 to Flesh (at 1.0x) -> total 25.0!
    let mut dir_ov = WorldEncounterDirector::new(Vec::new(), 8103).with_enemy_level(5);
    let ov_id = spawn_enemy(&mut dir_ov, "overflow_marauder", [500.0, 0.0, 82.0], WorldEnemyKind::MarauderRanged, 500.0, 10.0);
    let mut sim_ov = make_world_sim(dir_ov);
    assert!(sim_ov.apply_status_effect_to_world_enemy(ov_id, status_spec(DamageElement::Shock, 60.0, 2.0), Some(1)));
    let _ = step_until_status_ticks(&mut sim_ov, 1, 40);
    let ov_enemy = sim_ov.world_encounters().expect("dir").enemy(ov_id).expect("overflow enemy");
    assert!(ov_enemy.shield <= 1e-4, "shield must break cleanly, got {}", ov_enemy.shield);
    assert!(
        (ov_enemy.hp - (500.0 - 15.0)).abs() < 0.1,
        "two-stage Shock overflow into Flesh must deal 15.0 HP damage (remaining HP={})",
        ov_enemy.hp
    );

    // 2d. Armored LoaderBot (unshielded) taking Corrosive DoT:
    //     Unslagged: 10.0 * 1.5 = 15.0; Slagged: 10.0 * 2.0 * 1.5 = 30.0!
    let mut dir_arm = WorldEncounterDirector::new(Vec::new(), 8104).with_enemy_level(5);
    let loader_id = spawn_enemy(&mut dir_arm, "armored_loader", [550.0, 0.0, 82.0], WorldEnemyKind::LoaderBot, 500.0, 0.0);
    let mut sim_arm = make_world_sim(dir_arm);
    assert!(sim_arm.apply_status_effect_to_world_enemy(loader_id, status_spec(DamageElement::Corrosive, 30.0, 6.0), Some(1)));
    let _ = step_until_status_ticks(&mut sim_arm, 1, 40);
    let ev_arm = sim_arm
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot && e.element == DamageElement::Corrosive)
        .expect("Corrosive vs Armor StatusDot");
    assert!(
        (ev_arm.damage - 15.0).abs() < 0.05,
        "Unslagged Corrosive vs Armor must deal 10.0 * 1.5 = 15.0 (got {})",
        ev_arm.damage
    );

    let mut dir_arm_slag = WorldEncounterDirector::new(Vec::new(), 8105).with_enemy_level(5);
    let loader_slag_id = spawn_enemy(&mut dir_arm_slag, "slagged_armored_loader", [550.0, 0.0, 82.0], WorldEnemyKind::LoaderBot, 500.0, 0.0);
    let mut sim_arm_slag = make_world_sim(dir_arm_slag);
    assert!(sim_arm_slag.apply_status_effect_to_world_enemy(loader_slag_id, status_spec(DamageElement::Slag, 0.0, 8.0), Some(1)));
    assert!(sim_arm_slag.apply_status_effect_to_world_enemy(loader_slag_id, status_spec(DamageElement::Corrosive, 30.0, 6.0), Some(2)));
    let _ = step_until_status_ticks(&mut sim_arm_slag, 1, 40);
    let ev_arm_slag = sim_arm_slag
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot)
        .expect("Slagged Corrosive vs Armor StatusDot");
    assert!(
        (ev_arm_slag.damage - 30.0).abs() < 0.05,
        "Slagged Corrosive vs Armor must deal 10.0 * 2.0 * 1.5 = 30.0 (got {})",
        ev_arm_slag.damage
    );

    // 2e. Shielded LoaderBot takes Corrosive 0.75x vs Shield while shield holds (10.0 * 0.75 = 7.5).
    let mut dir_sh_loader = WorldEncounterDirector::new(Vec::new(), 8106).with_enemy_level(5);
    let sh_loader_id = spawn_enemy(&mut dir_sh_loader, "shielded_loader", [550.0, 0.0, 82.0], WorldEnemyKind::LoaderBot, 500.0, 100.0);
    let mut sim_sh_loader = make_world_sim(dir_sh_loader);
    assert!(sim_sh_loader.apply_status_effect_to_world_enemy(sh_loader_id, status_spec(DamageElement::Corrosive, 30.0, 6.0), Some(1)));
    let _ = step_until_status_ticks(&mut sim_sh_loader, 1, 40);
    let ev_sh_loader = sim_sh_loader
        .projectile_damage_log()
        .iter()
        .find(|e| e.kind == ProjectileDamageKind::StatusDot)
        .expect("Corrosive vs Shielded Loader StatusDot");
    assert!(
        (ev_sh_loader.damage - 7.5).abs() < 0.05,
        "Corrosive vs Shield must deal 10.0 * 0.75 = 7.5 (got {})",
        ev_sh_loader.damage
    );
}

// ================================================================================================
// 3. Throttled Elemental DoT Tick VFX, Spatial Audio & Floating Damage Numbers (Zero Spam!)
// ================================================================================================

#[test]
fn wave8_five_burning_bandits_and_four_elements_emit_throttled_vfx_audio_and_damage_numbers() {
    // 3a. 5 burning bandits simultaneously ticking via continuous 60 Hz WorldEncounterDirector DoTs:
    //     over 1.0 s (60 steps), ALL 5 bandits emit Fire VFX bursts at their positions (throttled
    //     >= 0.25 s per bandit, so <= 5 * 5 = 25 bursts, NOT 300!), while Fire crackle audio is
    //     strictly capped across ALL 5 bandits by >= 0.35 s per-element cooldown (<= 3 cues!).
    let mut dir = WorldEncounterDirector::new(Vec::new(), 8201).with_enemy_level(5);
    let mut bandit_ids = Vec::new();
    for idx in 0..5u64 {
        let id = spawn_enemy(
            &mut dir,
            &format!("burning_bandit_{idx}"),
            [400.0 + (idx as f64) * 120.0, -150.0 + (idx as f64) * 75.0, 82.0],
            WorldEnemyKind::PsychoMelee,
            2_000.0,
            0.0,
        );
        assert!(dir.apply_elemental_dot(
            id,
            ActiveElementalDot {
                kind: ElementalDotKind::Fire,
                dps: 24.0,
                remaining_sec: 5.0,
            }
        ));
        bandit_ids.push(id);
    }
    let mut sim = make_world_sim(dir);

    let mut total_fire_vfx = 0usize;
    let mut total_fire_audio = 0usize;
    let mut enemy_hit_cue_spam = 0usize;
    let mut saw_incendiary_feed = false;
    let mut distinct_bandit_bursts = [false; 5];

    for _ in 0..60 {
        let snap = sim.step(&[], FRAME_60).expect("step 5 burning bandits");
        for &(pos, elem, radius) in &snap.elemental_bursts {
            if elem == VfxElement::Fire && radius > 0.0 && radius <= 64.0 {
                total_fire_vfx += 1;
                for (i, &bid) in bandit_ids.iter().enumerate() {
                    if let Some(e) = sim.world_encounters().and_then(|d| d.enemy(bid)) {
                        let dx = (pos[0] - e.location[0] as f32).abs();
                        let dy = (pos[1] - e.location[1] as f32).abs();
                        if dx < 80.0 && dy < 80.0 {
                            distinct_bandit_bursts[i] = true;
                        }
                    }
                }
            }
        }
        for sfx in &snap.story_world_sfx_events {
            if sfx.event_name == ElementalDotFxKind::Burn.sfx_event_name() {
                total_fire_audio += 1;
                assert!(sfx.gain > 0.0 && sfx.gain <= 0.4, "DoT audio gain must stay subtle: {}", sfx.gain);
                assert!(sfx.position_uu.iter().all(|c| c.is_finite()));
            }
        }
        if snap.extra_audio_cues.contains(&PlayAudioCue::EnemyHit) {
            enemy_hit_cue_spam += 1;
        }
        if sim
            .hud_damage_number_feed()
            .active()
            .iter()
            .any(|e| e.element == DamageNumberElement::Incendiary && e.amount > 0)
        {
            saw_incendiary_feed = true;
        }
    }

    assert!(
        distinct_bandit_bursts.iter().all(|&seen| seen),
        "all 5 burning bandits must emit flame-ember VFX bursts at their world positions: {distinct_bandit_bursts:?}"
    );
    assert!(
        total_fire_vfx >= 15 && total_fire_vfx <= 25,
        "5 bandits over 1.0 s at >= 0.25 s VFX cooldown must emit ~20 bursts (not 300!), got {total_fire_vfx}"
    );
    assert!(
        total_fire_audio >= 2 && total_fire_audio <= 3,
        "5 simultaneous burning bandits over 1.0 s must emit at most 3 Fire crackle audio cues (cooldown >= 0.35 s), got {total_fire_audio}"
    );
    assert_eq!(
        enemy_hit_cue_spam, 0,
        "passive DoT ticks must never spam PlayAudioCue::EnemyHit bullet impact audio"
    );
    assert!(
        saw_incendiary_feed,
        "elemental DoT ticks must emit Incendiary entries into FloatingDamageNumberFeed"
    );

    // 3b. All 4 elemental channels (Burn, Shock, Corrosive, Slag) emit distinct VFX bursts,
    //     independent spatial audio cues, and matching FloatingDamageNumberFeed colors!
    let mut dir4 = WorldEncounterDirector::new(Vec::new(), 8202).with_enemy_level(5);
    let e_fire = spawn_enemy(&mut dir4, "elem_fire", [400.0, -200.0, 82.0], WorldEnemyKind::PsychoMelee, 2_000.0, 0.0);
    let e_shock = spawn_enemy(&mut dir4, "elem_shock", [400.0, -60.0, 82.0], WorldEnemyKind::MarauderRanged, 2_000.0, 500.0);
    let e_corr = spawn_enemy(&mut dir4, "elem_corr", [400.0, 80.0, 82.0], WorldEnemyKind::LoaderBot, 2_000.0, 0.0);
    let e_slag = spawn_enemy(&mut dir4, "elem_slag", [400.0, 220.0, 82.0], WorldEnemyKind::PsychoMelee, 2_000.0, 0.0);
    let _ = dir4.apply_elemental_dot(e_fire, ActiveElementalDot { kind: ElementalDotKind::Fire, dps: 25.0, remaining_sec: 4.0 });
    let _ = dir4.apply_elemental_dot(e_shock, ActiveElementalDot { kind: ElementalDotKind::Shock, dps: 25.0, remaining_sec: 4.0 });
    let _ = dir4.apply_elemental_dot(e_corr, ActiveElementalDot { kind: ElementalDotKind::Corrosive, dps: 25.0, remaining_sec: 4.0 });
    let _ = dir4.apply_elemental_dot(e_slag, ActiveElementalDot { kind: ElementalDotKind::Slag, dps: 12.0, remaining_sec: 4.0 });

    let mut sim4 = make_world_sim(dir4);
    let snap0 = sim4.step(&[], FRAME_60).expect("step 4-element scene");

    for (expected_vfx, expected_sfx, expected_hud) in [
        (VfxElement::Fire, ElementalDotFxKind::Burn.sfx_event_name(), DamageNumberElement::Incendiary),
        (VfxElement::Shock, ElementalDotFxKind::Shock.sfx_event_name(), DamageNumberElement::Shock),
        (VfxElement::Corrosive, ElementalDotFxKind::Corrosive.sfx_event_name(), DamageNumberElement::Corrosive),
        (VfxElement::Slag, ElementalDotFxKind::Slag.sfx_event_name(), DamageNumberElement::Slag),
    ] {
        assert!(
            snap0.elemental_bursts.iter().any(|&(_, el, _)| el == expected_vfx),
            "missing VFX burst for {expected_vfx:?}"
        );
        assert!(
            snap0.story_world_sfx_events.iter().any(|s| s.event_name == expected_sfx),
            "missing spatial DoT audio cue {expected_sfx} for {expected_vfx:?}"
        );
        assert!(
            sim4.hud_damage_number_feed().active().iter().any(|e| e.element == expected_hud),
            "missing FloatingDamageNumberFeed entry for {expected_hud:?}"
        );
    }
}

// ================================================================================================
// 4. Dead Enemies Stop Emitting DoT Tick VFX & Audio Cleanly
// ================================================================================================

#[test]
fn wave8_dead_world_enemies_stop_emitting_dot_tick_vfx_and_audio_cleanly() {
    // 4a. Enemy dies from a Fire DoT tick on `status_tracker`: once dead, stepping another 2.0 s
    //     (120 ticks) emits ZERO elemental bursts, ZERO DoT audio cues, and ZERO new StatusDot logs.
    let mut dir = WorldEncounterDirector::new(Vec::new(), 8301).with_enemy_level(5);
    let eid = spawn_enemy(&mut dir, "fragile_bandit", [450.0, 0.0, 82.0], WorldEnemyKind::PsychoMelee, 10.0, 0.0);
    let mut sim = make_world_sim(dir);

    assert!(sim.apply_status_effect_to_world_enemy(eid, status_spec(DamageElement::Slag, 0.0, 8.0), Some(1)));
    assert!(sim.apply_status_effect_to_world_enemy(eid, status_spec(DamageElement::Fire, 60.0, 5.0), Some(2)));

    let mut saw_death_cue = false;
    for _ in 0..40 {
        let snap = sim.step(&[], FRAME_60).expect("step until DoT kill");
        if snap.extra_audio_cues.contains(&PlayAudioCue::EnemyDeath) {
            saw_death_cue = true;
        }
        if sim.world_encounters().expect("dir").enemy(eid).is_some_and(|e| !e.is_alive()) {
            break;
        }
    }
    assert!(saw_death_cue, "lethal Fire DoT must trigger EnemyDeath");
    assert!(
        !sim.world_encounters().expect("dir").enemy(eid).expect("dead enemy").is_alive(),
        "fragile bandit must be dead after lethal Fire DoT"
    );
    let log_len_at_death = sim.projectile_damage_log().len();

    // Step another 2.0 s (120 ticks) after death: ZERO further DoT VFX, audio, or damage events!
    for step_idx in 0..120 {
        let snap = sim.step(&[], FRAME_60).expect("post-death step");
        assert!(
            snap.elemental_bursts.is_empty(),
            "dead enemy must not emit DoT VFX bursts on post-death tick {step_idx}: {:?}",
            snap.elemental_bursts
        );
        let dot_sfx_count = snap
            .story_world_sfx_events
            .iter()
            .filter(|s| {
                s.event_name == ElementalDotFxKind::Burn.sfx_event_name()
                    || s.event_name == ElementalDotFxKind::Shock.sfx_event_name()
                    || s.event_name == ElementalDotFxKind::Corrosive.sfx_event_name()
                    || s.event_name == ElementalDotFxKind::Slag.sfx_event_name()
            })
            .count();
        assert_eq!(
            dot_sfx_count, 0,
            "dead enemy must not emit DoT audio cues on post-death tick {step_idx}"
        );
    }
    assert_eq!(
        sim.projectile_damage_log().len(),
        log_len_at_death,
        "dead enemy must record zero additional StatusDot events"
    );

    // 4b. Dead enemy cannot accept new status effects via `apply_status_effect_to_world_enemy`.
    assert!(
        !sim.apply_status_effect_to_world_enemy(eid, status_spec(DamageElement::Shock, 50.0, 3.0), Some(3)),
        "dead world enemy must reject new status effects"
    );

    // 4c. Burning `WorldEncounterDirector` enemy killed externally mid-burn immediately stops
    //     emitting continuous-DoT VFX/audio on every subsequent frame!
    let mut dir2 = WorldEncounterDirector::new(Vec::new(), 8302).with_enemy_level(5);
    let eid2 = spawn_enemy(&mut dir2, "killed_mid_burn", [450.0, 0.0, 82.0], WorldEnemyKind::PsychoMelee, 200.0, 0.0);
    assert!(dir2.apply_elemental_dot(
        eid2,
        ActiveElementalDot {
            kind: ElementalDotKind::Fire,
            dps: 20.0,
            remaining_sec: 5.0,
        }
    ));
    let mut sim2 = make_world_sim(dir2);
    let first_snap = sim2.step(&[], FRAME_60).expect("alive burn tick");
    assert!(
        first_snap.elemental_bursts.iter().any(|&(_, el, _)| el == VfxElement::Fire),
        "alive burning enemy must emit initial Fire VFX burst"
    );

    // Kill the enemy directly inside WorldEncounterDirector.
    let kill_out = sim2
        .world_encounters_mut()
        .expect("dir2")
        .apply_damage(eid2, 9_999.0, None)
        .expect("kill burning enemy");
    assert!(kill_out.killed);

    // Drain any death tick & verify the next 1.5 s (90 ticks) emit zero DoT VFX/audio!
    for step_idx in 0..90 {
        let snap = sim2.step(&[], FRAME_60).expect("post-external-kill step");
        assert!(
            snap.elemental_bursts.is_empty(),
            "externally killed burning enemy must emit zero DoT VFX on step {step_idx}"
        );
        assert!(
            !snap
                .story_world_sfx_events
                .iter()
                .any(|s| s.event_name == ElementalDotFxKind::Burn.sfx_event_name()),
            "externally killed burning enemy must emit zero Burn audio on step {step_idx}"
        );
    }
}

// ================================================================================================
// 5. NaN / Inf / Negative Math Guards & Captain Flynt FlameCloak Fire Immunity
// ================================================================================================

#[test]
fn wave8_dot_math_guards_against_nan_inf_negative_and_respects_flynt_fire_immunity() {
    // 5a. Direct math guards in `eval_status_dot_tick_damage` & `ElementalDotFxThrottler`.
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -10.0, 0.0] {
        assert_eq!(
            eval_status_dot_tick_damage(bad, DamageElement::Fire, TargetSurface::Flesh, true, Bl2PlaythroughMode::Normal),
            0.0
        );
    }
    let mut throttler = ElementalDotFxThrottler::with_cooldowns(f32::NAN, -1.0, f32::INFINITY);
    assert!((throttler.audio_cooldown_sec() - DOT_TICK_AUDIO_COOLDOWN_SEC).abs() < 1e-6);
    assert!((throttler.vfx_cooldown_sec() - DOT_TICK_VFX_COOLDOWN_SEC).abs() < 1e-6);
    assert!(
        throttler
            .evaluate_tick(1, DamageElement::Fire, [f32::NAN, 0.0, 0.0], 10.0, true, 0.5, true)
            .is_none()
    );
    assert!(
        throttler
            .evaluate_tick(1, DamageElement::Fire, [0.0, 0.0, f32::INFINITY], 10.0, true, 0.5, true)
            .is_none()
    );
    assert!(
        throttler
            .evaluate_tick(1, DamageElement::Fire, [0.0, 0.0, 80.0], -5.0, true, 0.5, true)
            .is_none()
    );
    assert!(
        throttler
            .evaluate_tick(1, DamageElement::Fire, [0.0, 0.0, 80.0], 10.0, true, f32::NAN, true)
            .is_none()
    );

    // 5b. PlayWorld rejects NaN / Inf / negative status specs without corrupting enemy HP.
    let mut dir = WorldEncounterDirector::new(Vec::new(), 8401).with_enemy_level(5);
    let eid = spawn_enemy(&mut dir, "guard_bandit", [450.0, 0.0, 82.0], WorldEnemyKind::PsychoMelee, 500.0, 0.0);
    let mut sim = make_world_sim(dir);
    assert!(!sim.apply_status_effect_to_world_enemy(eid, status_spec(DamageElement::Fire, f64::NAN, 4.0), None));
    assert!(!sim.apply_status_effect_to_world_enemy(eid, status_spec(DamageElement::Fire, -20.0, 4.0), None));
    assert!(!sim.apply_status_effect_to_world_enemy(eid, status_spec(DamageElement::Fire, 20.0, f64::INFINITY), None));
    assert!(!sim.apply_status_effect_to_world_enemy(eid, status_spec(DamageElement::Fire, 20.0, -1.0), None));

    for _ in 0..30 {
        let snap = sim.step(&[], FRAME_60).expect("guard step");
        assert!(snap.elemental_bursts.is_empty());
    }
    let hp_after = sim.world_encounters().expect("dir").enemy(eid).expect("enemy").hp;
    assert!(hp_after.is_finite() && (hp_after - 500.0).abs() < 1e-4);

    // 5c. Captain Flynt during active FlameCloak resists Fire DoTs to 0 damage with 0 Burn FX!
    let mut flynt_dir = WorldEncounterDirector::new(Vec::new(), 8402).with_enemy_level(5);
    let flynt_id = spawn_enemy(&mut flynt_dir, "captain_flynt", [500.0, 0.0, 82.0], WorldEnemyKind::BossCaptainFlynt, 1_000.0, 0.0);
    assert!(flynt_dir.activate_flynt_flame_cloak(flynt_id), "ignite Flynt flame cloak");
    let mut sim_flynt = make_world_sim(flynt_dir);
    assert!(sim_flynt.apply_status_effect_to_world_enemy(flynt_id, status_spec(DamageElement::Slag, 0.0, 8.0), Some(1)));
    assert!(sim_flynt.apply_status_effect_to_world_enemy(flynt_id, status_spec(DamageElement::Fire, 50.0, 4.0), Some(2)));

    let snaps = step_until_status_ticks(&mut sim_flynt, 1, 40);
    let flynt_hp = sim_flynt.world_encounters().expect("dir").enemy(flynt_id).expect("flynt").hp;
    assert!(
        (flynt_hp - 1_000.0).abs() < 1e-4,
        "Captain Flynt FlameCloak must resist Fire DoT to 0 damage, got HP={flynt_hp}"
    );
    let burn_fx_on_flynt = snaps
        .iter()
        .flat_map(|s| s.story_world_sfx_events.iter())
        .filter(|s| s.event_name == ElementalDotFxKind::Burn.sfx_event_name())
        .count();
    assert_eq!(
        burn_fx_on_flynt, 0,
        "0-damage resisted Fire DoT on Flynt FlameCloak must emit zero Burn audio cues"
    );
}
