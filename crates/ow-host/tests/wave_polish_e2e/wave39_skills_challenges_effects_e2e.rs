//! Wave 39 pure-CPU synthetic E2E tests:
//! - Maya all 30 skills (`Motion`, `Harmony`, `Cataclysm`) `0..=11/5` & `0..=1/1` Class Mod rank
//!   clamping, duplicate-entry overflow protection, NaN/Inf/overflow resilience, and bounded aura /
//!   event-queue growth in `skill_effects`.
//! - `skills_movie` `0..=11/5` & `1/1` rank badge/tooltip formatting, clamped `skill_info_html`,
//!   `branch_progress_frame`, UTF-8 safety, and `RespecConfirmState` edge cases.
//! - `challenges_movie` 14-stat Badass Token sign convention (`-X.X%` for `ShieldRechargeDelay`,
//!   `+X.X%` for the other 13), tier progress bar `[0.0, 1.0]` clamping, NaN/Inf/overflow guards,
//!   and UTF-8/HTML fallback safety.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//! Clean-room synthetic fixtures only (`AGENTS.md` rules 1 & 9). Zero GPU / `wgpu`, zero raw trig,
//! zero float format specs.

use std::collections::BTreeMap;

use ow_assets::skill_tree::SkillTreeStrings;
use ow_host::challenges_movie::{
    BadassBonusStat, ChallengeTierProgress, ChallengeTracker, DEFAULT_BADASS_BONUS_STAT_NAMES,
    MAX_BADASS_STAT_BONUS_TENTHS, badass_bonus_tenths_for_redemptions,
    badass_rank_threshold_for_token, badass_tokens_earned_for_rank,
    build_challenge_progress_banner_with_scale, format_badass_bonus_stats_html,
    format_bonus_tenths, format_challenge_progress_banner_html, format_stat_bonus_tenths,
    next_badass_token_progress_ratio, sanitize_bonus_percent_to_tenths,
    summarize_challenge_categories,
};
use ow_host::inventory_movie::status_tabs::{
    BadassRankTabView, BadassStatBonusView, ChallengeRowView, MayaSkillTreeState,
};
use ow_host::pause_movie::VaultHunterClass;
use ow_host::skill_effects::{
    ActionSkillRuntime, BlightPhoenixAuraState, CLOUD_KILL_MAX_ACTIVE_CLOUDS, ChainReactionRoll,
    CloudKillTracker, KineticReflectionState, LifeTapHealCalc, LiveMayaSkillModifiers,
    MAX_BOOSTED_SKILL_RANK, MayaSkillId, PhaselockEnemySample, PhaselockTargetKind,
    ReaperDamageBonus, SubSequenceChainTracker, clamp_maya_skill_rank_with_com,
    effective_skill_rank_with_com, max_effective_rank_for_skill,
};
use ow_host::skills_movie::{
    RespecConfirmState, RespecSummary, SKILL_COLOR_CLASS_MOD, apply_maya_ranks_to_tree,
    branch_progress_frame, compute_respec_refund, evaluate_rank_badge,
    format_com_boosted_rank_plain, format_com_boosted_rank_tooltip, format_rank_badge,
    format_rank_badge_html, maya_skill_display_name, skill_info_html,
};

