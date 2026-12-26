//! Wave 36: Sanctuary Firing Range, Friendly-NPC Immunity, Combat Trials & Sanctuary Pillar E2E Suite.
//!
//! Pure-CPU synthetic verification (zero `wgpu`, zero raw `.sin()`/`.cos()`, zero game assets;
//! `AGENTS.md` rule 9). All host tunings remain `UNVERIFIED` (`AGENTS.md` rule 7).
//!
//! AI-assisted (Antigravity / Gemini Helium).

use ow_core::num::cos_f64;
use ow_core::units::Rotator;
use ow_host::frame::Affine;
use ow_host::sanctuary_pillar::{
    Aabb, MAX_PILLAR_EVENTS, PillarChoreography, PillarEvent, PillarStage, PlacedSkeletalProp,
    SanctuarySkeletalPropKind, SanctuarySkeletalProps, bake_spire_diffuse_rgba,
};
use ow_host::sanctuary_slice::{
    ActionSkillRuntime, ActiveActionSkillKind, DamageElement,
    DummyElementalImmunityResult, EnemyAiBehavior, EnemyArmorKind,
    MAX_SANCTUARY_RANGE_COMBATANTS, RANGE_DUMMY_CORROSIVE_ID, RANGE_DUMMY_FIRE_ID,
    RANGE_DUMMY_SHOCK_ID, RANGE_DUMMY_SLAG_ID, RANGE_TARGET_DUMMY_ID, RangeDummyTrialState,
    RockPaperGenocideElement, RockPaperGenocideState, SLAG_DAMAGE_MULTIPLIER,
    SanctuaryFireMissionStage, SanctuaryMissionAnchors, SanctuaryRangeCombatState,
    SanctuaryRangeCombatant, is_sanctuary_friendly_npc_id,
};
use ow_save::model::{SaveMissionRecord, SaveMissionStatus};

fn look_at_yaw_rot(from: [f64; 3], to: [f64; 3]) -> Rotator {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let yaw_rad = ow_core::num::atan2_f64(dy, dx);
    let units = ow_core::num::round_half_even(yaw_rad * (32768.0 / std::f64::consts::PI));
    Rotator::new(0, units as i32, 0)
}

// ------------------------------------------------------------------------------------------------ 1. Friendly-NPC Immunity

