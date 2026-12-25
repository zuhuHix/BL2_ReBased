use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_package::testkit::{Export, PackageBuilder};

use super::*;

static NEXT_POP_DIR: AtomicU32 = AtomicU32::new(0);

fn vec3_bytes(x: f32, y: f32, z: f32) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&x.to_le_bytes());
    out[4..8].copy_from_slice(&y.to_le_bytes());
    out[8..12].copy_from_slice(&z.to_le_bytes());
    out
}

fn rot_bytes(pitch: i32, yaw: i32, roll: i32) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&pitch.to_le_bytes());
    out[4..8].copy_from_slice(&yaw.to_le_bytes());
    out[8..12].copy_from_slice(&roll.to_le_bytes());
    out
}

fn placed_actor_payload(b: &mut PackageBuilder, loc: [f32; 3], yaw: i32, extra: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    payload.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(loc[0], loc[1], loc[2])));
    payload.extend_from_slice(&b.struct_tag("Rotation", "Rotator", &rot_bytes(0, yaw, 0)));
    for tag in extra {
        payload.extend_from_slice(tag);
    }
    payload.extend_from_slice(&b.none());
    payload
}

fn build_synthetic_population_package() -> Vec<u8> {
    let mut b = PackageBuilder::new_empty();
    let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
    let pkg_pop = b.add_import("Core", "Package", 0, "SynthPopDefs");

    let cls_den = b.add_import("Core", "Class", pkg_willow, "PopulationOpportunityDen");
    let cls_pt = b.add_import("Core", "Class", pkg_willow, "WillowPopulationPoint");

    let def_monglet = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_BullymongMonglet");
    let def_psycho = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_Psycho");
    let def_marauder = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_Marauder");
    let def_knuckle = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_KnuckleDragger");
    let def_flynt = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_CaptainFlynt");
    let def_skag = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_Skag");
    let def_loader = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_Loader");
    let def_chest = b.add_import("WillowGame", "PopulationDefinition", pkg_pop, "SynthPop_TreasureChest");

    // 1. Bullymong Monglet den with explicit OpportunityRadius and MaxActiveActors.
    let t_def = b.object_tag("PopulationDef", def_monglet);
    let t_rad = b.float_tag("OpportunityRadius", 600.0);
    let t_max = b.int_tag("MaxActiveActors", 4);
    let p1 = placed_actor_payload(&mut b, [100.0, 200.0, 10.0], 16384, &[t_def, t_rad, t_max]);
    b.add_export(cls_den, "PopulationOpportunityDen_Monglet", p1);

    // 2. Psycho Melee point.
    let t_def = b.object_tag("PopulationDef", def_psycho);
    let p2 = placed_actor_payload(&mut b, [300.0, -50.0, 0.0], 0, &[t_def]);
    b.add_export(cls_pt, "WillowPopulationPoint_Psycho", p2);

    // 3. Marauder Ranged den.
    let t_def = b.object_tag("PopulationDef", def_marauder);
    let p3 = placed_actor_payload(&mut b, [500.0, 100.0, 20.0], -16384, &[t_def]);
    b.add_export(cls_den, "PopulationOpportunityDen_Marauder", p3);

    // 4. Boss Knuckle Dragger den.
    let t_def = b.object_tag("PopulationDef", def_knuckle);
    let p4 = placed_actor_payload(&mut b, [900.0, 0.0, 0.0], 32768, &[t_def]);
    b.add_export(cls_den, "PopulationOpportunityDen_BossKD", p4);

    // 5. Boss Captain Flynt point.
    let t_def = b.object_tag("PopulationDef", def_flynt);
    let p5 = placed_actor_payload(&mut b, [1200.0, 400.0, 50.0], 0, &[t_def]);
    b.add_export(cls_pt, "WillowPopulationPoint_BossFlynt", p5);

    // 6. Skag Pup & Loader Bot dens.
    let t_def = b.object_tag("PopulationDef", def_skag);
    let p6 = placed_actor_payload(&mut b, [1500.0, 0.0, 0.0], 0, &[t_def]);
    b.add_export(cls_den, "PopulationOpportunityDen_Skag", p6);

    let t_def = b.object_tag("PopulationDef", def_loader);
    let p7 = placed_actor_payload(&mut b, [1800.0, 0.0, 0.0], 0, &[t_def]);
    b.add_export(cls_den, "PopulationOpportunityDen_Loader", p7);

    // 8. Excluded: Treasure chest population point must not spawn enemies.
    let t_def = b.object_tag("PopulationDef", def_chest);
    let p8 = placed_actor_payload(&mut b, [2000.0, 0.0, 0.0], 0, &[t_def]);
    b.add_export(cls_pt, "WillowPopulationPoint_Chest", p8);

    // 9. Corrupt NaN location export must be rejected cleanly.
    let t_def = b.object_tag("PopulationDef", def_psycho);
    let p_nan = placed_actor_payload(&mut b, [f32::NAN, 0.0, 0.0], 0, &[t_def]);
    b.add_export_with(Export::new(cls_den, "PopulationOpportunityDen_BadNaN", p_nan));

    b.build()
}

