//! Wave 33 synthetic E2E tests: Bad Maw (`Ice_P` Bloodshot Ramparts Gatekeeper) & Merry Midgets
//! encounter, Nomad/Bandit frontal riot-shield deflection vs flank/head/feet/explosive/Phaselock
//! stagger break, bounded ricochet event overflow telemetry, `CombatBarkCoordinator` Wwise routing &
//! swarm cooldown/priority throttling, single-call `drain_live_combat_juice_frame()` bundling, and
//! `NaN`/`Inf`/extreme-`dt` resilience across all First-Hour enemy archetypes.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Clean-room synthetic fixtures only (`AGENTS.md` Rule 9). All host AI tunings remain `UNVERIFIED`.

use ow_host::ai::{
    BAD_MAW_SHIELD_CONE_COS, BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC, BAD_MAW_SHIELD_RICOCHET_SFX,
    BAD_MAW_SHIELD_RICOCHET_SFX_COOLDOWN_SEC, BAD_MAW_SHIELD_STAGGER_ACCUM_THRESHOLD_FRAC,
    BOSS_BARK_MAX_DISTANCE_UU, CombatBarkCoordinator, DEFAULT_PHASELOCK_HOVER_LIFT_UU,
    EnemyBarkPriority, EnemyBarkVoiceProfile, EnemyCombatBarkKind, EnemyHitImpactKind,
    EnemyShieldHitZone, FirstHourEnemySubtype, MAX_PENDING_BARKS, MAX_PENDING_SHIELD_BLOCKS,
    NOMAD_SHIELD_EXPOSE_WINDOW_SEC, NOMAD_SHIELD_RICOCHET_SFX, STANDARD_BARK_MAX_DISTANCE_UU,
    ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind, bad_maw_gatekeeper_encounter_spec,
    bad_maw_riot_shield_blocks_hit, frontal_shield_blocks_hit, frontal_shield_cone_cos,
    wwise_route_for_bark,
};

fn spawn_bad_maw(dir: &mut WorldEncounterDirector, id: &str, hp: f32) -> u64 {
    dir.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: id.to_string(),
            level_name: "Ice_P".to_string(),
            location: [0.0, 0.0, 0.0],
            yaw_deg: 0.0,
            archetype: WorldEnemyKind::MarauderRanged,
            level: 10,
            max_hp_override: Some(hp),
            max_shield_override: Some(0.0),
            display_name_override: Some("Bad Maw".to_string()),
            boss_id: Some("bad_maw".to_string()),
            encounter_tag: Some("bad_maw_gatekeeper".to_string()),
            blueprint: None,
        },
        None,
    )
    .expect("spawn bad maw")
}

fn spawn_nomad_shield(dir: &mut WorldEncounterDirector, id: &str, hp: f32) -> u64 {
    dir.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: id.to_string(),
            level_name: "Ice_P".to_string(),
            location: [0.0, 0.0, 0.0],
            yaw_deg: 0.0,
            archetype: WorldEnemyKind::MarauderRanged,
            level: 10,
            max_hp_override: Some(hp),
            max_shield_override: Some(0.0),
            display_name_override: Some("Nomad Shield Bearer".to_string()),
            boss_id: None,
            encounter_tag: Some("ramparts_guard".to_string()),
            blueprint: None,
        },
        None,
    )
    .expect("spawn nomad shield bearer")
}

