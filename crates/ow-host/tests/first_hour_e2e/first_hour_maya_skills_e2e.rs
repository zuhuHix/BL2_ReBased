//! Synthetic E2E Tests for Maya Lv 5-10 First-Hour Skill Tree Mechanics Parity
//! (Motion / Harmony / Cataclysm Tier 1 & Tier 2 Live Stat Effects, Sweet Release Orbs,
//! Tier-2 Gating, Respec Reset, Bidirectional `skills_movie` <-> `skill_effects` Sync,
//! and `Pawn_BoomBoom` Unliftable Boss Classification).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium).
//!
//! Uses exclusively synthetic skill trees and invented combat targets (`AGENTS.md` Rule 9).
//! Zero Gearbox payloads, zero verbatim descriptions, zero config-path literals.
//! Unverified host tunings remain labeled `UNVERIFIED` in the owning modules.

use ow_host::inventory_movie::status_tabs::{MayaSkillTreeState, SkillSpendError};
use ow_host::pause_movie::VaultHunterClass;
use ow_host::skill_effects::{
    ActionSkillEffectEvent, ActionSkillRuntime, MAYA_ACTION_SKILL_UNLOCK_LEVEL, MayaCombatEvent,
    MayaSkillBranch, MayaSkillId, PhaselockActivationOutcome, PhaselockEnemySample,
    PhaselockTargetKind, SWEET_RELEASE_HEAL_MISSING_PCT, SkillEffectModifiers,
    classify_phaselock_target, eval_sweet_release_orbs, is_maya_phaselock_unlocked_at_level,
    validate_maya_build,
};
use ow_host::skills_movie::{
    LoadedSkillsRuntime, RespecConfirmState, SkillsInputAction, SkillsNavOutcome, TierLockReason,
    apply_maya_ranks_to_tree, branch_tier_lock_visuals, selected_tier_lock_preview,
    sync_skill_modifiers_from_tree, tier_lock_preview_for_node,
};

const EPS: f32 = 1e-4;

fn assert_near(actual: f32, expected: f32, label: &str) {
    assert!(
        actual.is_finite() && (actual - expected).abs() < EPS,
        "{label}: expected {expected}, got {actual}"
    );
}

// ==================================================================================================
// 1. Lv 1-5 Progression: Level 5 Unlocks Phaselock & Opens Tier 1 Across All 3 Trees
// ==================================================================================================

#[test]
fn maya_level_5_unlocks_phaselock_and_opens_tier_1_trees() {
    // Levels 1..=4: 0 skill points, Phaselock cannot be unlocked, Tier 1 is locked.
    for lvl in 1u8..MAYA_ACTION_SKILL_UNLOCK_LEVEL {
        assert!(!is_maya_phaselock_unlocked_at_level(lvl, 0));
        assert!(!is_maya_phaselock_unlocked_at_level(lvl, 1));
    }

    let mut rt = LoadedSkillsRuntime::synthetic_fallback(4);
    assert_eq!(rt.tree.available_points(), 0);
    assert!(!rt.tree.action_skill_unlocked());
    assert_eq!(
        rt.tree.allocate_action_skill(),
        Err(SkillSpendError::NoSkillPoints)
    );
    let preview_lv4 = selected_tier_lock_preview(&rt.tree).expect("Lv 4 Phaselock lock preview");
    assert!(matches!(
        preview_lv4.reason,
        TierLockReason::LevelTooLow {
            current_level: 4,
            required_level: 5
        }
    ));

    // Reaching Level 5 grants the 1st skill point.
    rt.tree.set_player_level(5);
    assert_eq!(rt.tree.available_points(), 1);

    // Attempting to spend in Motion Tier 1 (Ward) before unlocking Phaselock is refused.
    assert!(rt.tree.select_node(0, 0));
    assert_eq!(
        rt.tree.allocate_selected(),
        Err(SkillSpendError::ActionSkillLocked)
    );
    let tree_lock = tier_lock_preview_for_node(&rt.tree, 0, 0).expect("ActionSkillRequired lock");
    assert!(matches!(
        tree_lock.reason,
        TierLockReason::ActionSkillRequired { .. }
    ));

    // Spend the Level 5 point on Phaselock via skills_movie input + live modifier sync.
    assert!(rt.tree.select_action_skill());
    let mut mods = SkillEffectModifiers::default();
    let (outcome, changed) =
        rt.handle_input_and_sync_modifiers(SkillsInputAction::SpendPoint, &mut mods);
    assert_eq!(outcome, SkillsNavOutcome::Spent { new_rank: 1 });
    assert!(changed);
    assert!(rt.tree.action_skill_unlocked());
    assert_eq!(rt.tree.available_points(), 0);
    assert!(is_maya_phaselock_unlocked_at_level(
        5,
        rt.tree.action_skill().rank
    ));
    assert!(mods.phaselock_unlocked);
    assert_eq!(mods.revision, rt.tree.revision());

    // Tier 1 (tier 0) is now unlocked in Motion, Harmony, and Cataclysm; Tier 2 (tier 1) stays locked.
    for branch_idx in 0..3 {
        let visuals = branch_tier_lock_visuals(&rt.tree, branch_idx);
        assert!(visuals.len() >= 2);
        assert!(visuals[0].unlocked, "branch {branch_idx} Tier 1 must unlock after Phaselock");
        assert_eq!(visuals[0].required_points, 0);
        assert!(!visuals[1].unlocked, "branch {branch_idx} Tier 2 must require 5 points");
        assert_eq!(visuals[1].required_points, 5);
    }
}

