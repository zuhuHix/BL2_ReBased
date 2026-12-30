//! Wave 17 #3 E2E tests: Maya Siren Action Skill Depth — Immune-Boss Phaselock Instant Blast,
//! Converge Pull + Stagger, Helios (up to 11/5), Ruin Simultaneous Detonation, Sweet Release
//! Homing Healing Orbs, Cloud Kill Bounded Multi-Cloud Tracker, Sub-Sequence Chain Cap,
//! Thoughtlock Faction-Flip Aggro, and Skills UI Boosted Rank (`8/5`) + Cooldown/Duration Preview.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! Clean-room synthetic fixtures only (`AGENTS.md` rules 1 & 9).

use ow_assets::skill_tree::SkillTreeStrings;
use ow_host::inventory_movie::status_tabs::MayaSkillTreeState;
use ow_host::pause_movie::VaultHunterClass;
use ow_host::skill_effects::{
    ActionSkillPhase, ActionSkillRuntime, CLOUD_KILL_MAX_ACTIVE_CLOUDS,
    CLOUD_KILL_WAVE17_COOLDOWN_SEC, CLOUD_KILL_WAVE17_DURATION_SEC, CONVERGE_STAGGER_RADIUS_UU,
    CloudKillTracker, LiveMayaSkillModifiers, MAX_BOOSTED_SKILL_RANK, MayaSkillId,
    PhaselockEnemySample, PhaselockOutcome, PhaselockTargetKind, SUB_SEQUENCE_CHAIN_SEEK_RADIUS_UU,
    SUB_SEQUENCE_MAX_CHAINS_PER_CAST, SWEET_RELEASE_MAX_HP_FRAC_PER_ORB, SWEET_RELEASE_MAX_ORBS,
    SubSequenceChainTracker, THOUGHTLOCK_COOLDOWN_ADD_SEC, THOUGHTLOCK_DURATION_ADD_SEC,
    classify_phaselock_target, eval_converge_stagger_pull, eval_helios_detonation,
    eval_ruin_simultaneous_detonation, eval_sweet_release_homing_orbs, eval_thoughtlock_aggro,
};
use ow_host::skills_movie::{
    SKILL_COLOR_CLASS_MOD, apply_maya_ranks_to_tree, compute_phaselock_preview_summary,
    evaluate_rank_badge, format_phaselock_preview_html, format_rank_badge_html,
    skill_info_html_with_phaselock_preview,
};
use ow_host::weapon_firing_data::DamageElement;

#[test]
fn immune_boss_phaselock_triggers_blast_converge_helios_ruin_and_reduced_cooldown() {
    for hint in [
        "Knuckle Dragger",
        "Boom Bewm",
        "Captain Flynt",
        "Bad Maw",
        "Savage Lee",
    ] {
        assert_eq!(
            classify_phaselock_target(false, hint),
            PhaselockTargetKind::UnliftableBoss,
            "expected {hint} to classify as UnliftableBoss"
        );
    }

    let mods = LiveMayaSkillModifiers::from_maya_ranks(
        true,
        &[
            (MayaSkillId::Converge, 1),
            (MayaSkillId::Helios, 5),
            (MayaSkillId::Ruin, 1),
        ],
    );
    let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Siren);
    rt.set_player_level(24);
    let full_cd = mods.phaselock_cooldown(rt.profile().base_action_cooldown_sec);

    let boss = PhaselockEnemySample::new(
        10,
        [400.0, 0.0, 0.0],
        true,
        classify_phaselock_target(false, "Bad Maw"),
    );
    let mob_near = PhaselockEnemySample::new(
        11,
        [650.0, 0.0, 0.0],
        true,
        PhaselockTargetKind::StandardLiftable,
    );
    let outcome = rt.activate_phaselock_outcome([0.0, 0.0, 0.0], &[boss, mob_near], Some(&mods));

    match outcome {
        PhaselockOutcome::ImmuneBossBlast {
            plan,
            blast_damage,
            reduced_cooldown_sec,
            refunded_cooldown_frac,
            converge,
            helios,
            ruin,
        } => {
            assert_eq!(plan.target_id, 10);
            assert!(!plan.lifts_target);
            assert!(!plan.charms_target);
            assert!(blast_damage > 0.0 && blast_damage.is_finite());
            assert!(reduced_cooldown_sec > 0.0 && reduced_cooldown_sec < full_cd);
            assert!(refunded_cooldown_frac > 0.0 && refunded_cooldown_frac < 1.0);
            let conv = converge.expect("Converge must still trigger around immune boss");
            assert_eq!(conv.delay_sec, 0.0);
            assert_eq!(conv.pulls.len(), 1);
            assert_eq!(conv.pulls[0].target_id, 11);
            let hel = helios.expect("Helios must still trigger around immune boss");
            assert_eq!(hel.delay_sec, 0.0);
            assert!(!hel.hits.is_empty());
            let r = ruin.expect("Ruin must still trigger around immune boss");
            assert_eq!(r.delay_sec, 0.0);
            assert_eq!(r.applications.len(), 3);
        }
        other => panic!("expected ImmuneBossBlast, got {other:?}"),
    }
    assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
}