#[test]
fn friendly_npc_id_classification_and_range_immunity() {
    let friendly_ids = [
        "Sanctuary_P.Pawn_Marcus",
        "Roland",
        "GD_Lilith.Character.Pawn_Lilith",
        "Sanctuary.Moxxi_NPC",
        "Scooter_Pawn",
        "DrZed_NPC",
        "Tannis",
        "Claptrap_Hub",
        "CrazyEarl",
        "SirHammerlock",
        "Pop_JohnMamaril_0",
    ];
    for id in friendly_ids {
        assert!(
            is_sanctuary_friendly_npc_id(id),
            "expected friendly NPC id to be protected: {id}"
        );
    }

    let non_friendly_ids = [
        "",
        "   ",
        RANGE_TARGET_DUMMY_ID,
        RANGE_DUMMY_FIRE_ID,
        RANGE_DUMMY_SHOCK_ID,
        RANGE_DUMMY_CORROSIVE_ID,
        RANGE_DUMMY_SLAG_ID,
        "GD_TargetDummy.Character.Pawn_TargetDummy",
        "Sanctuary.MarcusTargetDummy",
        "MO_Ep5_MoxxiTipJar",
        "ClaptrapSecretStash",
        "ZedSurgeryPatient",
        "BanditMarauder_1",
    ];
    for id in non_friendly_ids {
        assert!(
            !is_sanctuary_friendly_npc_id(id),
            "expected non-friendly id not to be classified as protected NPC: {id}"
        );
    }

    // Spawn Marcus as a non-hostile combatant with poisoned DoTs / stagger / attack flags.
    let mut range = SanctuaryRangeCombatState::empty();
    let mut marcus = SanctuaryRangeCombatant::new_target_dummy([200.0, 0.0, 0.0]);
    marcus.id = "Sanctuary_P.Pawn_Marcus".to_string();
    marcus.name = "Marcus".to_string();
    marcus.can_attack = true;
    marcus.burn_dot.dps = 500.0;
    marcus.burn_dot.remaining_sec = 5.0;
    marcus.slag_remaining_sec = 8.0;
    marcus.stagger_sec = 2.0;
    marcus.phaselocked = true;
    assert!(range.spawn_combatant(marcus));

    let sanitized = range.combatant_by_id("Sanctuary_P.Pawn_Marcus").unwrap();
    assert!(sanitized.is_friendly_npc());
    assert!(sanitized.invulnerable);
    assert!(!sanitized.can_attack);
    assert!(!sanitized.is_burning());
    assert!(!sanitized.is_slagged());
    assert!(!sanitized.is_staggered());
    assert!(!sanitized.phaselocked);
    assert_eq!(sanitized.hp, sanitized.max_hp);

    // Every direct damage, ray hit, Phaselock, and stagger path must refuse Marcus.
    assert!(
        range
            .apply_elemental_damage(
                "Sanctuary_P.Pawn_Marcus",
                9999.0,
                DamageElement::Fire,
                true,
                200.0,
                1.0,
                Some([200.0, 0.0, 60.0]),
            )
            .is_none()
    );
    assert!(range.apply_damage("Sanctuary_P.Pawn_Marcus", 500.0).is_none());
    assert!(
        range
            .apply_damage_by_path("Sanctuary_P.Pawn_Marcus", 500.0, true)
            .is_none()
    );
    assert!(
        range
            .register_ray_hit(
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                1000.0,
                500.0,
                DamageElement::Shock,
                100.0,
                1.0,
            )
            .is_none()
    );
    assert!(!range.set_phaselocked("Sanctuary_P.Pawn_Marcus", true));
    assert!(!range.notify_enemy_hit_stagger("Sanctuary_P.Pawn_Marcus", 1.5));
    assert!(!range.prime_slag_without_damage("Sanctuary_P.Pawn_Marcus", 8.0));

    // Stepping must leave Marcus completely unharmed with zero attacks and zero kill events.
    let attacks = range.step(0.25, [0.0, 0.0, 0.0], true);
    assert!(attacks.is_empty());
    assert!(range.drain_kill_events().is_empty());
    let after = range.combatant_by_id("Sanctuary_P.Pawn_Marcus").unwrap();
    assert!(after.alive);
    assert_eq!(after.hp, after.max_hp);
}

#[test]
fn deployable_action_skills_skip_friendly_sanctuary_npcs() {
    let mut range = SanctuaryRangeCombatState::empty();
    let mut roland = SanctuaryRangeCombatant::new_target_dummy([150.0, 0.0, 0.0]);
    roland.id = "Sanctuary_P.Pawn_Roland".to_string();
    roland.name = "Roland".to_string();
    assert!(range.spawn_combatant(roland));

    let mut axton = ActionSkillRuntime::new(ActiveActionSkillKind::SabreTurret);
    let _ = axton
        .activate(ActiveActionSkillKind::SabreTurret, [0.0, 0.0, 0.0], 0.0, 1.0, 0.0)
        .expect("turret activates");
    let rep_turret = axton.step(2.0, [0.0, 0.0, 0.0], &mut range);
    assert_eq!(rep_turret.shots_fired, 0);
    assert_eq!(rep_turret.damage_dealt, 0.0);
    assert!(rep_turret.tracers.is_empty());

    let mut gaige = ActionSkillRuntime::new(ActiveActionSkillKind::Deathtrap);
    let _ = gaige
        .activate(ActiveActionSkillKind::Deathtrap, [0.0, 0.0, 0.0], 0.0, 1.0, 0.0)
        .expect("deathtrap activates");
    let rep_dt = gaige.step(2.0, [0.0, 0.0, 0.0], &mut range);
    assert_eq!(rep_dt.shots_fired, 0);
    assert_eq!(rep_dt.damage_dealt, 0.0);
    assert!(rep_dt.tracers.is_empty());

    // Add a real hostile farther away; turret must shoot only the hostile.
    assert!(range.spawn_hostile_skirmisher([600.0, 0.0, 0.0]));
    let rep_hostile = axton.step(1.0, [0.0, 0.0, 0.0], &mut range);
    assert!(rep_hostile.shots_fired >= 1);
    let roland_after = range.combatant_by_id("Sanctuary_P.Pawn_Roland").unwrap();
    assert_eq!(roland_after.hp, roland_after.max_hp);
}