#[test]
fn population_den_extraction_classifies_archetypes_and_rejects_nan_and_non_enemies() {
    let dir = std::env::temp_dir().join(format!(
        "ow-host-ai-pop-test-{}-{}",
        std::process::id(),
        NEXT_POP_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bytes = build_synthetic_population_package();
    std::fs::write(dir.join("SynthCombat_P.upk"), bytes).unwrap();

    let spawns = extract_population_dens_from_packages(&dir, &["SynthCombat_P"]);
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(spawns.len(), 7, "expected 7 valid enemy dens/points, skipping chest and NaN");
    assert_eq!(spawns[0].archetype, WorldEnemyKind::BullymongMonglet);
    assert!(!spawns[0].is_boss);
    assert_eq!(spawns[0].den_radius_uu, 600.0);
    assert_eq!(spawns[0].max_active, 4);
    assert!((spawns[0].yaw_deg - 90.0).abs() < 0.1);

    assert_eq!(spawns[1].archetype, WorldEnemyKind::PsychoMelee);
    assert_eq!(spawns[2].archetype, WorldEnemyKind::MarauderRanged);
    assert_eq!(spawns[3].archetype, WorldEnemyKind::BossKnuckleDragger);
    assert!(spawns[3].is_boss);
    assert_eq!(spawns[4].archetype, WorldEnemyKind::BossCaptainFlynt);
    assert!(spawns[4].is_boss);
    assert_eq!(spawns[5].archetype, WorldEnemyKind::SkagPup);
    assert_eq!(spawns[6].archetype, WorldEnemyKind::LoaderBot);

    for sp in &spawns {
        assert!(sp.location.iter().all(|c| c.is_finite()));
        assert!(sp.yaw_deg.is_finite());
    }

    // Also confirm WorldEncounterDirector::new drops manually supplied NaN/Inf spawns.
    let mut mixed = spawns;
    mixed.push(WorldEnemySpawnPoint {
        id: "nan_spawn".to_string(),
        level_name: "Synth".to_string(),
        location: [f64::NAN, 10.0, 0.0],
        yaw_deg: 0.0,
        archetype: WorldEnemyKind::PsychoMelee,
        is_boss: false,
        den_radius_uu: 300.0,
        max_active: 1,
        respawn_delay_sec: 10.0,
        blueprint: None,
    });
    mixed.push(WorldEnemySpawnPoint {
        id: "inf_spawn".to_string(),
        level_name: "Synth".to_string(),
        location: [0.0, f64::INFINITY, 0.0],
        yaw_deg: 0.0,
        archetype: WorldEnemyKind::MarauderRanged,
        is_boss: false,
        den_radius_uu: 300.0,
        max_active: 1,
        respawn_delay_sec: 10.0,
        blueprint: None,
    });
    let director = WorldEncounterDirector::new(mixed, 42);
    assert_eq!(director.spawns().len(), 7);
}

#[test]
fn encounter_director_proximity_activation_melee_rush_and_ranged_shots() {
    let melee_den = WorldEnemySpawnPoint {
        id: "den.melee".to_string(),
        level_name: "Synth_P".to_string(),
        location: [500.0, 0.0, 0.0],
        yaw_deg: 180.0,
        archetype: WorldEnemyKind::PsychoMelee,
        is_boss: false,
        den_radius_uu: 200.0,
        max_active: 1,
        respawn_delay_sec: 10.0,
        blueprint: None,
    };
    let ranged_den = WorldEnemySpawnPoint {
        id: "den.ranged".to_string(),
        level_name: "Synth_P".to_string(),
        location: [1100.0, 200.0, 0.0],
        yaw_deg: 180.0,
        archetype: WorldEnemyKind::MarauderRanged,
        is_boss: false,
        den_radius_uu: 200.0,
        max_active: 1,
        respawn_delay_sec: 10.0,
        blueprint: None,
    };
    let mut dir = WorldEncounterDirector::new(vec![melee_den, ranged_den], 1337);

    // Player far away (> 2400 uu): nothing spawns.
    let r0 = dir.step([-4000.0, 0.0, 0.0], 0.1);
    assert!(r0.spawned_ids.is_empty());
    assert_eq!(dir.active_enemy_count(), 0);

    // Non-finite input is safely ignored.
    let r_bad = dir.step([f64::NAN, 0.0, 0.0], 0.1);
    assert!(r_bad.spawned_ids.is_empty());
    assert_eq!(dir.active_enemy_count(), 0);

    // Player approaches within 2400 uu -> both dens activate.
    let r1 = dir.step([0.0, 0.0, 0.0], 0.1);
    assert_eq!(r1.spawned_ids.len(), 2);
    assert_eq!(dir.active_enemy_count(), 2);

    // Step combat forward: Psycho rushes in and lands melee damage; Marauder strafes and emits projectiles.
    let mut total_melee = 0.0f32;
    let mut total_shots = 0usize;
    for _ in 0..25 {
        let rep = dir.step([0.0, 0.0, 0.0], 0.1);
        total_melee += rep.player_melee_damage;
        total_shots += rep.projectiles.len();
        for shot in &rep.projectiles {
            let len = sqrt_f64(
                f64::from(shot.direction[0]) * f64::from(shot.direction[0])
                    + f64::from(shot.direction[1]) * f64::from(shot.direction[1])
                    + f64::from(shot.direction[2]) * f64::from(shot.direction[2]),
            );
            assert!((len - 1.0).abs() < 1e-3);
            assert!(shot.speed_uu > 0.0 && shot.damage > 0.0);
        }
    }
    assert!(total_melee > 0.0, "PsychoMelee should rush into range and deal melee damage");
    assert!(total_shots > 0, "MarauderRanged should emit EnemyProjectileShot");
}

#[test]
fn encounter_director_elemental_dots_slag_double_damage_and_shield_recharge() {
    // Flesh target (BullymongAdult) tests Fire bonus (1.5x) + Slag (2.0x) = 3.0x total.
    let flesh_den = WorldEnemySpawnPoint {
        id: "den.flesh".to_string(),
        level_name: "Synth_P".to_string(),
        location: [400.0, 0.0, 0.0],
        yaw_deg: 180.0,
        archetype: WorldEnemyKind::BullymongAdult,
        is_boss: false,
        den_radius_uu: 100.0,
        max_active: 1,
        respawn_delay_sec: 30.0,
        blueprint: None,
    };
    // Shielded + armored target (LoaderBot) tests Shock vs shield (2.0x), Corrosive vs armor (1.5x), and shield recharge.
    let loader_den = WorldEnemySpawnPoint {
        id: "den.loader".to_string(),
        level_name: "Synth_P".to_string(),
        location: [900.0, 0.0, 0.0],
        yaw_deg: 180.0,
        archetype: WorldEnemyKind::LoaderBot,
        is_boss: false,
        den_radius_uu: 100.0,
        max_active: 1,
        respawn_delay_sec: 30.0,
        blueprint: None,
    };
    let mut dir = WorldEncounterDirector::new(vec![flesh_den, loader_den], 99);
    let r0 = dir.step([0.0, 0.0, 0.0], 0.1);
    let flesh_id = r0.spawned_ids[0];
    let loader_id = r0.spawned_ids[1];

    // Apply Slag + Fire DoT (10 dps for 2s) on flesh target: 1s tick -> 10 * 2.0 (Slag) * 1.5 (Fire vs flesh) = 30.0.
    assert!(dir.apply_elemental_dot(
        flesh_id,
        ActiveElementalDot {
            kind: ElementalDotKind::Slag,
            dps: 0.0,
            remaining_sec: 3.0,
        }
    ));
    assert!(dir.apply_elemental_dot(
        flesh_id,
        ActiveElementalDot {
            kind: ElementalDotKind::Fire,
            dps: 10.0,
            remaining_sec: 2.0,
        }
    ));
    let hp_before = dir.enemy(flesh_id).unwrap().hp;
    let rep = dir.step([0.0, 0.0, 0.0], 1.0);
    let hp_after = dir.enemy(flesh_id).unwrap().hp;
    assert!((hp_before - hp_after - 30.0).abs() < 1e-3, "expected 30.0 Fire+Slag DoT damage");
    assert!((rep.dot_damage_dealt - 30.0).abs() < 1e-3);

    // LoaderBot shield (80.0): Shock hit of 20.0 deals 20 * 2.0 = 40.0 shield damage.
    let shock_out = dir
        .apply_damage(loader_id, 20.0, Some(ElementalDotKind::Shock))
        .unwrap();
    assert!((shock_out.shield_damage - 40.0).abs() < 1e-3);
    assert_eq!(shock_out.health_damage, 0.0);
    let shield_mid = dir.enemy(loader_id).unwrap().shield;
    assert!((shield_mid - 40.0).abs() < 1e-3);

    // Advance past recharge delay (4.0s) and verify shield recharges.
    for _ in 0..10 {
        dir.step([0.0, 0.0, 0.0], 0.5);
    }
    assert!(
        dir.enemy(loader_id).unwrap().shield > shield_mid,
        "shield should recharge after ENEMY_SHIELD_RECHARGE_DELAY_SEC"
    );

    // Break shield completely with Shock, then verify Corrosive bonus (1.5x) on armored HP.
    let _ = dir.apply_damage(loader_id, 100.0, Some(ElementalDotKind::Shock));
    assert_eq!(dir.enemy(loader_id).unwrap().shield, 0.0);
    let armor_hp_before = dir.enemy(loader_id).unwrap().hp;
    let corr_out = dir
        .apply_damage(loader_id, 20.0, Some(ElementalDotKind::Corrosive))
        .unwrap();
    assert!((corr_out.health_damage - 30.0).abs() < 1e-3);
    assert!((armor_hp_before - dir.enemy(loader_id).unwrap().hp - 30.0).abs() < 1e-3);
}

#[test]
fn encounter_director_boss_kill_emits_elevated_loot_explosion_and_den_leash_and_respawn() {
    let boss_den = WorldEnemySpawnPoint {
        id: "den.boss_flynt".to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location: [600.0, 0.0, 0.0],
        yaw_deg: 180.0,
        archetype: WorldEnemyKind::BossCaptainFlynt,
        is_boss: true,
        den_radius_uu: 250.0,
        max_active: 1,
        respawn_delay_sec: 120.0,
        blueprint: None,
    };
    let minion_den = WorldEnemySpawnPoint {
        id: "den.monglet".to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location: [400.0, 0.0, 0.0],
        yaw_deg: 180.0,
        archetype: WorldEnemyKind::BullymongMonglet,
        is_boss: false,
        den_radius_uu: 150.0,
        max_active: 1,
        respawn_delay_sec: 2.0,
        blueprint: None,
    };

    let mut dir = WorldEncounterDirector::new(vec![boss_den, minion_den], 2026)
        .with_enemy_level(5)
        .with_ranges(2400.0, 1800.0, 2000.0);
    let r0 = dir.step([0.0, 0.0, 0.0], 0.1);
    let boss_id = r0.spawned_ids[0];
    let minion_id = r0.spawned_ids[1];

    // Kill boss via massive Shock + kinetic damage -> emits deterministic Boss EnemyLootExplosion once.
    let boss_kill = dir.apply_damage(boss_id, 10_000.0, None).unwrap();
    assert!(boss_kill.killed);
    let boss_loot = boss_kill.loot.expect("boss kill must emit loot explosion");
    assert!(boss_loot.is_boss);
    assert_eq!(boss_loot.enemy_level, 5);
    assert!(boss_loot.drop_count >= 6, "boss drop_count should be elevated");
    assert!(
        boss_loot.xp_awarded > WorldEnemyKind::BullymongMonglet.xp_reward() * 5,
        "boss xp_awarded should be elevated"
    );
    // Second damage call on dead boss does not emit duplicate loot.
    assert!(dir.apply_damage(boss_id, 50.0, None).is_none());

    // Minion aggros toward player, then leashes home when player retreats beyond leash range (2000 uu).
    dir.step([0.0, 0.0, 0.0], 0.2);
    dir.step([0.0, 0.0, 0.0], 0.5);
    assert_eq!(dir.enemy(minion_id).unwrap().state, WorldEnemyAiState::RushMelee);
    assert!(dir.enemy(minion_id).unwrap().location[0] < 400.0);

    // Retreat far away -> triggers LeashReturn and returns minion to home.
    dir.step([-3000.0, 0.0, 0.0], 0.2);
    assert_eq!(dir.enemy(minion_id).unwrap().state, WorldEnemyAiState::LeashReturn);
    for _ in 0..20 {
        dir.step([-3000.0, 0.0, 0.0], 0.2);
    }
    let leashed = dir.enemy(minion_id).unwrap();
    assert_eq!(leashed.state, WorldEnemyAiState::Idle);
    assert!((leashed.location[0] - 400.0).abs() < 1e-3);

    // Return to player proximity, kill minion, then verify timed respawn after 2.0s.
    let minion_kill = dir.apply_damage(minion_id, 5000.0, None).unwrap();
    assert!(minion_kill.killed);
    assert!(minion_kill.loot.is_some());
    assert_eq!(dir.active_enemy_count(), 0);

    let before_respawn = dir.step([0.0, 0.0, 0.0], 1.0);
    assert!(before_respawn.spawned_ids.is_empty());

    let after_minion_respawn = dir.step([0.0, 0.0, 0.0], 1.5);
    assert_eq!(after_minion_respawn.spawned_ids.len(), 1);
    assert_eq!(dir.active_enemy_count(), 1);

    // Fallback spawns work for opening zones cleanly.
    assert!(!fallback_opening_zone_spawns("GlacialIntro_P").is_empty());
    assert!(!fallback_opening_zone_spawns("SouthernShelf_P").is_empty());
    assert!(!fallback_opening_zone_spawns("ThreeHornsDivide_P").is_empty());
    assert!(!fallback_opening_zone_spawns("CustomEmptyMap").is_empty());
}

#[test]
fn world_encounter_overlap_attack_exact_shield_delay_and_dt_clamp() {
    // 1. Overlapping player position still allows melee hit (no freeze on zero distance).
    let melee_sp = WorldEnemySpawnPoint {
        id: "overlap_melee".to_string(),
        location: [0.0, 0.0, 0.0],
        yaw_deg: 0.0,
        archetype: WorldEnemyKind::PsychoMelee,
        den_radius_uu: 128.0,
        max_active: 1,
        respawn_delay_sec: 10.0,
        is_boss: false,
        level_name: String::new(),
        blueprint: None,
    };
    let mut dir = WorldEncounterDirector::new(vec![melee_sp], 42);
    dir.step([0.0, 0.0, 0.0], 0.1); // spawn + Idle -> RushMelee
    let exact_pos = dir.enemies().values().next().unwrap().location;
    let rep = dir.step(exact_pos, 0.1);
    assert!(
        rep.player_melee_damage > 0.0 && !rep.melee_hits.is_empty(),
        "melee enemy overlapping exact player position must still attack"
    );

    // 2. Shield delay boundary consumes zero recharge on the exact tick delay hits 0.
    let shielded_sp = WorldEnemySpawnPoint {
        id: "shield_check".to_string(),
        location: [0.0, 0.0, 0.0],
        yaw_deg: 0.0,
        archetype: WorldEnemyKind::MarauderRanged,
        den_radius_uu: 128.0,
        max_active: 1,
        respawn_delay_sec: 10.0,
        is_boss: false,
        level_name: String::new(),
        blueprint: None,
    };
    let mut sdir = WorldEncounterDirector::new(vec![shielded_sp], 7);
    sdir.step([200.0, 0.0, 0.0], 0.1);
    let eid = sdir.enemies().values().next().unwrap().entity_id;
    let _ = sdir.apply_damage(eid, 10.0, None);
    let damaged_shield = sdir.enemy(eid).unwrap().shield;
    let delay = sdir.enemy(eid).unwrap().shield_recharge_delay_sec;
    sdir.step([200.0, 0.0, 0.0], delay);
    assert!(
        (sdir.enemy(eid).unwrap().shield - damaged_shield).abs() < 1e-4,
        "shield must not recharge during the exact delay window"
    );

    // 3. Huge finite dt_sec is clamped safely without NaN/Inf teleportation.
    sdir.step([200.0, 0.0, 0.0], f32::MAX);
    let e = sdir.enemy(eid).unwrap();
    assert!(e.location.iter().all(|c| c.is_finite()));
    assert!(e.shield.is_finite());
}

#[test]
fn unified_director_story_encounter_control_and_blueprint_overrides() {
    assert!(is_glacial_story_map("Glacial_P"));
    assert!(is_glacial_story_map("Glacial_Dynamic.upk"));
    assert!(!is_glacial_story_map("SouthernShelf_P"));
    assert!(is_southern_shelf_story_map("SouthernShelf_P"));
    assert!(is_southern_shelf_story_map("SouthernShelf_Dynamic.upk"));
    assert!(!is_southern_shelf_story_map("Glacial_P"));

    // Cooked EnemyBlueprint overrides legacy WorldEnemyKind fallback stats + drives BehaviorHooks.
    let hooks = EnemyBehaviorHooks {
        provider_paths: vec!["Synth.Provider_0".to_string()],
        values_decoded: true,
        triggers: vec![
            EnemyBehaviorTrigger {
                sequence_name: "Default".to_string(),
                event_name: "OnSpawn".to_string(),
                kind: EnemyBehaviorTriggerKind::OnSpawn,
                behavior_classes: vec!["Synth.Behavior_SpawnFx".to_string()],
                max_trigger_count: 1,
                re_trigger_delay_sec: 0.0,
                fired_count: 0,
                cooldown_remaining_sec: 0.0,
            },
            EnemyBehaviorTrigger {
                sequence_name: "Default".to_string(),
                event_name: "OnTakeDamage".to_string(),
                kind: EnemyBehaviorTriggerKind::OnHealthThreshold { fraction: 0.66 },
                behavior_classes: vec!["WillowGame.Behavior_CompareFloat".to_string()],
                max_trigger_count: 1,
                re_trigger_delay_sec: 0.0,
                fired_count: 0,
                cooldown_remaining_sec: 0.0,
            },
            EnemyBehaviorTrigger {
                sequence_name: "Default".to_string(),
                event_name: "OnDeath".to_string(),
                kind: EnemyBehaviorTriggerKind::OnDeath,
                behavior_classes: vec!["Synth.Behavior_DropLoot".to_string()],
                max_trigger_count: 1,
                re_trigger_delay_sec: 0.0,
                fired_count: 0,
                cooldown_remaining_sec: 0.0,
            },
        ],
    };
    let bp = Arc::new(EnemyBlueprint {
        balance_path: "Synth.PawnBalance_FrostBeast".to_string(),
        ai_class_path: Some("Synth.CharClass_FrostBeast".to_string()),
        ai_def_path: Some("Synth.AIDef_FrostBeast".to_string()),
        den_def_path: Some("Synth.AIDenDef_FrostBeast".to_string()),
        display_name: Some("Cooked Frost Alpha".to_string()),
        health_multiplier: Some(4.0),
        base_health: None,
        shield_capacity: Some(0.0),
        non_weapon_damage_multiplier: Some(1.25),
        move_speed_uu: Some(460.0),
        collision_cylinder_uu: Some((88.0, 92.0)),
        aggro_radius_uu: Some(3200.0),
        min_engagement_time_sec: Some(12.0),
        min_provoked_time_sec: Some(28.0),
        xp_reward: Some(330),
        is_champion: true,
        behavior_hooks: hooks,
    });

    let kd_den = WorldEnemySpawnPoint {
        id: "Glacial_Dynamic.TheWorld.PersistentLevel.PopulationOpportunityDen_36.PopDef_PrimalBeastKnuckleDragger".to_string(),
        level_name: "Glacial_Dynamic".to_string(),
        location: [600.0, 0.0, 0.0],
        yaw_deg: 180.0,
        archetype: WorldEnemyKind::BossKnuckleDragger,
        is_boss: true,
        den_radius_uu: 200.0,
        max_active: 1,
        respawn_delay_sec: 0.0,
        blueprint: Some(Arc::clone(&bp)),
    };
    let mut dir = WorldEncounterDirector::new(vec![kd_den], 0x5150).with_enemy_level(2);

    // 1. Gated off during Eye-Rip: approaching within activation range must NOT spawn KD.
    assert_eq!(dir.set_encounter_enabled("knuckle_dragger", false), 1);
    let gated_rep = dir.step([500.0, 0.0, 0.0], 0.1);
    assert!(gated_rep.spawned_ids.is_empty());
    assert!(dir.enemies_matching_boss_id("knuckle_dragger").is_empty());
    assert!(!dir.is_encounter_defeated("knuckle_dragger"));

    // 2. Re-enable after Eye-Rip -> KD spawns with cooked EnemyBlueprint overrides & OnSpawn fired.
    assert_eq!(dir.set_encounter_enabled("knuckle_dragger", true), 1);
    let live_rep = dir.step([500.0, 0.0, 0.0], 0.1);
    assert_eq!(live_rep.spawned_ids.len(), 1);
    let kd_id = live_rep.spawned_ids[0];
    let kd = dir.enemy(kd_id).unwrap();
    assert_eq!(kd.display_name(), "Cooked Frost Alpha");
    assert_eq!(kd.collision_cylinder_uu(), (88.0, 92.0));
    assert!((kd.effective_move_speed_uu() - 460.0).abs() < 1e-3);
    assert_eq!(kd.aggro_radius_uu(1800.0), 3200.0);
    assert_eq!(kd.xp_reward(), 330);
    assert_eq!(kd.den_forget_times_sec(), (12.0, 28.0));
    assert_eq!(dir.enemies_matching_boss_id("knuckle_dragger").len(), 1);
    assert!(kd.fired_behavior_events.iter().any(|e| e == "Default:OnSpawn"));

    // 3. Damage below 66% threshold fires OnHealthThreshold; lethal damage fires OnDeath & defeats encounter.
    let half_hp = kd.max_hp * 0.5;
    let _ = dir.apply_damage(kd_id, half_hp, None).unwrap();
    assert!(
        dir.enemy(kd_id)
            .unwrap()
            .fired_behavior_events
            .iter()
            .any(|e| e == "Default:OnTakeDamage")
    );
    let kill = dir.apply_damage(kd_id, 9999.0, None).unwrap();
    assert!(kill.killed);
    assert!(
        dir.enemy(kd_id)
            .unwrap()
            .fired_behavior_events
            .iter()
            .any(|e| e == "Default:OnDeath")
    );
    assert!(dir.is_encounter_defeated("knuckle_dragger"));

    // 4. spawn_scripted_enemy is idempotent and integrates cleanly with boss/tag queries.
    let s1 = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "synth_boss_boom".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [1200.0, 0.0, 0.0],
                yaw_deg: 90.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(420.0),
                max_shield_override: Some(40.0),
                display_name_override: Some("Boom".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: Some("boom_bewm_wave".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn scripted Boom");
    let s2 = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "synth_boss_boom".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [1200.0, 0.0, 0.0],
                yaw_deg: 90.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(420.0),
                max_shield_override: Some(40.0),
                display_name_override: Some("Boom".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: Some("boom_bewm_wave".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("idempotent scripted Boom lookup");
    assert_eq!(s1, s2, "spawn_scripted_enemy must be idempotent by scripted_id");
    assert_eq!(dir.enemies_matching_boss_id("boom_bewm").len(), 1);
    assert_eq!(dir.enemy(s1).unwrap().display_name(), "Boom");
}

#[test]
fn decode_behavior_hooks_reads_bvar_flag_with_dynamic_enum_and_refuses_missing_enum() {
    use ow_package::testkit::{Export, PackageBuilder};

    // Build a synthetic BehaviorProviderDefinition whose single sequence has:
    //   var 0: BVAR_Flag  (8 bytes in VALUE_SIZES)
    //   var 1: BVAR_Float (4 bytes, value = 0.66_f32)
    // linked to Behavior_CompareFloat on OnTakeDamage -> trailing value block is 12 bytes.
    let build_pkg = |include_enum: bool| -> (Package, i32) {
        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let pkg_gfw = b.add_import("Core", "Package", 0, "GearboxFramework");
        let cls_enum = b.add_import("Core", "Class", pkg_core, "Enum");
        let cls_bpd = b.add_import("Core", "Class", pkg_gfw, "BehaviorProviderDefinition");
        let cls_cmp = b.add_import("Core", "Class", pkg_gfw, "Behavior_CompareFloat");

        if include_enum {
            // Create outer `BehaviorProviderDefinition` and child `Enum` named `EBehaviorVariableType`
            // with a deliberately NON-DEFAULT ordering to prove no hardcoded byte table is used!
            let outer_bpd_class = b.add_export(cls_bpd, "BehaviorProviderDefinition", [0u8; 4]);
            let mut enum_payload = Vec::new();
            enum_payload.extend_from_slice(&0i32.to_le_bytes()); // NetIndex
            enum_payload.extend_from_slice(&b.none()); // None
            enum_payload.extend_from_slice(&0i32.to_le_bytes()); // Next
            let names = ["BVAR_None", "BVAR_Flag", "BVAR_Float"];
            enum_payload.extend_from_slice(&(names.len() as i32).to_le_bytes());
            for &n in &names {
                enum_payload.extend_from_slice(&b.fname(n, 0));
            }
            let mut exp = Export::new(cls_enum, "EBehaviorVariableType", enum_payload);
            exp.outer = outer_bpd_class;
            let _ = b.add_export_with(exp);
        }

        let mut cmp_payload = vec![0u8; 4];
        cmp_payload.extend_from_slice(&b.none());
        let e_cmp = b.add_export(cls_cmp, "Behavior_CompareFloat_0", cmp_payload);

        // VariableData[0] = { Type = 1 (BVAR_Flag) }, VariableData[1] = { Type = 2 (BVAR_Float) }
        let mut var_bytes = Vec::new();
        for t in [1i32, 2i32] {
            var_bytes.extend_from_slice(&b.int_tag("Type", t));
            var_bytes.extend_from_slice(&b.none());
        }

        // ConsolidatedLinkedVariables = [1] (pointing to var 1 = BVAR_Float)
        let lv_bytes = 1i32.to_le_bytes().to_vec();

        // ConsolidatedVariableLinkData[0] = { LinkedVariables = { ArrayIndexAndLength = (0 << 16) | 1 } }
        let mut vl_sub = b.int_tag("ArrayIndexAndLength", 1);
        vl_sub.extend_from_slice(&b.none());
        let mut vl_bytes = b.struct_tag("LinkedVariables", "BehaviorSubArray", &vl_sub);
        vl_bytes.extend_from_slice(&b.none());

        // BehaviorData2[0] = { Behavior = e_cmp, LinkedVariables = { ArrayIndexAndLength = (0 << 16) | 1 } }
        let mut beh_sub = b.int_tag("ArrayIndexAndLength", 1);
        beh_sub.extend_from_slice(&b.none());
        let mut beh_bytes = b.object_tag("Behavior", e_cmp);
        beh_bytes.extend_from_slice(&b.struct_tag("LinkedVariables", "BehaviorSubArray", &beh_sub));
        beh_bytes.extend_from_slice(&b.none());

        // ConsolidatedOutputLinkData[0] = { LinkIdAndLinkedBehavior = 0 } (behavior idx 0)
        let mut ol_bytes = b.int_tag("LinkIdAndLinkedBehavior", 0);
        ol_bytes.extend_from_slice(&b.none());

        // EventData2[0] = { UserData = { EventName = "OnTakeDamage" }, OutputLinks = { ArrayIndexAndLength = 1 } }
        let mut ud_bytes = b.name_tag("EventName", "OnTakeDamage");
        ud_bytes.extend_from_slice(&b.none());
        let mut ev_sub = b.int_tag("ArrayIndexAndLength", 1);
        ev_sub.extend_from_slice(&b.none());
        let mut ev_bytes = b.struct_tag("UserData", "BehaviorEventUserData", &ud_bytes);
        ev_bytes.extend_from_slice(&b.struct_tag("OutputLinks", "BehaviorSubArray", &ev_sub));
        ev_bytes.extend_from_slice(&b.none());

        // BehaviorSequences[0]
        let mut seq_bytes = b.name_tag("BehaviorSequenceName", "Default");
        seq_bytes.extend_from_slice(&b.array_tag("VariableData", 2, &var_bytes));
        seq_bytes.extend_from_slice(&b.array_tag("ConsolidatedLinkedVariables", 1, &lv_bytes));
        seq_bytes.extend_from_slice(&b.array_tag("ConsolidatedVariableLinkData", 1, &vl_bytes));
        seq_bytes.extend_from_slice(&b.array_tag("BehaviorData2", 1, &beh_bytes));
        seq_bytes.extend_from_slice(&b.array_tag("ConsolidatedOutputLinkData", 1, &ol_bytes));
        seq_bytes.extend_from_slice(&b.array_tag("EventData2", 1, &ev_bytes));
        seq_bytes.extend_from_slice(&b.none());

        let mut bpd_payload = vec![0u8; 4];
        bpd_payload.extend_from_slice(&b.array_tag("BehaviorSequences", 1, &seq_bytes));
        bpd_payload.extend_from_slice(&b.none());
        // Trailing untagged value block: 8 bytes for BVAR_Flag + 4 bytes for BVAR_Float (0.66) = 12 bytes!
        bpd_payload.extend_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
        bpd_payload.extend_from_slice(&0.66_f32.to_bits().to_le_bytes());

        let e_bpd = b.add_export(cls_bpd, "BehaviorProviderDefinition_Synth", bpd_payload);
        let raw = b.build();
        let pkg = Package::from_bytes(
            PathBuf::from("SynthBpd.upk"),
            "SynthBpd".to_string(),
            &raw,
        )
        .expect("valid synthetic package");
        (pkg, e_bpd)
    };

    // 1. With dynamically read enum (`BVAR_Flag` = 8 bytes + `BVAR_Float` = 4 bytes), exact consumption passes!
    let (pkg_with_enum, idx_with) = build_pkg(true);
    let hooks_ok = decode_behavior_hooks_from_package(&pkg_with_enum, idx_with)
        .expect("decode behavior hooks with enum");
    assert!(
        hooks_ok.values_decoded,
        "dynamically read enum with BVAR_Flag (8 B) + BVAR_Float (4 B) must satisfy exact value-block oracle"
    );
    assert_eq!(hooks_ok.triggers.len(), 1);
    match &hooks_ok.triggers[0].kind {
        EnemyBehaviorTriggerKind::OnHealthThreshold { fraction } => {
            assert!((fraction - 0.66).abs() < 1e-4);
        }
        other => panic!("expected OnHealthThreshold(0.66), got {other:?}"),
    }

    // 2. Without `EBehaviorVariableType` enum, MUST refuse to guess byte order (`values_decoded == false`)!
    let (pkg_no_enum, idx_no) = build_pkg(false);
    let hooks_no_enum = decode_behavior_hooks_from_package(&pkg_no_enum, idx_no)
        .expect("decode behavior hooks metadata without enum");
    assert!(
        !hooks_no_enum.values_decoded,
        "missing EBehaviorVariableType enum must refuse value-block decoding (values_decoded == false)"
    );
    assert_eq!(hooks_no_enum.triggers.len(), 1);
    assert_eq!(hooks_no_enum.triggers[0].kind, EnemyBehaviorTriggerKind::OnDamaged);
}

#[test]
fn encounter_matches_tag_or_id_requires_token_boundaries_and_dual_boss_member_inference() {
    // Short tags must NOT substring-match unrelated den IDs!
    assert!(!encounter_matches_tag_or_id(
        "a",
        "Glacial_Dynamic.PopulationOpportunityDen_0",
        WorldEnemyKind::BullymongAdult,
        None,
        None,
        None,
    ));
    assert!(!encounter_matches_tag_or_id(
        "den",
        "Glacial_Dynamic.PopulationOpportunityDen_0",
        WorldEnemyKind::BullymongAdult,
        None,
        None,
        None,
    ));
    // Exact token-boundary / boss alias matches still work cleanly.
    assert!(encounter_matches_tag_or_id(
        "knuckle_dragger",
        "Glacial_Dynamic.PopDef_KnuckleDragger",
        WorldEnemyKind::BossKnuckleDragger,
        None,
        Some("knuckle_dragger"),
        None,
    ));
    // Dual-boss member inference distinguishes cooked Boom vs Bewm dens cleanly.
    assert_eq!(
        infer_dual_boss_member_id("boom_bewm", None, "SouthernShelf_P.PopDef_Boom", "Boom"),
        Some("boom")
    );
    assert_eq!(
        infer_dual_boss_member_id("boom_bewm", None, "SouthernShelf_P.PopDef_Bewm", "Bewm"),
        Some("bewm")
    );
    assert_eq!(
        infer_dual_boss_member_id("boom_bewm", Some("bewm"), "scripted.bewm", "Bewm"),
        Some("bewm")
    );
    assert_eq!(
        infer_dual_boss_member_id("boom_bewm", None, "SouthernShelf_P.PopDef_BoomAndBewm", "Boom & Bewm"),
        None
    );
}

#[test]
fn extract_enemy_blueprint_from_synthetic_upk_chain_and_cache() {
    use ow_package::testkit::PackageBuilder;

    let mut b = PackageBuilder::new_empty();
    let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_den = b.add_import("Core", "Class", pkg_willow, "PopulationOpportunityDen");
    let cls_pop = b.add_import("Core", "Class", pkg_willow, "WillowPopulationDefinition");
    let cls_fac = b.add_import("Core", "Class", pkg_willow, "PopulationFactoryBalancedAIPawn");
    let cls_bal = b.add_import("Core", "Class", pkg_willow, "AIPawnBalanceDefinition");
    let cls_pawn = b.add_import("Core", "Class", pkg_willow, "WillowAIPawn");
    let cls_cyl = b.add_import("Core", "Class", pkg_engine, "CylinderComponent");
    let cls_aic = b.add_import("Core", "Class", pkg_willow, "AIClassDefinition");
    let cls_aid = b.add_import("Core", "Class", pkg_willow, "WillowAIDefinition");
    let cls_ddef = b.add_import("Core", "Class", pkg_willow, "WillowAIDenDefinition");

    let build_payload = |b: &mut PackageBuilder, prefix: &[u8], tags: Vec<Vec<u8>>| -> Vec<u8> {
        let mut out = prefix.to_vec();
        for t in tags {
            out.extend_from_slice(&t);
        }
        out.extend_from_slice(&b.none());
        out
    };

    let p_ddef = {
        let t = vec![
            b.float_tag("MinEngagementTime", 11.0),
            b.float_tag("MinProvokedTime", 27.0),
        ];
        build_payload(&mut b, &[0u8; 4], t)
    };
    let e_ddef = b.add_export(cls_ddef, "AIDenDef_SynthBeast", p_ddef);

    let p_aid = {
        let t = vec![b.float_tag("TargetSearchRadius", 3840.0)];
        build_payload(&mut b, &[0u8; 4], t)
    };
    let e_aid = b.add_export(cls_aid, "AIDef_SynthBeast", p_aid);

    let p_aic = {
        let t = vec![
            b.str_tag("DefaultDisplayName", "Synth Beast Class"),
            b.float_tag("GroundSpeed", 475.0),
            b.object_tag("AIDef", e_aid),
        ];
        build_payload(&mut b, &[0u8; 4], t)
    };
    let e_aic = b.add_export(cls_aic, "CharClass_SynthBeast", p_aic);

    let p_cyl = {
        let t = vec![
            b.float_tag("CollisionRadius", 92.0),
            b.float_tag("CollisionHeight", 88.0),
        ];
        build_payload(&mut b, &[0u8; 8], t)
    };
    let e_cyl = b.add_export(cls_cyl, "CylinderComponent_0", p_cyl);

    let p_pawn = {
        let t = vec![
            b.object_tag("AIClass", e_aic),
            b.object_tag("CylinderComponent", e_cyl),
        ];
        build_payload(&mut b, &[0u8; 4], t)
    };
    let e_pawn = b.add_export(cls_pawn, "Pawn_SynthBeast", p_pawn);

    let p_bal = {
        let t = vec![
            b.bool_tag("Champion", true),
            b.float_tag("HealthMultiplier", 5.5),
            b.int_tag("ExperienceAwarded", 390),
            b.object_tag("AIPawnArchetype", e_pawn),
        ];
        build_payload(&mut b, &[0u8; 4], t)
    };
    let e_bal = b.add_export(cls_bal, "PawnBalance_SynthBeast", p_bal);

    let p_fac = {
        let t = vec![b.object_tag("PawnBalanceDefinition", e_bal)];
        build_payload(&mut b, &[0u8; 4], t)
    };
    let e_fac = b.add_export(cls_fac, "PopulationFactoryBalancedAIPawn_0", p_fac);

    let p_pop = {
        let mut elem = b.object_tag("SpawnFactory", e_fac);
        elem.extend_from_slice(&b.none());
        let t = vec![
            b.object_tag("AIDef", e_ddef),
            b.array_tag("ActorArchetypeList", 1, &elem),
        ];
        build_payload(&mut b, &[0u8; 4], t)
    };
    let e_pop = b.add_export(cls_pop, "PopDef_PrimalBeast_Synth", p_pop);

    let p_den = {
        let mut vec3_bytes = Vec::with_capacity(12);
        for f in [100.0_f32, 200.0_f32, 300.0_f32] {
            vec3_bytes.extend_from_slice(&f.to_le_bytes());
        }
        let t = vec![
            b.object_tag("PopulationDef", e_pop),
            b.struct_tag("Location", "Vector", &vec3_bytes),
        ];
        build_payload(&mut b, &[0u8; 26], t)
    };
    let e_den = b.add_export(cls_den, "PopulationOpportunityDen_0", p_den);

    let raw = b.build();
    let pkg = Package::from_bytes(
        PathBuf::from("SynthBlueprint_Dynamic.upk"),
        "SynthBlueprint_Dynamic".to_string(),
        &raw,
    )
    .expect("valid synthetic package");
    let mut cache = EnemyBlueprintCache::new();
    let bp1 = extract_enemy_blueprint_from_package(&pkg, e_den, &mut cache)
        .expect("synthetic UPK chain must decode into EnemyBlueprint");
    let bp2 = extract_enemy_blueprint_from_package(&pkg, e_den, &mut cache)
        .expect("second lookup must hit cache");
    assert!(Arc::ptr_eq(&bp1, &bp2), "EnemyBlueprintCache must reuse Arc on repeat lookup");
    assert_eq!(bp1.display_name.as_deref(), Some("Synth Beast Class"));
    assert_eq!(bp1.health_multiplier, Some(5.5));
    assert_eq!(bp1.move_speed_uu, Some(475.0));
    assert_eq!(bp1.collision_cylinder_uu, Some((92.0, 88.0)));
    assert_eq!(bp1.aggro_radius_uu, Some(3840.0));
    assert_eq!(bp1.min_engagement_time_sec, Some(11.0));
    assert_eq!(bp1.min_provoked_time_sec, Some(27.0));
    assert_eq!(bp1.xp_reward, Some(390));
    assert!(bp1.is_champion);

    let extracted = extract_population_dens_from_package(&pkg);
    assert_eq!(extracted.len(), 1);
    assert!(extracted[0].blueprint.is_some());
    assert_eq!(
        extracted[0].blueprint.as_ref().unwrap().move_speed_uu,
        Some(475.0)
    );
}

#[test]
#[ignore = "needs installed Borderlands 2 CookedPCConsole"]
fn extract_population_dens_finds_spawns_in_southern_shelf() {
    let root = std::env::var_os("BL2_DIR")
        .or_else(|| std::env::var_os("OW_BL2_ROOT"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
    let Ok(install) = crate::find_install(&root) else {
        eprintln!("skipping extract_population_dens_finds_spawns_in_southern_shelf: no BL2 install at {}", root.display());
        return;
    };

    let shelf = extract_population_dens_from_packages(&install.cooked, &["SouthernShelf_P"]);
    let glacial = extract_population_dens_from_packages(&install.cooked, &["GlacialIntro_P"]);

    let mut shelf_by_kind: DetMap<WorldEnemyKind, usize> = DetMap::new();
    for sp in &shelf {
        assert!(sp.location.iter().all(|c| c.is_finite()));
        assert!(sp.yaw_deg.is_finite());
        *shelf_by_kind.entry(sp.archetype).or_insert(0) += 1;
    }
    let mut glacial_by_kind: DetMap<WorldEnemyKind, usize> = DetMap::new();
    for sp in &glacial {
        assert!(sp.location.iter().all(|c| c.is_finite()));
        assert!(sp.yaw_deg.is_finite());
        *glacial_by_kind.entry(sp.archetype).or_insert(0) += 1;
    }

    println!(
        "SouthernShelf_P extracted spawns: {} (bosses={}, by_kind={:?})",
        shelf.len(),
        shelf.iter().filter(|s| s.is_boss).count(),
        shelf_by_kind,
    );
    println!(
        "GlacialIntro_P (Glacial_P) extracted spawns: {} (bosses={}, by_kind={:?})",
        glacial.len(),
        glacial.iter().filter(|s| s.is_boss).count(),
        glacial_by_kind,
    );

    assert!(
        !shelf.is_empty(),
        "SouthernShelf_P should yield extracted PopulationOpportunityDen / WillowPopulationPoint spawns"
    );
    assert!(
        !glacial.is_empty(),
        "GlacialIntro_P (Glacial_P) should yield extracted PopulationOpportunityDen / WillowPopulationPoint spawns"
    );
}

fn synth_test_spawn(id: &str, loc: [f64; 3], archetype: WorldEnemyKind, max_active: usize) -> WorldEnemySpawnPoint {
    WorldEnemySpawnPoint {
        id: id.to_string(),
        level_name: "SynthParity_P".to_string(),
        location: loc,
        yaw_deg: 0.0,
        archetype,
        is_boss: archetype.is_boss(),
        den_radius_uu: 120.0,
        max_active,
        respawn_delay_sec: 120.0,
        blueprint: None,
    }
}

fn synth_box(min: [f64; 3], max: [f64; 3]) -> crate::movement::Brush {
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        pts.push([
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ]);
    }
    crate::movement::Brush::from_hull(&pts, &[], 1).expect("synthetic brush")
}

#[test]
fn bl2_cooked_archetype_speeds_profiles_and_flynt_fire_resistance() {
    assert_eq!(AI_MAX_STEP_HEIGHT_UU, 70.0);
    assert_eq!(WorldEnemyKind::BullymongMonglet.move_speed_uu(), 300.0);
    assert_eq!(WorldEnemyKind::BullymongAdult.move_speed_uu(), 375.0);
    assert_eq!(WorldEnemyKind::PsychoMelee.move_speed_uu(), 622.0);
    assert_eq!(WorldEnemyKind::MarauderRanged.move_speed_uu(), 400.0);
    assert_eq!(WorldEnemyKind::BossKnuckleDragger.move_speed_uu(), 500.0);
    assert_eq!(WorldEnemyKind::BossBoomBewm.move_speed_uu(), 350.0);
    assert_eq!(WorldEnemyKind::BossCaptainFlynt.move_speed_uu(), 350.0);

    let adult_prof = WorldEnemyKind::BullymongAdult.combat_profile();
    assert_eq!(adult_prof.melee_windup_sec, BL2_BULLYMONG_MELEE_WINDUP_SEC);
    assert_eq!(adult_prof.melee_recovery_sec, BL2_BULLYMONG_MELEE_INTERVAL_SEC);
    assert!(adult_prof.can_leap);
    assert_eq!(adult_prof.leap_min_range_uu, 1024.0);
    assert_eq!(adult_prof.leap_max_range_uu, 2048.0);
    assert_eq!(adult_prof.injured_health_pct, 0.20);
    assert_eq!(adult_prof.injured_speed_scale, 0.50);

    let psycho_prof = WorldEnemyKind::PsychoMelee.combat_profile();
    assert!(!psycho_prof.can_leap);
    assert_eq!(psycho_prof.injured_health_pct, 0.0);

    assert!(is_within_bl2_close_threat(800.0, 44.0)); // 800 - 44 = 756 < 768
    assert!(!is_within_bl2_close_threat(820.0, 44.0)); // 820 - 44 = 776 >= 768
    assert!(!is_within_bl2_close_threat(f64::NAN, 44.0));

    // Captain Flynt has cooked 95% Fire resistance (`0.05x` multiplier).
    let mut dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.flynt_fire",
            [400.0, 0.0, 0.0],
            WorldEnemyKind::BossCaptainFlynt,
            1,
        )],
        701,
    );
    let r0 = dir.step([0.0, 0.0, 0.0], 0.05);
    let fid = r0.spawned_ids[0];
    // Strip Flynt's 300 shield with kinetic damage first.
    let _ = dir.apply_damage(fid, 300.0, None);
    assert_eq!(dir.enemy(fid).unwrap().shield, 0.0);
    let hp_before = dir.enemy(fid).unwrap().hp;
    // 100 Fire damage * 0.05 (Flynt resist) * 1.5 (Fire vs flesh) = 7.5 HP damage.
    let fire_out = dir
        .apply_damage(fid, 100.0, Some(ElementalDotKind::Fire))
        .unwrap();
    assert!(
        (fire_out.health_damage - 7.5).abs() < 1e-3,
        "expected Flynt 95% fire resistance (7.5 HP), got {:?}",
        fire_out.health_damage
    );
    assert!((hp_before - dir.enemy(fid).unwrap().hp - 7.5).abs() < 1e-3);
}

#[test]
fn melee_telegraphed_windup_lunge_dodge_and_interrupt_cancellation() {
    // 1. BullymongAdult enters telegraphed MeleeWindup (~0.41 s) with zero hit during telegraph,
    //    lunges forward, and deals melee damage once windup finishes.
    let mut dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.windup_bm",
            [150.0, 0.0, 0.0],
            WorldEnemyKind::BullymongAdult,
            1,
        )],
        702,
    );
    let init = dir.step([0.0, 0.0, 0.0], 0.05);
    let eid = init.spawned_ids[0];
    // Step into RushMelee and start windup.
    let r1 = dir.step([0.0, 0.0, 0.0], 0.05);
    assert_eq!(r1.player_melee_damage, 0.0);
    assert!(
        dir.enemy(eid).unwrap().is_winding_up_melee(),
        "expected MeleeWindup telegraph, got {:?}",
        dir.enemy(eid).unwrap().combat_action
    );
    let x_start_windup = dir.enemy(eid).unwrap().location[0];

    // Mid-windup (0.20 s elapsed < 0.41 s): still winding up, lunged closer, 0 damage so far.
    let r2 = dir.step([0.0, 0.0, 0.0], 0.20);
    assert_eq!(r2.player_melee_damage, 0.0);
    assert!(dir.enemy(eid).unwrap().is_winding_up_melee());
    assert!(
        dir.enemy(eid).unwrap().location[0] < x_start_windup,
        "melee windup must lunge forward toward player"
    );

    // Complete windup (+0.25 s -> 0.45 s >= 0.41 s): hit lands and enters MeleeRecovery.
    let r3 = dir.step([0.0, 0.0, 0.0], 0.25);
    assert!(r3.player_melee_damage > 0.0);
    assert!(matches!(
        dir.enemy(eid).unwrap().combat_action,
        EnemyCombatAction::MeleeRecovery { .. }
    ));

    // 2. Dodging outside melee reach mid-windup whiffs cleanly with zero damage.
    let mut dodge_dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.dodge_bm",
            [140.0, 0.0, 0.0],
            WorldEnemyKind::BullymongAdult,
            1,
        )],
        703,
    );
    let d0 = dodge_dir.step([0.0, 0.0, 0.0], 0.05);
    let did = d0.spawned_ids[0];
    let _ = dodge_dir.step([0.0, 0.0, 0.0], 0.05);
    assert!(dodge_dir.enemy(did).unwrap().is_winding_up_melee());
    let whiff = dodge_dir.step([-450.0, 0.0, 0.0], 0.50);
    assert_eq!(whiff.player_melee_damage, 0.0, "dodging outside windup reach must whiff cleanly");

    // 3. Stagger and Phaselock interrupt active melee windup cleanly (0 melee damage).
    let mut int_dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.interrupt_bm",
            [140.0, 0.0, 0.0],
            WorldEnemyKind::BullymongAdult,
            1,
        )],
        704,
    );
    let i0 = int_dir.step([0.0, 0.0, 0.0], 0.05);
    let iid = i0.spawned_ids[0];
    let _ = int_dir.step([0.0, 0.0, 0.0], 0.05);
    assert!(int_dir.enemy(iid).unwrap().is_winding_up_melee());
    assert!(int_dir.apply_stagger(iid, 0.6));
    assert!(int_dir.enemy(iid).unwrap().is_staggered());
    assert!(!int_dir.enemy(iid).unwrap().is_winding_up_melee());
    let st_rep = int_dir.step([0.0, 0.0, 0.0], 0.50);
    assert_eq!(st_rep.player_melee_damage, 0.0);

    // Phaselock also cancels windup immediately.
    assert!(int_dir.apply_phaselock(iid, 1.5, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    assert_eq!(int_dir.enemy(iid).unwrap().combat_action, EnemyCombatAction::Phaselocked);
    let pl_rep = int_dir.step([0.0, 0.0, 0.0], 0.50);
    assert_eq!(pl_rep.player_melee_damage, 0.0);
}

#[test]
fn bullymong_leap_arc_solver_flight_landing_slam_and_injured_crawl_suppression() {
    // 1. Direct verification of BL2 fixed-speed custom-gravity solver against NATIVE_AI_LEAP_THROW.md tables.
    let adult_arc = solve_bl2_fixed_speed_arc(
        [0.0, 0.0, 0.0],
        [1024.0, 0.0, 0.0],
        BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
        BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
    )
    .expect("adult leap arc");
    assert!((adult_arc.flight_time_sec - 0.5063).abs() < 0.01);
    assert!((adult_arc.apex_height_above_origin_uu - 186.0).abs() < 1.0);
    // Verify exact landing on target at t = flight_time_sec.
    let t = adult_arc.flight_time_sec;
    let land_x = adult_arc.initial_velocity[0] * t;
    let land_z = adult_arc.initial_velocity[2] * t - 0.5 * adult_arc.gravity_uu_s2 * t * t;
    assert!((land_x - 1024.0).abs() < 1e-6);
    assert!(land_z.abs() < 1e-6);

    let baby_arc = solve_bl2_fixed_speed_arc(
        [0.0, 0.0, 0.0],
        [1024.0, 0.0, 0.0],
        BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
        BL2_BULLYMONG_LEAP_ANGLE_PCT_BABY,
    )
    .expect("baby leap arc");
    assert!((baby_arc.flight_time_sec - 0.5387).abs() < 0.01);
    assert!((baby_arc.apex_height_above_origin_uu - 218.7).abs() < 1.0);

    let rock_arc = solve_bl2_fixed_speed_arc(
        [0.0, 0.0, 0.0],
        [1024.0, 0.0, 0.0],
        BL2_BULLYMONG_ROCK_SPEED_UU_S,
        BL2_BULLYMONG_ROCK_ANGLE_PCT,
    )
    .expect("rock arc");
    assert!((rock_arc.flight_time_sec - 0.5746).abs() < 0.01);
    assert!((rock_arc.apex_height_above_origin_uu - 130.4).abs() < 1.0);

    // 2. Live BullymongAdult at 1250 uu enters LeapWindup -> Leaping -> landing slam -> MeleeRecovery.
    let floor = synth_box([-500.0, -500.0, -100.0], [2000.0, 500.0, 0.0]);
    let world = CollisionWorld::new(vec![floor]);
    let player_loc = [0.0, 0.0, 80.0];
    let mut dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.leap_bm",
            [1250.0, 0.0, 76.0],
            WorldEnemyKind::BullymongAdult,
            1,
        )],
        705,
    );
    let init = dir.step_with_collision(player_loc, 0.05, Some(&world));
    let eid = init.spawned_ids[0];
    let mut saw_windup = false;
    let mut saw_leaping = false;
    let mut max_z = dir.enemy(eid).unwrap().location[2];
    let mut slam_dmg = 0.0f32;
    for _ in 0..45 {
        let rep = dir.step_with_collision(player_loc, 0.05, Some(&world));
        slam_dmg += rep.player_melee_damage;
        let e = dir.enemy(eid).unwrap();
        if e.location[2] > max_z {
            max_z = e.location[2];
        }
        match e.combat_action {
            EnemyCombatAction::LeapWindup { .. } => saw_windup = true,
            EnemyCombatAction::Leaping { .. } => saw_leaping = true,
            _ => {}
        }
    }
    assert!(saw_windup, "BullymongAdult at 1250 uu must enter LeapWindup");
    assert!(saw_leaping, "BullymongAdult must transition into Leaping ballistic flight");
    assert!(max_z > 150.0, "leaping Bullymong must ascend into ballistic arc, max_z={:?}", max_z);
    assert!(slam_dmg > 0.0, "Bullymong leap landing AoE must deal slam damage");
    assert!(dir.enemy(eid).unwrap().leap_cooldown_sec > 0.0);

    // 3. Injured Bullymong (<= 20% HP) enters injured_crawl at 0.5x speed and cannot leap.
    let mut inj_dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.inj_bm",
            [1300.0, 0.0, 0.0],
            WorldEnemyKind::BullymongAdult,
            1,
        )],
        706,
    );
    let i0 = inj_dir.step([0.0, 0.0, 0.0], 0.05);
    let iid = i0.spawned_ids[0];
    // Drop HP from 180 down to 30 (16.7% <= 20%).
    let _ = inj_dir.apply_damage(iid, 150.0, None);
    let injured = inj_dir.enemy(iid).unwrap();
    assert!(injured.injured_crawl);
    assert!((injured.effective_move_speed_uu() - 187.5).abs() < 1e-3);
    assert!(
        !inj_dir.trigger_leap(iid, [0.0, 0.0, 0.0]),
        "injured Bullymong must not be allowed to leap"
    );
}