#[test]
fn converge_stagger_pull_respects_600_uu_radius_and_boss_immunity() {
    let mods = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Converge, 1)]);
    let center = [0.0, 0.0, 100.0];
    let enemies = [
        PhaselockEnemySample::new(1, [0.0, 0.0, 100.0], true, PhaselockTargetKind::StandardLiftable),
        PhaselockEnemySample::new(2, [300.0, 0.0, 100.0], true, PhaselockTargetKind::StandardLiftable),
        PhaselockEnemySample::new(3, [599.0, 0.0, 100.0], true, PhaselockTargetKind::StandardLiftable),
        PhaselockEnemySample::new(4, [605.0, 0.0, 100.0], true, PhaselockTargetKind::StandardLiftable),
        PhaselockEnemySample::new(5, [250.0, 0.0, 100.0], true, PhaselockTargetKind::UnliftableBoss),
    ];

    let ev = eval_converge_stagger_pull(&mods, Some(1), center, 18, &enemies)
        .expect("Converge should emit stagger pull");
    assert_eq!(ev.radius_uu, CONVERGE_STAGGER_RADIUS_UU);
    assert_eq!(ev.targets.len(), 3);

    let boss_hit = ev.targets.iter().find(|t| t.target_id == 5).expect("boss in range");
    assert_eq!(boss_hit.pull_velocity_uu_s, [0.0, 0.0, 0.0]);
    assert_eq!(boss_hit.stagger_impulse, 0.0);
    assert!(boss_hit.damage > 0.0);

    let near = ev.targets.iter().find(|t| t.target_id == 2).expect("near mob");
    let edge = ev.targets.iter().find(|t| t.target_id == 3).expect("edge mob");
    assert!(near.pull_velocity_uu_s[0] < 0.0, "pull must drag toward center");
    assert!(near.stagger_impulse > edge.stagger_impulse);
    assert!(edge.stagger_impulse > 0.0 && near.stagger_impulse <= 1.0);
    assert!(ev.targets.iter().all(|t| t.target_id != 4 && t.target_id != 1));
}

#[test]
fn helios_scales_up_to_11_of_5_with_class_mod_and_ruin_is_simultaneous() {
    let base_mods = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Helios, 5)]);
    let boosted_mods = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
        true,
        &[(MayaSkillId::Helios, 5), (MayaSkillId::Ruin, 1)],
        &[("helios".to_string(), 6)],
    );
    let untrained_com = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
        true,
        &[],
        &[("helios".to_string(), 6)],
    );

    let enemy = PhaselockEnemySample::new(1, [100.0, 0.0, 0.0], true, PhaselockTargetKind::StandardLiftable);
    assert!(eval_helios_detonation(&untrained_com, [0.0; 3], 30, &[enemy]).is_none());

    let d5 = eval_helios_detonation(&base_mods, [0.0; 3], 30, &[enemy]).expect("rank 5 Helios");
    let d11 = eval_helios_detonation(&boosted_mods, [0.0; 3], 30, &[enemy]).expect("rank 11 Helios");
    assert_eq!(d5.effective_rank, 5);
    assert_eq!(d11.effective_rank, MAX_BOOSTED_SKILL_RANK);
    assert!(d11.blast_damage > d5.blast_damage * 2.0);
    assert!(d11.burn_dps > d5.burn_dps * 2.0);
    assert_eq!(d11.status_chance, 1.0);

    let ruin = eval_ruin_simultaneous_detonation(&boosted_mods, [0.0; 3], 30, &[enemy])
        .expect("Ruin detonation");
    let apps = ruin.applications();
    assert_eq!(apps[0].element, DamageElement::Slag);
    assert_eq!(apps[1].element, DamageElement::Shock);
    assert_eq!(apps[2].element, DamageElement::Corrosive);
    for app in apps {
        assert_eq!(app.delay_sec, 0.0, "Ruin elements must detonate simultaneously");
        assert_eq!(app.status_chance, 1.0);
        assert!(app.burst_damage > 0.0);
    }
}

