//! Comprehensive Synthetic E2E Tests for Wave 4 First-Hour AI Polish, Multi-Wave Encounters,
//! Bullymong Pack Coordination, and Three Horns Divide (`Ice_P`) Bandit Technical Tactics.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium on zuhuPC).
//!
//! Uses exclusively invented synthetic geometry, actors, and blueprints (`AGENTS.md` Rule 9).
//! Zero Gearbox payloads, zero verbatim dialogue, zero config-path literals.
//! All host-runtime AI/encounter tunings verified here remain **UNVERIFIED** against the
//! live running game unless explicitly cited in the owning module.

use std::sync::Arc;

use ow_host::ai::{
    BULLYMONG_PACK_MIN_SEPARATION_UU, BoomDismountReason, BossTelegraphKind, EnemyBlueprint,
    EnemyCombatAction, EnemyProjectileKind, EnemyProjectileShot, FirstHourEnemySubtype,
    LEASH_REAGGRO_GRACE_SEC, ScriptedEnemySpawn, TECHNICAL_ROCKET_VOLLEY_COUNT,
    TECHNICAL_VULNERABLE_DAMAGE_MULT, TechnicalRaiderPhase, WorldEncounterDirector,
    WorldEnemyAiState, WorldEnemyKind, flynt_ship_multi_wave_spec, liars_berg_multi_wave_spec,
};
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::projectiles::{ProjectileKind, ProjectileWorld};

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
    Brush::from_hull(&pts, &[], source).expect("valid synthetic box brush")
}

fn open_arena_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-25_000.0, -25_000.0, -200.0],
        [25_000.0, 25_000.0, 0.0],
        0,
    )])
}

// ==================================================================================================
// 1. #35 Polish Fix (a): Cryo slow scales Boom cannon & Bewm grenade cooldowns via cd_rate
// ==================================================================================================

