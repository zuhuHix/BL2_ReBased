//! Wave 16 #1 E2E parity suite: Nomad frontal door-shield & stagger-expose window, Psycho frenzy
//! rush & Suicide Psycho live-grenade fuse / headshot-drop counterplay, Bullymong boulder telegraph
//! interruption & leaping pounce bounds, and Badass tier / elemental modifiers.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! All host timings, multipliers, radii, and fuses are `UNVERIFIED` stand-ins; synthetic fixtures only.

use ow_host::ai::{
    BAD_MAW_SHIELD_RICOCHET_SFX, BADASS_SCALE_MAX, BADASS_SCALE_MIN, BULLYMONG_BOULDER_TELEGRAPH_SEC,
    BadassModifier, BossTelegraphKind, ElementalDotKind, EnemyBlueprint, EnemyCombatAction,
    EnemyHitImpactKind, EnemyShieldHitZone, FirstHourEnemySubtype, NOMAD_SHIELD_EXPOSE_WINDOW_SEC,
    NOMAD_SHIELD_RICOCHET_SFX, NOMAD_SHIELD_STAGGER_ACCUM_THRESHOLD_FRAC,
    PSYCHO_FRENZY_HEALTH_FRAC, PSYCHO_FRENZY_MELEE_DAMAGE_MULT, PSYCHO_FRENZY_SPEED_MULT,
    SUICIDE_PSYCHO_ARM_RANGE_UU, SUICIDE_PSYCHO_BLAST_RADIUS_UU, SUICIDE_PSYCHO_FUSE_SEC,
    ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind, bad_maw_riot_shield_blocks_hit,
    frontal_shield_blocks_hit, infer_first_hour_subtype,
};

fn spawn_scripted(
    dir: &mut WorldEncounterDirector,
    id: &str,
    loc: [f64; 3],
    yaw_deg: f32,
    archetype: WorldEnemyKind,
    display_name: &str,
) -> u64 {
    dir.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: id.to_string(),
            level_name: "SouthernShelf_P".to_string(),
            location: loc,
            yaw_deg,
            archetype,
            level: 1,
            max_hp_override: None,
            max_shield_override: None,
            display_name_override: Some(display_name.to_string()),
            boss_id: None,
            encounter_tag: Some("w16_test".to_string()),
            blueprint: None,
        },
        None,
    )
    .expect("spawn scripted enemy")
}