#[test]
fn bandit_marauder_burst_cadence_cover_peek_and_mid_burst_los_cancel() {
    let floor = synth_box([-500.0, -500.0, -100.0], [1600.0, 500.0, 0.0]);
    let wall = synth_box([350.0, -400.0, 0.0], [400.0, 400.0, 320.0]);
    let open_world = CollisionWorld::new(vec![floor.clone()]);
    let walled_world = CollisionWorld::new(vec![floor, wall]);

    let mut dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.burst_marauder",
            [100.0, 0.0, 80.0],
            WorldEnemyKind::MarauderRanged,
            1,
        )],
        707,
    );
    let player_loc = [800.0, 0.0, 80.0];
    let init = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
    let mid = init.spawned_ids[0];

    // Observe first burst until it finishes: 3..=5 rapid shots spaced ~0.15 s apart.
    let mut shot_ticks = Vec::new();
    let mut saw_burst_action = false;
    for tick in 0..20 {
        let rep = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
        if !rep.projectiles.is_empty() {
            shot_ticks.push(tick);
        }
        if matches!(dir.enemy(mid).unwrap().combat_action, EnemyCombatAction::RangedBurst { .. }) {
            saw_burst_action = true;
        }
        if !shot_ticks.is_empty() && dir.enemy(mid).unwrap().burst_shots_remaining == 0 {
            break;
        }
    }
    assert!(saw_burst_action, "Marauder must enter EnemyCombatAction::RangedBurst");
    assert!(
        shot_ticks.len() >= BL2_BANDIT_BURST_COUNT_MIN as usize
            && shot_ticks.len() <= BL2_BANDIT_BURST_COUNT_MAX as usize,
        "first Marauder burst must emit 3..=5 shots, got {:?}",
        shot_ticks
    );

    // Next 0.60 s (< 0.85 s inter-burst pause) right after burst 1 ends must hold fire.
    let mut pause_shots = 0usize;
    for _ in 0..12 {
        let rep = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
        pause_shots += rep.projectiles.len();
    }
    assert_eq!(pause_shots, 0, "inter-burst pause must hold fire between volleys");

    // Advancing past 0.85 s resumes burst 2 cleanly.
    let mut next_burst_shots = 0usize;
    for _ in 0..10 {
        let rep = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
        next_burst_shots += rep.projectiles.len();
    }
    assert!(next_burst_shots > 0, "Marauder must resume next burst after inter-burst pause");

    // Advance past BL2_BANDIT_COVER_FIRE_MIN_SEC (4.0 s) and verify cover_peeking toggles cleanly.
    let mut saw_cover_dip = false;
    for _ in 0..70 {
        let _ = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
        if !dir.enemy(mid).unwrap().cover_peeking {
            saw_cover_dip = true;
            break;
        }
    }
    assert!(saw_cover_dip, "Marauder should alternate into brief cover dip after sustained fire window");

    // Trigger a fresh burst on a new Marauder, then slam wall in front mid-burst -> burst cancels with 0 shots.
    let mut cut_dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.cut_marauder",
            [100.0, 0.0, 80.0],
            WorldEnemyKind::MarauderRanged,
            1,
        )],
        708,
    );
    let c0 = cut_dir.step_with_collision(player_loc, 0.05, Some(&open_world));
    let cid = c0.spawned_ids[0];
    let _ = cut_dir.step_with_collision(player_loc, 0.05, Some(&open_world));
    assert!(
        cut_dir.enemy(cid).unwrap().burst_shots_remaining > 0,
        "Marauder should be mid-burst right after first shot"
    );
    let occluded_rep = cut_dir.step_with_collision(player_loc, 0.15, Some(&walled_world));
    assert!(occluded_rep.projectiles.is_empty());
    assert_eq!(
        cut_dir.enemy(cid).unwrap().burst_shots_remaining,
        0,
        "losing LOS mid-burst must cancel remaining burst shots"
    );
}