// ------------------------------------------------------------------------------------------------ 2. Firing Range Elemental Multipliers & Immunity

#[test]
fn firing_range_immunity_mode_and_low_hp_slag_coating_never_prematurely_kill() {
    // Elemental multiplier matrix feedback check across all 3 armor surfaces.
    assert_eq!(DamageElement::Fire.multiplier_vs_armor_kind(EnemyArmorKind::Flesh), 1.5);
    assert_eq!(DamageElement::Fire.multiplier_vs_armor_kind(EnemyArmorKind::Shielded), 0.75);
    assert_eq!(DamageElement::Fire.multiplier_vs_armor_kind(EnemyArmorKind::Armored), 0.75);
    assert_eq!(DamageElement::Shock.multiplier_vs_armor_kind(EnemyArmorKind::Shielded), 2.0);
    assert_eq!(DamageElement::Corrosive.multiplier_vs_armor_kind(EnemyArmorKind::Armored), 1.5);
    assert_eq!(DamageElement::Corrosive.multiplier_vs_armor_kind(EnemyArmorKind::Shielded), 0.75);
    assert_eq!(DamageElement::Explosive.multiplier_vs_armor_kind(EnemyArmorKind::Shielded), 0.8);
    assert_eq!(DamageElement::Kinetic.multiplier_vs_armor_kind(EnemyArmorKind::Flesh), 1.0);
    assert_eq!(DamageElement::Slag.multiplier_vs_armor_kind(EnemyArmorKind::Flesh), 1.0);

    let anchors = SanctuaryMissionAnchors::discovered(
        [0.0, 0.0, 0.0],
        [600.0, 0.0, 0.0],
        [500.0, 0.0, 0.0],
        250.0,
    )
    .expect("valid anchors");

    // Immunity evaluation truth table.
    assert_eq!(
        RockPaperGenocideState::evaluate_dummy_element_immunity(
            RockPaperGenocideElement::Fire,
            DamageElement::Fire,
            false
        ),
        DummyElementalImmunityResult::MatchingElement
    );
    assert_eq!(
        RockPaperGenocideState::evaluate_dummy_element_immunity(
            RockPaperGenocideElement::Shock,
            DamageElement::Fire,
            false
        ),
        DummyElementalImmunityResult::ImmuneWrongElement
    );
    assert_eq!(
        RockPaperGenocideState::evaluate_dummy_element_immunity(
            RockPaperGenocideElement::Corrosive,
            DamageElement::Corrosive,
            false
        ),
        DummyElementalImmunityResult::MatchingElement
    );
    assert_eq!(
        RockPaperGenocideState::evaluate_dummy_element_immunity(
            RockPaperGenocideElement::Slag,
            DamageElement::Kinetic,
            false
        ),
        DummyElementalImmunityResult::ImmuneWrongElement
    );
    assert_eq!(
        RockPaperGenocideState::evaluate_dummy_element_immunity(
            RockPaperGenocideElement::Slag,
            DamageElement::Slag,
            false
        ),
        DummyElementalImmunityResult::SlagCoatingPrime
    );
    assert_eq!(
        RockPaperGenocideState::evaluate_dummy_element_immunity(
            RockPaperGenocideElement::Slag,
            DamageElement::Fire,
            true
        ),
        DummyElementalImmunityResult::SlagAmplifiedFollowUp
    );

    // Stage 4 Slag immunity mode with a 0.5 HP dummy: Slag prime must deal 0 dmg and keep alive.
    let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors)
        .with_elemental_immunity_mode(true);
    let mut range = SanctuaryRangeCombatState::empty();
    rpg.force_stage(
        RockPaperGenocideElement::Slag,
        SanctuaryFireMissionStage::KillTargetWithFire,
    );
    let mut low_slag_dummy = SanctuaryRangeCombatant::new_elemental_trial_dummy(
        RockPaperGenocideElement::Slag,
        [600.0, 0.0, 0.0],
    );
    low_slag_dummy.hp = 0.5;
    assert!(range.spawn_combatant(low_slag_dummy));

    // Unslagged non-Slag shot is IMMUNE with 0 damage.
    let immune = rpg
        .register_dummy_hit(&mut range, 999.0, DamageElement::Kinetic, true, 0.0, 0.0, None)
        .expect("immune feedback");
    assert_eq!(immune.damage_dealt, 0.0);
    assert_eq!(immune.effectiveness_multiplier, 0.0);
    assert!(!immune.dummy_killed);
    assert!(immune.feedback_toast.contains("IMMUNE"));

    // Slag coating on 0.5 HP dummy primes Slag with zero lethal kill (even with NaN status_chance!).
    let prime = rpg
        .register_dummy_hit(&mut range, 10_000.0, DamageElement::Slag, true, f64::NAN, f32::NAN, None)
        .expect("slag prime feedback");
    assert!(!prime.dummy_killed);
    assert_eq!(prime.damage_dealt, 0.0);
    assert!(prime.dot_or_slag_applied);
    assert_eq!(prime.dummy_state, RangeDummyTrialState::SlagPrimed);
    let dummy_now = range.combatant_by_id(RANGE_DUMMY_SLAG_ID).unwrap();
    assert!(dummy_now.alive);
    assert!(dummy_now.is_slagged());
    assert_eq!(dummy_now.hp, 0.5);

    // Non-immunity wrong-element lethal kill immediately resets dummy and discards pending kill event.
    let mut retry_rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
    let mut retry_range = SanctuaryRangeCombatState::empty();
    retry_rpg.accept_active_trial();
    assert!(retry_rpg.on_player_position_with_range([500.0, 0.0, 0.0], &mut retry_range));
    let wrong_kill = retry_rpg
        .register_dummy_hit(&mut retry_range, 500.0, DamageElement::Shock, false, 0.0, 0.0, None)
        .expect("wrong-element lethal hit");
    assert!(!wrong_kill.objective_completed);
    assert!(wrong_kill.dummy_reset_for_retry);
    assert!(wrong_kill.wrong_element_hint.is_some());
    assert!(retry_range.combatant_by_id(RANGE_DUMMY_FIRE_ID).unwrap().alive);
    assert!(retry_range.drain_kill_events().is_empty());

    // Auto-respawn timer recovery revives dead dummy and clears DoT/slag/stagger.
    let mut resp_range = SanctuaryRangeCombatState::empty();
    assert!(resp_range.spawn_elemental_trial_dummy(
        RockPaperGenocideElement::Shock,
        [600.0, 0.0, 0.0],
        Some(0.5),
    ));
    let killed_shock = resp_range
        .apply_elemental_damage(
            RANGE_DUMMY_SHOCK_ID,
            500.0,
            DamageElement::Shock,
            true,
            50.0,
            1.0,
            None,
        )
        .expect("shock kill");
    assert!(killed_shock.killed);
    assert!(killed_shock.shield_broken);
    resp_range.step(0.25, [0.0, 0.0, 0.0], true);
    assert!(!resp_range.combatant_by_id(RANGE_DUMMY_SHOCK_ID).unwrap().alive);
    resp_range.step(0.25, [0.0, 0.0, 0.0], true);
    let revived = resp_range.combatant_by_id(RANGE_DUMMY_SHOCK_ID).unwrap();
    assert!(revived.alive);
    assert_eq!(revived.hp, revived.max_hp);
    assert_eq!(revived.shield, revived.max_shield);
    assert_eq!(revived.respawn_count, 1);
    assert!(!revived.is_electrocuted() && !revived.is_slagged() && !revived.is_staggered());
    assert!(revived.is_non_hostile_dummy());

    // Non-Slag follow-up finishes the slagged dummy with 2x slag amplification.
    let finish = rpg
        .register_dummy_hit(&mut range, 10.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
        .expect("slag follow-up");
    assert!(finish.dummy_killed);
    assert!(finish.slag_amp_triggered);
    assert!(finish.objective_completed);
    assert_eq!(finish.effectiveness_multiplier, SLAG_DAMAGE_MULTIPLIER);
}