#[test]
fn w16_nomad_door_shield_deflect_bypass_and_stagger_expose() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1601);
    let nomad = spawn_scripted(
        &mut dir,
        "nomad_shield_01",
        [0.0, 0.0, 0.0],
        0.0,
        WorldEnemyKind::MarauderRanged,
        "Nomad Shield Bearer",
    );
    let e = dir.enemy(nomad).expect("nomad exists");
    assert_eq!(e.subtype, FirstHourEnemySubtype::NomadShieldBearer);
    assert!(e.has_frontal_shield());
    assert!(!e.is_shield_exposed());
    assert_eq!(
        infer_first_hour_subtype(
            WorldEnemyKind::MarauderRanged,
            None,
            "pop_nomad_shield",
            "Nomad"
        ),
        FirstHourEnemySubtype::NomadShieldBearer
    );

    // Frontal non-explosive body bullet -> deflected.
    let front_origin = [500.0, 0.0, 0.0];
    let blocked = dir
        .apply_damage_from_origin_with_zone(
            nomad,
            40.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front_origin,
            false,
            EnemyShieldHitZone::Body,
        )
        .expect("damage outcome");
    assert_eq!(blocked.total_damage, 0.0);
    let blocks = dir.drain_pending_shield_blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].cue_tag, NOMAD_SHIELD_RICOCHET_SFX);

    // Head, feet, flank, and explosive splash bypass cleanly.
    let head = dir
        .apply_damage_from_origin_with_zone(
            nomad,
            10.0,
            None,
            EnemyHitImpactKind::CriticalHit,
            front_origin,
            false,
            EnemyShieldHitZone::Head,
        )
        .expect("head bypass");
    assert!(head.total_damage > 0.0);

    let feet = dir
        .apply_damage_from_origin_with_zone(
            nomad,
            10.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front_origin,
            false,
            EnemyShieldHitZone::Feet,
        )
        .expect("feet bypass");
    assert!(feet.total_damage > 0.0);

    let flank = dir
        .apply_damage_from_origin_with_zone(
            nomad,
            10.0,
            None,
            EnemyHitImpactKind::BodyHit,
            [-500.0, 0.0, 0.0],
            false,
            EnemyShieldHitZone::Body,
        )
        .expect("flank bypass");
    assert!(flank.total_damage > 0.0);

    let splash = dir
        .apply_damage_from_origin_with_zone(
            nomad,
            10.0,
            None,
            EnemyHitImpactKind::ExplosiveHeavy,
            front_origin,
            true,
            EnemyShieldHitZone::Body,
        )
        .expect("splash bypass");
    assert!(splash.total_damage > 0.0);

    // Sustained stagger opens the expose window -> frontal body bullets pierce!
    let max_hp = dir.enemy(nomad).expect("nomad").max_hp;
    let accum_dmg = max_hp * (NOMAD_SHIELD_STAGGER_ACCUM_THRESHOLD_FRAC + 0.05);
    let _ = dir.apply_damage_from_origin_with_zone(
        nomad,
        accum_dmg,
        None,
        EnemyHitImpactKind::ExplosiveHeavy,
        front_origin,
        true,
        EnemyShieldHitZone::Body,
    );
    let exposed_enemy = dir.enemy(nomad).expect("nomad");
    assert!(exposed_enemy.is_shield_exposed());
    assert!(exposed_enemy.shield_expose_remaining_sec > 0.0);
    assert!(
        frontal_shield_blocks_hit(exposed_enemy, front_origin, false, EnemyShieldHitZone::Body)
            .is_none()
    );

    let pierced = dir
        .apply_damage_from_origin_with_zone(
            nomad,
            12.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front_origin,
            false,
            EnemyShieldHitZone::Body,
        )
        .expect("exposed pierce");
    assert!(pierced.total_damage > 0.0);

    // Step past the expose window -> frontal body shield closes again.
    let _ = dir.step([2500.0, 0.0, 0.0], NOMAD_SHIELD_EXPOSE_WINDOW_SEC + 0.25);
    assert!(!dir.enemy(nomad).expect("nomad").is_shield_exposed());
    let reblocked = dir
        .apply_damage_from_origin_with_zone(
            nomad,
            25.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front_origin,
            false,
            EnemyShieldHitZone::Body,
        )
        .expect("reblocked");
    assert_eq!(reblocked.total_damage, 0.0);

    // Bad Maw retains full backwards compatibility.
    let bm = spawn_scripted(
        &mut dir,
        "bad_maw_compat",
        [0.0, 500.0, 0.0],
        0.0,
        WorldEnemyKind::MarauderRanged,
        "Bad Maw",
    );
    let bm_e = dir.enemy(bm).expect("bad maw");
    assert!(bad_maw_riot_shield_blocks_hit(bm_e, [500.0, 500.0, 0.0], false).is_some());
    let bm_blk = dir
        .apply_damage_from_origin(
            bm,
            30.0,
            None,
            EnemyHitImpactKind::BodyHit,
            [500.0, 500.0, 0.0],
            false,
        )
        .expect("bad maw block");
    assert_eq!(bm_blk.total_damage, 0.0);
    let bm_events = dir.drain_pending_shield_blocks();
    assert_eq!(bm_events.last().expect("event").cue_tag, BAD_MAW_SHIELD_RICOCHET_SFX);
}