// ==================================================================================================
// 2. Lv 6-10 Tier-1 Skill Stat Math: Exact SkillEffectModifiers Across All 6 Tier-1 Skills
// ==================================================================================================

#[test]
fn maya_tier_1_all_six_skills_produce_exact_skill_effect_modifiers() {
    // Motion Tier 1: Ward (+5%/rank Shield Capacity, -8%/rank Shield Recharge Delay via reciprocal).
    for rank in 1u8..=5 {
        let mut tree = MayaSkillTreeState::new_maya_fallback(10);
        let mods = apply_maya_ranks_to_tree(&mut tree, true, &[(MayaSkillId::Ward, rank)])
            .expect("apply Ward");
        let g = f32::from(rank);
        assert_near(mods.shield_capacity_bonus, 0.05 * g, "Ward shield_capacity_bonus");
        assert_near(
            mods.shield_capacity_multiplier(),
            1.0 + 0.05 * g,
            "Ward shield_capacity_multiplier",
        );
        assert_near(
            mods.shield_recharge_delay_bonus,
            -0.08 * g,
            "Ward shield_recharge_delay_bonus",
        );
        // Live BL2 verified reciprocal delay scaling: delay = base / (1 + 0.08 * g), strictly > 0.
        let expected_delay_mult = 1.0 / (1.0 + 0.08 * g);
        assert_near(
            mods.shield_recharge_delay_multiplier(),
            expected_delay_mult,
            "Ward shield_recharge_delay_multiplier",
        );
        assert!(mods.shield_recharge_delay_multiplier() > 0.0);
    }

    // Motion Tier 1: Accelerate (+3%/rank Gun Damage, +4%/rank Bullet Speed).
    for rank in 1u8..=5 {
        let mut tree = MayaSkillTreeState::new_maya_fallback(10);
        let mods = apply_maya_ranks_to_tree(&mut tree, true, &[(MayaSkillId::Accelerate, rank)])
            .expect("apply Accelerate");
        let g = f32::from(rank);
        let w = mods.to_weapon_modifiers(false);
        assert_near(mods.gun_damage_bonus, 0.03 * g, "Accelerate gun_damage_bonus");
        assert_near(
            mods.projectile_speed_bonus,
            0.04 * g,
            "Accelerate projectile_speed_bonus",
        );
        assert_near(w.gun_damage_mult, 1.0 + 0.03 * g, "Accelerate gun_damage_mult");
        assert_near(
            w.projectile_speed_mult,
            1.0 + 0.04 * g,
            "Accelerate projectile_speed_mult",
        );
    }

    // Harmony Tier 1: Mind's Eye (+5%/rank Crit Damage, +6%/rank Melee Damage).
    for rank in 1u8..=5 {
        let mut tree = MayaSkillTreeState::new_maya_fallback(10);
        let mods = apply_maya_ranks_to_tree(&mut tree, true, &[(MayaSkillId::MindsEye, rank)])
            .expect("apply Mind's Eye");
        let g = f32::from(rank);
        let w = mods.to_weapon_modifiers(false);
        assert_near(mods.crit_damage_bonus, 0.05 * g, "Mind's Eye crit_damage_bonus");
        assert_near(mods.melee_damage_bonus, 0.06 * g, "Mind's Eye melee_damage_bonus");
        assert_near(w.crit_damage_mult, 1.0 + 0.05 * g, "Mind's Eye crit_damage_mult");
        assert_near(
            mods.melee_damage_multiplier(),
            1.0 + 0.06 * g,
            "Mind's Eye melee_damage_multiplier",
        );
    }

    // Harmony Tier 1: Sweet Release (1 orb per rank, each healing up to 15% max HP / missing HP).
    for rank in 1u8..=5 {
        let mut tree = MayaSkillTreeState::new_maya_fallback(10);
        let mods = apply_maya_ranks_to_tree(&mut tree, true, &[(MayaSkillId::SweetRelease, rank)])
            .expect("apply Sweet Release");
        assert_eq!(mods.effective_rank(MayaSkillId::SweetRelease), rank);
        assert_near(
            mods.phaselock_kill_heal_pct,
            SWEET_RELEASE_HEAL_MISSING_PCT * f32::from(rank),
            "Sweet Release phaselock_kill_heal_pct",
        );
        let orbs = mods
            .sweet_release_orb_payload(0.0, 200.0)
            .expect("Sweet Release orb payload");
        assert_eq!(orbs.orb_count, rank);
        assert_near(orbs.heal_per_orb, 30.0, "Sweet Release 15% of 200 max HP per orb");
        assert_near(
            orbs.total_potential_heal,
            (30.0 * f32::from(rank)).min(200.0),
            "Sweet Release total heal capped at missing HP",
        );
    }

    // Cataclysm Tier 1: Flicker (+6%/rank Elemental Effect Chance).
    for rank in 1u8..=5 {
        let mut tree = MayaSkillTreeState::new_maya_fallback(10);
        let mods = apply_maya_ranks_to_tree(&mut tree, true, &[(MayaSkillId::Flicker, rank)])
            .expect("apply Flicker");
        let g = f32::from(rank);
        let w = mods.to_weapon_modifiers(false);
        assert_near(
            mods.elemental_chance_bonus,
            0.06 * g,
            "Flicker elemental_chance_bonus",
        );
        assert_near(
            w.elemental_chance_mult,
            1.0 + 0.06 * g,
            "Flicker elemental_chance_mult",
        );
    }

    // Cataclysm Tier 1: Foresight (+4%/rank Magazine Size, +5%/rank Reload Speed).
    for rank in 1u8..=5 {
        let mut tree = MayaSkillTreeState::new_maya_fallback(10);
        let mods = apply_maya_ranks_to_tree(&mut tree, true, &[(MayaSkillId::Foresight, rank)])
            .expect("apply Foresight");
        let g = f32::from(rank);
        let w = mods.to_weapon_modifiers(false);
        assert_near(mods.mag_size_bonus, 0.04 * g, "Foresight mag_size_bonus");
        assert_near(mods.reload_speed_bonus, 0.05 * g, "Foresight reload_speed_bonus");
        assert_near(w.mag_size_mult, 1.0 + 0.04 * g, "Foresight mag_size_mult");
        assert_near(w.reload_speed_mult, 1.0 + 0.05 * g, "Foresight reload_speed_mult");
    }

    // Mixed Lv 10 build (1 Phaselock + 5 points across Motion/Harmony/Cataclysm Tier 1).
    let mut mixed_tree = MayaSkillTreeState::new_maya_fallback(10);
    let mixed_mods = apply_maya_ranks_to_tree(
        &mut mixed_tree,
        true,
        &[
            (MayaSkillId::Ward, 1),
            (MayaSkillId::Accelerate, 1),
            (MayaSkillId::MindsEye, 1),
            (MayaSkillId::SweetRelease, 1),
            (MayaSkillId::Foresight, 1),
        ],
    )
    .expect("mixed Lv 10 build");
    assert_eq!(mixed_tree.total_points_spent(), 6);
    assert_eq!(mixed_tree.available_points(), 0);
    assert_near(mixed_mods.shield_capacity_multiplier(), 1.05, "mixed Ward cap");
    assert_near(
        mixed_mods.shield_recharge_delay_multiplier(),
        1.0 / 1.08,
        "mixed Ward delay",
    );
    let mw = mixed_mods.to_weapon_modifiers(false);
    assert_near(mw.gun_damage_mult, 1.03, "mixed Accelerate dmg");
    assert_near(mw.projectile_speed_mult, 1.04, "mixed Accelerate speed");
    assert_near(mw.crit_damage_mult, 1.05, "mixed Mind's Eye crit");
    assert_near(mixed_mods.melee_damage_multiplier(), 1.06, "mixed Mind's Eye melee");
    assert_near(mw.mag_size_mult, 1.04, "mixed Foresight mag");
    assert_near(mw.reload_speed_mult, 1.05, "mixed Foresight reload");
    assert_eq!(mixed_mods.effective_rank(MayaSkillId::SweetRelease), 1);
}