#[test]
fn maya_all_30_skills_clamp_com_ranks_and_reject_untrained_and_duplicate_overflow() {
    assert_eq!(MayaSkillId::ALL.len(), 30);

    for skill in MayaSkillId::ALL {
        let spec = skill.spec();
        let expected_cap = if spec.is_one_point_skill() {
            1
        } else {
            MAX_BOOSTED_SKILL_RANK
        };
        assert_eq!(max_effective_rank_for_skill(skill), expected_cap);

        // Class Mod bonus MUST do nothing when base rank is 0.
        assert_eq!(clamp_maya_skill_rank_with_com(skill, 0, 6), 0);
        assert_eq!(clamp_maya_skill_rank_with_com(skill, 0, u8::MAX), 0);
        assert_eq!(effective_skill_rank_with_com(0, 6), 0);

        // `clamp_maya_skill_rank_with_com` keeps its existing `wave30` backward-compatible contract:
        // base clamped to `skill.spec().max_rank` + up to 6 COM bonus (never > 11, 0 if untrained).
        let expected_raw_clamp = if spec.is_one_point_skill() {
            7
        } else {
            MAX_BOOSTED_SKILL_RANK
        };
        assert_eq!(
            clamp_maya_skill_rank_with_com(skill, 5, 6),
            expected_raw_clamp,
            "skill {skill:?} max valid COM boost"
        );
        assert_eq!(
            clamp_maya_skill_rank_with_com(skill, u8::MAX, u8::MAX),
            expected_raw_clamp,
            "skill {skill:?} extreme overflow clamp"
        );

        // Direct construction with duplicate oversized entries must still stay within cap.
        let direct = LiveMayaSkillModifiers::from_maya_ranks(true, &[(skill, 20), (skill, 200)]);
        assert_eq!(direct.effective_rank(skill), expected_cap);

        // Bonus construction with Class Mod label must enforce both base >= 1 and cap.
        let label = maya_skill_display_name(skill).to_string();
        let untrained_com = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
            true,
            &[(skill, 0)],
            &[(label.clone(), 6)],
        );
        assert_eq!(untrained_com.effective_rank(skill), 0);

        // `from_maya_ranks_with_bonuses` keeps its existing `wave15b` `#1368` backward-compatible
        // contract (`0` when untrained, combined rank clamped strictly to `<= 11`).
        let boosted_com = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
            true,
            &[(skill, spec.max_rank), (skill, spec.max_rank)],
            &[(label, u8::MAX)],
        );
        assert!(boosted_com.effective_rank(skill) <= MAX_BOOSTED_SKILL_RANK);
        assert_eq!(
            boosted_com.effective_rank(skill),
            effective_skill_rank_with_com(spec.max_rank, u8::MAX)
                .saturating_mul(2)
                .min(MAX_BOOSTED_SKILL_RANK)
        );
    }

    // Skill tree projection must also clamp 1-point capstones to 1 and 5-rank skills to 11.
    let mut tree = MayaSkillTreeState::new_maya_fallback(72);
    let _ = apply_maya_ranks_to_tree(
        &mut tree,
        true,
        &[
            (MayaSkillId::Ward, 5),
            (MayaSkillId::Accelerate, 5),
            (MayaSkillId::Suspension, 5),
            (MayaSkillId::KineticReflection, 5),
            (MayaSkillId::Converge, 1),
            (MayaSkillId::SubSequence, 5),
            (MayaSkillId::Thoughtlock, 1),
            (MayaSkillId::Flicker, 5),
            (MayaSkillId::Foresight, 5),
            (MayaSkillId::Helios, 5),
            (MayaSkillId::ChainReaction, 5),
            (MayaSkillId::CloudKill, 1),
            (MayaSkillId::Reaper, 5),
            (MayaSkillId::Ruin, 1),
        ],
    )
    .expect("valid level 72 Maya build");
    let mut bonuses = BTreeMap::new();
    for branch in tree.branches() {
        for node in &branch.nodes {
            bonuses.insert(node.id.clone(), 6u8);
        }
    }
    tree.set_class_mod_context("Synthetic Cat COM", bonuses);
    let mods = LiveMayaSkillModifiers::from_skill_tree(&tree);
    assert_eq!(mods.effective_rank(MayaSkillId::Ward), 11);
    assert_eq!(mods.effective_rank(MayaSkillId::Helios), 11);
    assert_eq!(mods.effective_rank(MayaSkillId::SubSequence), 11);
    assert_eq!(mods.effective_rank(MayaSkillId::Converge), 1);
    assert_eq!(mods.effective_rank(MayaSkillId::Thoughtlock), 1);
    assert_eq!(mods.effective_rank(MayaSkillId::CloudKill), 1);
    assert_eq!(mods.effective_rank(MayaSkillId::Ruin), 1);
    // Untrained skill in tree stays 0 even with +6 COM bonus.
    assert_eq!(mods.effective_rank(MayaSkillId::Fleet), 0);
}