#[test]
fn heavy_hit_stagger_slag_threshold_cryo_slow_and_stagger_immunity() {
    // PsychoMelee max_hp = 130.0, threshold = 0.20 (26.0 unslagged, 19.5 when Slagged).
    let mut dir = WorldEncounterDirector::new(
        vec![
            synth_test_spawn("den.st_unslagged", [300.0, 0.0, 0.0], WorldEnemyKind::PsychoMelee, 1),
            synth_test_spawn("den.st_slagged", [300.0, 200.0, 0.0], WorldEnemyKind::PsychoMelee, 1),
        ],
        709,
    );
    let init = dir.step([0.0, 0.0, 0.0], 0.05);
    let uid = init.spawned_ids[0];
    let sid = init.spawned_ids[1];

    // 22 raw kinetic damage on unslagged Psycho (< 26.0) does NOT stagger.
    let _ = dir.apply_damage(uid, 22.0, None);
    assert!(!dir.enemy(uid).unwrap().is_staggered());

    // Slag + 11 raw kinetic damage (= 22.0 effective >= 19.5 Slag threshold) DOES stagger!
    assert!(dir.apply_elemental_dot(
        sid,
        ActiveElementalDot {
            kind: ElementalDotKind::Slag,
            dps: 0.0,
            remaining_sec: 4.0,
        }
    ));
    let _ = dir.apply_damage(sid, 11.0, None);
    assert!(dir.enemy(sid).unwrap().is_staggered());
    assert!(dir.enemy(sid).unwrap().stagger_immunity_sec > 0.0);

    // Stagger immunity blocks immediate re-stagger.
    assert!(!dir.apply_stagger(sid, 1.0));

    // Cryo slow halves movement speed and recovers cleanly on expiry.
    assert!(dir.apply_cryo_slow(uid, 0.5, 0.4));
    assert!(dir.enemy(uid).unwrap().is_cryo_slowed());
    assert!((dir.enemy(uid).unwrap().effective_move_speed_uu() - 311.0).abs() < 1e-3);
    let _ = dir.step([0.0, 0.0, 0.0], 0.5);
    assert!(!dir.enemy(uid).unwrap().is_cryo_slowed());
    assert!((dir.enemy(uid).unwrap().effective_move_speed_uu() - 622.0).abs() < 1e-3);
}