// ==================================================================================================
// 3. Sweet Release Orb Healing on Phaselock Kill (ActionSkillRuntime + eval_sweet_release_orbs)
// ==================================================================================================

#[test]
fn sweet_release_spawns_life_orbs_and_heals_on_phaselock_kill() {
    let mut tree = MayaSkillTreeState::new_maya_fallback(9); // Lv 9 -> 5 points (1 Phaselock + 4 Sweet Release)
    let mods = apply_maya_ranks_to_tree(&mut tree, true, &[(MayaSkillId::SweetRelease, 4)])
        .expect("Lv 9 Sweet Release 4/5");

    // 1. Standalone orb evaluator at partial HP (100/300 -> missing 200 -> 30 HP/orb * 4 = 120 HP).
    let orb_event = eval_sweet_release_orbs(&mods, [500.0, 0.0, 90.0], [0.0, 0.0, 90.0], 100.0, 300.0)
        .expect("Sweet Release orb event");
    assert_eq!(orb_event.orb_count, 4);
    assert_near(orb_event.heal_per_orb, 30.0, "Sweet Release partial-HP heal per orb");
    assert_near(orb_event.total_heal, 120.0, "Sweet Release partial-HP total heal");

    // 2. Full ActionSkillRuntime Phaselock cast -> enemy killed -> Sweet Release HealPlayer + Orbs!
    let mut runtime = ActionSkillRuntime::for_class(VaultHunterClass::Siren);
    runtime.set_player_level(9);
    runtime.set_player_max_health(300.0);
    runtime.set_maya_modifiers(mods);

    let bandit = PhaselockEnemySample {
        id: 42,
        position: [600.0, 0.0, 90.0],
        alive: true,
        target_kind: classify_phaselock_target(false, "Pawn_BanditMarauder"),
    };
    assert_eq!(bandit.target_kind, PhaselockTargetKind::StandardLiftable);

    let cast = runtime.activate_phaselock_detailed([0.0, 0.0, 90.0], &[bandit], Some(&mods));
    assert!(matches!(cast, PhaselockActivationOutcome::Lifted(_)));

    let (action_events, maya_events) = runtime.on_phaselock_target_killed_with_subsequence(
        bandit.position,
        &[],
        1.0,
        Some(&mods),
    );
    let heal_amount = action_events
        .iter()
        .find_map(|ev| match *ev {
            ActionSkillEffectEvent::HealPlayer { amount } => Some(amount),
            _ => None,
        })
        .expect("Sweet Release must emit HealPlayer event on Phaselock kill");
    // 4 ranks * 15% * 300 max HP = 180 HP.
    assert_near(heal_amount, 180.0, "Sweet Release runtime HealPlayer");

    let orbs = maya_events
        .iter()
        .find_map(|ev| match *ev {
            MayaCombatEvent::SweetReleaseOrbs { payload } => Some(payload),
            _ => None,
        })
        .expect("Sweet Release must emit SweetReleaseOrbs event on Phaselock kill");
    assert_eq!(orbs.orb_count, 4);
    assert_near(orbs.heal_per_orb, 45.0, "Sweet Release 15% of 300 max HP per orb");
    assert_near(orbs.total_potential_heal, 180.0, "Sweet Release 4-orb total heal");
}