#[test]
fn polish_35_cryo_slow_slows_boom_cannon_and_bewm_grenade_cooldowns() {
    let arena = open_arena_world();
    let player_pos = [0.0, 0.0, 78.0];

    let spawn_duo = |seed: u64| -> (WorldEncounterDirector, u64, u64) {
        let mut dir = WorldEncounterDirector::new(Vec::new(), seed).with_enemy_level(4);
        let boom_id = dir
            .spawn_scripted_enemy(
                ScriptedEnemySpawn {
                    scripted_id: "boom".to_string(),
                    level_name: "SouthernShelf_P".to_string(),
                    location: [950.0, 0.0, 88.0],
                    yaw_deg: 180.0,
                    archetype: WorldEnemyKind::BossBoomBewm,
                    level: 4,
                    max_hp_override: Some(1200.0),
                    max_shield_override: Some(0.0),
                    display_name_override: Some("Boom".to_string()),
                    boss_id: Some("boom_bewm".to_string()),
                    encounter_tag: Some("cryo_test_arena".to_string()),
                    blueprint: None,
                },
                Some(&arena),
            )
            .expect("spawn Boom");
        let bewm_id = dir
            .spawn_scripted_enemy(
                ScriptedEnemySpawn {
                    scripted_id: "bewm".to_string(),
                    level_name: "SouthernShelf_P".to_string(),
                    location: [780.0, 220.0, 88.0],
                    yaw_deg: 180.0,
                    archetype: WorldEnemyKind::BossBoomBewm,
                    level: 4,
                    max_hp_override: Some(800.0),
                    max_shield_override: Some(0.0),
                    display_name_override: Some("Bewm".to_string()),
                    boss_id: Some("boom_bewm".to_string()),
                    encounter_tag: Some("cryo_test_arena".to_string()),
                    blueprint: None,
                },
                Some(&arena),
            )
            .expect("spawn Bewm");
        (dir, boom_id, bewm_id)
    };

    let (mut dir_ctrl, boom_ctrl, bewm_ctrl) = spawn_duo(11);
    let (mut dir_cryo, boom_cryo, bewm_cryo) = spawn_duo(11);

    // Step both identically until Boom fires Big Bertha and Bewm throws Bonus Package (populating both cooldowns).
    for _ in 0..80 {
        let _ = dir_ctrl.step_with_collision(player_pos, 0.05, Some(&arena));
        let _ = dir_cryo.step_with_collision(player_pos, 0.05, Some(&arena));
        let boom_ready = dir_ctrl.enemy(boom_ctrl).unwrap().boom_cannon_cooldown_sec > 1.5;
        let bewm_ready = dir_ctrl.enemy(bewm_ctrl).unwrap().grenade_cooldown_sec > 1.5;
        if boom_ready && bewm_ready {
            break;
        }
    }

    let boom_cd_start = dir_ctrl.enemy(boom_ctrl).unwrap().boom_cannon_cooldown_sec;
    let bewm_cd_start = dir_ctrl.enemy(bewm_ctrl).unwrap().grenade_cooldown_sec;
    assert!(boom_cd_start > 1.5, "Boom cannon cooldown must be active");
    assert!(bewm_cd_start > 1.5, "Bewm grenade cooldown must be active");

    // Apply 50% cryo slow to dir_cryo's Boom & Bewm, then step both worlds by 0.5 s.
    assert!(dir_cryo.apply_cryo_slow(boom_cryo, 0.50, 2.0));
    assert!(dir_cryo.apply_cryo_slow(bewm_cryo, 0.50, 2.0));
    for _ in 0..10 {
        let _ = dir_ctrl.step_with_collision(player_pos, 0.05, Some(&arena));
        let _ = dir_cryo.step_with_collision(player_pos, 0.05, Some(&arena));
    }

    let boom_cd_ctrl = dir_ctrl.enemy(boom_ctrl).unwrap().boom_cannon_cooldown_sec;
    let boom_cd_cryo = dir_cryo.enemy(boom_cryo).unwrap().boom_cannon_cooldown_sec;
    let bewm_cd_ctrl = dir_ctrl.enemy(bewm_ctrl).unwrap().grenade_cooldown_sec;
    let bewm_cd_cryo = dir_cryo.enemy(bewm_cryo).unwrap().grenade_cooldown_sec;

    let boom_decay_ctrl = boom_cd_start - boom_cd_ctrl;
    let boom_decay_cryo = boom_cd_start - boom_cd_cryo;
    let bewm_decay_ctrl = bewm_cd_start - bewm_cd_ctrl;
    let bewm_decay_cryo = bewm_cd_start - bewm_cd_cryo;

    assert!(
        (boom_decay_ctrl - 0.50).abs() < 0.02 && (boom_decay_cryo - 0.25).abs() < 0.02,
        "Cryo 50% slow must halve Boom cannon cooldown decay (ctrl={boom_decay_ctrl}, cryo={boom_decay_cryo})"
    );
    assert!(
        (bewm_decay_ctrl - 0.50).abs() < 0.02 && (bewm_decay_cryo - 0.25).abs() < 0.02,
        "Cryo 50% slow must halve Bewm grenade cooldown decay (ctrl={bewm_decay_ctrl}, cryo={bewm_decay_cryo})"
    );
}

// ==================================================================================================
// 2. #35 Polish Fix (b): Encounter-scoped Bewm defeat prevents cross-encounter Boom dismount
// ==================================================================================================