#[test]
fn skill_effects_are_resilient_to_nan_inf_negative_overflow_and_unbounded_pools() {
    let poisoned = LiveMayaSkillModifiers {
        phaselock_unlocked: true,
        shield_capacity_bonus: f32::NAN,
        shield_recharge_delay_bonus: f32::NEG_INFINITY,
        shield_recharge_rate_bonus: f32::INFINITY,
        gun_damage_bonus: f32::INFINITY,
        wreck_gun_damage_bonus: f32::NAN,
        fire_rate_bonus: f32::NEG_INFINITY,
        wreck_fire_rate_bonus: f32::INFINITY,
        projectile_speed_bonus: f32::NAN,
        reload_speed_bonus: f32::INFINITY,
        mag_size_bonus: f32::NEG_INFINITY,
        crit_damage_bonus: f32::NAN,
        elemental_chance_bonus: f32::INFINITY,
        phaselock_duration_add_sec: f32::NAN,
        phaselock_cooldown_add_sec: f32::INFINITY,
        cooldown_rate_bonus: f32::NAN,
        phaselock_health_regen_pct: f32::INFINITY,
        passive_health_regen_pct: f32::NAN,
        phaselock_kill_heal_pct: f32::INFINITY,
        move_speed_bonus: f32::INFINITY,
        melee_damage_bonus: f32::NEG_INFINITY,
        max_health_bonus: f32::NAN,
        restoration_ally_heal_pct: f32::INFINITY,
        sustenance_missing_hp_regen_pct: f32::NAN,
        kill_skill_shield_regen_pct: f32::INFINITY,
        kill_skill_reload_speed_bonus: f32::NEG_INFINITY,
        kinetic_reflection_damage_reduction_pct: f32::INFINITY,
        kinetic_reflection_reflect_damage_scale: f32::INFINITY,
        life_tap_lifesteal_pct: f32::NAN,
        immolate_ffyl_fire_bonus_pct: f32::INFINITY,
        reaper_over_half_hp_gun_damage_bonus: f32::NAN,
        helios_rank: 255,
        ruin_rank: 255,
        converge_rank: 255,
        cloud_kill_rank: 255,
        chain_reaction_rank: 255,
        thoughtlock_rank: 255,
        sub_sequence_rank: 255,
        sweet_release_rank: 255,
        recompense_rank: 255,
        res_rank: 255,
        scorn_rank: 255,
        backdraft_rank: 255,
        blight_phoenix_rank: 255,
        kinetic_reflection_rank: 255,
        inertia_rank: 255,
        life_tap_rank: 255,
        immolate_rank: 255,
        reaper_rank: 255,
        sustenance_rank: 255,
        restoration_rank: 255,
        skill_ranks: [255; MayaSkillId::COUNT],
        revision: u64::MAX,
    };

    for skill in MayaSkillId::ALL {
        assert!(poisoned.effective_rank(skill) <= MAX_BOOSTED_SKILL_RANK);
    }

    let wm = poisoned.to_weapon_modifiers(true);
    assert!(wm.gun_damage_mult.is_finite() && wm.gun_damage_mult > 0.0);
    assert!(wm.fire_rate_mult.is_finite() && wm.fire_rate_mult > 0.0);
    assert!(wm.reload_speed_mult.is_finite() && wm.reload_speed_mult > 0.0);
    assert!(wm.mag_size_mult.is_finite() && wm.mag_size_mult > 0.0);
    assert!(wm.projectile_speed_mult.is_finite() && wm.projectile_speed_mult > 0.0);
    assert!(wm.crit_damage_mult.is_finite() && wm.crit_damage_mult > 0.0);
    assert!(wm.elemental_chance_mult.is_finite() && wm.elemental_chance_mult > 0.0);

    assert!(poisoned.phaselock_duration(f32::NAN).is_finite());
    assert!(poisoned.phaselock_cooldown(f32::NEG_INFINITY).is_finite());
    assert!(poisoned.shield_capacity_multiplier().is_finite());
    assert!(poisoned.shield_recharge_delay_multiplier().is_finite());
    assert!(poisoned.shield_recharge_rate_multiplier().is_finite());
    assert!(poisoned.cloud_kill_dps(u8::MAX).is_finite());
    assert!(poisoned.chain_reaction_ricochet_chance(true) <= 0.80);
    assert_eq!(poisoned.sweet_release_heal_amount(f32::NAN), 0.0);
    assert_eq!(poisoned.active_fleet_move_bonus(f32::NAN), 0.0);
    assert_eq!(poisoned.restoration_ally_heal(f32::INFINITY), 0.0);
    assert_eq!(poisoned.active_elated_regen_per_sec(true, f32::NAN), 0.0);
    assert_eq!(poisoned.active_sustenance_regen_per_sec(f32::NAN, 100.0), 0.0);
    assert!(poisoned.active_inertia_bonuses(true, f32::INFINITY).0 == 0.0);
    assert!(poisoned.active_life_tap_heal(true, f32::INFINITY) == 0.0);
    assert!(poisoned.active_reaper_gun_damage_bonus(f32::NAN) == 0.0);
    assert!(poisoned.recompense_reflect_payload(f32::NAN, false, true).is_none());
    assert!(poisoned.sweet_release_orb_payload(f32::NAN, 100.0).is_none());
    assert!(poisoned.active_immolate_bonus_damage(true, f32::INFINITY, 80).is_none());
    assert!(poisoned.sub_sequence_relock_chance() <= 1.0);

    let kr = poisoned.active_kinetic_reflection(true, true);
    assert!(kr.incoming_damage_scale >= 0.0 && kr.incoming_damage_scale <= 1.0);
    assert!(kr.reflected_damage_scale.is_finite() && kr.reflected_damage_scale >= 0.0);

    // Wave 26 formulas clamp rank 255 -> 11 and neutralize NaN/Inf/negative inputs.
    let cr = ChainReactionRoll::evaluate(255, true, 0, f32::NAN);
    assert_eq!(cr.effective_rank, MAX_BOOSTED_SKILL_RANK);
    assert!(!cr.triggered);
    let reaper = ReaperDamageBonus::evaluate(255, f32::INFINITY);
    assert_eq!(reaper.effective_rank, MAX_BOOSTED_SKILL_RANK);
    assert!(!reaper.active);
    assert_eq!(reaper.apply_to_damage(f64::NAN), 0.0);
    let kr_state = KineticReflectionState::evaluate(255, true, true);
    assert_eq!(kr_state.effective_rank, MAX_BOOSTED_SKILL_RANK);
    assert_eq!(kr_state.damage_reduction_fraction, 1.0);
    assert_eq!(kr_state.mitigate_incoming_damage(500.0), 0.0);
    assert_eq!(kr_state.mitigate_incoming_damage(f32::NAN), 0.0);
    let lt = LifeTapHealCalc::compute(255, true, f32::INFINITY);
    assert_eq!(lt.effective_rank, MAX_BOOSTED_SKILL_RANK);
    assert_eq!(lt.heal_amount, 0.0);
    let mut bp = BlightPhoenixAuraState::new(255, u8::MAX);
    assert_eq!(bp.effective_rank, MAX_BOOSTED_SKILL_RANK);
    bp.trigger_kill(f32::INFINITY);
    assert!(!bp.active);
    bp.trigger_kill(7.0);
    assert_eq!(bp.step(f32::NAN), 0);
    assert!(bp.step(10_000.0) <= 32);
    assert!(SubSequenceChainTracker::chance_for_rank(255) <= 1.0);

    // CloudKillTracker stays capped at CLOUD_KILL_MAX_ACTIVE_CLOUDS.
    let ck_mods = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::CloudKill, 1)]);
    let mut tracker = CloudKillTracker::with_max_clouds(999);
    let enemies = [PhaselockEnemySample::new(
        1,
        [0.0, 0.0, 0.0],
        true,
        PhaselockTargetKind::StandardLiftable,
    )];
    for i in 0..10 {
        let _ = tracker.on_gun_hit([i as f32, 0.0, 0.0], &ck_mods, 20);
        let _ = tracker.tick(1.6, &enemies);
        assert!(tracker.active_cloud_count() <= CLOUD_KILL_MAX_ACTIVE_CLOUDS);
    }

    // ActionSkillRuntime buffers Maya events with a strict cap when caller never drains.
    let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Siren);
    rt.set_maya_modifiers(poisoned);
    for _ in 0..200 {
        let _ = rt.on_enemy_killed(1);
        let _ = rt.tick(0.5, [0.0, 0.0, 0.0], &[], None);
    }
    assert!(rt.drain_maya_events().len() <= 64);
}