// ==================================================================================================
// 4. Tier-2 Gating at Exactly 5 Points Spent in Each Tree (Motion / Harmony / Cataclysm)
// ==================================================================================================

#[test]
fn tier_2_unlocks_at_exactly_5_points_in_tree_and_stays_locked_at_4() {
    let mut rt = LoadedSkillsRuntime::synthetic_fallback(11); // 7 points: 1 Phaselock + 6 tree pts
    assert_eq!(rt.tree.allocate_action_skill(), Ok(1));

    // Spend 4 points in Motion Tier 1 (Ward 2 + Accelerate 2).
    assert!(rt.tree.select_node(0, 0)); // Ward
    assert_eq!(rt.tree.allocate_selected(), Ok(1));
    assert_eq!(rt.tree.allocate_selected(), Ok(2));
    assert!(rt.tree.select_node(0, 1)); // Accelerate
    assert_eq!(rt.tree.allocate_selected(), Ok(1));
    assert_eq!(rt.tree.allocate_selected(), Ok(2));
    assert_eq!(rt.tree.points_in_tree(0), 4);

    // Motion Tier 2 (Suspension, node 2) must be LOCKED at 4 points.
    assert!(!rt.tree.is_tier_unlocked(0, 1));
    assert!(rt.tree.select_node(0, 2)); // Suspension
    assert_eq!(
        rt.tree.allocate_selected(),
        Err(SkillSpendError::TierLocked {
            required_points: 5,
            current_points: 4,
        })
    );
    let preview = tier_lock_preview_for_node(&rt.tree, 0, 2).expect("4/5 tier lock preview");
    assert!(preview.message.contains("Need 1 more point in Motion"));

    // Spend the 5th point in Motion Tier 1 (Ward -> 3/5).
    assert!(rt.tree.select_node(0, 0));
    assert_eq!(rt.tree.allocate_selected(), Ok(3));
    assert_eq!(rt.tree.points_in_tree(0), 5);

    // Motion Tier 2 is now UNLOCKED, while Harmony & Cataclysm Tier 2 stay LOCKED!
    assert!(rt.tree.is_tier_unlocked(0, 1));
    assert!(!rt.tree.is_tier_unlocked(1, 1));
    assert!(!rt.tree.is_tier_unlocked(2, 1));
    assert!(tier_lock_preview_for_node(&rt.tree, 0, 2).is_none());

    // Spending 1 point in Motion Tier 2 (Suspension) now succeeds and extends Phaselock duration!
    assert!(rt.tree.select_node(0, 2));
    let mut mods = SkillEffectModifiers::default();
    let (outcome, changed) =
        rt.handle_input_and_sync_modifiers(SkillsInputAction::SpendPoint, &mut mods);
    assert_eq!(outcome, SkillsNavOutcome::Spent { new_rank: 1 });
    assert!(changed);
    assert_near(mods.phaselock_duration(5.0), 5.5, "Suspension rank 1 (+0.5s)");

    // Validate the clean-room build validator agrees for all 3 branches.
    assert!(validate_maya_build(
        true,
        &[(MayaSkillId::Ward, 4), (MayaSkillId::Suspension, 1)]
    )
    .is_err());
    assert!(validate_maya_build(
        true,
        &[(MayaSkillId::Ward, 5), (MayaSkillId::Suspension, 1)]
    )
    .is_ok());
    assert!(validate_maya_build(
        true,
        &[(MayaSkillId::MindsEye, 5), (MayaSkillId::Wreck, 1)]
    )
    .is_ok());
    assert!(validate_maya_build(
        true,
        &[(MayaSkillId::Flicker, 5), (MayaSkillId::Helios, 1)]
    )
    .is_ok());
}