#[test]
fn polish_35_bewm_defeat_is_scoped_to_same_encounter_tag() {
    let arena = open_arena_world();
    let mut dir = WorldEncounterDirector::new(Vec::new(), 22).with_enemy_level(4);

    let boom_a = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "boom_a".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [900.0, -300.0, 88.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(1000.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Boom".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: Some("arena_alpha".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Boom A");
    let bewm_a = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "bewm_a".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [760.0, -240.0, 88.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(500.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bewm".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: Some("arena_alpha".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Bewm A");

    let boom_b = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "boom_b".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [900.0, 300.0, 88.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(1000.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Boom".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: Some("arena_beta".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Boom B");
    let bewm_b = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "bewm_b".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [760.0, 360.0, 88.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(500.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bewm".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: Some("arena_beta".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Bewm B");

    // Defeating Bewm B in arena_beta must dismount Boom B ONLY — Boom A in arena_alpha stays mounted!
    let kill_b = dir.apply_damage(bewm_b, 5000.0, None).expect("kill Bewm B");
    assert!(kill_b.killed);
    let _ = dir.step_with_collision([0.0, 0.0, 78.0], 0.05, Some(&arena));

    assert!(
        !dir.enemy(boom_b).unwrap().is_boom_mounted(),
        "Boom B must dismount when same-encounter Bewm B dies"
    );
    assert_eq!(
        dir.enemy(boom_b).unwrap().boom_dismount_reason,
        Some(BoomDismountReason::BewmDefeated)
    );
    assert!(
        dir.enemy(boom_a).unwrap().is_boom_mounted(),
        "Boom A in arena_alpha must NOT prematurely dismount from arena_beta's Bewm defeat"
    );

    // Now defeat Bewm A -> Boom A dismounts cleanly.
    let kill_a = dir.apply_damage(bewm_a, 5000.0, None).expect("kill Bewm A");
    assert!(kill_a.killed);
    let _ = dir.step_with_collision([0.0, 0.0, 78.0], 0.05, Some(&arena));
    assert!(!dir.enemy(boom_a).unwrap().is_boom_mounted());
    assert_eq!(
        dir.enemy(boom_a).unwrap().boom_dismount_reason,
        Some(BoomDismountReason::BewmDefeated)
    );
}

// ==================================================================================================
// 3. #35 Polish Fix (c): Level-scaled BanditBruiser shotgun pellets via next.attack_damage()
// ==================================================================================================

#[test]
fn polish_35_bandit_bruiser_shotgun_pellets_use_level_scaled_attack_damage() {
    let arena = open_arena_world();
    let player_pos = [0.0, 0.0, 78.0];

    let bp = Arc::new(EnemyBlueprint {
        balance_path: "Synth.Test.BanditBruiser".to_string(),
        ai_class_path: None,
        ai_def_path: None,
        den_def_path: None,
        display_name: Some("Bandit Bruiser".to_string()),
        health_multiplier: None,
        base_health: None,
        shield_capacity: None,
        non_weapon_damage_multiplier: Some(2.0),
        move_speed_uu: None,
        collision_cylinder_uu: None,
        aggro_radius_uu: None,
        min_engagement_time_sec: None,
        min_provoked_time_sec: None,
        xp_reward: None,
        is_champion: false,
        behavior_hooks: Default::default(),
    });

    let fire_bruiser_pellet_dmg = |level: u32| -> (f32, f32, usize) {
        let mut dir = WorldEncounterDirector::new(Vec::new(), 33).with_enemy_level(level);
        let bruiser_id = dir
            .spawn_scripted_enemy(
                ScriptedEnemySpawn {
                    scripted_id: "synth_bruiser".to_string(),
                    level_name: "SouthernShelf_P".to_string(),
                    location: [340.0, 0.0, 92.0],
                    yaw_deg: 180.0,
                    archetype: WorldEnemyKind::MarauderRanged,
                    level,
                    max_hp_override: Some(600.0),
                    max_shield_override: Some(0.0),
                    display_name_override: Some("Bandit Bruiser".to_string()),
                    boss_id: None,
                    encounter_tag: Some("bruiser_scale_test".to_string()),
                    blueprint: Some(Arc::clone(&bp)),
                },
                Some(&arena),
            )
            .expect("spawn Bruiser");
        assert_eq!(
            dir.enemy(bruiser_id).unwrap().subtype,
            FirstHourEnemySubtype::BanditBruiser
        );
        let expected_attack_dmg = dir.enemy(bruiser_id).unwrap().attack_damage();
        for _ in 0..80 {
            let rep = dir.step_with_collision(player_pos, 0.05, Some(&arena));
            let pellets: Vec<_> = rep
                .projectiles
                .iter()
                .filter(|p| p.attacker_id == bruiser_id)
                .collect();
            if pellets.len() >= 5 {
                return (expected_attack_dmg, pellets[0].damage, pellets.len());
            }
        }
        panic!("BanditBruiser at level {level} never fired a 5-pellet shotgun spread");
    };

    let (atk_lv1, pellet_lv1, count_lv1) = fire_bruiser_pellet_dmg(1);
    let (atk_lv8, pellet_lv8, count_lv8) = fire_bruiser_pellet_dmg(8);

    assert_eq!(count_lv1, 5);
    assert_eq!(count_lv8, 5);
    assert!(
        (pellet_lv1 - (atk_lv1 * 0.45).max(4.0)).abs() < 1e-3,
        "Lv 1 Bruiser pellet must match level-scaled attack_damage()*0.45 (got {pellet_lv1} vs {})",
        (atk_lv1 * 0.45).max(4.0)
    );
    assert!(
        (pellet_lv8 - (atk_lv8 * 0.45).max(4.0)).abs() < 1e-3,
        "Lv 8 Bruiser pellet must match level-scaled attack_damage()*0.45 (got {pellet_lv8} vs {})",
        (atk_lv8 * 0.45).max(4.0)
    );
    assert!(
        pellet_lv8 > pellet_lv1 * 1.5,
        "Lv 8 Bruiser pellets ({pellet_lv8}) must scale strictly above Lv 1 ({pellet_lv1})"
    );
}

// ==================================================================================================
// 4. Three Horns Divide (Ice_P) Bandit Technical: Orbit/Strafe, MG Burst, Rocket Volley & Vulnerable Window
// ==================================================================================================

#[test]
fn three_horns_bandit_technical_orbit_mg_rocket_volley_telegraph_and_vulnerable_window() {
    let arena = open_arena_world();
    let mut dir = WorldEncounterDirector::new(Vec::new(), 44).with_enemy_level(6);

    let tech_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "poppoint_130_technical".to_string(),
                level_name: "Ice_P".to_string(),
                location: [1_100.0, 0.0, 72.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::MarauderRanged,
                level: 6,
                max_hp_override: Some(1_500.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bandit Technical".to_string()),
                boss_id: None,
                encounter_tag: Some("three_horns_poppoint_130".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Bandit Technical");

    let tech_init = dir.enemy(tech_id).expect("technical present");
    assert_eq!(tech_init.subtype, FirstHourEnemySubtype::BanditTechnical);
    assert!(tech_init.is_bandit_technical());
    let (cyl_r, cyl_hh) = tech_init.collision_cylinder_uu();
    assert!(cyl_r >= 100.0 && cyl_hh >= 70.0, "Technical must have vehicle collision cylinder");
    let normal_speed = tech_init.effective_move_speed_uu();

    let player_pos = [0.0, 0.0, 78.0];
    let mut mg_shots = Vec::new();
    let mut rocket_shots = Vec::new();
    let mut saw_volley_telegraph = false;
    let mut saw_vulnerable_window = false;
    let mut max_lateral_y = 0.0_f64;

    for _ in 0..160 {
        let rep = dir.step_with_collision(player_pos, 0.05, Some(&arena));
        let cur = dir.enemy(tech_id).unwrap();
        max_lateral_y = max_lateral_y.max(cur.location[1].abs());
        if rep
            .boss_telegraphs
            .iter()
            .any(|t| t.attacker_id == tech_id && t.kind == BossTelegraphKind::TechnicalRocketVolley)
        {
            saw_volley_telegraph = true;
        }
        for s in rep.projectiles {
            if s.attacker_id == tech_id {
                match s.projectile_kind {
                    EnemyProjectileKind::TechnicalMgBurst => mg_shots.push(s),
                    EnemyProjectileKind::TechnicalRocket => rocket_shots.push(s),
                    _ => {}
                }
            }
        }
        if cur.is_technical_vulnerable_window() {
            saw_vulnerable_window = true;
            assert_eq!(
                cur.technical_state.unwrap().phase,
                TechnicalRaiderPhase::VulnerableCooldown
            );
            assert!(
                cur.effective_move_speed_uu() < normal_speed * 0.55,
                "Technical must slow down during vulnerable cooldown window"
            );
            // Damage taken during vulnerable cooldown window is amplified by TECHNICAL_VULNERABLE_DAMAGE_MULT.
            let vuln_hit = dir.apply_damage(tech_id, 100.0, None).expect("damage during vulnerable window");
            assert!(
                (vuln_hit.total_damage - 100.0 * TECHNICAL_VULNERABLE_DAMAGE_MULT).abs() < 0.5,
                "Technical must take 1.25x damage during vulnerable window, got {}",
                vuln_hit.total_damage
            );
            break;
        }
    }

    assert!(max_lateral_y > 150.0, "Technical must orbit/strafe laterally around player (max |y|={max_lateral_y})");
    assert!(!mg_shots.is_empty(), "Technical must fire mounted MG bursts while orbiting");
    assert!(saw_volley_telegraph, "Technical must emit TechnicalRocketVolley telegraph");
    assert_eq!(
        rocket_shots.len(),
        usize::from(TECHNICAL_ROCKET_VOLLEY_COUNT),
        "Technical must fire full 3-rocket volley before entering vulnerable cooldown"
    );
    assert!(saw_vulnerable_window, "Technical must enter VulnerableCooldown window after rocket volley");

    // Verify ProjectileWorld cleanly spawns both TechnicalRocket and TechnicalMgBurst and rejects NaN/Inf inputs.
    let mut proj_world = ProjectileWorld::new();
    let rid = proj_world
        .spawn_from_enemy_shot(&rocket_shots[0], None)
        .expect("spawn TechnicalRocket");
    let mid = proj_world
        .spawn_from_enemy_shot(&mg_shots[0], None)
        .expect("spawn TechnicalMgBurst");
    assert_eq!(proj_world.active().len(), 2);
    let rocket_proj = proj_world.active().iter().find(|p| p.id == rid).unwrap();
    let mg_proj = proj_world.active().iter().find(|p| p.id == mid).unwrap();
    assert_eq!(rocket_proj.kind, ProjectileKind::Rocket);
    assert!(rocket_proj.splash.is_some());
    assert_eq!(mg_proj.kind, ProjectileKind::LightBullet);

    let mut bad_rocket = rocket_shots[0].clone();
    bad_rocket.initial_velocity = [f32::NAN, 0.0, 0.0];
    assert!(
        proj_world.spawn_from_enemy_shot(&bad_rocket, None).is_none(),
        "non-finite rocket velocity must be rejected cleanly"
    );
    let mut bad_dmg = EnemyProjectileShot {
        damage: f32::INFINITY,
        ..mg_shots[0].clone()
    };
    assert!(proj_world.spawn_from_enemy_shot(&bad_dmg, None).is_none());
    bad_dmg.damage = -10.0;
    assert!(proj_world.spawn_from_enemy_shot(&bad_dmg, None).is_none());
}

// ==================================================================================================
// 5. Bullymong Pack Coordination: Never Stack on Exact Same Pixel + Monglet Flanking During Adult Telegraph
// ==================================================================================================

#[test]
fn bullymong_pack_separates_identical_spawns_and_monglets_flank_during_adult_telegraph() {
    let arena = open_arena_world();
    let mut dir = WorldEncounterDirector::new(Vec::new(), 55).with_enemy_level(3);

    // Deliberately spawn Adult + 2 Monglets on the EXACT same XY coordinate [800, 0] to prove separation!
    let adult_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "pack_adult".to_string(),
                level_name: "Glacial_P".to_string(),
                location: [800.0, 0.0, 76.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BullymongAdult,
                level: 3,
                max_hp_override: Some(300.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bullymong".to_string()),
                boss_id: None,
                encounter_tag: Some("bullymong_pack".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Adult");
    let m1_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "pack_monglet_1".to_string(),
                level_name: "Glacial_P".to_string(),
                location: [800.0, 0.0, 48.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BullymongMonglet,
                level: 3,
                max_hp_override: Some(120.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bullymong Monglet".to_string()),
                boss_id: None,
                encounter_tag: Some("bullymong_pack".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Monglet 1");
    let m2_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "pack_monglet_2".to_string(),
                level_name: "Glacial_P".to_string(),
                location: [800.0, 0.0, 48.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BullymongMonglet,
                level: 3,
                max_hp_override: Some(120.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bullymong Monglet".to_string()),
                boss_id: None,
                encounter_tag: Some("bullymong_pack".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Monglet 2");

    let player_pos = [0.0, 0.0, 78.0];
    let mut saw_adult_telegraph = false;
    let mut max_monglet_flank_y = 0.0_f64;

    for _ in 0..45 {
        let _ = dir.step_with_collision(player_pos, 0.05, Some(&arena));
        let adult = dir.enemy(adult_id).unwrap();
        let m1 = dir.enemy(m1_id).unwrap();
        let m2 = dir.enemy(m2_id).unwrap();
        if matches!(
            adult.combat_action,
            EnemyCombatAction::LeapWindup { .. }
                | EnemyCombatAction::Leaping { .. }
                | EnemyCombatAction::ThrowRock { .. }
        ) {
            saw_adult_telegraph = true;
            max_monglet_flank_y = max_monglet_flank_y.max(m1.location[1].abs()).max(m2.location[1].abs());
        }
    }

    let m1 = dir.enemy(m1_id).unwrap().location;
    let m2 = dir.enemy(m2_id).unwrap().location;
    let dx = m1[0] - m2[0];
    let dy = m1[1] - m2[1];
    let dist_sq_m1_m2 = dx * dx + dy * dy;
    let min_sep = BULLYMONG_PACK_MIN_SEPARATION_UU * 0.75;

    assert!(
        dist_sq_m1_m2 >= min_sep * min_sep,
        "Identically-spawned Monglets must separate cleanly (dist_sq={dist_sq_m1_m2})"
    );
    assert!(saw_adult_telegraph, "Adult Bullymong must telegraph leap or boulder throw");
    assert!(
        max_monglet_flank_y > 45.0,
        "Monglets must flank laterally while adult Bullymong telegraphs leap/rock (max |y|={max_monglet_flank_y})"
    );
}

// ==================================================================================================
// 6. Liar's Berg & Flynt's Ship Multi-Wave Reinforcement Pacing + Smooth Aggro Leash & Return-to-Patrol
// ==================================================================================================

#[test]
fn liars_berg_and_flynt_ship_multi_wave_reinforcements_and_smooth_aggro_leash_patrol() {
    let arena = open_arena_world();
    let mut dir = WorldEncounterDirector::new(Vec::new(), 66).with_enemy_level(4);

    // 1. Liar's Berg 3-wave encounter: Wave 2 triggers at <= 1 alive, Wave 3 triggers at 0 alive.
    let lb_spec = liars_berg_multi_wave_spec([0.0, 0.0, 80.0], 4);
    let wave1_ids = dir.register_multi_wave_encounter(lb_spec, Some(&arena));
    assert_eq!(wave1_ids.len(), 3);
    assert_eq!(dir.multi_wave_status("liars_berg_wave"), Some((1, 3, 3)));

    let player_pos = [0.0, 0.0, 78.0];
    // Stepping while all 3 Wave 1 enemies are alive must NOT spawn Wave 2 yet.
    let rep_no_trigger = dir.step_with_collision(player_pos, 0.30, Some(&arena));
    assert!(rep_no_trigger.wave_pacing_events.is_empty());

    // Defeat 2 of 3 Wave 1 enemies (alive drops to 1 == Wave 2 threshold) -> Wave 2 triggers!
    let _ = dir.apply_damage(wave1_ids[0], 50_000.0, None);
    let _ = dir.apply_damage(wave1_ids[1], 50_000.0, None);
    let rep_w2 = dir.step_with_collision(player_pos, 0.30, Some(&arena));
    assert_eq!(rep_w2.wave_pacing_events.len(), 1);
    assert_eq!(rep_w2.wave_pacing_events[0].wave_index, 2);
    assert_eq!(rep_w2.wave_pacing_events[0].alive_before_spawn, 1);
    let wave2_ids = rep_w2.wave_pacing_events[0].spawned_entity_ids.clone();
    assert_eq!(wave2_ids.len(), 2);
    assert_eq!(dir.multi_wave_status("liars_berg_wave"), Some((2, 3, 3)));

    // Defeat remaining Wave 1 + Wave 2 enemies (alive drops to 0) -> Wave 3 triggers with Bruiser!
    let _ = dir.apply_damage(wave1_ids[2], 50_000.0, None);
    for &eid in &wave2_ids {
        let _ = dir.apply_damage(eid, 50_000.0, None);
    }
    let rep_w3 = dir.step_with_collision(player_pos, 0.30, Some(&arena));
    assert_eq!(rep_w3.wave_pacing_events.len(), 1);
    assert_eq!(rep_w3.wave_pacing_events[0].wave_index, 3);
    assert!(
        rep_w3.wave_pacing_events[0]
            .spawned_entity_ids
            .iter()
            .any(|&id| dir.enemy(id).unwrap().subtype == FirstHourEnemySubtype::BanditBruiser),
        "Liar's Berg Wave 3 must include a Bandit Bruiser"
    );
    assert_eq!(dir.multi_wave_status("liars_berg_wave"), Some((3, 3, 2)));

    // 2. Flynt's Ship multi-wave helper spawns Wave 2 when Wave 1 drops to <= 1 alive.
    let fs_spec = flynt_ship_multi_wave_spec([4_000.0, 0.0, 80.0], 5);
    let fs_w1 = dir.register_multi_wave_encounter(fs_spec, Some(&arena));
    assert_eq!(fs_w1.len(), 2);
    let _ = dir.apply_damage(fs_w1[0], 50_000.0, None);
    let rep_fs = dir.step_with_collision(player_pos, 0.30, Some(&arena));
    assert!(
        rep_fs
            .wave_pacing_events
            .iter()
            .any(|e| e.encounter_tag == "flynt_ship_wave" && e.wave_index == 2),
        "Flynt's Ship Wave 2 must trigger when Wave 1 drops to 1 alive"
    );

    // 3. Smooth aggro leash & return-to-patrol: enemy breaks off pursuit past leash, returns home,
    //    respects re-aggro grace window, and walks smoothly along patrol waypoints!
    let mut patrol_dir = WorldEncounterDirector::new(Vec::new(), 77).with_enemy_level(3);
    let guard_id = patrol_dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "liars_berg_patrol_guard".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [500.0, 0.0, 80.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::PsychoMelee,
                level: 3,
                max_hp_override: Some(250.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bandit Psycho".to_string()),
                boss_id: None,
                encounter_tag: Some("patrol_leash_test".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn patrol guard");
    assert!(patrol_dir.set_enemy_leash_range(guard_id, 900.0));
    assert!(patrol_dir.set_enemy_patrol_waypoints(
        guard_id,
        vec![[500.0, 260.0, 80.0], [500.0, -260.0, 80.0]],
    ));

    // Engage guard near home -> enters RushMelee and chases player.
    for _ in 0..10 {
        let _ = patrol_dir.step_with_collision([120.0, 0.0, 78.0], 0.05, Some(&arena));
    }
    assert_eq!(patrol_dir.enemy(guard_id).unwrap().state, WorldEnemyAiState::RushMelee);

    // Kite player far beyond 900 uu leash -> guard breaks off into LeashReturn and returns home.
    let far_player = [-2_500.0, 0.0, 78.0];
    let mut saw_leash_return = false;
    let mut returned_home_with_grace = false;
    for _ in 0..80 {
        let _ = patrol_dir.step_with_collision(far_player, 0.05, Some(&arena));
        let g = patrol_dir.enemy(guard_id).unwrap();
        if g.state == WorldEnemyAiState::LeashReturn {
            saw_leash_return = true;
        }
        if saw_leash_return && g.state == WorldEnemyAiState::Idle && g.leash_reaggro_grace_sec > 0.0 {
            returned_home_with_grace = true;
            assert!(g.leash_reaggro_grace_sec <= LEASH_REAGGRO_GRACE_SEC);
            break;
        }
    }
    assert!(saw_leash_return, "guard must enter LeashReturn when player kites past 900 uu");
    assert!(
        returned_home_with_grace,
        "guard must return home to Idle with smooth re-aggro grace timer"
    );

    // Even if player steps back into aggro range during the grace period (without damaging), guard holds Idle & patrols!
    let y_before_patrol = patrol_dir.enemy(guard_id).unwrap().location[1];
    for _ in 0..10 {
        let _ = patrol_dir.step_with_collision([120.0, 0.0, 78.0], 0.05, Some(&arena));
    }
    let g_after_patrol = patrol_dir.enemy(guard_id).unwrap();
    assert_eq!(
        g_after_patrol.state,
        WorldEnemyAiState::Idle,
        "guard must respect post-leash re-aggro grace window instead of thrashing"
    );
    assert!(
        (g_after_patrol.location[1] - y_before_patrol).abs() > 25.0,
        "guard must smoothly resume walking its patrol waypoints after returning home"
    );
}