#[test]
fn sweet_release_homing_orbs_cap_at_11_and_heal_pct_of_max_hp() {
    let r3 = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::SweetRelease, 3)]);
    let burst3 = eval_sweet_release_homing_orbs(&r3, [200.0, 0.0, 0.0], [0.0; 3], 200.0, 1000.0)
        .expect("rank 3 Sweet Release");
    assert_eq!(burst3.orb_count, 3);
    assert!((burst3.max_hp_pct_per_orb - SWEET_RELEASE_MAX_HP_FRAC_PER_ORB).abs() < 1e-6);
    assert!((burst3.heal_per_orb - 150.0).abs() < 1e-4);
    assert!((burst3.raw_total_heal - 450.0).abs() < 1e-4);
    assert!((burst3.effective_heal - 450.0).abs() < 1e-4);

    let r11 = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
        true,
        &[(MayaSkillId::SweetRelease, 5)],
        &[("sweet_release".to_string(), 9)],
    );
    let burst11 = eval_sweet_release_homing_orbs(&r11, [200.0, 0.0, 0.0], [0.0; 3], 700.0, 1000.0)
        .expect("rank 11 Sweet Release");
    assert_eq!(burst11.orb_count, SWEET_RELEASE_MAX_ORBS);
    assert!((burst11.effective_heal - 300.0).abs() < 1e-4, "must clamp to missing HP");
}

#[test]
fn cloud_kill_tracker_enforces_5s_duration_1_5s_cooldown_and_bounded_cap() {
    let mods = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::CloudKill, 1)]);
    let mut tracker = CloudKillTracker::new();
    let enemy = PhaselockEnemySample::new(1, [100.0, 0.0, 0.0], true, PhaselockTargetKind::StandardLiftable);

    assert!(tracker.on_gun_hit([100.0, 0.0, 0.0], &mods, 20));
    assert_eq!(tracker.active_cloud_count(), 1);
    assert!((tracker.cooldown_remaining_sec() - CLOUD_KILL_WAVE17_COOLDOWN_SEC).abs() < 1e-5);
    assert!(
        (tracker.active_clouds()[0].remaining_sec - CLOUD_KILL_WAVE17_DURATION_SEC).abs() < 1e-5
    );

    // Blocked while internal 1.5s cooldown is active.
    assert!(!tracker.on_gun_hit([110.0, 0.0, 0.0], &mods, 20));

    // Spawn past the cap by stepping 1.5s between gun hits.
    for i in 1..=(CLOUD_KILL_MAX_ACTIVE_CLOUDS + 2) {
        let ticks = tracker.tick(CLOUD_KILL_WAVE17_COOLDOWN_SEC, &[enemy]);
        assert!(!ticks.is_empty(), "active acid cloud should tick corrosive damage");
        assert!(tracker.on_gun_hit([100.0 + i as f32 * 10.0, 0.0, 0.0], &mods, 20));
        assert!(
            tracker.active_cloud_count() <= CLOUD_KILL_MAX_ACTIVE_CLOUDS,
            "active cloud count must never exceed cap"
        );
    }

    // Advance past 5.0s so all clouds expire cleanly.
    let _ = tracker.tick(CLOUD_KILL_WAVE17_DURATION_SEC + 0.5, &[enemy]);
    assert_eq!(tracker.active_cloud_count(), 0);
    assert_eq!(tracker.cooldown_remaining_sec(), 0.0);
}

#[test]
fn sub_sequence_chain_seek_scales_20_to_100_respects_1200_uu_and_caps_chains() {
    assert!((SubSequenceChainTracker::chance_for_rank(0) - 0.0).abs() < 1e-6);
    assert!((SubSequenceChainTracker::chance_for_rank(1) - 0.20).abs() < 1e-6);
    assert!((SubSequenceChainTracker::chance_for_rank(3) - 0.60).abs() < 1e-6);
    assert!((SubSequenceChainTracker::chance_for_rank(5) - 1.00).abs() < 1e-6);

    let mods = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::SubSequence, 5)]);
    let mut tracker = SubSequenceChainTracker::new();
    let enemies = [
        PhaselockEnemySample::new(2, [400.0, 0.0, 0.0], true, PhaselockTargetKind::StandardLiftable),
        PhaselockEnemySample::new(
            3,
            [SUB_SEQUENCE_CHAIN_SEEK_RADIUS_UU + 50.0, 0.0, 0.0],
            true,
            PhaselockTargetKind::StandardLiftable,
        ),
        PhaselockEnemySample::new(4, [200.0, 0.0, 0.0], true, PhaselockTargetKind::UnliftableBoss),
    ];

    // Boss at 200uu and out-of-range enemy at 1250uu must be skipped; selects standard mob #2.
    let first = tracker
        .try_chain_seek(&mods, 1, [0.0; 3], 3.75, 0.5, &enemies)
        .expect("Sub-Sequence should chain to enemy 2");
    assert_eq!(first.next_target_id, 2);
    assert!((first.transferred_duration_sec - 3.75).abs() < 1e-5);
    assert_eq!(first.chain_index, 1);

    // Exhaust remaining chains up to SUB_SEQUENCE_MAX_CHAINS_PER_CAST.
    for expected_idx in 2..=SUB_SEQUENCE_MAX_CHAINS_PER_CAST {
        let next = tracker
            .try_chain_seek(&mods, 1, [0.0; 3], 2.0, 0.1, &enemies)
            .expect("chain under cap should succeed");
        assert_eq!(next.chain_index, expected_idx);
    }
    assert_eq!(tracker.remaining_chains(), 0);
    assert!(
        tracker
            .try_chain_seek(&mods, 1, [0.0; 3], 2.0, 0.0, &enemies)
            .is_none(),
        "must stop chaining once per-cast cap is reached"
    );
}