// ==================================================================================================
// 5. Respec Reset & Bidirectional Sync (`skills_movie` <-> `skill_effects`) + Zero NaN/Neg Divisors
// ==================================================================================================

#[test]
fn respec_resets_modifiers_to_zero_and_bidirectional_sync_is_atomic() {
    let mut rt = LoadedSkillsRuntime::synthetic_fallback(10); // 6 points
    let mut mods = SkillEffectModifiers::default();

    // Reverse sync (`skill_effects` -> `skills_movie`): valid Lv 10 build.
    let synced = apply_maya_ranks_to_tree(
        &mut rt.tree,
        true,
        &[
            (MayaSkillId::Ward, 3),
            (MayaSkillId::Accelerate, 2),
        ],
    )
    .expect("valid reverse sync");
    assert!(sync_skill_modifiers_from_tree(&rt.tree, &mut mods));
    assert_eq!(mods, synced);
    assert_eq!(rt.tree.total_points_spent(), 6);
    assert_eq!(rt.tree.available_points(), 0);
    assert!(!mods.is_neutral());

    // Reverse sync with an invalid Tier-2 build (only 4 pts in Motion) must roll back untouched!
    let before_invalid = rt.tree.clone();
    let err = apply_maya_ranks_to_tree(
        &mut rt.tree,
        true,
        &[
            (MayaSkillId::Ward, 4),
            (MayaSkillId::Suspension, 1),
        ],
    )
    .expect_err("Tier 2 with 4 lower-tier points must fail");
    assert!(matches!(err, SkillSpendError::TierLocked { .. }));
    assert_eq!(rt.tree, before_invalid, "failed reverse sync must roll back atomically");

    // Two-step Quick-Change respec confirmation (`skills_movie` -> `skill_effects`).
    let mut respec = RespecConfirmState::default();
    let mut cash = 1_000u32;
    let summary = respec.request(&rt.tree, cash);
    assert!(summary.can_respec());
    assert_eq!(summary.refunded_points, 6);
    let executed = respec
        .confirm(&mut rt.tree, &mut cash)
        .expect("respec confirm succeeds");
    assert_eq!(executed.refunded_points, 6);
    assert!(cash < 1_000);
    assert_eq!(rt.tree.total_points_spent(), 0);
    assert_eq!(rt.tree.available_points(), 6);
    assert!(!rt.tree.action_skill_unlocked());
    assert!(rt.tree.is_action_skill_selected());

    // Forward sync resets all modifiers cleanly to 0 / 1.0x neutral!
    assert!(rt.sync_skill_modifiers(&mut mods));
    assert!(mods.is_neutral(), "respec must reset all modifiers and ranks to 0");
    assert_near(mods.shield_capacity_multiplier(), 1.0, "post-respec shield cap");
    assert_near(mods.shield_recharge_delay_multiplier(), 1.0, "post-respec delay");
    assert_near(mods.phaselock_duration(5.0), 5.0, "post-respec duration");
    assert_near(mods.phaselock_cooldown(13.0), 13.0, "post-respec cooldown");
    assert_near(mods.melee_damage_multiplier(), 1.0, "post-respec melee");

    // Poison / extreme negative / NaN divisor guards remain strictly finite and > 0.
    let poison = SkillEffectModifiers {
        shield_capacity_bonus: f32::NAN,
        shield_recharge_delay_bonus: -9999.0,
        cooldown_rate_bonus: -1.0,
        gun_damage_bonus: f32::NEG_INFINITY,
        reload_speed_bonus: f32::INFINITY,
        crit_damage_bonus: f32::NAN,
        ..SkillEffectModifiers::default()
    };
    assert!(poison.shield_capacity_multiplier().is_finite() && poison.shield_capacity_multiplier() > 0.0);
    assert!(
        poison.shield_recharge_delay_multiplier().is_finite()
            && poison.shield_recharge_delay_multiplier() > 0.0
    );
    assert!(poison.phaselock_cooldown(13.0).is_finite() && poison.phaselock_cooldown(13.0) > 0.0);
    assert!(poison.phaselock_duration(5.0).is_finite() && poison.phaselock_duration(5.0) > 0.0);
    let pw = poison.to_weapon_modifiers(true);
    assert!(pw.gun_damage_mult.is_finite() && pw.gun_damage_mult > 0.0);
    assert!(pw.reload_speed_mult.is_finite() && pw.reload_speed_mult > 0.0);
    assert!(pw.crit_damage_mult.is_finite() && pw.crit_damage_mult > 0.0);
}