#[test]
fn w16_psycho_frenzy_and_suicide_psycho_fuse_and_drop_counterplay() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1602);
    let psycho = spawn_scripted(
        &mut dir,
        "psycho_01",
        [0.0, 0.0, 0.0],
        0.0,
        WorldEnemyKind::PsychoMelee,
        "Bandit Psycho",
    );
    let base_speed = dir.enemy(psycho).expect("psycho").effective_move_speed_uu();
    let base_dmg = dir.enemy(psycho).expect("psycho").attack_damage();
    let max_hp = dir.enemy(psycho).expect("psycho").max_hp;
    assert!(!dir.enemy(psycho).expect("psycho").is_psycho_frenzy_active());

    // Drop below 40% HP -> frenzy activates.
    let drop_dmg = max_hp * (1.0 - PSYCHO_FRENZY_HEALTH_FRAC + 0.15);
    let _ = dir.apply_damage(psycho, drop_dmg, None);
    let p_after = dir.enemy(psycho).expect("psycho");
    assert!(p_after.is_psycho_frenzy_active());
    assert!(
        (p_after.effective_move_speed_uu() - base_speed * f64::from(PSYCHO_FRENZY_SPEED_MULT))
            .abs()
            < 0.5
    );
    assert!((p_after.attack_damage() - base_dmg * PSYCHO_FRENZY_MELEE_DAMAGE_MULT).abs() < 0.25);

    // Suicide Psycho A: arms proximity fuse and detonates on player.
    let sp_a = spawn_scripted(
        &mut dir,
        "suicide_psycho_a",
        [200.0, 0.0, 0.0],
        180.0,
        WorldEnemyKind::PsychoMelee,
        "Suicide Psycho",
    );
    assert_eq!(dir.enemy(sp_a).expect("sp_a").subtype, FirstHourEnemySubtype::SuicidePsycho);
    assert!(!dir.enemy(sp_a).expect("sp_a").is_suicide_fuse_armed());

    // Step close enough to arm (`<= 480 uu`).
    let _ = dir.step([0.0, 0.0, 0.0], 0.1);
    assert!(SUICIDE_PSYCHO_ARM_RANGE_UU >= 200.0);
    assert!(dir.enemy(sp_a).expect("sp_a").is_suicide_fuse_armed());

    let mut detonated = None;
    for _ in 0..30 {
        let rep = dir.step([0.0, 0.0, 0.0], 0.1);
        if let Some(ev) = rep.suicide_detonations.first().copied() {
            detonated = Some(ev);
            break;
        }
    }
    let det = detonated.expect("suicide psycho detonated");
    assert!(!det.from_dropped_grenade);
    assert!((det.blast_radius_uu - SUICIDE_PSYCHO_BLAST_RADIUS_UU).abs() < 1e-3);
    assert!(det.player_hit);
    assert!(!dir.enemy(sp_a).expect("sp_a").is_alive());

    // Suicide Psycho B: armed, then headshotted/killed before detonation -> drops live grenade!
    let sp_b = spawn_scripted(
        &mut dir,
        "suicide_psycho_b",
        [300.0, 500.0, 0.0],
        180.0,
        WorldEnemyKind::PsychoMelee,
        "Suicide Psycho",
    );
    let _ = dir.step([0.0, 500.0, 0.0], 0.1);
    assert!(dir.enemy(sp_b).expect("sp_b").is_suicide_fuse_armed());
    let kill = dir
        .apply_damage_with_impact(sp_b, 9999.0, None, EnemyHitImpactKind::CriticalHit)
        .expect("killed sp_b");
    assert!(kill.killed);
    assert_eq!(dir.dropped_live_grenades().len(), 1);

    // Move player safely out of blast radius (240 uu) and wait for dropped grenade to blow.
    let mut dropped_det = None;
    for _ in 0..30 {
        let rep = dir.step([0.0, 1500.0, 0.0], 0.1);
        if let Some(ev) = rep.suicide_detonations.first().copied() {
            dropped_det = Some(ev);
            break;
        }
    }
    let dd = dropped_det.expect("dropped live grenade detonated");
    assert!(dd.from_dropped_grenade);
    assert!(!dd.player_hit);
    assert!(dir.dropped_live_grenades().is_empty());
    assert!(SUICIDE_PSYCHO_FUSE_SEC > 1.0);
}

#[test]
fn w16_bullymong_boulder_telegraph_interrupt_and_leap_bounds() {
    assert!((BULLYMONG_BOULDER_TELEGRAPH_SEC - 0.65).abs() < 1e-4);

    let mut dir = WorldEncounterDirector::new(Vec::new(), 1603);
    // Position Adult Bullymong at 750 uu (inside boulder range, outside adult leap_min 1024 uu).
    let bm = spawn_scripted(
        &mut dir,
        "bm_adult_01",
        [750.0, 0.0, 0.0],
        180.0,
        WorldEnemyKind::BullymongAdult,
        "Bullymong",
    );
    let mut saw_telegraph = false;
    for _ in 0..20 {
        let rep = dir.step([0.0, 0.0, 0.0], 0.05);
        if rep
            .boss_telegraphs
            .iter()
            .any(|t| t.attacker_id == bm && t.kind == BossTelegraphKind::BullymongBoulder)
        {
            saw_telegraph = true;
            break;
        }
    }
    assert!(saw_telegraph, "expected Bullymong boulder telegraph event");
    assert!(matches!(
        dir.enemy(bm).expect("bm").combat_action,
        EnemyCombatAction::ThrowRock {
            released: false,
            ..
        }
    ));

    // Crit stagger during telegraph cancels the boulder throw before release!
    assert!(dir.apply_stagger(bm, 0.75));
    assert!(dir.enemy(bm).expect("bm").is_staggered());
    let mut released_after_stagger = false;
    for _ in 0..10 {
        let rep = dir.step([0.0, 0.0, 0.0], 0.05);
        if rep.projectiles.iter().any(|p| p.attacker_id == bm) {
            released_after_stagger = true;
        }
    }
    assert!(
        !released_after_stagger,
        "staggered Bullymong must not release interrupted boulder"
    );

    // Leap pounce cooldown & initiation bounds on Monglet.
    let mong = spawn_scripted(
        &mut dir,
        "bm_monglet_01",
        [1200.0, 400.0, 0.0],
        180.0,
        WorldEnemyKind::BullymongMonglet,
        "Bullymong Monglet",
    );
    assert!(dir.trigger_leap(mong, [400.0, 400.0, 0.0]));
    assert!(dir.enemy(mong).expect("mong").is_leaping());
    assert!(!dir.trigger_leap(mong, [400.0, 400.0, 0.0]));
}