#[test]
fn thoughtlock_adds_duration_and_cooldown_and_flips_nearby_enemy_aggro() {
    let base_mods = LiveMayaSkillModifiers::from_maya_ranks(true, &[]);
    let tl_mods = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Thoughtlock, 1)]);

    let base_dur = base_mods.phaselock_duration(5.0);
    let tl_dur = tl_mods.phaselock_duration(5.0);
    let base_cd = base_mods.phaselock_cooldown(13.0);
    let tl_cd = tl_mods.phaselock_cooldown(13.0);
    assert!((tl_dur - (base_dur + THOUGHTLOCK_DURATION_ADD_SEC)).abs() < 1e-4);
    assert!((tl_cd - (base_cd + THOUGHTLOCK_COOLDOWN_ADD_SEC)).abs() < 1e-4);

    let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Siren);
    let charmed = PhaselockEnemySample::new(100, [300.0, 0.0, 0.0], true, PhaselockTargetKind::StandardLiftable);
    let ally_mob = PhaselockEnemySample::new(101, [700.0, 0.0, 0.0], true, PhaselockTargetKind::StandardLiftable);
    let far_mob = PhaselockEnemySample::new(102, [5000.0, 0.0, 0.0], true, PhaselockTargetKind::StandardLiftable);

    match rt.activate_phaselock_outcome([0.0; 3], &[charmed, ally_mob, far_mob], Some(&tl_mods)) {
        PhaselockOutcome::Thoughtlocked { plan, aggro } => {
            assert!(plan.charms_target && !plan.lifts_target);
            assert!(aggro.faction_flipped);
            assert_eq!(aggro.charmed_target_id, 100);
            assert_eq!(aggro.duration_delta_sec, THOUGHTLOCK_DURATION_ADD_SEC);
            assert_eq!(aggro.cooldown_delta_sec, THOUGHTLOCK_COOLDOWN_ADD_SEC);
            assert_eq!(aggro.prioritized_by_enemy_ids, vec![101]);
        }
        other => panic!("expected Thoughtlocked outcome, got {other:?}"),
    }
}