// ==================================================================================================
// 6. `@reviewer` #35 Polish: `Pawn_BoomBoom` Classified as UnliftableBoss Even When `is_boss == false`
// ==================================================================================================

#[test]
fn pawn_boomboom_is_classified_as_unliftable_boss_even_without_boss_flag() {
    assert_eq!(
        classify_phaselock_target(false, "Pawn_BoomBoom"),
        PhaselockTargetKind::UnliftableBoss
    );
    assert_eq!(
        classify_phaselock_target(false, "GD_Population_BoomBoom.Pawn_BoomBoom"),
        PhaselockTargetKind::UnliftableBoss
    );
    assert_eq!(
        classify_phaselock_target(false, "boomboom"),
        PhaselockTargetKind::UnliftableBoss
    );
    // Standard non-boss enemy remains liftable.
    assert_eq!(
        classify_phaselock_target(false, "Pawn_BanditMarauder"),
        PhaselockTargetKind::StandardLiftable
    );

    // End-to-end Phaselock cast against cooked `Pawn_BoomBoom` (`is_boss == false`) triggers
    // instant boss blast + shorter cooldown rather than lifting.
    let mods = SkillEffectModifiers::from_maya_ranks(true, &[(MayaSkillId::Ward, 3)]);
    let mut runtime = ActionSkillRuntime::for_class(VaultHunterClass::Siren);
    runtime.set_player_level(6);
    runtime.set_maya_modifiers(mods);

    let boom_boom = PhaselockEnemySample {
        id: 77,
        position: [750.0, 0.0, 90.0],
        alive: true,
        target_kind: classify_phaselock_target(false, "Pawn_BoomBoom"),
    };
    match runtime.activate_phaselock_detailed([0.0, 0.0, 90.0], &[boom_boom], Some(&mods)) {
        PhaselockActivationOutcome::BossInstantBlast(plan) => {
            assert!(!plan.lifts_target);
            assert!(plan.direct_burst_damage > 0.0);
            assert!(plan.cooldown_sec > 0.0 && plan.cooldown_sec < 13.0);
        }
        other => panic!("expected BossInstantBlast for Pawn_BoomBoom, got {other:?}"),
    }

    // Verify canonical branch/tier/column mapping covers all 6 Tier-1 skills cleanly.
    assert_eq!(
        MayaSkillId::from_branch_tier_col(MayaSkillBranch::Motion, 0, 0),
        Some(MayaSkillId::Ward)
    );
    assert_eq!(
        MayaSkillId::from_branch_tier_col(MayaSkillBranch::Motion, 0, 2),
        Some(MayaSkillId::Accelerate)
    );
    assert_eq!(
        MayaSkillId::from_branch_tier_col(MayaSkillBranch::Harmony, 0, 0),
        Some(MayaSkillId::MindsEye)
    );
    assert_eq!(
        MayaSkillId::from_branch_tier_col(MayaSkillBranch::Harmony, 0, 2),
        Some(MayaSkillId::SweetRelease)
    );
    assert_eq!(
        MayaSkillId::from_branch_tier_col(MayaSkillBranch::Cataclysm, 0, 0),
        Some(MayaSkillId::Flicker)
    );
    assert_eq!(
        MayaSkillId::from_branch_tier_col(MayaSkillBranch::Cataclysm, 0, 2),
        Some(MayaSkillId::Foresight)
    );
}