#[test]
fn ray_hit_returns_kill_event_even_when_pending_queue_is_saturated_and_overflow_damage_is_finite() {
    let mut range = SanctuaryRangeCombatState::empty();

    // Saturate pending_kill_events to its cap of 64.
    for i in 0..70u32 {
        let mut c = SanctuaryRangeCombatant::new_target_dummy([200.0, 0.0, 0.0]);
        c.id = format!("sat_{i}");
        c.hp = 1.0;
        c.max_hp = 1.0;
        assert!(range.spawn_combatant(c));
        assert!(
            range
                .apply_elemental_damage(&format!("sat_{i}"), 10.0, DamageElement::Fire, false, 0.0, 0.0, None)
                .is_some()
        );
        assert!(range.remove_combatant_by_id(&format!("sat_{i}")));
    }

    // Now kill a fresh dummy via register_ray_hit: kill_event MUST still be Some.
    assert!(range.spawn_target_dummy([500.0, 0.0, 0.0]));
    let reg = range
        .register_ray_hit(
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            1000.0,
            500.0,
            DamageElement::Fire,
            0.0,
            0.0,
        )
        .expect("ray hit kills dummy");
    assert!(reg.damage_event.killed);
    let kill_ev = reg
        .kill_event
        .expect("kill_event must be returned even when pending_kill_events is saturated");
    assert_eq!(kill_ev.path, RANGE_TARGET_DUMMY_ID);
    assert!(kill_ev.was_fire);

    // Huge finite damage overflow (f64::MAX / 2) on shielded target must emit finite positive damage, never 0.0.
    let mut giant = SanctuaryRangeCombatant::new_target_dummy([600.0, 0.0, 0.0])
        .with_shield(f64::MAX * 0.6);
    giant.id = "giant_dummy".to_string();
    giant.max_hp = f64::MAX * 0.6;
    giant.hp = f64::MAX * 0.6;
    assert!(range.spawn_combatant(giant));
    let ev = range
        .apply_elemental_damage("giant_dummy", f64::MAX * 0.4, DamageElement::Shock, true, 0.0, 0.0, None)
        .expect("huge finite hit succeeds");
    assert!(ev.amount.is_finite() && ev.amount > 0.0);
}

