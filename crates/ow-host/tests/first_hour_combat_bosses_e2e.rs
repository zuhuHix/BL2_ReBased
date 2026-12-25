//! Comprehensive Synthetic E2E Tests for First-Hour BL2 Combat, Bosses, Maya Lv 5 Phaselock,
//! and Manufacturer Gun Feel (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Uses exclusively invented synthetic geometry, actors, and weapon stats (`AGENTS.md` Rule 9).
//! Zero Gearbox payloads, zero verbatim dialogue, zero config-path literals.
//! All host-runtime combat/boss/gun-feel tunings verified here remain **UNVERIFIED** against the
//! live running game unless explicitly cited in the owning module.

use ow_core::ParityMode;
use ow_core::rand::GameRng;
use ow_core::units::Rotator;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::ObjRef;

use ow_host::ai::{
    ActiveElementalDot, BOOM_CANNON_BLAST_RADIUS_UU, BOOM_DISMOUNT_HEALTH_FRAC, BoomDismountReason,
    BossTelegraphKind, ElementalDotKind, EnemyCombatAction, EnemyProjectileKind,
    FLYNT_FLAME_CLOAK_COOLDOWN_SEC, FLYNT_FLAME_CLOAK_DURATION_SEC, FirstHourEnemySubtype,
    FlyntPhase, ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint,
};
use ow_host::loadout::WeaponFamily;
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::projectiles::{
    BIG_BERTHA_BLAST_RADIUS_UU, GrenadePool, ProjectileKind, ProjectileWorld,
};
use ow_host::skill_effects::{
    ActionSkillPhase, ActionSkillRuntime, LiveMayaSkillModifiers, MAYA_ACTION_SKILL_UNLOCK_LEVEL,
    MayaSkillId, PHASELOCK_HOVER_AMPLITUDE_UU, PHASELOCK_LIFT_HEIGHT_UU,
    PHASELOCK_WHIFF_COOLDOWN_SEC, PhaselockActivationOutcome, PhaselockEnemySample,
    PhaselockTargetKind, classify_phaselock_target, eval_phaselock_elemental_dot_synergy,
    evaluate_phaselock_orb_position, is_maya_phaselock_unlocked_at_level,
};
use ow_host::viewmodel::{
    FiringGlowImpulse, MuzzleKickSpring, ReloadAnimPhase, WeaponViewmodelClass,
    evaluate_ads_viewmodel_lerp, evaluate_reload_phase_pose,
};
use ow_host::weapon::{
    Gun, PawnTarget, WeaponManufacturerFeel, WeaponStats, manufacturer_gun_feel_profile,
};
use ow_host::weapon_firing_data::DamageElement;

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
        [-20_000.0, -20_000.0, -200.0],
        [20_000.0, 20_000.0, 0.0],
        0,
    )])
}

fn make_spawn(
    id: &str,
    location: [f64; 3],
    archetype: WorldEnemyKind,
    is_boss: bool,
) -> WorldEnemySpawnPoint {
    WorldEnemySpawnPoint {
        id: id.to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location,
        yaw_deg: 180.0,
        archetype,
        is_boss,
        den_radius_uu: 1800.0,
        max_active: 1,
        respawn_delay_sec: 300.0,
        blueprint: None,
    }
}

// ==================================================================================================
// 1. Boom & Bewm (SouthernShelf_P): Big Bertha Cannonball Arc + Splash + Dismount + Bewm MIRV Grenade
// ==================================================================================================