#[test]
fn skills_movie_rank_badges_tooltips_utf8_and_respec_edge_cases() {
    // 5-rank skills clamp to 0..=11/5 and gate on base_rank >= 1.
    assert_eq!(format_rank_badge(0, 6, 5), ("0/5".to_string(), false));
    assert_eq!(format_rank_badge(5, 6, 5), ("11/5".to_string(), true));
    assert_eq!(format_rank_badge(5, 250, 5), ("11/5".to_string(), true));
    assert_eq!(format_com_boosted_rank_plain(5, 6, 5), "5 + 6 = 11/5");
    assert_eq!(format_com_boosted_rank_plain(5, 250, 5), "5 + 6 = 11/5");
    assert!(format_com_boosted_rank_tooltip(5, 6, 5).contains(SKILL_COLOR_CLASS_MOD));

    // 1-point capstones/game-changers clamp strictly to 1/1 (never 6/1 or cyan-boosted).
    let capstone_badge = evaluate_rank_badge(1, 6, 1);
    assert_eq!(capstone_badge.text, "1/1");
    assert_eq!(capstone_badge.effective_rank, 1);
    assert_eq!(capstone_badge.active_bonus, 0);
    assert!(!capstone_badge.is_boosted);
    assert_eq!(format_com_boosted_rank_plain(1, 6, 1), "1/1");
    assert!(!format_com_boosted_rank_tooltip(1, 6, 1).contains(SKILL_COLOR_CLASS_MOD));
    assert!(!format_rank_badge_html(1, 6, 1).contains("<b>"));

    // skill_info_html safely renders UTF-8 descriptions and clamps boosted grades.
    let mut tree = MayaSkillTreeState::new_maya_fallback(30);
    let _ = apply_maya_ranks_to_tree(
        &mut tree,
        true,
        &[
            (MayaSkillId::Ward, 5),
            (MayaSkillId::Suspension, 5),
            (MayaSkillId::Converge, 1),
        ],
    )
    .expect("valid level 30 Maya Motion build");
    let mut ward = tree.branches()[0].nodes[0].clone();
    ward.description_html.clear();
    ward.summary = "Shields — 100% café <safe>".to_string();
    let html = skill_info_html(&ward, false, 200, &SkillTreeStrings::default());
    assert!(html.contains("café"));
    assert!(html.contains("&lt;safe&gt;"));

    let frame = branch_progress_frame(&tree, 0);
    assert!((1..=962).contains(&frame));

    // Respec edge cases: 0 invested, extreme level, insufficient cash, exact cash.
    assert_eq!(compute_respec_refund(0, 80), (0, 0));
    assert_eq!(compute_respec_refund(5, 0), (5, 25));
    assert_eq!(compute_respec_refund(10, u32::MAX), (10, 32_000));

    let too_poor = RespecSummary::for_tree(&tree, 0);
    assert!(!too_poor.can_respec());
    let mut confirm = RespecConfirmState::default();
    assert!(!confirm.request(&tree, 0).can_respec());
    assert!(!confirm.is_awaiting_confirm());

    let cost = too_poor.cash_cost;
    let mut cash = cost;
    assert!(confirm.request(&tree, cash).can_respec());
    assert!(confirm.is_awaiting_confirm());
    let executed = confirm
        .confirm(&mut tree, &mut cash)
        .expect("exact-cash respec must succeed");
    assert_eq!(executed.refunded_points, executed.invested_points);
    assert_eq!(cash, 0);
    assert_eq!(tree.total_points_spent(), 0);
    assert!(!confirm.is_awaiting_confirm());
}