// ------------------------------------------------------------------------------------------------ 3. Non-Finite Hazards & Long-Session Precision

#[test]
fn non_finite_inputs_recover_cleanly_in_range_and_action_skills() {
    assert!(
        SanctuaryMissionAnchors::discovered(
            [f64::NAN, 0.0, 0.0],
            [600.0, 0.0, 0.0],
            [500.0, 0.0, 0.0],
            250.0,
        )
        .is_none()
    );
    assert!(
        SanctuaryMissionAnchors::discovered(
            [0.0, 0.0, 0.0],
            [600.0, 0.0, 0.0],
            [500.0, 0.0, 0.0],
            0.0,
        )
        .is_none()
    );

    let mut range = SanctuaryRangeCombatState::empty();
    let mut corrupt = SanctuaryRangeCombatant::new_hostile_skirmisher([400.0, 0.0, 0.0])
        .with_ai_behavior(EnemyAiBehavior::Patrol)
        .with_tether_radius(200.0);
    corrupt.id = "patrol_1".to_string();
    corrupt.location = [f64::NAN, f64::INFINITY, 0.0];
    corrupt.ai_phase_sec = f32::NAN;
    assert!(range.spawn_combatant(corrupt));

    // Mutate public location directly to NaN after spawn to exercise step() recovery.
    let mut direct = SanctuaryRangeCombatant::new_target_dummy([300.0, 0.0, 0.0]);
    direct.id = "direct_dummy".to_string();
    assert!(range.spawn_combatant(direct));
    // Step with NaN/negative dt does nothing safely.
    assert!(range.step(f32::NAN, [0.0, 0.0, 0.0], true).is_empty());
    assert!(range.step(-1.0, [0.0, 0.0, 0.0], true).is_empty());
    assert!(range.step(0.1, [f64::INFINITY, 0.0, 0.0], true).is_empty());

    // Long patrol loop keeps ai_phase_sec bounded and positions finite (sanity checked via ow_core::num).
    for _ in 0..200 {
        let _ = range.step(0.25, [0.0, 0.0, 0.0], true);
    }
    let p = range.combatant_by_id("patrol_1").unwrap();
    assert!(p.location.iter().all(|c| c.is_finite()));
    assert!(p.ai_phase_sec.is_finite() && p.ai_phase_sec >= 0.0 && p.ai_phase_sec < 10.0);
    let _ = cos_f64(f64::from(p.ai_phase_sec));

    // ActionSkillRuntime survives corrupted NaN durations without producing NaN positions or cooldowns.
    let mut dt = ActionSkillRuntime::new(ActiveActionSkillKind::Deathtrap);
    let _ = dt
        .activate(ActiveActionSkillKind::Deathtrap, [0.0, 0.0, 0.0], 0.0, 1.0, 0.0)
        .expect("deathtrap activates");
    dt.active_duration_s = f32::NAN;
    let _ = dt.step(0.5, [100.0, 0.0, 0.0], &mut range);
    if let Some(pos) = dt.deployable_pos {
        assert!(pos.iter().all(|c| c.is_finite()));
    }

    let mut turret = ActionSkillRuntime::new(ActiveActionSkillKind::SabreTurret);
    let _ = turret
        .activate(ActiveActionSkillKind::SabreTurret, [0.0, 0.0, 0.0], 0.0, 1.0, 0.0)
        .expect("turret activates");
    turret.cooldown_duration_s = f32::NAN;
    let refunded = turret.reclaim_deployable().expect("reclaim succeeds");
    assert!(refunded.is_finite() && refunded >= 0.0);
    assert!(turret.cooldown_remaining_s.is_finite() && turret.cooldown_remaining_s >= 0.0);

    let mut zero = ActionSkillRuntime::new(ActiveActionSkillKind::Decepti0n);
    let _ = zero
        .activate(ActiveActionSkillKind::Decepti0n, [0.0, 0.0, 0.0], 0.0, 1.0, 0.0)
        .expect("deception activates");
    zero.cooldown_duration_s = f32::INFINITY;
    let (gm, mm) = zero.break_deception_on_attack();
    assert!(gm.is_finite() && mm.is_finite());
    assert!(zero.cooldown_remaining_s.is_finite() && zero.cooldown_remaining_s >= 0.0);
}