#[test]
fn boom_and_bewm_big_bertha_cannonball_arc_splash_dismount_and_bewm_mirv_grenade() {
    let arena = open_arena_world();
    let mut director = WorldEncounterDirector::new(Vec::new(), 101).with_enemy_level(4);

    let boom_id = director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "boom".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [950.0, 0.0, 88.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(1000.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Boom".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: Some("boom_bewm_arena".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Boom");

    let bewm_id = director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "bewm".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [780.0, 260.0, 88.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(750.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bewm".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: Some("boom_bewm_arena".to_string()),
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Bewm");

    assert!(director.enemy(boom_id).expect("boom").is_boom_mounted());
    assert_eq!(
        director.enemy(bewm_id).expect("bewm").subtype,
        FirstHourEnemySubtype::BewmGrenadier
    );

    let player_pos = [0.0, 0.0, 78.0];
    let mut saw_cannon_telegraph = false;
    let mut saw_grenade_telegraph = false;
    let mut cannon_shot = None;
    let mut bewm_grenade_shot = None;

    for _ in 0..80 {
        let rep = director.step_with_collision(player_pos, 0.05, Some(&arena));
        for t in &rep.boss_telegraphs {
            if t.kind == BossTelegraphKind::BigBerthaCannon {
                saw_cannon_telegraph = true;
                assert!((t.radius_uu - BOOM_CANNON_BLAST_RADIUS_UU).abs() < 1e-3);
            }
            if t.kind == BossTelegraphKind::BewmGrenade {
                saw_grenade_telegraph = true;
            }
        }
        for shot in rep.projectiles {
            if shot.projectile_kind == EnemyProjectileKind::BigBerthaCannonShell && cannon_shot.is_none() {
                cannon_shot = Some(shot);
            } else if shot.projectile_kind == EnemyProjectileKind::BonusPackageGrenade
                && bewm_grenade_shot.is_none()
            {
                bewm_grenade_shot = Some(shot);
            }
        }
        if cannon_shot.is_some() && bewm_grenade_shot.is_some() {
            break;
        }
    }

    assert!(saw_cannon_telegraph, "Boom must emit visible Big Bertha cannon telegraph");
    assert!(saw_grenade_telegraph, "Bewm must emit visible Bonus Package grenade telegraph");

    // 1. Simulate Boom's Big Bertha arcing explosive cannonball in ProjectileWorld -> splash + knockback!
    let shell = cannon_shot.expect("Boom must fire Big Bertha cannonball after telegraph");
    assert!(shell.is_ballistic);
    assert!(shell.initial_velocity[2] > 0.0, "cannonball must arc upward");
    assert!(shell.blast_radius_uu >= 300.0);
    assert!(shell.knockback_speed_uu_s > 0.0);

    let mut proj_world = ProjectileWorld::new();
    let shell_id = proj_world
        .spawn_from_enemy_shot(&shell, None)
        .expect("spawn_from_enemy_shot must spawn Big Bertha CannonShell");
    assert_eq!(proj_world.active()[0].id, shell_id);
    assert_eq!(proj_world.active()[0].kind, ProjectileKind::CannonShell);
    assert_eq!(proj_world.active_cannon_shell_visuals().len(), 1);
    assert!(
        (f64::from(proj_world.active_cannon_shell_visuals()[0].blast_radius_uu)
            - BIG_BERTHA_BLAST_RADIUS_UU)
            .abs()
            < 1.0
    );

    let mut space = ObjectSpace::new();
    let pawn_cls = space
        .classes
        .define("Test.PlayerPawn", None, Vec::new())
        .expect("define dummy pawn class");
    let player_ref: ObjRef = space
        .alloc(pawn_cls, "SynthPlayer0", None, Origin::Runtime)
        .expect("alloc dummy player ref");
    let player_targets = [PawnTarget::cylinder(player_ref, player_pos, 34.0, 78.0)];
    let mut rng = GameRng::from_world_seed(9, ParityMode::Off);
    let mut cannon_splashed = false;
    let mut cannon_knockback_nonzero = false;
    for _ in 0..120 {
        let step_rep = proj_world.step(0.025, &arena, &player_targets, &mut rng);
        if !step_rep.explosions.is_empty() {
            cannon_splashed = true;
            if let Some(sh) = step_rep.splash_hits.first() {
                let mom_len = sh.momentum[0] * sh.momentum[0]
                    + sh.momentum[1] * sh.momentum[1]
                    + sh.momentum[2] * sh.momentum[2];
                if mom_len > 1.0 && sh.damage > 0.0 {
                    cannon_knockback_nonzero = true;
                }
            }
            break;
        }
    }
    assert!(cannon_splashed, "Big Bertha cannon shell must arc and detonate with AoE explosion");
    assert!(
        cannon_knockback_nonzero,
        "Big Bertha cannon shell splash must deliver damage + radial knockback momentum"
    );

    // 2. Simulate Bewm's bouncing/timed Bonus Package MIRV grenade in GrenadePool -> warning + MIRV split!
    let b_gren = bewm_grenade_shot.expect("Bewm must lob Bonus Package MIRV grenade");
    assert!(b_gren.fuse_time_sec > 0.5);
    assert!(b_gren.mirv_child_count >= 2);
    let mut grenades = GrenadePool::new().with_floor_z(0.0);
    let gid = grenades
        .spawn_from_enemy_shot(&b_gren)
        .expect("spawn_from_enemy_shot must launch Bewm Bonus Package grenade");
    let warnings = grenades.active_warning_indicators();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].id, gid);
    assert!(warnings[0].is_mirv_parent);

    let mut parent_detonated = false;
    let mut mirv_children_spawned = 0usize;
    let mut child_detonations = 0usize;
    for _ in 0..160 {
        let g_rep = grenades.step_with_signals(0.025, &[[0.0, 0.0, 78.0]], |_, _| None);
        mirv_children_spawned += g_rep.spawned_child_count;
        for det in g_rep.detonations {
            if det.is_child {
                child_detonations += 1;
            } else {
                parent_detonated = true;
            }
        }
    }
    assert!(parent_detonated, "Bewm Bonus Package parent grenade must detonate on fuse");
    assert_eq!(
        mirv_children_spawned,
        usize::from(b_gren.mirv_child_count),
        "Bewm Bonus Package must spawn MIRV child sub-grenades"
    );
    assert_eq!(
        child_detonations,
        usize::from(b_gren.mirv_child_count),
        "all Bewm MIRV child sub-grenades must detonate"
    );

    // 3. Boom turret dismount trigger: dropping Boom to <= 60% HP dismounts him onto foot!
    let dismount_dmg = 1000.0 * (1.0 - BOOM_DISMOUNT_HEALTH_FRAC) + 25.0;
    let _ = director.apply_damage(boom_id, dismount_dmg, None);
    let boom_after = director.enemy(boom_id).expect("boom alive on foot");
    assert!(!boom_after.is_boom_mounted(), "Boom must dismount Big Bertha below 60% HP");
    assert_eq!(boom_after.subtype, FirstHourEnemySubtype::BoomOnFoot);
    assert_eq!(
        boom_after.boom_dismount_reason,
        Some(BoomDismountReason::TurretHealthThreshold)
    );

    // Verify peer-death dismount path on a fresh Boom & Bewm duo: killing Bewm dismounts full-HP Boom!
    let mut duo_dir = WorldEncounterDirector::new(Vec::new(), 202).with_enemy_level(4);
    let b1 = duo_dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "boom".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [900.0, 0.0, 88.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(1000.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Boom".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: None,
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Boom 2");
    let b2 = duo_dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "bewm".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [750.0, 200.0, 88.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                level: 4,
                max_hp_override: Some(400.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bewm".to_string()),
                boss_id: Some("boom_bewm".to_string()),
                encounter_tag: None,
                blueprint: None,
            },
            Some(&arena),
        )
        .expect("spawn Bewm 2");
    let kill_bewm = duo_dir.apply_damage(b2, 5000.0, None).expect("kill bewm");
    assert!(kill_bewm.killed);
    let _ = duo_dir.step_with_collision(player_pos, 0.05, Some(&arena));
    let boom2 = duo_dir.enemy(b1).expect("boom2");
    assert!(!boom2.is_boom_mounted(), "killing Bewm must trigger Boom dismount");
    assert_eq!(boom2.boom_dismount_reason, Some(BoomDismountReason::BewmDefeated));
}

// ==================================================================================================
// 2. Captain Flynt (SouthernShelf_P): Perch Jump, Flame Cloak Fire Immunity & Vulnerable Window
// ==================================================================================================

#[test]
fn captain_flynt_perch_jump_flame_cloak_fire_immunity_and_vulnerable_cooldown_window() {
    let arena = open_arena_world();
    let mut director = WorldEncounterDirector::new(Vec::new(), 303).with_enemy_level(5);

    // Spawn Flynt elevated on his ship perch (+240 uu above arena player).
    let flynt_id = director
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "captain_flynt".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [900.0, 0.0, 320.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossCaptainFlynt,
                level: 5,
                max_hp_override: Some(2000.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Captain Flynt".to_string()),
                boss_id: Some("captain_flynt".to_string()),
                encounter_tag: Some("flynt_deck".to_string()),
                blueprint: None,
            },
            None, // Keep perched elevation above arena floor.
        )
        .expect("spawn Captain Flynt");

    let player_pos = [0.0, 0.0, 78.0];
    let mut saw_perch_jump = false;
    for _ in 0..10 {
        let rep = director.step_with_collision(player_pos, 0.1, None);
        if rep
            .boss_telegraphs
            .iter()
            .any(|t| t.kind == BossTelegraphKind::FlyntPerchJump)
        {
            saw_perch_jump = true;
            break;
        }
    }
    assert!(saw_perch_jump, "elevated Captain Flynt must jump down from ship perch");

    // Step until Flynt finishes jumping down and recovering, then drop him to 80% HP -> activates Flame Cloak!
    let mut saw_cloak_telegraph = false;
    for _ in 0..30 {
        let rep = director.step_with_collision(player_pos, 0.1, None);
        if rep
            .boss_telegraphs
            .iter()
            .any(|t| t.kind == BossTelegraphKind::FlyntFlameCloak)
        {
            saw_cloak_telegraph = true;
        }
        let f = director.enemy(flynt_id).expect("flynt");
        if !f.is_leaping() && !matches!(f.combat_action, EnemyCombatAction::MeleeRecovery { .. }) {
            break;
        }
    }
    let _ = director.apply_damage(flynt_id, 400.0, None);
    for _ in 0..20 {
        let rep = director.step_with_collision(player_pos, 0.1, None);
        if rep
            .boss_telegraphs
            .iter()
            .any(|t| t.kind == BossTelegraphKind::FlyntFlameCloak)
        {
            saw_cloak_telegraph = true;
        }
        if director.enemy(flynt_id).expect("flynt").is_flynt_flame_cloak_active() {
            break;
        }
    }
    assert!(saw_cloak_telegraph, "Flynt must telegraph Incendiary Flame Cloak activation");
    assert!(
        director.enemy(flynt_id).expect("flynt").is_flynt_flame_cloak_active(),
        "Flynt must enter FlameCloakActive phase"
    );

    // During FlameCloakActive: 100% immune to Fire direct damage AND Fire DoTs rejected!
    let fire_during_cloak = director
        .apply_damage(flynt_id, 250.0, Some(ElementalDotKind::Fire))
        .expect("fire hit during cloak");
    assert_eq!(
        fire_during_cloak.total_damage, 0.0,
        "Captain Flynt Flame Cloak must grant 100% Fire damage immunity"
    );
    assert!(
        !director.apply_elemental_dot(
            flynt_id,
            ActiveElementalDot {
                kind: ElementalDotKind::Fire,
                dps: 40.0,
                remaining_sec: 4.0,
            }
        ),
        "Captain Flynt Flame Cloak must reject Fire DoTs"
    );

    // Non-fire hit during cloak deals dampened damage (0.75x) vs full 1.0x during vulnerable window.
    let kinetic_during_cloak = director
        .apply_damage(flynt_id, 100.0, None)
        .expect("kinetic hit during cloak");
    assert!(
        (kinetic_during_cloak.total_damage - 75.0).abs() < 0.5,
        "cloaked Flynt non-fire damage should be lightly dampened (75), got {}",
        kinetic_during_cloak.total_damage
    );

    // While cloaked near player, Flynt emits blazing fire melee shockwave / incendiary DoT aura hits!
    let flynt_loc = director.enemy(flynt_id).expect("flynt").location;
    let close_player = [flynt_loc[0] - 120.0, flynt_loc[1], flynt_loc[2]];
    let mut saw_fire_aura_or_shockwave = false;
    let mut total_elapsed = 0.0f32;
    while total_elapsed < FLYNT_FLAME_CLOAK_DURATION_SEC + 0.5 {
        let rep = director.step_with_collision(close_player, 0.25, Some(&arena));
        if rep
            .melee_hits
            .iter()
            .any(|m| m.attacker_id == flynt_id && m.element == Some(ElementalDotKind::Fire))
        {
            saw_fire_aura_or_shockwave = true;
        }
        total_elapsed += 0.25;
        if director.enemy(flynt_id).expect("flynt").is_flynt_vulnerable_window() {
            break;
        }
    }
    assert!(
        saw_fire_aura_or_shockwave,
        "cloaked Captain Flynt must deal Fire shockwave / incendiary aura hits in close range"
    );

    // After Flame Cloak expires -> enters clear cooldown vulnerability window!
    let flynt_vuln = director.enemy(flynt_id).expect("flynt");
    assert!(
        flynt_vuln.is_flynt_vulnerable_window(),
        "Flynt must enter FlameCloakCooldownVulnerable window after cloak expires"
    );
    assert_eq!(
        flynt_vuln.flynt_state.expect("flynt state").phase,
        FlyntPhase::FlameCloakCooldownVulnerable
    );
    assert!(
        flynt_vuln.flynt_state.expect("flynt state").cloak_cooldown_sec
            <= FLYNT_FLAME_CLOAK_COOLDOWN_SEC
    );

    // During vulnerable cooldown window: full 1.0x kinetic damage AND non-zero (cooked 5%) fire damage!
    let kinetic_vuln = director
        .apply_damage(flynt_id, 100.0, None)
        .expect("kinetic hit in vulnerable window");
    assert!(
        (kinetic_vuln.total_damage - 100.0).abs() < 0.5,
        "vulnerable Flynt must take full 1.0x non-fire damage, got {}",
        kinetic_vuln.total_damage
    );
    let fire_vuln = director
        .apply_damage(flynt_id, 100.0, Some(ElementalDotKind::Fire))
        .expect("fire hit in vulnerable window");
    assert!(
        fire_vuln.total_damage > 0.0 && fire_vuln.total_damage < 20.0,
        "vulnerable Flynt reverts to cooked 95% fire resistance (5% damage), got {}",
        fire_vuln.total_damage
    );
}

// ==================================================================================================
// 3. First-Hour Enemy Roster Differentiation: Psycho vs Marauder vs Bruiser vs Midget vs Bullymong
// ==================================================================================================

#[test]
fn first_hour_enemy_archetypes_differentiate_psycho_marauder_bruiser_midget_and_bullymong() {
    let arena = open_arena_world();
    let mut director = WorldEncounterDirector::new(
        vec![
            make_spawn("den_bandit_psycho", [450.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee, false),
            make_spawn("den_bandit_marauder", [750.0, 120.0, 80.0], WorldEnemyKind::MarauderRanged, false),
            make_spawn("den_bandit_bruiser", [600.0, -120.0, 92.0], WorldEnemyKind::MarauderRanged, false),
            make_spawn("den_bandit_midget", [520.0, 220.0, 44.0], WorldEnemyKind::PsychoMelee, false),
            make_spawn("den_bullymong_brute", [1300.0, -240.0, 76.0], WorldEnemyKind::BullymongAdult, false),
        ],
        404,
    )
    .with_enemy_level(3);

    let player_pos = [0.0, 0.0, 78.0];
    let _ = director.step_with_collision(player_pos, 0.05, Some(&arena));

    let psycho_id = director
        .enemies()
        .values()
        .find(|e| e.subtype == FirstHourEnemySubtype::BanditPsycho)
        .expect("BanditPsycho spawned")
        .entity_id;
    let marauder_id = director
        .enemies()
        .values()
        .find(|e| e.subtype == FirstHourEnemySubtype::BanditMarauder)
        .expect("BanditMarauder spawned")
        .entity_id;
    let bruiser_id = director
        .enemies()
        .values()
        .find(|e| e.subtype == FirstHourEnemySubtype::BanditBruiser)
        .expect("BanditBruiser spawned")
        .entity_id;
    let midget_id = director
        .enemies()
        .values()
        .find(|e| e.subtype == FirstHourEnemySubtype::BanditMidget)
        .expect("BanditMidget spawned")
        .entity_id;
    let brute_id = director
        .enemies()
        .values()
        .find(|e| e.subtype == FirstHourEnemySubtype::BullymongBrute)
        .expect("BullymongBrute spawned")
        .entity_id;

    // Speed & profile differentiation: Midget & Psycho fast, Marauder mid, Bruiser slow & heavy.
    let psycho_spd = director.enemy(psycho_id).unwrap().effective_move_speed_uu();
    let marauder_spd = director.enemy(marauder_id).unwrap().effective_move_speed_uu();
    let bruiser_spd = director.enemy(bruiser_id).unwrap().effective_move_speed_uu();
    let midget_spd = director.enemy(midget_id).unwrap().effective_move_speed_uu();
    assert!(psycho_spd > marauder_spd && marauder_spd > bruiser_spd);
    assert!(midget_spd > marauder_spd);
    // Low-profile Midget cylinder vs towering Bruiser cylinder.
    let (_, midget_hh) = director.enemy(midget_id).unwrap().collision_cylinder_uu();
    let (_, bruiser_hh) = director.enemy(bruiser_id).unwrap().collision_cylinder_uu();
    assert!(midget_hh < 50.0 && bruiser_hh > 85.0);

    // Crit stagger differentiation: light crit immediately staggers Psycho, but Bruiser resists it!
    let _ = director.apply_damage_detailed(psycho_id, 12.0, None, true);
    let _ = director.apply_damage_detailed(bruiser_id, 12.0, None, true);
    assert!(
        director.enemy(psycho_id).unwrap().is_staggered(),
        "Bandit Psycho must stagger reliably on critical hit"
    );
    assert!(
        !director.enemy(bruiser_id).unwrap().is_staggered(),
        "Bandit Bruiser must resist stagger from light critical hit"
    );

    // Step combat: Marauder bursts + takes cover/crouches; Bruiser fires multi-pellet shotgun spread;
    // Bullymong Brute telegraphs leap or boulder throw!
    let mut marauder_burst_seen = false;
    let mut marauder_crouch_seen = false;
    let mut bruiser_shotgun_spread_seen = false;
    let mut bullymong_telegraph_seen = false;

    for _ in 0..100 {
        let rep = director.step_with_collision(player_pos, 0.08, Some(&arena));
        if matches!(
            director.enemy(marauder_id).unwrap().combat_action,
            EnemyCombatAction::RangedBurst { .. }
        ) {
            marauder_burst_seen = true;
        }
        if director.enemy(marauder_id).unwrap().is_crouched_in_cover() {
            marauder_crouch_seen = true;
        }
        let bruiser_pellets = rep
            .projectiles
            .iter()
            .filter(|p| p.attacker_id == bruiser_id)
            .count();
        if bruiser_pellets >= 5 {
            bruiser_shotgun_spread_seen = true;
        }
        if rep.boss_telegraphs.iter().any(|t| {
            t.attacker_id == brute_id
                && matches!(
                    t.kind,
                    BossTelegraphKind::BullymongLeap | BossTelegraphKind::BullymongBoulder
                )
        }) {
            bullymong_telegraph_seen = true;
        }
    }

    assert!(marauder_burst_seen, "Bandit Marauder must fire multi-round rifle bursts");
    assert!(marauder_crouch_seen, "Bandit Marauder must enter cover/crouch cadence");
    assert!(
        bruiser_shotgun_spread_seen,
        "Bandit Bruiser must fire multi-pellet shotgun spread"
    );
    assert!(
        bullymong_telegraph_seen,
        "Bullymong Brute must emit telegraphed leap or boulder throw"
    );
}

// ==================================================================================================
// 4. Maya Lv 5 Phaselock: Lift + Hover Oscillation, Immune-Boss Instant Blast, Whiff Refund & Synergy
// ==================================================================================================

#[test]
fn maya_lv5_phaselock_lift_hover_immune_boss_blast_whiff_refund_and_dot_synergy() {
    assert!(!is_maya_phaselock_unlocked_at_level(4, 1));
    assert!(!is_maya_phaselock_unlocked_at_level(5, 0));
    assert!(is_maya_phaselock_unlocked_at_level(MAYA_ACTION_SKILL_UNLOCK_LEVEL, 1));

    // Boss classification covers every first-hour boss cleanly.
    assert_eq!(
        classify_phaselock_target(false, "bandit_marauder"),
        PhaselockTargetKind::StandardLiftable
    );
    for boss_hint in [
        "knuckle_dragger",
        "boom",
        "bewm",
        "boom_bewm",
        "big_bertha",
        "captain_flynt",
    ] {
        assert_eq!(
            classify_phaselock_target(false, boss_hint),
            PhaselockTargetKind::UnliftableBoss,
            "{boss_hint} must classify as UnliftableBoss"
        );
    }

    let lv5_mods = LiveMayaSkillModifiers::from_maya_ranks(
        true,
        &[(MayaSkillId::Flicker, 2), (MayaSkillId::Helios, 1)],
    );

    // 1. Standard liftable bandit -> suspended in orb with smooth lift + hover oscillation!
    let mut rt_lift = ActionSkillRuntime::default();
    rt_lift.set_player_level(5);
    let bandit = PhaselockEnemySample::new(10, [400.0, 0.0, 0.0], true, PhaselockTargetKind::StandardLiftable);
    let lift_outcome = rt_lift.activate_phaselock_detailed([0.0, 0.0, 0.0], &[bandit], Some(&lv5_mods));
    let lift_plan = match lift_outcome {
        PhaselockActivationOutcome::Lifted(p) => p,
        other => panic!("expected Lifted on normal bandit, got {other:?}"),
    };
    assert!(lift_plan.lifts_target);
    assert_eq!(lift_plan.direct_burst_damage, 0.0);
    assert!(lift_plan.hold_duration_sec >= 5.0);
    assert_eq!(rt_lift.phase(), ActionSkillPhase::Active);

    // Orb motion smoothly rises to +PHASELOCK_LIFT_HEIGHT_UU and oscillates vertically!
    let m0 = evaluate_phaselock_orb_position([400.0, 0.0, 0.0], 0.0, lift_plan.hold_duration_sec);
    let m_peak = evaluate_phaselock_orb_position([400.0, 0.0, 0.0], 1.0, lift_plan.hold_duration_sec);
    let m_trough = evaluate_phaselock_orb_position([400.0, 0.0, 0.0], 3.0, lift_plan.hold_duration_sec);
    assert_eq!(m0.lift_offset_z_uu, 0.0);
    assert!(
        m_peak.lift_offset_z_uu > PHASELOCK_LIFT_HEIGHT_UU + PHASELOCK_HOVER_AMPLITUDE_UU * 0.85,
        "orb must oscillate above lift height at t=1s, got {}",
        m_peak.lift_offset_z_uu
    );
    assert!(
        m_trough.lift_offset_z_uu < PHASELOCK_LIFT_HEIGHT_UU - PHASELOCK_HOVER_AMPLITUDE_UU * 0.85,
        "orb must oscillate below lift height at t=3s, got {}",
        m_trough.lift_offset_z_uu
    );

    // 2. Immune boss (Captain Flynt / Boom / Bewm / Knuckle Dragger) -> instant blast damage + shorter cooldown!
    let mut rt_boss = ActionSkillRuntime::default();
    rt_boss.set_player_level(5);
    let flynt = PhaselockEnemySample::new(20, [500.0, 0.0, 0.0], true, PhaselockTargetKind::UnliftableBoss);
    let boss_outcome = rt_boss.activate_phaselock_detailed([0.0, 0.0, 0.0], &[flynt], Some(&lv5_mods));
    let boss_plan = match boss_outcome {
        PhaselockActivationOutcome::BossInstantBlast(p) => p,
        other => panic!("expected BossInstantBlast on immune boss, got {other:?}"),
    };
    assert!(!boss_plan.lifts_target);
    assert!(boss_plan.direct_burst_damage > 200.0);
    assert!(boss_plan.cooldown_sec < lift_plan.cooldown_sec);
    assert!(boss_plan.refunded_cooldown_frac > 0.40);
    assert_eq!(rt_boss.phase(), ActionSkillPhase::Cooldown);

    // 3. Whiff (no enemy in range) -> ~3.0 s short cooldown refund!
    let mut rt_whiff = ActionSkillRuntime::default();
    rt_whiff.set_player_level(5);
    let far_enemy = PhaselockEnemySample::new(30, [9_500.0, 0.0, 0.0], true, PhaselockTargetKind::StandardLiftable);
    let whiff_outcome = rt_whiff.activate_phaselock_detailed([0.0, 0.0, 0.0], &[far_enemy], Some(&lv5_mods));
    match whiff_outcome {
        PhaselockActivationOutcome::Whiffed {
            cooldown_sec,
            refunded_frac,
        } => {
            assert!((cooldown_sec - PHASELOCK_WHIFF_COOLDOWN_SEC).abs() < 1e-3);
            assert!(refunded_frac > 0.70, "whiff must refund most of 13s cooldown, got {refunded_frac}");
        }
        other => panic!("expected Whiffed when no enemy in range, got {other:?}"),
    }

    // 4. Elemental DoT synergy boosts status chance via Flicker + amplifies DoT on Slag & active Phaselock!
    let syn_idle = eval_phaselock_elemental_dot_synergy(&lv5_mods, DamageElement::Fire, 30.0, 0.20, false, false, 5);
    let syn_locked_slag =
        eval_phaselock_elemental_dot_synergy(&lv5_mods, DamageElement::Fire, 30.0, 0.20, true, true, 5);
    assert!(syn_locked_slag.slag_amplified);
    assert!(syn_locked_slag.effective_dot_dps > syn_idle.effective_dot_dps * 2.1);
    assert!(syn_locked_slag.bonus_cataclysm_dps > 0.0);
}

// ==================================================================================================
// 5. Manufacturer Gun Feel Invariants: Jakobs, Maliwan, Dahl ADS Burst, Tediore, Vladof, Bandit + Viewmodel
// ==================================================================================================

#[test]
fn manufacturer_gun_feel_recoil_ads_dahl_burst_glow_reload_and_viewmodel_invariants() {
    let arena = open_arena_world();
    let eye = [0.0, 0.0, 78.0];
    let view = Rotator::new(0, 0, 0);

    // 1. Dahl ADS 3-round burst vs full-auto hipfire!
    let mut dahl_stats = WeaponStats::new(30.0, 0.10, Some(1.0), Some(6000.0));
    dahl_stats.clip_size = Some(18);
    dahl_stats.initial_clip = Some(18);
    dahl_stats.burst_interval = 0.35;
    let mut dahl = Gun::new(Ok(dahl_stats));
    let dahl_prof = dahl.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::AssaultRifle);
    assert_eq!(dahl_prof.ads_burst_count, 3);
    assert_eq!(dahl.effective_burst_count(), 0, "Dahl AR hipfire stays full-auto");
    dahl.set_aiming_down_sights(true);
    assert_eq!(dahl.effective_burst_count(), 3, "Dahl AR ADS switches to 3-round burst");

    // Tap trigger once while ADS -> emits exactly 3 burst shots, then stops until re-pressed!
    let mut burst_shots = 0usize;
    for step in 0..12 {
        let held = step == 0;
        if dahl.step(&arena, held, eye, view, 0.05, step).is_some() {
            burst_shots += 1;
        }
    }
    assert_eq!(burst_shots, 3, "single ADS trigger pull on Dahl AR must fire exactly 3 burst rounds");

    // 2. Jakobs snappy kick + semi-auto trigger gating (higher vertical kick & faster recovery than Bandit).
    let jakobs_prof = manufacturer_gun_feel_profile(WeaponManufacturerFeel::Jakobs, WeaponFamily::Pistol);
    let bandit_prof = manufacturer_gun_feel_profile(WeaponManufacturerFeel::Bandit, WeaponFamily::AssaultRifle);
    assert!(jakobs_prof.jakobs_semi_auto);
    assert!(jakobs_prof.kick_data.up > bandit_prof.kick_data.up);
    assert!(jakobs_prof.kick_data.recovery_time < bandit_prof.kick_data.recovery_time);

    let mut jakobs_stats = WeaponStats::new(60.0, 0.06, Some(1.0), Some(6000.0));
    jakobs_stats.clip_size = Some(6);
    jakobs_stats.initial_clip = Some(6);
    let mut jakobs = Gun::new(Ok(jakobs_stats));
    let _ = jakobs.apply_manufacturer_feel_profile(Some("Jakobs"), WeaponFamily::Pistol);
    assert_eq!(jakobs.effective_burst_count(), 1, "Jakobs must enforce semi-auto");
    assert!(jakobs.step(&arena, true, eye, view, 0.06, 0).is_some());
    assert!(
        jakobs.step(&arena, true, eye, view, 0.06, 1).is_none(),
        "holding trigger on Jakobs semi-auto must NOT fire a 2nd shot without release"
    );

    // 3. Bandit large mag vs Tediore fast reload + throw prep!
    let mut bandit_stats = WeaponStats::new(22.0, 0.14, Some(1.0), Some(6000.0));
    bandit_stats.clip_size = Some(20);
    bandit_stats.initial_clip = Some(20);
    bandit_stats.reload_time = Some(2.0);
    let mut bandit = Gun::new(Ok(bandit_stats.clone()));
    let _ = bandit.apply_manufacturer_feel_profile(Some("Bandit"), WeaponFamily::AssaultRifle);
    let bandit_mag_before_skills = bandit.ammo().unwrap().clip_size;
    assert!(
        bandit_mag_before_skills >= 32,
        "Bandit must expand magazine capacity cleanly, got {bandit_mag_before_skills}"
    );
    bandit.set_skill_modifiers(ow_host::weapon::WeaponSkillModifiers::default());
    assert_eq!(
        bandit.ammo().unwrap().clip_size,
        bandit_mag_before_skills,
        "updating neutral skill modifiers must preserve Bandit manufacturer mag scale"
    );

    let mut tediore = Gun::new(Ok(bandit_stats));
    let _ = tediore.apply_manufacturer_feel_profile(Some("Tediore"), WeaponFamily::Smg);
    let _ = tediore.step(&arena, true, eye, view, 0.14, 0);
    let (started, throw_req) = tediore.begin_reload_with_throw();
    assert!(started);
    assert!(throw_req.is_some(), "Tediore reload must emit reload-throw prep request");
    assert!(
        tediore.reload_state().unwrap().duration < 1.5,
        "Tediore fast reload must be significantly shorter than 2.0 s base"
    );

    // 4. Vladof rapid spin-up ramps fire rate monotonically while holding trigger.
    let mut vladof_stats = WeaponStats::new(20.0, 0.10, Some(1.0), Some(6000.0));
    vladof_stats.clip_size = Some(40);
    vladof_stats.initial_clip = Some(40);
    let mut vladof = Gun::new(Ok(vladof_stats));
    let _ = vladof.apply_manufacturer_feel_profile(Some("Vladof"), WeaponFamily::AssaultRifle);
    let rate_cold = vladof.spin_fire_rate_scale();
    for s in 0..20 {
        let _ = vladof.step(&arena, true, eye, view, 0.05, s);
    }
    let rate_warm = vladof.spin_fire_rate_scale();
    assert!(
        rate_warm > rate_cold + 0.35,
        "Vladof spin-up must ramp fire rate while holding trigger ({rate_cold} -> {rate_warm})"
    );

    // 5. Maliwan elemental charge/glow ramps brighter than standard weapons!
    let mut maliwan_glow = FiringGlowImpulse::for_manufacturer(Some("Maliwan"), 1.0);
    let mut std_glow = FiringGlowImpulse::for_manufacturer(Some("Dahl"), 1.0);
    maliwan_glow.on_shot();
    std_glow.on_shot();
    assert!(maliwan_glow.emissive_scale() > std_glow.emissive_scale());

    // 6. Viewmodel ADS FOV/offset lerp, muzzle-kick spring, and reload/Tediore-throw curves!
    let ads_hip = evaluate_ads_viewmodel_lerp(WeaponFamily::AssaultRifle, 0.0, 90.0, 45.0, 16.0 / 9.0);
    let ads_mid = evaluate_ads_viewmodel_lerp(WeaponFamily::AssaultRifle, 0.75, 90.0, 45.0, 16.0 / 9.0);
    let ads_full = evaluate_ads_viewmodel_lerp(WeaponFamily::AssaultRifle, 1.0, 90.0, 45.0, 16.0 / 9.0);
    assert!(ads_hip.effective_fov_deg > ads_mid.effective_fov_deg);
    assert!(ads_mid.effective_fov_deg > ads_full.effective_fov_deg);
    assert!(ads_full.sway_damp_scale < ads_hip.sway_damp_scale);

    let mut kick_jakobs = MuzzleKickSpring::new(WeaponViewmodelClass::Pistol, WeaponManufacturerFeel::Jakobs);
    let mut kick_maliwan = MuzzleKickSpring::new(WeaponViewmodelClass::Pistol, WeaponManufacturerFeel::Maliwan);
    kick_jakobs.on_shot(0.0);
    kick_maliwan.on_shot(0.0);
    let (j_pos, j_rot) = kick_jakobs.step(0.03);
    let (_, m_rot) = kick_maliwan.step(0.03);
    assert!(j_pos[0] < 0.0, "muzzle kick must pull backward (-X)");
    assert!(j_rot[0] > m_rot[0], "Jakobs pistol must kick harder upward than Maliwan");
    for _ in 0..40 {
        let _ = kick_jakobs.step(0.05);
    }
    let (_, j_rest) = kick_jakobs.current_offset();
    assert!(j_rest[0].abs() < 1e-3, "critically damped muzzle kick must recover cleanly to rest");

    let std_mag_out = evaluate_reload_phase_pose(WeaponViewmodelClass::AssaultRifle, 0.15, 0.75, false);
    let std_mag_swap = evaluate_reload_phase_pose(WeaponViewmodelClass::AssaultRifle, 0.50, 0.75, false);
    let std_bolt = evaluate_reload_phase_pose(WeaponViewmodelClass::AssaultRifle, 0.85, 0.75, false);
    assert_eq!(std_mag_out.phase, ReloadAnimPhase::MagOut);
    assert_eq!(std_mag_swap.phase, ReloadAnimPhase::MagSwap);
    assert_eq!(std_bolt.phase, ReloadAnimPhase::BoltChamber);

    let ted_prep = evaluate_reload_phase_pose(WeaponViewmodelClass::Smg, 0.16, 0.75, true);
    let ted_rel = evaluate_reload_phase_pose(WeaponViewmodelClass::Smg, 0.36, 0.75, true);
    let ted_rise = evaluate_reload_phase_pose(WeaponViewmodelClass::Smg, 0.75, 0.75, true);
    assert_eq!(ted_prep.phase, ReloadAnimPhase::TedioreThrowPrep);
    assert!(ted_prep.throw_prep_weight > 0.4);
    assert_eq!(ted_rel.phase, ReloadAnimPhase::TedioreThrowRelease);
    assert_eq!(ted_rise.phase, ReloadAnimPhase::TedioreDigistructRise);
}