#[test]
fn skills_ui_highlights_boosted_8_of_5_cyan_and_previews_phaselock_timings() {
    // Boosted 5 + 3 = 8/5 -> crisp cyan/blue tint.
    let boosted = evaluate_rank_badge(5, 3, 5);
    assert_eq!(boosted.text, "8/5");
    assert!(boosted.is_boosted);
    assert_eq!(boosted.hex_color, "33FFFF");
    let boosted_html = format_rank_badge_html(5, 3, 5);
    assert!(boosted_html.contains("8/5"));
    assert!(boosted_html.contains(SKILL_COLOR_CLASS_MOD));

    // Base >= 1 rule (#1368): 0 invested + 3 Class Mod stays 0/5 unboosted.
    let uninvested = evaluate_rank_badge(0, 3, 5);
    assert_eq!(uninvested.text, "0/5");
    assert!(!uninvested.is_boosted);
    assert_eq!(uninvested.hex_color, "E6F2FA");

    // Live cooldown/duration preview from a valid MayaSkillTreeState Motion + Cataclysm build.
    let mut tree = MayaSkillTreeState::new_for_class_fallback(VaultHunterClass::Siren, 72);
    apply_maya_ranks_to_tree(
        &mut tree,
        true,
        &[
            // Motion (27 pts -> unlocks Thoughtlock at tier 5)
            (MayaSkillId::Ward, 5),
            (MayaSkillId::Accelerate, 5),
            (MayaSkillId::Suspension, 5),
            (MayaSkillId::Fleet, 5),
            (MayaSkillId::Converge, 1),
            (MayaSkillId::SubSequence, 5),
            (MayaSkillId::Thoughtlock, 1),
            // Cataclysm (26 pts -> unlocks Ruin at tier 5)
            (MayaSkillId::Flicker, 5),
            (MayaSkillId::Foresight, 5),
            (MayaSkillId::Helios, 5),
            (MayaSkillId::CloudKill, 1),
            (MayaSkillId::ChainReaction, 5),
            (MayaSkillId::Reaper, 5),
            (MayaSkillId::Ruin, 1),
        ],
    )
    .expect("valid Motion + Cataclysm build");
    let summary = compute_phaselock_preview_summary(&tree);
    assert_eq!(summary.label, "Thoughtlock");
    assert!(summary.thoughtlock_active);
    assert!(summary.converge_active);
    assert!(summary.ruin_active);
    assert!(summary.effective_duration_sec > summary.base_duration_sec);
    let preview_html = format_phaselock_preview_html(&tree);
    assert!(preview_html.contains("Thoughtlock:"));
    assert!(preview_html.contains("duration"));
    assert!(preview_html.contains("cooldown"));
    assert!(preview_html.contains("Converge"));
    assert!(preview_html.contains("Ruin"));

    let strings = SkillTreeStrings::default();
    let info_html = skill_info_html_with_phaselock_preview(
        tree.action_skill(),
        false,
        0,
        &strings,
        None,
        &tree,
    );
    assert!(info_html.contains("Thoughtlock:"));
}

#[test]
fn nan_inf_and_zero_dt_inputs_are_safely_rejected_across_all_wave17_helpers() {
    let mods = LiveMayaSkillModifiers::from_maya_ranks(
        true,
        &[
            (MayaSkillId::Converge, 1),
            (MayaSkillId::Helios, 5),
            (MayaSkillId::Ruin, 1),
            (MayaSkillId::SweetRelease, 5),
            (MayaSkillId::CloudKill, 1),
            (MayaSkillId::SubSequence, 5),
            (MayaSkillId::Thoughtlock, 1),
        ],
    );
    let bad_pos = [f32::NAN, f32::INFINITY, -f32::INFINITY];
    let good_enemy = PhaselockEnemySample::new(1, [100.0, 0.0, 0.0], true, PhaselockTargetKind::StandardLiftable);
    let bad_enemy = PhaselockEnemySample::new(2, bad_pos, true, PhaselockTargetKind::StandardLiftable);

    assert!(eval_converge_stagger_pull(&mods, None, bad_pos, 10, &[good_enemy]).is_none());
    assert!(eval_helios_detonation(&mods, bad_pos, 10, &[good_enemy]).is_none());
    assert!(eval_ruin_simultaneous_detonation(&mods, bad_pos, 10, &[good_enemy]).is_none());
    assert!(eval_sweet_release_homing_orbs(&mods, bad_pos, [0.0; 3], 50.0, 100.0).is_none());
    assert!(eval_sweet_release_homing_orbs(&mods, [0.0; 3], [0.0; 3], f32::NAN, 100.0).is_none());
    assert!(eval_sweet_release_homing_orbs(&mods, [0.0; 3], [0.0; 3], 50.0, 0.0).is_none());
    assert!(eval_thoughtlock_aggro(&mods, bad_enemy, &[good_enemy]).is_none());

    let mut ck = CloudKillTracker::new();
    assert!(!ck.on_gun_hit(bad_pos, &mods, 10));
    assert!(ck.on_gun_hit([0.0; 3], &mods, 10));
    assert!(ck.tick(0.0, &[good_enemy]).is_empty());
    assert!(ck.tick(-1.0, &[good_enemy]).is_empty());
    assert!(ck.tick(f32::NAN, &[good_enemy]).is_empty());
    assert!(ck.tick(f32::INFINITY, &[good_enemy]).is_empty());

    let mut ss = SubSequenceChainTracker::new();
    assert!(ss.try_chain_seek(&mods, 99, bad_pos, 3.0, 0.1, &[good_enemy]).is_none());
    assert!(ss.try_chain_seek(&mods, 99, [0.0; 3], 0.0, 0.1, &[good_enemy]).is_none());
    assert!(ss.try_chain_seek(&mods, 99, [0.0; 3], f32::NAN, 0.1, &[good_enemy]).is_none());
    assert!(ss.try_chain_seek(&mods, 99, [0.0; 3], 3.0, f32::NAN, &[good_enemy]).is_none());
}