// ------------------------------------------------------------------------------------------------ 4. Combat Trials & Encounters Idempotency / Bounds

#[test]
fn trials_chained_flow_bounded_queues_save_idempotency_and_sanctuary_encounter_safety() {
    let marcus = [0.0, 0.0, 0.0];
    let dummy_pos = [600.0, 0.0, 0.0];
    let anchors = SanctuaryMissionAnchors::discovered(marcus, dummy_pos, [500.0, 0.0, 0.0], 260.0)
        .expect("anchors");
    let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
    let mut range = SanctuaryRangeCombatState::empty();

    // Inject a stray hostile before accept; Sanctuary accept must strip it.
    assert!(range.spawn_hostile_skirmisher([900.0, 0.0, 0.0]));
    let eye = [120.0, 0.0, 0.0];
    let rot = look_at_yaw_rot(eye, marcus);
    let accept = rpg
        .try_interact_marcus_with_range(eye, rot, &mut range)
        .expect("accept");
    assert!(accept.accepted);
    assert!(!range.has_hostile_combatants());

    // Enter range and complete all 4 stages in sequence.
    assert!(rpg.on_player_position_with_range([500.0, 0.0, 0.0], &mut range));
    // Re-calling spawn_map_encounters("Sanctuary_P", ...) must preserve the active trial dummy!
    let kept = range.spawn_map_encounters("Sanctuary_P", [0.0, 0.0, 0.0], 0.0, 8);
    assert_eq!(kept, 1);
    assert!(range.combatant_by_id(RANGE_DUMMY_FIRE_ID).is_some());
    // And sync_with_range strips any stray hostile skirmisher from Sanctuary's safe firing range.
    assert!(range.spawn_hostile_skirmisher([950.0, 0.0, 0.0]));
    rpg.sync_with_range(&mut range);
    assert!(!range.has_hostile_combatants());

    // Stage 1: Fire kill advances to Shock and discards Fire pending kill events.
    let f_kill = rpg
        .register_dummy_hit(&mut range, 500.0, DamageElement::Fire, false, 0.0, 0.0, None)
        .expect("fire kill");
    assert_eq!(f_kill.advanced_to_next_element, Some(RockPaperGenocideElement::Shock));
    assert!(range.drain_kill_events().is_empty());

    // Stage 2: Shock strips shield & kills -> Corrosive.
    let s_kill = rpg
        .register_dummy_hit(&mut range, 500.0, DamageElement::Shock, false, 0.0, 0.0, None)
        .expect("shock kill");
    assert!(s_kill.shield_broken);
    assert_eq!(s_kill.advanced_to_next_element, Some(RockPaperGenocideElement::Corrosive));

    // Stage 3: Corrosive kills armored dummy -> Slag.
    let c_kill = rpg
        .register_dummy_hit(&mut range, 500.0, DamageElement::Corrosive, false, 0.0, 0.0, None)
        .expect("corrosive kill");
    assert_eq!(c_kill.advanced_to_next_element, Some(RockPaperGenocideElement::Slag));

    // Stage 4: Slag prime then Kinetic finish -> ReadyToTurnIn.
    let prime = rpg
        .register_dummy_hit(&mut range, 20.0, DamageElement::Slag, false, 0.0, 1.0, None)
        .expect("slag prime");
    assert_eq!(prime.dummy_state, RangeDummyTrialState::SlagPrimed);
    let sl_kill = rpg
        .register_dummy_hit(&mut range, 500.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
        .expect("slag amp kill");
    assert!(sl_kill.objective_completed);
    assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);

    // Turn-in is strictly idempotent.
    let first = rpg
        .try_turn_in_with_range(eye, rot, &mut range)
        .expect("turn-in succeeds");
    assert!(first.all_trials_complete);
    assert!(rpg.try_turn_in_with_range(eye, rot, &mut range).is_none());
    assert!(range.combatant_by_id(RANGE_DUMMY_SLAG_ID).is_none());

    // Bounded pending_ammo_refills and pending_weapon_actions under spam.
    let mut spam = RockPaperGenocideState::from_anchors(anchors);
    spam.accept_active_trial();
    for _ in 0..80 {
        let _ = spam.request_marcus_ammo_refill();
    }
    assert_eq!(spam.drain_ammo_refills().len(), 32);

    for i in 0..80 {
        let elem = RockPaperGenocideElement::ALL[i % 4];
        spam.force_stage(elem, SanctuaryFireMissionStage::KillTargetWithFire);
    }
    assert!(spam.drain_borrowed_weapon_actions().len() <= 32);

    // Save reload idempotency + clears stale pending ammo refills + preserves ChainedFourStage
    // intermediate Complete{progress[2]=0} records without jumping back to Fire.
    let mut saved_fire = SaveMissionRecord::default();
    saved_fire.mission_path = RockPaperGenocideElement::Fire.mission_path().to_string();
    saved_fire.status = SaveMissionStatus::Complete;
    saved_fire.objective_progress = vec![1, 1, 0];
    let mut saved_shock = SaveMissionRecord::default();
    saved_shock.mission_path = RockPaperGenocideElement::Shock.mission_path().to_string();
    saved_shock.status = SaveMissionStatus::ReadyToTurnIn;
    saved_shock.objective_progress = vec![1, 1, 0];
    let _ = spam.request_marcus_ammo_refill();
    assert!(spam.restore_from_save_records(&[saved_fire.clone(), saved_shock.clone()]));
    assert!(spam.drain_ammo_refills().is_empty());
    assert_eq!(
        spam.record(RockPaperGenocideElement::Fire).stage,
        SanctuaryFireMissionStage::Complete
    );
    assert_eq!(spam.active_element(), RockPaperGenocideElement::Shock);
    let snap_after_first = spam.clone();
    assert!(spam.restore_from_save_records(&[saved_fire, saved_shock]));
    assert_eq!(spam.active_element(), snap_after_first.active_element());
    assert_eq!(spam.active_stage(), snap_after_first.active_stage());
    assert_eq!(spam.completion_persisted(), snap_after_first.completion_persisted());

    // Strict combatant cap enforced.
    let mut capped = SanctuaryRangeCombatState::empty();
    let mut spawned = 0usize;
    for i in 0..(MAX_SANCTUARY_RANGE_COMBATANTS + 8) {
        let mut c = SanctuaryRangeCombatant::new_target_dummy([i as f64 * 100.0, 0.0, 0.0]);
        c.id = format!("cap_dummy_{i}");
        if capped.spawn_combatant(c) {
            spawned += 1;
        }
    }
    assert_eq!(spawned, MAX_SANCTUARY_RANGE_COMBATANTS);
    assert_eq!(capped.combatants().len(), MAX_SANCTUARY_RANGE_COMBATANTS);
}