#[test]
fn den_shared_aggro_bl2_close_threat_and_los_forget_leash_reset() {
    let floor = synth_box([-500.0, -1000.0, -100.0], [1600.0, 1000.0, 0.0]);
    let tall_wall = synth_box([350.0, -900.0, 0.0], [400.0, 900.0, 320.0]);
    let walled_world = CollisionWorld::new(vec![floor.clone(), tall_wall]);
    let open_world = CollisionWorld::new(vec![floor]);

    // 1. Den-shared aggro + BL2 live-confirmed close-threat radius (768 uu).
    let mut den_dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.shared_monglets",
            [100.0, 0.0, 48.0],
            WorldEnemyKind::BullymongMonglet,
            2,
        )],
        710,
    )
    .with_bl2_close_threat_radius();
    // Player at x=750 behind solid wall: distance ~650 - 28 = 622 < 768 -> close threat triggers & alerts whole den.
    let r0 = den_dir.step_with_collision([750.0, 0.0, 80.0], 0.05, Some(&walled_world));
    assert_eq!(r0.spawned_ids.len(), 2);
    let _ = den_dir.step_with_collision([750.0, 0.0, 80.0], 0.05, Some(&walled_world));
    for id in &r0.spawned_ids {
        assert_eq!(
            den_dir.enemy(*id).unwrap().state,
            WorldEnemyAiState::RushMelee,
            "both den members must share aggro alert"
        );
    }

    // 2. LOS forget leash: Marauder engaged in open world, then hidden behind wide wall for > 5.0 s -> LeashReturn -> Idle.
    let mut forget_dir = WorldEncounterDirector::new(
        vec![synth_test_spawn(
            "den.forget_marauder",
            [100.0, 0.0, 80.0],
            WorldEnemyKind::MarauderRanged,
            1,
        )],
        711,
    );
    let f0 = forget_dir.step_with_collision([800.0, 0.0, 80.0], 0.05, Some(&open_world));
    let fid = f0.spawned_ids[0];
    let _ = forget_dir.step_with_collision([800.0, 0.0, 80.0], 0.10, Some(&open_world));
    assert_eq!(forget_dir.enemy(fid).unwrap().state, WorldEnemyAiState::StrafeCover);

    // Hide behind wide wall for 5.5 s (> BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC = 5.0 s).
    let mut saw_leash = false;
    for _ in 0..30 {
        let _ = forget_dir.step_with_collision([800.0, 0.0, 80.0], 0.20, Some(&walled_world));
        if forget_dir.enemy(fid).unwrap().state == WorldEnemyAiState::LeashReturn {
            saw_leash = true;
            break;
        }
    }
    assert!(saw_leash, "Marauder occluded past 5.0 s unprovoked must enter LeashReturn");

    // Let it finish walking home and reset cleanly to Idle.
    for _ in 0..25 {
        let _ = forget_dir.step_with_collision([800.0, 0.0, 80.0], 0.20, Some(&walled_world));
    }
    let home = forget_dir.enemy(fid).unwrap();
    assert_eq!(home.state, WorldEnemyAiState::Idle);
    assert_eq!(home.combat_action, EnemyCombatAction::Idle);
    assert_eq!(home.time_since_los_sec, 0.0);
}