#[test]
fn bad_maw_gatekeeper_encounter_spawns_boss_merry_midgets_and_reinforcements() {
    let mut dir = WorldEncounterDirector::new(vec![], 33001).with_bark_cooldowns(0.0, 0.0);
    let spec = bad_maw_gatekeeper_encounter_spec([1200.0, -400.0, 50.0], 11);
    let initial_ids = dir.register_multi_wave_encounter(spec, None);
    assert_eq!(initial_ids.len(), 4, "Bad Maw + 3 Merry Midgets in initial wave");

    let (wave_num, total_waves, alive) = dir
        .multi_wave_status("bad_maw_gatekeeper")
        .expect("bad maw encounter status");
    assert_eq!((wave_num, total_waves, alive), (1, 2, 4));

    let bad_maw_id = initial_ids
        .iter()
        .copied()
        .find(|&id| dir.enemy(id).is_some_and(|e| e.subtype == FirstHourEnemySubtype::BadMaw))
        .expect("Bad Maw subtype present");
    let bad_maw = dir.enemy(bad_maw_id).expect("bad maw instance");
    assert!(bad_maw.is_boss, "Bad Maw must be promoted to boss");
    assert!(bad_maw.has_frontal_shield(), "Bad Maw must carry a frontal shield");
    assert_eq!(bad_maw.voice_profile(), EnemyBarkVoiceProfile::BossBadMaw);

    let midget_ids: Vec<u64> = initial_ids
        .iter()
        .copied()
        .filter(|&id| {
            dir.enemy(id)
                .is_some_and(|e| e.subtype == FirstHourEnemySubtype::BanditMidget)
        })
        .collect();
    assert_eq!(midget_ids.len(), 3, "three initial Merry Midgets must flank Bad Maw");

    // Kill two Merry Midgets to drop alive count to 2 -> triggers reinforcement wave of 2 more midgets.
    for &mid in &midget_ids[..2] {
        let out = dir
            .apply_damage(mid, 10_000.0, None)
            .expect("fatal midget damage");
        assert!(out.killed);
    }
    let step_report = dir.step([1600.0, -400.0, 50.0], 0.60);
    assert_eq!(
        step_report.wave_pacing_events.len(),
        1,
        "reinforcement wave should spawn once alive <= 2"
    );
    assert_eq!(step_report.wave_pacing_events[0].wave_index, 2);
    assert_eq!(step_report.wave_pacing_events[0].spawned_entity_ids.len(), 2);

    let (wave_after, _, alive_after) = dir
        .multi_wave_status("bad_maw_gatekeeper")
        .expect("status after reinforcement");
    assert_eq!((wave_after, alive_after), (2, 4));

    // Push Bad Maw below 50% HP from behind (bypassing frontal shield & accounting for any shield) -> enraged phase shift bark.
    let bm = dir.enemy(bad_maw_id).expect("bm");
    let yaw_rad = f64::from(bm.yaw_deg) * (std::f64::consts::PI / 180.0);
    let rear_origin = [
        bm.location[0] - ow_core::num::cos_f64(yaw_rad) * 400.0,
        bm.location[1] - ow_core::num::sin_f64(yaw_rad) * 400.0,
        bm.location[2],
    ];
    let dmg_past_half = bm.shield + bm.max_hp * 0.55;
    let out = dir
        .apply_damage_from_origin(
            bad_maw_id,
            dmg_past_half,
            None,
            EnemyHitImpactKind::BodyHit,
            rear_origin,
            false,
        )
        .expect("rear flank hit");
    assert!(out.health_damage > 0.0);
    assert!(
        dir.enemy(bad_maw_id).expect("bm").enraged,
        "Bad Maw must enter enraged phase below 50% HP"
    );
    let juice = dir.drain_live_combat_juice_frame();
    assert!(
        juice.barks.iter().any(|b| {
            b.event.speaker_id == bad_maw_id
                && b.event.kind == EnemyCombatBarkKind::BossPhaseShift
                && b.wwise.wwise_bus == "bus_vo_boss"
                && b.wwise.cue_id == "bark.boss_bad_maw.boss_phase_shift"
        }),
        "expected Bad Maw BossPhaseShift bark routed to boss Wwise bus; got {:?}",
        juice.barks
    );
}