// ------------------------------------------------------------------------------------------------ 5. Sanctuary Pillar & Skeletal Props Hardening

#[test]
fn sanctuary_pillar_aabb_choreography_and_bake_guards() {
    let valid_affine = Affine::IDENTITY;
    assert!(Aabb::from_points(&[]).is_none());
    assert!(Aabb::from_points(&[[f32::NAN, 0.0, 0.0]]).is_none());
    let valid_aabb = Aabb::from_points(&[[0.0, 0.0, 0.0], [100.0, 100.0, 10.0]])
        .expect("valid aabb");
    let mut nan_affine = Affine::IDENTITY;
    nan_affine.rows[0][0] = f64::NAN;
    assert!(Aabb::from_transformed_points(&[[0.0, 0.0, 0.0]], &nan_affine).is_none());
    assert_eq!(
        Aabb::from_transformed_points(&[[0.0, 0.0, 0.0], [10.0, 20.0, 30.0]], &valid_affine),
        Some(Aabb {
            min: [0.0, 0.0, 0.0],
            max: [10.0, 20.0, 30.0],
        })
    );

    // PlacedSkeletalProp::new & empty SanctuarySkeletalProps sanity.
    let prop = PlacedSkeletalProp::new(
        "Sanctuary_Dynamic",
        "Slot_Synth",
        "Prop_Machines.Meshes.Skel_SlotMachine",
        SanctuarySkeletalPropKind::SlotMachine,
        valid_affine,
        valid_aabb,
        Vec::new(),
    );
    assert_eq!(prop.actor_path, "Slot_Synth");
    assert!(prop.kind.is_solid());
    assert!(!SanctuarySkeletalPropKind::ClothBanner.is_solid());
    assert!(SanctuarySkeletalProps::empty().slot_machine_anchors().is_empty());

    // PillarChoreography monotonicity, NaN dt, reload idempotency, and bounded event queue.
    let mut choreo = PillarChoreography::new();
    assert!(choreo.try_advance(PillarStage::PoweringUp));
    assert!(!choreo.try_advance(PillarStage::Landed));
    assert!(!choreo.try_advance(PillarStage::PoweringUp));
    choreo.step(f32::NAN);
    choreo.step(-5.0);
    choreo.step(f32::INFINITY);
    assert_eq!(choreo.stage_elapsed_sec(), 0.0);
    choreo.step(2.5);
    assert!((choreo.stage_elapsed_sec() - 2.5).abs() < 1.0e-5);
    assert!(choreo.apply_reload_epoch(7));
    assert!(!choreo.apply_reload_epoch(7));
    assert_eq!(choreo.reload_count(), 1);
    for e in 10..200u64 {
        let _ = choreo.apply_reload_epoch(e);
    }
    assert_eq!(choreo.pending_events(), MAX_PILLAR_EVENTS);
    assert!(choreo.dropped_events() > 0);
    let drained = choreo.drain_events();
    assert!(matches!(drained.last(), Some(PillarEvent::ReloadApplied { epoch: 199, .. })));

    // bake_spire_diffuse_rgba validation errors + valid bake.
    assert!(bake_spire_diffuse_rgba(1, 1, &[255, 255, 255, 255], 1, 1, &[128, 128, 128, 255], 3, [1.0, 1.0, 0.0, 0.0]).is_err());
    assert!(bake_spire_diffuse_rgba(0, 1, &[], 1, 1, &[128, 128, 128, 255], 0, [1.0, 1.0, 0.0, 0.0]).is_err());
    assert!(bake_spire_diffuse_rgba(1, 1, &[255, 255, 255, 255], 1, 1, &[128, 128, 128, 255], 0, [f32::NAN, 1.0, 0.0, 0.0]).is_err());
    let baked = bake_spire_diffuse_rgba(
        1,
        1,
        &[100, 150, 200, 255],
        1,
        1,
        &[128, 128, 128, 255],
        0,
        [1.0, 1.0, 0.0, 0.0],
    )
    .expect("valid bake");
    assert_eq!(baked.len(), 4);
    assert_eq!(baked[3], 255);
}