#[test]
fn challenges_movie_14_stat_signs_progress_clamping_and_utf8_safety() {
    assert_eq!(BadassBonusStat::ALL.len(), 14);
    assert_eq!(DEFAULT_BADASS_BONUS_STAT_NAMES.len(), 14);

    for stat in BadassBonusStat::ALL {
        let pos = format_stat_bonus_tenths(stat, 17);
        if stat == BadassBonusStat::ShieldRechargeDelay {
            assert!(stat.is_reduction_stat());
            assert_eq!(pos, "-1.7%");
        } else {
            assert!(!stat.is_reduction_stat());
            assert_eq!(pos, "+1.7%");
        }
        assert_eq!(format_stat_bonus_tenths(stat, 0), "+0.0%");
    }

    // Integer overflow boundaries for formatting & sanitization.
    assert!(format_bonus_tenths(i32::MIN).starts_with('-'));
    assert!(format_bonus_tenths(i32::MAX).starts_with('+'));
    assert_eq!(sanitize_bonus_percent_to_tenths(f64::NAN), 0);
    assert_eq!(sanitize_bonus_percent_to_tenths(f64::INFINITY), 0);
    assert_eq!(sanitize_bonus_percent_to_tenths(f64::NEG_INFINITY), 0);
    assert_eq!(
        sanitize_bonus_percent_to_tenths(999_999.0),
        MAX_BADASS_STAT_BONUS_TENTHS
    );
    assert_eq!(
        sanitize_bonus_percent_to_tenths(-999_999.0),
        -MAX_BADASS_STAT_BONUS_TENTHS
    );
    assert_eq!(
        badass_bonus_tenths_for_redemptions(u32::MAX),
        MAX_BADASS_STAT_BONUS_TENTHS
    );

    // Next-token ratio and threshold safety across extreme BAR inputs.
    for bar in [0u32, 1, 5, 17, 1_000, u32::MAX - 1, u32::MAX] {
        let (_, _, ratio) = next_badass_token_progress_ratio(bar);
        assert!(ratio.is_finite() && (0.0..=1.0).contains(&ratio));
        let earned = badass_tokens_earned_for_rank(bar);
        assert!(badass_rank_threshold_for_token(earned) <= bar || bar == u32::MAX);
    }

    // Tier progress & banner HTML stay finite and clamped to [0.0, 1.0] even with goal=0/overflow.
    let weird_row = ChallengeRowView {
        title: "Élite 100% <Boss>".to_string(),
        category: "  ".to_string(),
        description: "Test — café".to_string(),
        current_tier: 99,
        max_tiers: 0,
        progress: u32::MAX,
        goal: 0,
        reward_points: 0,
        completed: false,
    };
    let tp = ChallengeTierProgress::from_row_view(&weird_row);
    assert!(tp.ratio_01.is_finite() && (0.0..=1.0).contains(&tp.ratio_01));
    assert_eq!(tp.format_bar_ascii(10).len(), 12);

    let mut banner = build_challenge_progress_banner_with_scale(&weird_row, u32::MAX, 2, true);
    banner.ratio_01 = f64::NAN;
    banner.next_token_ratio_01 = f64::INFINITY;
    let banner_html = format_challenge_progress_banner_html(&banner);
    assert!(banner_html.contains("Élite 100% &lt;Boss&gt;"));
    assert!(banner_html.contains("(0%)"));

    let summaries = summarize_challenge_categories(&[weird_row]);
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].category, "General");
    assert!(
        summaries[0].completion_ratio_01.is_finite()
            && (0.0..=1.0).contains(&summaries[0].completion_ratio_01)
    );

    // Bonus stats HTML renders all 14 rows cleanly and flips only ShieldRechargeDelay sign.
    let view = BadassRankTabView {
        badass_rank: 500,
        badass_tokens: 1,
        bonus_stats_enabled: true,
        stat_bonuses: BadassBonusStat::ALL
            .into_iter()
            .map(|s| BadassStatBonusView {
                stat_name: s.name().to_string(),
                bonus_percent_tenths: 10,
            })
            .collect(),
        challenges_completed: 0,
        challenges_total: 0,
        challenges: Vec::new(),
    };
    let html = format_badass_bonus_stats_html(&view);
    assert!(html.contains("Shield Recharge Delay <font color=\"#E6F2FA\">-1.0%</font>"));
    assert!(html.contains("Gun Damage <font color=\"#E6F2FA\">+1.0%</font>"));
    assert!(html.contains("Gun Accuracy <font color=\"#E6F2FA\">+1.0%</font>"));
    assert!(html.contains("Recoil Reduction <font color=\"#E6F2FA\">+1.0%</font>"));

    // Redeem modal sign check when ShieldRechargeDelay is offered.
    let mut tracker = ChallengeTracker::empty("Sanctuary — UTF8");
    let _ = tracker.award_badass_rank(100);
    assert!(tracker.open_redeem_token());
    let modal_html = tracker.redeem_modal().format_flash_html();
    assert!(modal_html.contains("REDEEM BADASS TOKEN"));
    assert!(modal_html.contains("-1.0%") || !modal_html.contains("Shield Recharge Delay"));
}