#[test]
fn dead_corpse_vertical_settle_locks_without_horizontal_slide_or_attacks() {
    let floor = synth_box([-500.0, -500.0, -100.0], [1000.0, 500.0, 0.0]);
    let world = CollisionWorld::new(vec![floor]);
    let player_loc = [0.0, 0.0, 80.0];

    let mut dir = WorldEncounterDirector::new(
        vec![
            synth_test_spawn("den.dead_air", [400.0, 0.0, 80.0], WorldEnemyKind::MarauderRanged, 1),
            synth_test_spawn("den.dead_ground", [120.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee, 1),
        ],
        712,
    );
    let init = dir.step_with_collision(player_loc, 0.05, Some(&world));
    let air_id = init.spawned_ids[0];
    let gnd_id = init.spawned_ids[1];

    // Lift Marauder with Phaselock to +140 uu, then kill mid-air.
    assert!(dir.apply_phaselock(air_id, 3.0, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    for _ in 0..5 {
        let _ = dir.step_with_collision(player_loc, 0.1, Some(&world));
    }
    let pre_kill_loc = dir.enemy(air_id).unwrap().location;
    let pre_kill_yaw = dir.enemy(air_id).unwrap().yaw_deg;
    assert!(pre_kill_loc[2] > 180.0);

    let air_kill = dir.apply_damage(air_id, 5000.0, None).unwrap();
    assert!(air_kill.killed);
    assert!(matches!(
        dir.enemy(air_id).unwrap().combat_action,
        EnemyCombatAction::CorpseSettling { .. }
    ));

    // Kill grounded Psycho -> immediately CorpseSettled.
    let gnd_kill = dir.apply_damage(gnd_id, 5000.0, None).unwrap();
    assert!(gnd_kill.killed);
    assert!(dir.enemy(gnd_id).unwrap().is_corpse_settled());
    let gnd_dead_loc = dir.enemy(gnd_id).unwrap().location;

    // Dead corpses reject knockback, stagger, and Phaselock.
    assert!(!dir.apply_knockback_impulse(air_id, [900.0, 0.0, 200.0]));
    assert!(!dir.apply_stagger(air_id, 1.0));
    assert!(!dir.apply_phaselock(air_id, 2.0, 140.0));

    // Step world: airborne corpse drops strictly vertically to floor, zero XY slide, zero yaw turn, zero attacks.
    for _ in 0..25 {
        let rep = dir.step_with_collision(player_loc, 0.1, Some(&world));
        assert!(rep.projectiles.is_empty(), "dead corpses must never fire projectiles");
        assert!(rep.melee_hits.is_empty(), "dead corpses must never deal melee hits");
        let air_cur = dir.enemy(air_id).unwrap();
        assert!((air_cur.location[0] - pre_kill_loc[0]).abs() < 1e-6);
        assert!((air_cur.location[1] - pre_kill_loc[1]).abs() < 1e-6);
        assert_eq!(air_cur.yaw_deg, pre_kill_yaw);
        assert_eq!(dir.enemy(gnd_id).unwrap().location, gnd_dead_loc);
    }

    let settled = dir.enemy(air_id).unwrap();
    assert!(settled.is_corpse_settled());
    assert!((settled.location[2] - 80.0).abs() < 1.0);
    assert_eq!(settled.knockback_velocity_uu_s, [0.0; 3]);
}

#[test]
fn phaselock_bob_live_formula_matches_real_game_parameters() {
    let base_z = 220.0;
    assert!((phaselock_bob_target_z(base_z, 0.0) - 220.0).abs() < 1e-9);
    assert!((phaselock_bob_target_z(base_z, 1.0) - 250.0).abs() < 1e-6);
    assert!((phaselock_bob_target_z(base_z, 2.0) - 220.0).abs() < 1e-6);
    assert!((phaselock_bob_target_z(base_z, 3.0) - 190.0).abs() < 1e-6);
    assert!((phaselock_bob_target_z(base_z, 4.0) - 220.0).abs() < 1e-6);

    let z1 = phaselock_bob_vinterp(220.0, 250.0, 0.25);
    assert!((z1 - 227.5).abs() < 1e-9);
    assert_eq!(phaselock_bob_vinterp(220.0, 250.0, 0.0), 220.0);
}