#[test]
fn riot_shield_front_arc_vs_exposed_zones_explosive_break_flinch_and_phaselock() {
    let mut dir = WorldEncounterDirector::new(vec![], 33002);
    let bm_id = spawn_bad_maw(&mut dir, "bad_maw_shield_test", 1_000.0);
    let nomad_id = spawn_nomad_shield(&mut dir, "nomad_shield_test", 500.0);

    // Move Nomad aside so tests target each enemy independently.
    assert_eq!(frontal_shield_cone_cos(FirstHourEnemySubtype::BadMaw), BAD_MAW_SHIELD_CONE_COS);

    // Facing +X (yaw = 0): frontal body hit is deflected.
    let front = [400.0, 0.0, 0.0];
    let back = [-400.0, 0.0, 0.0];
    let flank = [0.0, 400.0, 0.0];
    let blocked = dir
        .apply_damage_from_origin_with_zone(
            bm_id,
            80.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front,
            false,
            EnemyShieldHitZone::Body,
        )
        .expect("blocked hit");
    assert_eq!(blocked.total_damage, 0.0);

    // Head & feet crit/exposed zones bypass frontal shield cleanly.
    let head_hit = dir
        .apply_damage_from_origin_with_zone(
            bm_id,
            40.0,
            None,
            EnemyHitImpactKind::CriticalHit,
            front,
            false,
            EnemyShieldHitZone::Head,
        )
        .expect("head bypass");
    assert!(head_hit.health_damage > 0.0);

    let feet_hit = dir
        .apply_damage_from_origin_with_zone(
            nomad_id,
            20.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front,
            false,
            EnemyShieldHitZone::Feet,
        )
        .expect("feet bypass");
    assert!(feet_hit.health_damage > 0.0);

    // Flank and rear hits bypass shield cleanly.
    let flank_hit = dir
        .apply_damage_from_origin(
            bm_id,
            20.0,
            None,
            EnemyHitImpactKind::BodyHit,
            flank,
            false,
        )
        .expect("flank bypass");
    assert!(flank_hit.health_damage > 0.0);
    let back_hit = dir
        .apply_damage_from_origin(
            nomad_id,
            20.0,
            None,
            EnemyHitImpactKind::BodyHit,
            back,
            false,
        )
        .expect("rear bypass");
    assert!(back_hit.health_damage > 0.0);

    // Sustained stagger accumulation opens Bad Maw's shield expose window and keeps both helpers consistent.
    let accum_dmg = 1_000.0 * BAD_MAW_SHIELD_STAGGER_ACCUM_THRESHOLD_FRAC + 10.0;
    let _ = dir.apply_damage_from_origin(
        bm_id,
        accum_dmg,
        None,
        EnemyHitImpactKind::BodyHit,
        flank,
        false,
    );
    let bm = dir.enemy(bm_id).expect("bm");
    assert!(bm.is_shield_exposed(), "sustained damage must expose Bad Maw shield");
    assert!(
        bad_maw_riot_shield_blocks_hit(bm, front, false).is_none(),
        "bad_maw_riot_shield_blocks_hit must match frontal_shield_blocks_hit during expose window"
    );
    assert!(
        frontal_shield_blocks_hit(bm, front, false, EnemyShieldHitZone::Body).is_none(),
        "frontal shield must stay open during expose window"
    );

    // Wait out expose window so shield raises again, then verify ExplosiveHeavy grenade breaks it immediately.
    let _ = dir.step([2_000.0, 0.0, 0.0], BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC + 0.30);
    let bm = dir.enemy(bm_id).expect("bm after recovery");
    assert!(!bm.is_shield_exposed());
    assert!(bad_maw_riot_shield_blocks_hit(bm, front, false).is_some());

    // Direct grenade splash (`is_splash == true`, `ExplosiveHeavy`) deals damage and breaks shield open!
    let exp_hit = dir
        .apply_damage_from_origin(
            bm_id,
            180.0,
            None,
            EnemyHitImpactKind::ExplosiveHeavy,
            front,
            true,
        )
        .expect("explosive splash hit");
    assert!(exp_hit.health_damage > 0.0);
    assert!(
        dir.enemy(bm_id).expect("bm after explosive").is_shield_exposed(),
        "explosive/grenade hit must break Bad Maw's frontal shield open"
    );

    // Wait out expose window and verify trigger_hit_flinch also opens Nomad shield expose window.
    let _ = dir.step([2_000.0, 0.0, 0.0], NOMAD_SHIELD_EXPOSE_WINDOW_SEC + 0.30);
    assert!(!dir.enemy(nomad_id).expect("nomad").is_shield_exposed());
    assert!(dir.trigger_hit_flinch(nomad_id, [-1.0, 0.0], 150.0, 0.35));
    assert!(
        dir.enemy(nomad_id).expect("nomad after flinch").is_shield_exposed(),
        "trigger_hit_flinch must expose Nomad frontal shield"
    );

    // Phaselock drops Bad Maw's frontal shield immediately while lifted.
    let _ = dir.step([2_000.0, 0.0, 0.0], BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC + 0.30);
    assert!(dir.apply_phaselock(bm_id, 2.5, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    let pl_hit = dir
        .apply_damage_from_origin(
            bm_id,
            50.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front,
            false,
        )
        .expect("phaselocked hit");
    assert!(pl_hit.health_damage > 0.0, "Phaselock must bypass Bad Maw's riot shield");
}

#[test]
fn bounded_ricochet_drain_and_live_combat_juice_frame_bundle() {
    let mut dir = WorldEncounterDirector::new(vec![], 33003);
    let bm_id = spawn_bad_maw(&mut dir, "bad_maw_overflow", 1_000.0);
    let nomad_id = spawn_nomad_shield(&mut dir, "nomad_overflow", 500.0);
    let front = [500.0, 0.0, 0.0];

    // Flood 50 frontal blocked hits across Bad Maw + Nomad -> strictly bounded to MAX_PENDING_SHIELD_BLOCKS.
    for i in 0..50usize {
        let target = if i % 2 == 0 { bm_id } else { nomad_id };
        let out = dir
            .apply_damage_from_origin(
                target,
                25.0,
                None,
                EnemyHitImpactKind::BodyHit,
                front,
                false,
            )
            .expect("deflected hit");
        assert_eq!(out.total_damage, 0.0);
    }

    assert_eq!(dir.pending_shield_blocks().len(), MAX_PENDING_SHIELD_BLOCKS);
    assert_eq!(
        dir.dropped_shield_block_count(),
        (50 - MAX_PENDING_SHIELD_BLOCKS) as u64
    );

    // Emit one throttled bark so the single-call frame bundle carries barks + shield blocks + SFX.
    assert!(dir.emit_combat_bark_for_enemy(bm_id, EnemyCombatBarkKind::AggroSpotted));

    let frame = dir.drain_live_combat_juice_frame();
    assert!(!frame.is_empty());
    assert_eq!(frame.shield_blocks.len(), MAX_PENDING_SHIELD_BLOCKS);
    assert_eq!(frame.dropped_shield_blocks, (50 - MAX_PENDING_SHIELD_BLOCKS) as u64);
    assert!(frame.shield_blocks.iter().any(|sb| {
        sb.is_boss_shield
            && sb.suggested_sfx_event == BAD_MAW_SHIELD_RICOCHET_SFX
            && sb.max_audible_distance_uu >= 3_000.0
    }));
    assert!(frame.shield_blocks.iter().any(|sb| {
        !sb.is_boss_shield
            && sb.suggested_sfx_event == NOMAD_SHIELD_RICOCHET_SFX
            && sb.max_audible_distance_uu == 2_600.0
    }));
    assert_eq!(frame.barks.len(), 1);
    assert_eq!(frame.barks[0].wwise.wwise_bus, "bus_vo_boss");
    assert_eq!(frame.barks[0].wwise.max_audible_distance_uu, BOSS_BARK_MAX_DISTANCE_UU);
    assert!(
        frame
            .sfx_events
            .iter()
            .any(|s| s.event_name == BAD_MAW_SHIELD_RICOCHET_SFX || s.event_name == NOMAD_SHIELD_RICOCHET_SFX),
        "expected throttled ricochet SFX event in frame bundle"
    );

    // Second drain immediately returns an empty bundle and resets overflow telemetry.
    assert!(dir.drain_live_combat_juice_frame().is_empty());
    assert_eq!(dir.dropped_shield_block_count(), 0);

    // After cooldown expires, another deflected hit emits fresh ricochet SFX.
    let _ = dir.step([2_000.0, 0.0, 0.0], BAD_MAW_SHIELD_RICOCHET_SFX_COOLDOWN_SEC + 0.05);
    let _ = dir.apply_damage_from_origin(
        bm_id,
        10.0,
        None,
        EnemyHitImpactKind::BodyHit,
        front,
        false,
    );
    let frame2 = dir.drain_live_combat_juice_frame();
    assert_eq!(frame2.shield_blocks.len(), 1);
    assert_eq!(frame2.sfx_events.len(), 1);
}

#[test]
fn bark_coordinator_swarm_throttling_priority_eviction_and_finite_position_guard() {
    let mut dir = WorldEncounterDirector::new(vec![], 33004);
    let mut ids = Vec::new();
    for i in 0..48u32 {
        let id = dir
            .spawn_scripted_enemy(
                ScriptedEnemySpawn {
                    scripted_id: format!("swarm_psycho_{i}"),
                    level_name: "Ice_P".to_string(),
                    location: [i as f64 * 40.0, 0.0, 0.0],
                    yaw_deg: 0.0,
                    archetype: WorldEnemyKind::PsychoMelee,
                    level: 5,
                    max_hp_override: Some(100.0),
                    max_shield_override: Some(0.0),
                    display_name_override: Some("Bandit Psycho".to_string()),
                    boss_id: None,
                    encounter_tag: None,
                    blueprint: None,
                },
                None,
            )
            .expect("spawn swarm psycho");
        ids.push(id);
    }

    let mut coord = CombatBarkCoordinator::new();
    // Standard swarm storm under default cooldowns: exactly 1 accepted, 47 throttled.
    let mut accepted = 0usize;
    for &id in &ids {
        let e = dir.enemy(id).expect("enemy");
        if coord.try_emit(e, EnemyCombatBarkKind::TakingFire, false) {
            accepted += 1;
        }
    }
    assert_eq!(accepted, 1, "global squad cooldown must suppress overlapping standard chatter");
    assert_eq!(coord.dropped_by_cooldown_count(), 47);

    // Zero cooldown fill to test MAX_PENDING_BARKS priority eviction under saturation.
    let mut sat = CombatBarkCoordinator::new();
    assert!(sat.set_cooldowns(0.0, 0.0));
    for i in 0..MAX_PENDING_BARKS {
        let e = dir.enemy(ids[i]).expect("enemy");
        assert!(sat.try_emit(e, EnemyCombatBarkKind::TakingFire, false));
    }
    // Same-priority ambient bark drops cleanly when full.
    assert!(!sat.try_emit(
        dir.enemy(ids[32]).expect("enemy"),
        EnemyCombatBarkKind::Reloading,
        false
    ));
    assert_eq!(sat.dropped_by_queue_cap_count(), 1);

    // Higher-priority Urgent grenade warning & BossPhaseShift evict lowest-priority ambient barks.
    assert!(sat.try_emit(
        dir.enemy(ids[33]).expect("enemy"),
        EnemyCombatBarkKind::ThrowingGrenade,
        false
    ));
    assert!(sat.try_emit(
        dir.enemy(ids[34]).expect("enemy"),
        EnemyCombatBarkKind::BossPhaseShift,
        false
    ));
    assert_eq!(sat.pending().len(), MAX_PENDING_BARKS);
    assert_eq!(sat.evicted_for_priority_count(), 2);
    assert!(sat.pending().iter().any(|b| b.priority == EnemyBarkPriority::Boss));
    assert!(sat.pending().iter().any(|b| b.priority == EnemyBarkPriority::Urgent));

    // Huge finite f64 coordinates that overflow f32 must be rejected cleanly before enqueueing.
    let mut huge_enemy = dir.enemy(ids[0]).expect("enemy").clone();
    huge_enemy.location = [1.0e300, 0.0, 0.0];
    assert!(!sat.try_emit(&huge_enemy, EnemyCombatBarkKind::DeathCry, true));

    // Dead enemy without allow_on_death_frame never emits a bark.
    let dead_out = dir.apply_damage(ids[0], 500.0, None).expect("kill");
    assert!(dead_out.killed);
    assert!(!sat.try_emit(
        dir.enemy(ids[0]).expect("dead"),
        EnemyCombatBarkKind::AggroSpotted,
        false
    ));

    // Clean-room Wwise routing metadata check for non-boss voice.
    let route = wwise_route_for_bark(
        EnemyBarkVoiceProfile::BanditPsycho,
        EnemyCombatBarkKind::ThrowingGrenade,
        false,
    );
    assert_eq!(route.max_audible_distance_uu, STANDARD_BARK_MAX_DISTANCE_UU);
    assert_eq!(route.wwise_switch_group, "sw_enemy_bark_kind");
    assert_eq!(route.wwise_switch_state, "throwing_grenade");
    assert!(route.interrupt_lower_priority);
}

#[test]
fn nan_inf_and_extreme_dt_resilience_across_all_first_hour_archetypes() {
    let mut dir = WorldEncounterDirector::new(vec![], 33005);
    let specs: [(&str, WorldEnemyKind, &str, Option<&str>); 16] = [
        ("fh_psycho", WorldEnemyKind::PsychoMelee, "Bandit Psycho", None),
        ("fh_suicide", WorldEnemyKind::PsychoMelee, "Suicide Psycho", None),
        ("fh_marauder", WorldEnemyKind::MarauderRanged, "Bandit Marauder", None),
        ("fh_bruiser", WorldEnemyKind::MarauderRanged, "Bandit Bruiser", None),
        ("fh_midget", WorldEnemyKind::PsychoMelee, "Bandit Midget", None),
        ("fh_nomad_shd", WorldEnemyKind::MarauderRanged, "Nomad Shield Bearer", None),
        ("fh_monglet", WorldEnemyKind::BullymongMonglet, "Bullymong Monglet", None),
        ("fh_adult", WorldEnemyKind::BullymongAdult, "Bullymong Brute", None),
        ("fh_knuckle", WorldEnemyKind::BossKnuckleDragger, "Knuckle Dragger", Some("knuckle_dragger")),
        ("fh_boom", WorldEnemyKind::BossBoomBewm, "Boom", Some("boom_bewm")),
        ("fh_bewm", WorldEnemyKind::BossBoomBewm, "Bewm", Some("boom_bewm")),
        ("fh_flynt", WorldEnemyKind::BossCaptainFlynt, "Captain Flynt", Some("captain_flynt")),
        ("fh_bad_maw", WorldEnemyKind::MarauderRanged, "Bad Maw", Some("bad_maw")),
        ("fh_technical", WorldEnemyKind::MarauderRanged, "Bandit Technical", None),
        ("fh_skag", WorldEnemyKind::SkagPup, "Skag Pup", None),
        ("fh_loader", WorldEnemyKind::LoaderBot, "Loader Bot", None),
    ];

    let mut ids = Vec::new();
    for (idx, (sid, arch, name, bid)) in specs.into_iter().enumerate() {
        let id = dir
            .spawn_scripted_enemy(
                ScriptedEnemySpawn {
                    scripted_id: sid.to_string(),
                    level_name: "Ice_P".to_string(),
                    location: [idx as f64 * 120.0, 0.0, 0.0],
                    yaw_deg: if idx % 2 == 0 { 0.0 } else { f32::NAN },
                    archetype: arch,
                    level: 8,
                    max_hp_override: Some(300.0),
                    max_shield_override: Some(50.0),
                    display_name_override: Some(name.to_string()),
                    boss_id: bid.map(str::to_string),
                    encounter_tag: None,
                    blueprint: None,
                },
                None,
            )
            .expect("spawn archetype");
        ids.push(id);
    }

    // Feed non-finite & extreme inputs into every combat mutator.
    for &id in &ids {
        assert!(dir.apply_damage(id, f32::NAN, None).is_none());
        assert!(dir.apply_damage(id, f32::INFINITY, None).is_none());
        assert!(dir.apply_damage(id, -10.0, None).is_none());
        assert!(
            dir.apply_damage_from_origin(
                id,
                50.0,
                None,
                EnemyHitImpactKind::ExplosiveHeavy,
                [f64::NAN, 0.0, 0.0],
                false
            )
            .is_some()
        );
        assert!(!dir.apply_stagger(id, f32::NAN));
        assert!(!dir.apply_phaselock(id, f32::INFINITY, 100.0));
        assert!(!dir.apply_phaselock(id, 2.0, f64::NAN));
        assert!(!dir.apply_cryo_slow(id, f32::NAN, 2.0));
        assert!(!dir.set_enemy_leash_range(id, f64::NAN));
        assert!(!dir.apply_knockback_impulse(id, [f64::INFINITY, 0.0, 0.0]));
    }

    // Step with NaN, Inf, negative, zero, and extreme huge finite dt_sec.
    let _ = dir.step([f64::NAN, 0.0, 0.0], 0.016);
    let _ = dir.step([0.0, 0.0, 0.0], f32::NAN);
    let _ = dir.step([0.0, 0.0, 0.0], f32::INFINITY);
    let _ = dir.step([0.0, 0.0, 0.0], -1.0);
    let _ = dir.step([0.0, 0.0, 0.0], 0.0);
    let _ = dir.step([300.0, 0.0, 0.0], 10_000.0);
    let _ = dir.step([300.0, 0.0, 0.0], 0.05);

    for &id in &ids {
        let e = dir.enemy(id).expect("enemy present");
        assert!(e.location.iter().all(|c| c.is_finite()), "non-finite location on {}", e.display_name());
        assert!(e.yaw_deg.is_finite(), "non-finite yaw on {}", e.display_name());
        assert!(e.hp.is_finite() && e.max_hp.is_finite(), "non-finite HP on {}", e.display_name());
        assert!(e.shield.is_finite() && e.max_shield.is_finite(), "non-finite shield on {}", e.display_name());
        assert!(e.effective_move_speed_uu().is_finite(), "non-finite speed on {}", e.display_name());
        assert!(e.attack_damage().is_finite(), "non-finite damage on {}", e.display_name());
        assert!(e.hand_throw_origin().iter().all(|c| c.is_finite()), "non-finite throw origin on {}", e.display_name());
        assert!(e.eye_location().iter().all(|c| c.is_finite()), "non-finite eye on {}", e.display_name());
        assert!(e.anim_elapsed_sec.is_finite(), "non-finite anim clock on {}", e.display_name());
    }
    let frame = dir.drain_live_combat_juice_frame();
    assert!(frame.barks.len() <= MAX_PENDING_BARKS);
    assert!(frame.shield_blocks.len() <= MAX_PENDING_SHIELD_BLOCKS);
    assert!(frame.barks.iter().all(|b| b.event.position_uu.iter().all(|c| c.is_finite())));
}