#[test]
fn w16_badass_modifier_elemental_resistance_and_safety() {
    // Scale factor clamped strictly to 1.25..=1.40 including NaN/Inf.
    let low = BadassModifier::standard().with_scale(0.5);
    assert!((low.scale_factor - BADASS_SCALE_MIN).abs() < 1e-5);
    let high = BadassModifier::standard().with_scale(3.0);
    assert!((high.scale_factor - BADASS_SCALE_MAX).abs() < 1e-5);
    let nan = BadassModifier::standard().with_scale(f32::NAN);
    assert!(nan.scale_factor >= BADASS_SCALE_MIN && nan.scale_factor <= BADASS_SCALE_MAX);

    let mut dir = WorldEncounterDirector::new(Vec::new(), 1604);
    let eid = spawn_scripted(
        &mut dir,
        "marauder_base_01",
        [0.0, 0.0, 0.0],
        0.0,
        WorldEnemyKind::MarauderRanged,
        "Marauder",
    );
    let base_hp = dir.enemy(eid).expect("e").max_hp;
    let base_xp = dir.enemy(eid).expect("e").xp_reward();
    let base_drops = dir.enemy(eid).expect("e").effective_loot_drop_count();

    let mod_fire = BadassModifier::elemental(ElementalDotKind::Fire).with_scale(1.36);
    assert!(dir.apply_badass_modifier(eid, mod_fire));

    let e = dir.enemy(eid).expect("badass");
    assert!((e.effective_scale_factor() - 1.36).abs() < 1e-5);
    assert!(e.max_hp > base_hp * 2.5);
    assert!(e.xp_reward() > base_xp * 3);
    assert!(e.effective_loot_drop_count() > base_drops);
    assert_eq!(e.effective_attack_element(), Some(ElementalDotKind::Fire));

    // Fire aura grants 75% resistance to incoming Fire while Shock hits unresisted.
    let fire_res = mod_fire.incoming_element_mult(Some(ElementalDotKind::Fire));
    let shock_res = mod_fire.incoming_element_mult(Some(ElementalDotKind::Shock));
    assert!((fire_res - 0.25).abs() < 1e-5);
    assert!((shock_res - 1.0).abs() < 1e-5);

    // Strip shield first to compare HP elemental resistance directly.
    let shield_hp = dir.enemy(eid).expect("badass").shield;
    let _ = dir.apply_damage(eid, shield_hp + 1.0, Some(ElementalDotKind::Shock));
    let fire_hit = dir
        .apply_damage(eid, 100.0, Some(ElementalDotKind::Fire))
        .expect("fire hit");
    let shock_hit = dir
        .apply_damage(eid, 100.0, Some(ElementalDotKind::Shock))
        .expect("shock hit");
    assert!(fire_hit.health_damage < shock_hit.health_damage);

    // Blueprint inference helper detects Badass + element.
    let bp = EnemyBlueprint {
        balance_path: "GD_Bandit.AIPawnBalance_Badass_Shock_Marauder".to_string(),
        ai_class_path: None,
        ai_def_path: None,
        den_def_path: None,
        display_name: Some("Badass Shock Marauder".to_string()),
        health_multiplier: None,
        base_health: None,
        shield_capacity: None,
        non_weapon_damage_multiplier: None,
        move_speed_uu: None,
        collision_cylinder_uu: None,
        aggro_radius_uu: None,
        min_engagement_time_sec: None,
        min_provoked_time_sec: None,
        xp_reward: None,
        is_champion: true,
        behavior_hooks: Default::default(),
    };
    let inferred = bp.infer_badass_modifier().expect("inferred shock badass");
    assert_eq!(inferred.elemental_aura, Some(ElementalDotKind::Shock));

    // NaN / Inf / zero-dt safety checks.
    let _ = dir.step([0.0, 0.0, 0.0], 0.0);
    let _ = dir.step([0.0, 0.0, 0.0], f32::NAN);
    let _ = dir.step([0.0, 0.0, 0.0], f32::INFINITY);
    let _ = dir.apply_damage_from_origin_with_zone(
        eid,
        f32::NAN,
        None,
        EnemyHitImpactKind::BodyHit,
        [100.0, 0.0, 0.0],
        false,
        EnemyShieldHitZone::Body,
    );

    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<BadassModifier>();
    assert_send_sync::<EnemyShieldHitZone>();
    assert_send_sync::<FirstHourEnemySubtype>();
}
