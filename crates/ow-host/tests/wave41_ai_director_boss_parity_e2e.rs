//! Wave 41 synthetic E2E tests: First-Hour AI director & boss choreography zero-softlock /
//! zero-panic hardening (`Knuckle Dragger`, `Boom & Bewm`, `Captain Flynt`, `Bad Maw`,
//! `Midgemong`, `Bandit Technical`, `Bullymong`, `Psycho`, `SuicidePsycho`, `Bandit Bruiser`,
//! `Nomad Shield Bearer`, and `Skag`), bark queue cap & speaker/kind deduplication under burst
//! load, bounded multi-wave encounter tracking, and `NaN`/`Inf`/negative/huge `dt` & position fuzzing.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Clean-room synthetic fixtures only (`AGENTS.md` Rule 9). All host AI timings, cooldowns,
//! thresholds, and phase durations remain `UNVERIFIED` against running `Borderlands2.exe`.

use ow_core::num::{cos_f64, sin_f64};
use ow_host::ai::{
    ActiveElementalDot, BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC, BAD_MAW_SHIELD_RICOCHET_SFX,
    BadassModifier, BoomDismountReason, CombatBarkCoordinator, DEFAULT_PHASELOCK_HOVER_LIFT_UU,
    ElementalDotKind, EnemyBarkPriority, EnemyCombatAction, EnemyCombatBarkKind,
    EnemyHitImpactKind, EnemyShieldHitZone, FLYNT_FLAME_CLOAK_COOLDOWN_SEC,
    FLYNT_FLAME_CLOAK_DURATION_SEC, FirstHourEnemySubtype, FlyntPhase,
    MAX_DROPPED_LIVE_GRENADES, MAX_PENDING_BARKS, MAX_PENDING_SHIELD_BLOCKS,
    MultiWaveEncounterSpec, ScriptedEnemySpawn, TECHNICAL_ROCKET_VOLLEY_COUNT,
    TECHNICAL_VULNERABLE_WINDOW_SEC, TechnicalRaiderPhase, WorldEncounterDirector,
    WorldEnemyKind, bad_maw_gatekeeper_encounter_spec, compute_melee_angular_slot,
    evaluate_stagger_trigger,
};

fn spawn_scripted(
    dir: &mut WorldEncounterDirector,
    id: &str,
    loc: [f64; 3],
    archetype: WorldEnemyKind,
    display_name: &str,
    boss_id: Option<&str>,
    encounter_tag: Option<&str>,
    hp: f32,
    shield: f32,
) -> u64 {
    dir.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: id.to_string(),
            level_name: "Ice_P".to_string(),
            location: loc,
            yaw_deg: 0.0,
            archetype,
            level: 9,
            max_hp_override: Some(hp),
            max_shield_override: Some(shield),
            display_name_override: Some(display_name.to_string()),
            boss_id: boss_id.map(str::to_string),
            encounter_tag: encounter_tag.map(str::to_string),
            blueprint: None,
        },
        None,
    )
    .unwrap_or_else(|| panic!("failed to spawn synthetic enemy {id}"))
}

fn next_fuzz_u64(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state
}

#[test]
fn knuckle_dragger_enrage_simultaneous_cc_and_clean_loot_completion() {
    let mut dir = WorldEncounterDirector::new(vec![], 41001).with_bark_cooldowns(0.0, 0.0);
    let kd_id = spawn_scripted(
        &mut dir,
        "knuckle_dragger_w41",
        [0.0, 0.0, 0.0],
        WorldEnemyKind::BossKnuckleDragger,
        "Knuckle Dragger",
        Some("knuckle_dragger"),
        Some("kd_arena"),
        1_200.0,
        0.0,
    );

    // Push Knuckle Dragger below 50% HP -> enrage triggers, injured_crawl stays false.
    let dmg_out = dir.apply_damage(kd_id, 650.0, None);
    assert!(dmg_out.is_some_and(|o| o.health_damage > 0.0 && !o.killed));
    let kd = dir.enemy(kd_id);
    assert!(kd.is_some_and(|e| e.enraged && !e.injured_crawl));

    // Apply simultaneous Phaselock + Cryo slow + attempted stagger (Phaselock must win cleanly).
    assert!(dir.apply_cryo_slow(kd_id, 0.55, 1.5));
    assert!(dir.apply_phaselock(kd_id, 0.6, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    assert!(!dir.apply_stagger(kd_id, 1.0));
    assert!(dir.is_phaselocked(kd_id));

    for _ in 0..20 {
        let _ = dir.step([650.0, 0.0, 0.0], 0.1);
    }
    let kd_after = dir.enemy(kd_id);
    assert!(kd_after.is_some_and(|e| {
        e.is_alive()
            && !e.is_phaselocked()
            && !e.is_staggered()
            && !e.is_cryo_slowed()
            && e.location.iter().all(|c| c.is_finite())
            && e.location[2].abs() <= 1.0
    }));

    // Fatal blow awards exactly one loot explosion and marks encounter defeated.
    let kill_out = dir.apply_damage(kd_id, 5_000.0, Some(ElementalDotKind::Fire));
    assert!(kill_out.is_some_and(|o| o.killed && o.loot.is_some()));
    assert!(dir.apply_damage(kd_id, 100.0, None).is_none());
    assert!(dir.is_encounter_defeated("kd_arena"));
}

#[test]
fn boom_and_bewm_both_defeat_orders_dismount_and_never_softlock() {
    // Order A: Defeat Bewm first -> Boom dismounts Big Bertha via BewmDefeated.
    {
        let mut dir = WorldEncounterDirector::new(vec![], 41002).with_bark_cooldowns(0.0, 0.0);
        let boom_id = spawn_scripted(
            &mut dir,
            "boom_order_a",
            [0.0, 0.0, 0.0],
            WorldEnemyKind::BossBoomBewm,
            "Boom",
            Some("boom_bewm"),
            Some("bb_a"),
            1_000.0,
            0.0,
        );
        let bewm_id = spawn_scripted(
            &mut dir,
            "bewm_order_a",
            [350.0, 120.0, 0.0],
            WorldEnemyKind::BossBoomBewm,
            "Bewm",
            Some("boom_bewm"),
            Some("bb_a"),
            800.0,
            0.0,
        );

        assert!(dir.enemy(boom_id).is_some_and(|e| e.is_boom_mounted()));
        assert!(dir.apply_phaselock(boom_id, 0.5, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
        let kill_bewm = dir.apply_damage(bewm_id, 5_000.0, None);
        assert!(kill_bewm.is_some_and(|o| o.killed));
        assert!(!dir.is_encounter_defeated("bb_a"));

        // Step until Phaselock expires: Boom must dismount even while transitioning out of Phaselock.
        for _ in 0..10 {
            let _ = dir.step([900.0, 0.0, 0.0], 0.1);
        }
        assert!(dir.enemy(boom_id).is_some_and(|e| {
            !e.is_boom_mounted()
                && e.subtype == FirstHourEnemySubtype::BoomOnFoot
                && e.boom_dismount_reason == Some(BoomDismountReason::BewmDefeated)
        }));
        assert!(dir.apply_damage(boom_id, 5_000.0, None).is_some_and(|o| o.killed));
        assert!(dir.is_encounter_defeated("bb_a"));
    }

    // Order B: Damage Boom below 60% HP first -> Boom dismounts via TurretHealthThreshold;
    // Bewm stays active until killed.
    {
        let mut dir = WorldEncounterDirector::new(vec![], 41003).with_bark_cooldowns(0.0, 0.0);
        let boom_id = spawn_scripted(
            &mut dir,
            "boom_order_b",
            [0.0, 0.0, 0.0],
            WorldEnemyKind::BossBoomBewm,
            "Boom",
            Some("boom_bewm"),
            Some("bb_b"),
            1_000.0,
            0.0,
        );
        let bewm_id = spawn_scripted(
            &mut dir,
            "bewm_order_b",
            [320.0, -140.0, 0.0],
            WorldEnemyKind::BossBoomBewm,
            "Bewm",
            Some("boom_bewm"),
            Some("bb_b"),
            800.0,
            0.0,
        );

        let _ = dir.apply_damage(boom_id, 450.0, None);
        assert!(dir.enemy(boom_id).is_some_and(|e| {
            !e.is_boom_mounted()
                && e.boom_dismount_reason == Some(BoomDismountReason::TurretHealthThreshold)
        }));
        assert!(dir.apply_damage(boom_id, 5_000.0, None).is_some_and(|o| o.killed));
        assert!(!dir.is_encounter_defeated("bb_b"));

        // Interrupt Bewm with Cryo + stagger during grenade windup; ensure clean completion.
        let _ = dir.step([700.0, 0.0, 0.0], 0.1);
        assert!(dir.apply_cryo_slow(bewm_id, 0.4, 1.0));
        let _ = dir.apply_stagger(bewm_id, 0.5);
        for _ in 0..10 {
            let _ = dir.step([700.0, 0.0, 0.0], 0.1);
        }
        assert!(dir.apply_damage(bewm_id, 5_000.0, None).is_some_and(|o| o.killed));
        assert!(dir.is_encounter_defeated("bb_b"));
    }
}

#[test]
fn captain_flynt_flame_cloak_recovers_from_normal_and_corrupted_timers() {
    let mut dir = WorldEncounterDirector::new(vec![], 41004).with_bark_cooldowns(0.0, 0.0);
    let flynt_id = spawn_scripted(
        &mut dir,
        "flynt_w41",
        [0.0, 0.0, 0.0],
        WorldEnemyKind::BossCaptainFlynt,
        "Captain Flynt",
        Some("captain_flynt"),
        Some("flynt_ship"),
        2_000.0,
        0.0,
    );

    assert!(dir.apply_elemental_dot(
        flynt_id,
        ActiveElementalDot {
            kind: ElementalDotKind::Fire,
            dps: 25.0,
            remaining_sec: 4.0,
        }
    ));
    assert!(dir.activate_flynt_flame_cloak(flynt_id));
    assert!(dir.enemy(flynt_id).is_some_and(|e| {
        e.is_flynt_flame_cloak_active() && e.active_dots.is_empty()
    }));

    // Fire damage must be 0 during active Flame Cloak, while Cryo/Phaselock do not break recovery.
    let fire_hit = dir.apply_damage(flynt_id, 200.0, Some(ElementalDotKind::Fire));
    assert!(fire_hit.is_some_and(|o| o.total_damage == 0.0));
    assert!(dir.apply_cryo_slow(flynt_id, 0.5, 1.0));
    assert!(dir.apply_phaselock(flynt_id, 0.8, DEFAULT_PHASELOCK_HOVER_LIFT_UU));

    // Step past cloak duration -> must transition to FlameCloakCooldownVulnerable.
    let cloak_steps = ((FLYNT_FLAME_CLOAK_DURATION_SEC + 0.5) / 0.25) as usize + 2;
    for _ in 0..cloak_steps {
        let _ = dir.step([500.0, 0.0, 0.0], 0.25);
    }
    assert!(dir.enemy(flynt_id).is_some_and(|e| {
        !e.is_flynt_flame_cloak_active()
            && e.flynt_state
                .is_some_and(|fs| fs.phase == FlyntPhase::FlameCloakCooldownVulnerable)
    }));

    // Step across cooldown window: Flynt exits FlameCloakCooldownVulnerable cleanly back into
    // active combat (and may legitimately cycle into a fresh cloak once engaged >= 4s).
    let cd_steps = ((FLYNT_FLAME_CLOAK_COOLDOWN_SEC + 0.5) / 0.25) as usize + 2;
    let mut saw_normal_or_next_cloak = false;
    let prev_transitions = dir
        .enemy(flynt_id)
        .and_then(|e| e.flynt_state.map(|fs| fs.phase_transition_count))
        .unwrap_or(0);
    for _ in 0..cd_steps {
        let _ = dir.step([500.0, 0.0, 0.0], 0.25);
        if dir.enemy(flynt_id).is_some_and(|e| {
            e.flynt_state.is_some_and(|fs| {
                fs.phase == FlyntPhase::NormalCombat || fs.phase_transition_count > prev_transitions
            })
        }) {
            saw_normal_or_next_cloak = true;
            break;
        }
    }
    assert!(saw_normal_or_next_cloak, "Flynt must exit FlameCloakCooldownVulnerable");

    // Verify anti-invincibility recovery under extreme dt: timers must cap/decay cleanly
    // and never leave Flynt stuck with non-finite timers or permanent fire immunity.
    if !dir
        .enemy(flynt_id)
        .is_some_and(|e| e.is_flynt_flame_cloak_active())
    {
        assert!(dir.activate_flynt_flame_cloak(flynt_id));
    }
    let mut left_cloak_under_huge_dt = false;
    for _ in 0..4 {
        let _ = dir.step([500.0, 0.0, 0.0], 1.0e6);
        if dir.enemy(flynt_id).is_some_and(|e| !e.is_flynt_flame_cloak_active()) {
            left_cloak_under_huge_dt = true;
            break;
        }
    }
    assert!(left_cloak_under_huge_dt, "huge dt must advance and exit Flame Cloak");
    let f = dir.enemy(flynt_id);
    assert!(f.is_some_and(|e| {
        e.flynt_state.is_some_and(|fs| {
            fs.cloak_remaining_sec.is_finite()
                && fs.cloak_cooldown_sec.is_finite()
                && fs.aura_tick_accum_sec.is_finite()
                && fs.charge_shockwave_cooldown_sec.is_finite()
        })
    }));
}

#[test]
fn bad_maw_and_nomad_shield_expose_and_bypass_without_permanent_invincibility() {
    let mut dir = WorldEncounterDirector::new(vec![], 41005).with_bark_cooldowns(0.0, 0.0);
    let spec = bad_maw_gatekeeper_encounter_spec([0.0, 0.0, 0.0], 10);
    let initial = dir.register_multi_wave_encounter(spec, None);
    let bm_id = initial
        .iter()
        .copied()
        .find(|&id| dir.enemy(id).is_some_and(|e| e.subtype == FirstHourEnemySubtype::BadMaw))
        .unwrap_or(0);
    assert_ne!(bm_id, 0);

    let nomad_id = spawn_scripted(
        &mut dir,
        "nomad_w41",
        [0.0, 300.0, 0.0],
        WorldEnemyKind::MarauderRanged,
        "Nomad Shield Bearer",
        None,
        Some("nomad_guard"),
        600.0,
        0.0,
    );

    let (bm_loc, bm_yaw_rad) = dir
        .enemy(bm_id)
        .map(|e| (e.location, f64::from(e.yaw_deg) * (std::f64::consts::PI / 180.0)))
        .unwrap_or(([0.0; 3], 0.0));
    let front_bm = [
        bm_loc[0] + cos_f64(bm_yaw_rad) * 400.0,
        bm_loc[1] + sin_f64(bm_yaw_rad) * 400.0,
        bm_loc[2],
    ];
    let rear_bm = [
        bm_loc[0] - cos_f64(bm_yaw_rad) * 400.0,
        bm_loc[1] - sin_f64(bm_yaw_rad) * 400.0,
        bm_loc[2],
    ];

    // Frontal body hit is deflected; head, feet, splash, and rear flank all bypass cleanly
    // (Bad Maw spawns with energy shield capacity, so check total_damage > 0.0 for bypass hits).
    let blocked = dir.apply_damage_from_origin_with_zone(
        bm_id,
        80.0,
        None,
        EnemyHitImpactKind::BodyHit,
        front_bm,
        false,
        EnemyShieldHitZone::Body,
    );
    assert!(blocked.is_some_and(|o| o.total_damage == 0.0));
    assert!(dir
        .apply_damage_from_origin_with_zone(
            bm_id,
            80.0,
            None,
            EnemyHitImpactKind::CriticalHit,
            front_bm,
            false,
            EnemyShieldHitZone::Head,
        )
        .is_some_and(|o| o.total_damage > 0.0));
    assert!(dir
        .apply_damage_from_origin_with_zone(
            bm_id,
            60.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front_bm,
            false,
            EnemyShieldHitZone::Feet,
        )
        .is_some_and(|o| o.total_damage > 0.0));
    assert!(dir
        .apply_damage_from_origin_with_zone(
            bm_id,
            90.0,
            None,
            EnemyHitImpactKind::ExplosiveHeavy,
            front_bm,
            true,
            EnemyShieldHitZone::Body,
        )
        .is_some_and(|o| o.total_damage > 0.0));
    assert!(dir
        .apply_damage_from_origin(
            bm_id,
            90.0,
            None,
            EnemyHitImpactKind::BodyHit,
            rear_bm,
            false,
        )
        .is_some_and(|o| o.total_damage > 0.0));

    // Nomad frontal block + stagger expose window + clean recovery back to guarded state.
    let front_nomad = [400.0, 300.0, 0.0];
    assert!(dir
        .apply_damage_from_origin(
            nomad_id,
            50.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front_nomad,
            false,
        )
        .is_some_and(|o| o.total_damage == 0.0));
    assert!(dir.apply_stagger(nomad_id, 0.6));
    assert!(dir
        .apply_damage_from_origin(
            nomad_id,
            50.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front_nomad,
            false,
        )
        .is_some_and(|o| o.health_damage > 0.0));

    // Step past shield expose window -> shield recovers and never stays stuck open or closed forever.
    let wait_steps = ((BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC + 1.0) / 0.25) as usize + 2;
    for _ in 0..wait_steps {
        let _ = dir.step([1_200.0, 0.0, 0.0], 0.25);
    }
    assert!(dir.enemy(nomad_id).is_some_and(|e| {
        e.is_alive() && !e.is_shield_exposed() && e.shield_expose_remaining_sec.is_finite()
    }));

    // Recompute Bad Maw's current frontal arc after combat steps turned him toward the player.
    let (bm_loc_now, bm_yaw_now) = dir
        .enemy(bm_id)
        .map(|e| (e.location, f64::from(e.yaw_deg) * (std::f64::consts::PI / 180.0)))
        .unwrap_or(([0.0; 3], 0.0));
    let front_bm_now = [
        bm_loc_now[0] + cos_f64(bm_yaw_now) * 400.0,
        bm_loc_now[1] + sin_f64(bm_yaw_now) * 400.0,
        bm_loc_now[2],
    ];
    // Verify shield block queue stays strictly bounded under spam.
    for _ in 0..64 {
        let _ = dir.apply_damage_from_origin(
            bm_id,
            10.0,
            None,
            EnemyHitImpactKind::BodyHit,
            front_bm_now,
            false,
        );
    }
    let juice = dir.drain_live_combat_juice_frame();
    assert!(juice.shield_blocks.len() <= MAX_PENDING_SHIELD_BLOCKS);
    assert!(juice.dropped_shield_blocks > 0);
    assert!(juice
        .shield_blocks
        .iter()
        .any(|s| s.event.cue_tag == BAD_MAW_SHIELD_RICOCHET_SFX));
}

#[test]
fn bandit_technical_recovers_cleanly_after_phaselock_and_stagger_in_every_phase() {
    let mut dir = WorldEncounterDirector::new(vec![], 41006).with_bark_cooldowns(0.0, 0.0);
    let tech_id = spawn_scripted(
        &mut dir,
        "tech_w41",
        [0.0, 0.0, 0.0],
        WorldEnemyKind::MarauderRanged,
        "Bandit Technical",
        None,
        Some("ice_tech"),
        2_500.0,
        0.0,
    );
    assert!(dir.enemy(tech_id).is_some_and(|e| e.is_bandit_technical()));

    // Phase 1: Advance until Technical enters VolleyTelegraph (initial volley_cooldown_sec = 2.2s),
    // then interrupt with Phaselock.
    let mut saw_telegraph = false;
    for _ in 0..40 {
        let _ = dir.step([900.0, 0.0, 0.0], 0.1);
        if dir.enemy(tech_id).is_some_and(|e| {
            matches!(e.combat_action, EnemyCombatAction::TechnicalVolleyTelegraph { .. })
        }) {
            saw_telegraph = true;
            break;
        }
    }
    assert!(saw_telegraph, "Technical must enter VolleyTelegraph");
    assert!(dir.apply_phaselock(tech_id, 0.4, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    // Immediately upon Phaselock, phase must reset cleanly to OrbitStrafe (never stranded).
    assert!(
        dir.enemy(tech_id).is_some_and(|e| {
            e.is_phaselocked()
                && e.technical_state
                    .is_some_and(|ts| ts.phase == TechnicalRaiderPhase::OrbitStrafe)
        }),
        "Phaselock during VolleyTelegraph must reset phase to OrbitStrafe, never softlock"
    );
    for _ in 0..8 {
        let _ = dir.step([900.0, 0.0, 0.0], 0.1);
    }
    assert!(dir.enemy(tech_id).is_some_and(|e| !e.is_phaselocked()));

    // Phase 2: Step through VolleyTelegraph -> VolleyFiring -> VulnerableCooldown.
    let mut saw_rockets = 0usize;
    let mut saw_vulnerable = false;
    for _ in 0..80 {
        let rep = dir.step([900.0, 0.0, 0.0], 0.1);
        saw_rockets += rep
            .projectiles
            .iter()
            .filter(|p| p.attacker_id == tech_id)
            .count();
        if dir.enemy(tech_id).is_some_and(|e| {
            e.technical_state
                .is_some_and(|ts| ts.phase == TechnicalRaiderPhase::VulnerableCooldown)
        }) {
            saw_vulnerable = true;
            break;
        }
    }
    assert!(saw_vulnerable, "Technical must reach VulnerableCooldown after volley");
    assert!(
        saw_rockets >= TECHNICAL_ROCKET_VOLLEY_COUNT as usize,
        "Technical must emit rocket volley after recovering from Phaselock"
    );

    // Interrupt VulnerableCooldown with Phaselock and confirm it does NOT softlock!
    assert!(dir.apply_phaselock(tech_id, 0.3, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    for _ in 0..8 {
        let _ = dir.step([900.0, 0.0, 0.0], 0.1);
    }
    assert!(
        dir.enemy(tech_id).is_some_and(|e| {
            !e.is_phaselocked()
                && e.technical_state.is_some_and(|ts| {
                    ts.phase == TechnicalRaiderPhase::OrbitStrafe
                        && ts.vulnerable_remaining_sec == 0.0
                })
        }),
        "Phaselock during VulnerableCooldown must recover to OrbitStrafe cleanly"
    );

    // Also verify stagger during VulnerableCooldown (Wait: advance to next volley window first).
    let steps_for_cd = ((TECHNICAL_VULNERABLE_WINDOW_SEC + 10.0) / 0.25) as usize;
    let mut staggered_in_vuln = false;
    for _ in 0..steps_for_cd {
        let _ = dir.step([900.0, 0.0, 0.0], 0.25);
        if dir.enemy(tech_id).is_some_and(|e| {
            e.technical_state
                .is_some_and(|ts| ts.phase == TechnicalRaiderPhase::VulnerableCooldown)
        }) {
            let _ = dir.apply_stagger(tech_id, 0.4);
            staggered_in_vuln = true;
            break;
        }
    }
    assert!(staggered_in_vuln, "expected second VulnerableCooldown cycle");
    for _ in 0..10 {
        let _ = dir.step([900.0, 0.0, 0.0], 0.1);
    }
    assert!(
        dir.enemy(tech_id).is_some_and(|e| {
            !e.is_staggered()
                && e.technical_state.is_some_and(|ts| {
                    ts.phase == TechnicalRaiderPhase::OrbitStrafe
                        && ts.vulnerable_remaining_sec == 0.0
                })
        }),
        "Stagger during VulnerableCooldown must recover to OrbitStrafe cleanly"
    );
}

#[test]
fn first_hour_roster_midgemong_bullymong_psycho_bruiser_skag_and_suicide_cap() {
    let mut dir = WorldEncounterDirector::new(vec![], 41007).with_bark_cooldowns(0.0, 0.0);
    let midgemong = spawn_scripted(
        &mut dir,
        "midgemong_w41",
        [100.0, 0.0, 0.0],
        WorldEnemyKind::PsychoMelee,
        "Midgemong",
        Some("midgemong"),
        Some("southern_shelf_bay"),
        400.0,
        0.0,
    );
    let bullymong = spawn_scripted(
        &mut dir,
        "bullymong_w41",
        [260.0, 0.0, 0.0],
        WorldEnemyKind::BullymongAdult,
        "Bullymong Brute",
        None,
        None,
        400.0,
        0.0,
    );
    let psycho = spawn_scripted(
        &mut dir,
        "psycho_w41",
        [180.0, 80.0, 0.0],
        WorldEnemyKind::PsychoMelee,
        "Bandit Psycho",
        None,
        None,
        200.0,
        0.0,
    );
    let bruiser = spawn_scripted(
        &mut dir,
        "bruiser_w41",
        [340.0, 80.0, 0.0],
        WorldEnemyKind::MarauderRanged,
        "Bandit Bruiser",
        None,
        None,
        500.0,
        0.0,
    );
    let skag = spawn_scripted(
        &mut dir,
        "skag_w41",
        [220.0, -80.0, 0.0],
        WorldEnemyKind::SkagPup,
        "Skag Pup",
        None,
        None,
        150.0,
        0.0,
    );

    // Spawn > MAX_DROPPED_LIVE_GRENADES armed Suicide Psychos and kill them all.
    let mut suicide_ids = Vec::new();
    for i in 0..(MAX_DROPPED_LIVE_GRENADES + 6) {
        let sid = spawn_scripted(
            &mut dir,
            &format!("suicide_{i}"),
            [120.0 + (i as f64) * 8.0, 0.0, 0.0],
            WorldEnemyKind::PsychoMelee,
            "Suicide Psycho",
            None,
            None,
            100.0,
            0.0,
        );
        suicide_ids.push(sid);
    }

    // Step close so every Suicide Psycho arms its fuse, then kill them all to test drop cap.
    let _ = dir.step([150.0, 0.0, 0.0], 0.05);
    for &sid in &suicide_ids {
        let _ = dir.apply_damage(sid, 1_000.0, None);
    }
    assert!(dir.dropped_live_grenades().len() <= MAX_DROPPED_LIVE_GRENADES);

    // Advance past fuse so dropped grenades detonate cleanly and drain to zero.
    for _ in 0..25 {
        let _ = dir.step([150.0, 0.0, 0.0], 0.1);
    }
    assert!(dir.dropped_live_grenades().is_empty());

    // Ensure Midgemong, Bullymong, Psycho, Bruiser, and Skag all survived simultaneous CC cleanly.
    for &eid in &[midgemong, bullymong, psycho, bruiser, skag] {
        assert!(dir.apply_cryo_slow(eid, 0.6, 1.0));
        let _ = dir.apply_stagger(eid, 0.5);
        assert!(dir.apply_phaselock(eid, 0.25, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
        let _ = dir.step([400.0, 0.0, 0.0], 0.3);
        let e = dir.enemy(eid);
        assert!(e.is_some_and(|inst| {
            inst.is_alive()
                && !inst.is_phaselocked()
                && inst.location.iter().all(|c| c.is_finite())
                && inst.yaw_deg.is_finite()
        }));
    }
}

#[test]
fn bark_queue_cap_speaker_kind_dedup_and_priority_eviction_under_burst() {
    let mut dir = WorldEncounterDirector::new(vec![], 41008);
    let mut ids = Vec::new();
    for i in 0..48usize {
        let id = spawn_scripted(
            &mut dir,
            &format!("burst_{i}"),
            [(i as f64) * 20.0, 0.0, 0.0],
            WorldEnemyKind::PsychoMelee,
            "Bandit Psycho",
            None,
            None,
            200.0,
            0.0,
        );
        ids.push(id);
    }

    // Mode A (throttled): even high-priority BossPhaseShift that bypasses per-enemy cooldowns
    // must dedup identical `(speaker_id, kind)` entries while still pending drain.
    let mut throttled = CombatBarkCoordinator::new();
    if let Some(first) = dir.enemy(ids[0]) {
        assert!(throttled.try_emit(first, EnemyCombatBarkKind::BossPhaseShift, false));
        throttled.tick(1.0); // past BOSS_PHASE_BARK_GLOBAL_COOLDOWN_SEC (0.20s)
        assert!(!throttled.try_emit(first, EnemyCombatBarkKind::BossPhaseShift, false));
        assert_eq!(throttled.pending().len(), 1);
        assert!(throttled.dropped_by_cooldown_count() >= 1);
    } else {
        panic!("missing first burst speaker");
    }

    // Mode B (zero-cooldown saturation): preserves raw queue-cap & priority eviction contract.
    let mut coord = CombatBarkCoordinator::new();
    assert!(coord.set_cooldowns(0.0, 0.0));
    for &id in &ids[..MAX_PENDING_BARKS] {
        if let Some(e) = dir.enemy(id) {
            assert!(coord.try_emit(e, EnemyCombatBarkKind::TakingFire, false));
        }
    }
    assert_eq!(coord.pending().len(), MAX_PENDING_BARKS);

    // Extra same-priority bark drops cleanly.
    if let Some(e) = dir.enemy(ids[32]) {
        assert!(!coord.try_emit(e, EnemyCombatBarkKind::Reloading, false));
    }
    assert_eq!(coord.dropped_by_queue_cap_count(), 1);

    // Higher-priority Urgent & Boss barks evict Ambient entries while keeping queue strictly bounded.
    if let Some(e) = dir.enemy(ids[33]) {
        assert!(coord.try_emit(e, EnemyCombatBarkKind::ThrowingGrenade, false));
    }
    if let Some(e) = dir.enemy(ids[34]) {
        assert!(coord.try_emit(e, EnemyCombatBarkKind::BossPhaseShift, false));
    }
    assert_eq!(coord.pending().len(), MAX_PENDING_BARKS);
    assert_eq!(coord.evicted_for_priority_count(), 2);
    assert!(coord.pending().iter().any(|b| b.priority == EnemyBarkPriority::Urgent));
    assert!(coord.pending().iter().any(|b| b.priority == EnemyBarkPriority::Boss));

    // Different kind from same speaker is NOT suppressed by TakingFire dedup.
    if let Some(first) = dir.enemy(ids[0]) {
        assert!(coord.try_emit(first, EnemyCombatBarkKind::DeathCry, true));
    }
    assert_eq!(coord.pending().len(), MAX_PENDING_BARKS);
}

#[test]
fn nan_inf_negative_huge_dt_fuzz_and_multi_wave_cap() {
    let mut dir = WorldEncounterDirector::new(vec![], 41009);
    let mut ids = Vec::new();
    let roster: [(&str, WorldEnemyKind, &str, Option<&str>); 8] = [
        ("fz_kd", WorldEnemyKind::BossKnuckleDragger, "Knuckle Dragger", Some("knuckle_dragger")),
        ("fz_boom", WorldEnemyKind::BossBoomBewm, "Boom", Some("boom_bewm")),
        ("fz_flynt", WorldEnemyKind::BossCaptainFlynt, "Captain Flynt", Some("captain_flynt")),
        ("fz_maw", WorldEnemyKind::MarauderRanged, "Bad Maw", Some("bad_maw")),
        ("fz_tech", WorldEnemyKind::MarauderRanged, "Bandit Technical", None),
        ("fz_psycho", WorldEnemyKind::PsychoMelee, "Bandit Psycho", None),
        ("fz_bruiser", WorldEnemyKind::MarauderRanged, "Bandit Bruiser", None),
        ("fz_skag", WorldEnemyKind::SkagPup, "Skag Pup", None),
    ];
    for (idx, (sid, arch, name, bid)) in roster.into_iter().enumerate() {
        ids.push(spawn_scripted(
            &mut dir,
            sid,
            [(idx as f64) * 180.0, 0.0, 0.0],
            arch,
            name,
            bid,
            None,
            600.0,
            100.0,
        ));
    }

    // Apply Badass modifier with non-finite fields (must sanitize safely).
    let wild_mod = BadassModifier {
        scale_factor: f32::NAN,
        hp_mult: f32::INFINITY,
        shield_mult: -5.0,
        damage_mult: f32::NEG_INFINITY,
        xp_mult: f32::NAN,
        loot_bonus_drops: 99,
        elemental_aura: Some(ElementalDotKind::Fire),
        elemental_resistance_mult: f32::NAN,
    };
    assert!(dir.apply_badass_modifier(ids[5], wild_mod));
    assert!(dir.enemy(ids[5]).is_some_and(|e| e.hp.is_finite() && e.max_hp.is_finite() && e.shield.is_finite()));

    let mut rng = 0x5EED_4100_9999_u64;
    let dt_table = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -10.0,
        0.0,
        1.0e-7,
        0.016,
        0.25,
        5.0,
        1.0e6,
    ];
    let pos_table = [
        [f64::NAN, 0.0, 0.0],
        [0.0, f64::INFINITY, 0.0],
        [1.0e200, 0.0, 0.0],
        [-500.0, 250.0, 0.0],
        [0.0, 0.0, 0.0],
        [600.0, -300.0, 0.0],
    ];

    for _ in 0..120 {
        let dt = dt_table[(next_fuzz_u64(&mut rng) as usize) % dt_table.len()];
        let pos = pos_table[(next_fuzz_u64(&mut rng) as usize) % pos_table.len()];
        let eid = ids[(next_fuzz_u64(&mut rng) as usize) % ids.len()];
        let _ = dir.apply_phaselock(eid, dt, pos[0]);
        let _ = dir.apply_stagger(eid, dt);
        let _ = dir.apply_cryo_slow(eid, dt, dt);
        let rep = dir.step(pos, dt);
        assert!(rep.dot_damage_dealt.is_finite());
        assert!(rep.player_melee_damage.is_finite());
        assert!(rep.combat_barks.len() <= MAX_PENDING_BARKS);
        assert!(rep
            .projectiles
            .iter()
            .all(|p| p.origin.iter().all(|c| c.is_finite()) && p.direction.iter().all(|c| c.is_finite())));
        assert!(rep
            .melee_hits
            .iter()
            .all(|m| m.origin.iter().all(|c| c.is_finite()) && m.damage.is_finite()));
    }

    for &eid in &ids {
        let e = dir.enemy(eid);
        assert!(e.is_some_and(|inst| {
            inst.location.iter().all(|c| c.is_finite())
                && inst.yaw_deg.is_finite()
                && inst.hp.is_finite()
                && inst.max_hp.is_finite()
                && inst.shield.is_finite()
                && inst.shield_expose_remaining_sec.is_finite()
                && inst.stagger_immunity_sec.is_finite()
                && inst.cryo_slow_remaining_sec.is_finite()
                && inst.anim_elapsed_sec.is_finite()
        }));
    }

    // Verify bounded multi-wave encounter registration (no unbounded Vec growth).
    let mut mw_dir = WorldEncounterDirector::new(vec![], 41010);
    for i in 0..80usize {
        let tag = format!("mw_cap_{i}");
        let spec = MultiWaveEncounterSpec {
            encounter_tag: tag,
            leash_range_uu: Some(2_000.0),
            initial_wave: vec![],
            reinforcement_waves: vec![],
        };
        let _ = mw_dir.register_multi_wave_encounter(spec, None);
    }
    let tracked = (0..80usize)
        .filter(|i| mw_dir.multi_wave_status(&format!("mw_cap_{i}")).is_some())
        .count();
    assert!(tracked <= 64, "multi_wave_encounters must stay bounded at <= 64 (got {tracked})");

    // Helper math sanity checks using ow_core::num only (N3 rule).
    let ang = 0.75_f64;
    let centroid = [cos_f64(ang) * 300.0, sin_f64(ang) * 300.0, 0.0];
    let slot = compute_melee_angular_slot([0.0, 0.0, 0.0], centroid, 1, 3, 120.0);
    assert!(slot.is_some_and(|p| p.iter().all(|c| c.is_finite())));
    assert!(compute_melee_angular_slot([f64::NAN, 0.0, 0.0], centroid, 0, 2, 120.0).is_none());
    let mut bad_prof = dir
        .enemy(ids[5])
        .map(|e| e.stagger_profile())
        .unwrap_or_else(|| panic!("psycho missing"));
    bad_prof.body_stagger_sec = f32::NAN;
    let trig = evaluate_stagger_trigger(bad_prof, 100.0, 99.0, false, EnemyHitImpactKind::BodyHit);
    assert!(trig.is_some_and(|d| d.is_finite() && d > 0.0));
}
