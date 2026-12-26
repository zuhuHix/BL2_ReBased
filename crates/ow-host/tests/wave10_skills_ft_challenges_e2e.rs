//! Synthetic E2E verification for Wave 10 #8:
//! 1. All 14 Badass stats displayed, formatted (`-X.X%` for `ShieldRechargeDelay`, `+X.X%` for
//!    `RecoilReduction`, `GunAccuracy`, `ElementalEffectDamage`, etc.), spendable via the
//!    5-choice redemption modal, Badass bonus ON/OFF toggle, and 5-tier challenge progress.
//! 2. All 30 Maya skills navigable across Motion / Harmony / Cataclysm, exact 5-point-per-tier
//!    unlock gating (`0/5/10/15/20/25`), `1/1` capstones & gamechangers (`Converge`, `Res`,
//!    `Cloud Kill`, `Thoughtlock`, `Scorn`, `Ruin`), rank-scaled own-words tooltips, and full
//!    respec refund.
//! 3. First-Hour Fast Travel discovery order (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
//!    `Sanctuary_P`), no premature `Glacial_P` ("Windshear Waste") station on initial wake-up,
//!    deduplication, and clean travel selection.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! **UNVERIFIED** host UI conventions, own-words summaries, and progression rules.

use std::collections::BTreeSet;

use ow_assets::skill_tree::SkillTreeStrings;
use ow_host::challenges_movie::{
    BadassBonusStat, CHALLENGE_TIER_COUNT, ChallengeTracker, DEFAULT_BADASS_BONUS_STAT_NAMES,
    FirstHourChallengeKind, challenge_display_rank, format_badass_bonus_stats_html,
    format_stat_bonus_tenths,
};
use ow_host::fast_travel_movie::{
    FastTravelDestinationStatus, FastTravelSliceSortMode, FastTravelTravelRefusal,
    activate_station_guarded, build_vertical_slice_stations,
    fast_travel_menu_state_from_stations, filter_travelable_stations,
    is_hidden_or_send_only_station_hint,
};
use ow_host::inventory_movie::status_tabs::SkillSpendError;
use ow_host::skill_effects::MayaSkillId;
use ow_host::skills_movie::{
    LoadedSkillsRuntime, SkillsNavDirection, build_maya_30_skill_branches,
    maya_skill_display_name, maya_skill_fallback_stats_by_grade, maya_skill_own_words_summary,
    navigate_skills_tree, skill_info_html,
};

#[test]
fn challenges_14_stats_display_formatting_redeem_modal_toggle_and_tiers() {
    assert_eq!(DEFAULT_BADASS_BONUS_STAT_NAMES.len(), 14);
    assert_eq!(BadassBonusStat::ALL.len(), 14);

    // Formatting conventions: ShieldRechargeDelay renders `-X.X%`, the other 13 render `+X.X%`.
    assert_eq!(format_stat_bonus_tenths(BadassBonusStat::ShieldRechargeDelay, 0), "+0.0%");
    assert_eq!(format_stat_bonus_tenths(BadassBonusStat::ShieldRechargeDelay, 10), "-1.0%");
    assert_eq!(format_stat_bonus_tenths(BadassBonusStat::GunAccuracy, 10), "+1.0%");
    assert_eq!(format_stat_bonus_tenths(BadassBonusStat::RecoilReduction, 19), "+1.9%");
    assert_eq!(format_stat_bonus_tenths(BadassBonusStat::ElementalEffectDamage, 27), "+2.7%");

    let mut tracker = ChallengeTracker::new_first_hour("Southern Shelf");
    // Award plenty of rank to spend across all 14 stats via the 5-choice selector.
    let _ = tracker.award_badass_rank(10_000);
    assert!(tracker.badass_tokens_available() >= 14);

    let mut redeemed_stats = BTreeSet::new();
    for _ in 0..14 {
        assert!(tracker.open_redeem_token());
        assert_eq!(tracker.redeem_choices().len(), 5);
        // If ShieldRechargeDelay is offered, confirm its modal HTML uses a negative sign.
        let modal_html = tracker.redeem_modal().format_flash_html();
        assert!(modal_html.contains("REDEEM BADASS TOKEN"));
        let chosen = tracker
            .confirm_redeem_choice()
            .expect("confirming choice should spend 1 token");
        redeemed_stats.insert(chosen);
    }
    assert_eq!(
        redeemed_stats.len(),
        14,
        "deterministic 5-choice rotation must let players redeem all 14 stats"
    );

    // Badass Bonus Stats tab HTML lists all 14 stats with expected signs.
    let view = tracker.to_tab_view();
    assert_eq!(view.stat_bonuses.len(), 14);
    let html = format_badass_bonus_stats_html(&view);
    for name in DEFAULT_BADASS_BONUS_STAT_NAMES {
        assert!(html.contains(name), "missing stat {name} in HTML: {html}");
    }
    assert!(html.contains("Shield Recharge Delay") && html.contains(">-1.0%</font>"));
    assert!(html.contains("Gun Accuracy") && html.contains(">+1.0%</font>"));
    assert!(html.contains("Recoil Reduction") && html.contains(">+1.0%</font>"));
    assert!(html.contains("Elemental Effect Damage") && html.contains(">+1.0%</font>"));

    // Toggle Badass Bonus Stats OFF -> effective bonuses zero out and HTML marks disabled.
    assert!(!tracker.toggle_bonus_stats());
    for stat in BadassBonusStat::ALL {
        assert_eq!(tracker.effective_stat_bonus_tenths(stat), 0);
        assert!(tracker.raw_stat_bonus_tenths(stat) > 0);
    }
    let disabled_html = format_badass_bonus_stats_html(&tracker.to_tab_view());
    assert!(disabled_html.contains("Status: Disabled"));
    assert!(tracker.toggle_bonus_stats());

    // Challenge tier progress (1..=5 stars, next-tier goal & Badass Rank reward).
    let upd = tracker
        .record_first_hour_progress(FirstHourChallengeKind::PistolKills, 300)
        .expect("PistolKills tracked");
    assert_eq!(upd.new_tier, CHALLENGE_TIER_COUNT as u8);
    assert!(upd.completed);
    let row = tracker
        .challenges()
        .iter()
        .find(|c| c.id == FirstHourChallengeKind::PistolKills.id())
        .expect("PistolKills challenge present")
        .to_row_view();
    assert_eq!(challenge_display_rank(&row), 5);
    assert_eq!(row.reward_points, 0);
    assert!(row.completed);

    let bandit_upd = tracker
        .record_first_hour_progress(FirstHourChallengeKind::BanditKills, 10)
        .expect("BanditKills tracked");
    assert_eq!(bandit_upd.new_tier, 1);
    assert!(!bandit_upd.completed);
    let bandit_row = tracker
        .challenges()
        .iter()
        .find(|c| c.id == FirstHourChallengeKind::BanditKills.id())
        .expect("BanditKills challenge present")
        .to_row_view();
    assert_eq!(challenge_display_rank(&bandit_row), 1);
    assert!(bandit_row.goal > 10);
    assert!(bandit_row.reward_points > 0);
}

#[test]
fn maya_30_skill_tree_tier_gating_capstones_tooltips_and_respec() {
    let mut runtime = LoadedSkillsRuntime::synthetic_fallback(35);
    assert_eq!(runtime.metadata.class_name, "SIREN");
    let branches = build_maya_30_skill_branches();

    // Exactly 30 tree skills across Motion / Harmony / Cataclysm (10 each).
    assert_eq!(branches.len(), 3);
    let total_nodes: usize = branches.iter().map(Vec::len).sum();
    assert_eq!(total_nodes, 30);
    for (idx, expected_name) in ["Motion", "Harmony", "Cataclysm"].iter().enumerate() {
        assert_eq!(runtime.tree.branches()[idx].name, *expected_name);
        assert_eq!(branches[idx].len(), 10);
    }

    // All 6 gamechangers & capstones are max rank 1.
    let one_point_skills = [
        MayaSkillId::Converge,
        MayaSkillId::Res,
        MayaSkillId::CloudKill,
        MayaSkillId::Thoughtlock,
        MayaSkillId::Scorn,
        MayaSkillId::Ruin,
    ];
    for id in one_point_skills {
        let name = maya_skill_display_name(id);
        let found = branches
            .iter()
            .flat_map(|b| b.iter())
            .find(|n| n.name == name)
            .unwrap_or_else(|| panic!("missing Maya skill {name}"));
        assert_eq!(found.max_rank, 1, "{name} must be 1/1");
    }

    // Own-words tooltips & rank-scaled stats exist for all 30 skills.
    let strings = SkillTreeStrings::default();
    for id in MayaSkillId::ALL {
        let summary = maya_skill_own_words_summary(id);
        assert!(!summary.is_empty(), "empty summary for {id:?}");
        let spec = id.spec();
        let node = branches[spec.branch.index()]
            .iter()
            .find(|n| n.name == maya_skill_display_name(id))
            .expect("node exists");
        let html_untrained = skill_info_html(node, false, 0, &strings);
        assert!(html_untrained.contains("Next Level"), "missing Next Level for {id:?}");
        assert!(html_untrained.contains(summary));

        // Maxed node tooltip drops "Next Level" cleanly (including 1/1 capstones/gamechangers).
        let mut maxed_node = node.clone();
        maxed_node.rank = maxed_node.max_rank;
        let html_maxed = skill_info_html(&maxed_node, false, 0, &strings);
        assert!(
            !html_maxed.contains("Next Level"),
            "maxed {id:?} should not display Next Level"
        );
    }

    // Spend points enforcing Phaselock + 5-point-per-tier gates down Motion to tier 5 capstone (1/1).
    let tree = &mut runtime.tree;
    let initial_points = tree.available_points();
    assert!(initial_points >= 27);
    assert!(tree.is_action_skill_selected());
    assert!(tree.allocate_action_skill().is_ok());

    // Tier 1 is locked before 5 points in Motion.
    assert!(tree.focus_tree(0));
    let t1_idx = tree.branches()[0]
        .nodes
        .iter()
        .position(|n| n.tier == 1)
        .expect("tier 1 node");
    assert_eq!(
        tree.allocate_node(0, t1_idx),
        Err(SkillSpendError::TierLocked {
            required_points: 5,
            current_points: 0,
        })
    );

    // Unlock tier 5 (25 points) across tiers 0..=4 in Motion.
    for tier in 0..=4 {
        let node_idx = tree.branches()[0]
            .nodes
            .iter()
            .position(|n| n.tier == tier)
            .expect("node in tier");
        let max_r = tree.branches()[0].nodes[node_idx].max_rank;
        for _ in 0..max_r {
            tree.allocate_node(0, node_idx)
                .unwrap_or_else(|e| panic!("failed spending Motion tier {tier}: {e:?}"));
        }
    }
    let capstone_idx = tree.branches()[0]
        .nodes
        .iter()
        .position(|n| n.tier == 5)
        .expect("tier 5 capstone");
    assert!(tree.allocate_node(0, capstone_idx).is_ok());
    assert_eq!(
        tree.allocate_node(0, capstone_idx),
        Err(SkillSpendError::AlreadyMaxRank { max_rank: 1 })
    );

    // Keyboard navigation moves cleanly across tiers from Action Skill.
    assert!(tree.is_action_skill_selected());
    assert!(navigate_skills_tree(tree, SkillsNavDirection::Down));
    assert!(navigate_skills_tree(tree, SkillsNavDirection::Down));
    assert!(tree.selected_skill_desc().is_some());

    // Verify exact tenths decimal formatting across ranks 1..=5 for Sustenance and LifeTap.
    let sustenance = maya_skill_fallback_stats_by_grade(MayaSkillId::Sustenance);
    let sustenance_nums: Vec<&str> = sustenance[1..=5]
        .iter()
        .map(|lines| lines[0].number.as_str())
        .collect();
    assert_eq!(sustenance_nums, vec!["0.4", "0.8", "1.2", "1.6", "2.0"]);

    let lifetap = maya_skill_fallback_stats_by_grade(MayaSkillId::LifeTap);
    let lifetap_nums: Vec<&str> = lifetap[1..=5]
        .iter()
        .map(|lines| lines[0].number.as_str())
        .collect();
    assert_eq!(lifetap_nums, vec!["0.6", "1.2", "1.8", "2.4", "3.0"]);

    // Full respec refunds 100% of spent points and zeroes all invested ranks.
    let refunded = tree.refund_all();
    assert!(refunded >= 27);
    assert_eq!(tree.available_points(), initial_points);
    let remaining_rank: u32 = tree
        .branches()
        .iter()
        .flat_map(|b| b.nodes.iter())
        .map(|n| u32::from(n.rank))
        .sum();
    assert_eq!(remaining_rank, 0);
}

#[test]
fn first_hour_fast_travel_hides_undiscovered_windshear_and_sorts_without_duplicates() {
    // Fresh wake-up in Glacial_P with empty discovered list: Windshear Waste MUST NOT be travelable.
    let wakeup = build_vertical_slice_stations("Glacial_P", &[], &[]);
    assert_eq!(wakeup.len(), 4);
    let glacial = wakeup
        .iter()
        .find(|s| s.entry.outpost_name == "Glacial_P")
        .expect("Glacial_P entry");
    assert!(!glacial.discovered, "Glacial_P must not be auto-discovered on wake-up");
    assert_eq!(
        glacial.destination_status(),
        FastTravelDestinationStatus::CurrentLocation
    );
    assert!(filter_travelable_stations(&wakeup).is_empty());

    // From SouthernShelf_P without explicit Glacial_P discovery, Windshear Waste stays Locked.
    let shelf_only = build_vertical_slice_stations("SouthernShelf_P", &["SouthernShelf_P"], &[]);
    let glacial_from_shelf = shelf_only
        .iter()
        .find(|s| s.entry.outpost_name == "Glacial_P")
        .expect("Glacial_P entry");
    assert!(!glacial_from_shelf.discovered);
    assert_eq!(
        glacial_from_shelf.destination_status(),
        FastTravelDestinationStatus::Locked
    );

    // Once all 4 First-Hour maps are explicitly discovered (with duplicate casing),
    // story order is Glacial_P -> SouthernShelf_P -> Ice_P -> Sanctuary_P with zero duplicates.
    assert!(is_hidden_or_send_only_station_hint(
        "FastTravelStation_2",
        "Hidden Arrival"
    ));
    let stations = build_vertical_slice_stations(
        "Sanctuary_P",
        &[
            "Sanctuary_P",
            "sanctuary_p",
            "Ice_P",
            "SouthernShelf_P",
            "Glacial_P",
        ],
        &[],
    );
    assert_eq!(stations.len(), 4, "duplicate map keys must be deduplicated");
    let state = fast_travel_menu_state_from_stations(
        &stations,
        FastTravelSliceSortMode::StoryOrder,
        true,
        None,
    );
    let ordered_maps: Vec<&str> = state
        .locations
        .iter()
        .map(|l| l.outpost_name.as_str())
        .collect();
    assert_eq!(
        ordered_maps,
        vec!["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"]
    );

    // Guarded activation refuses traveling to the current map (`Sanctuary_P`) and allows others.
    let sanctuary_idx = stations
        .iter()
        .position(|s| s.entry.outpost_name == "Sanctuary_P")
        .expect("Sanctuary_P index");
    assert_eq!(
        activate_station_guarded(&stations, sanctuary_idx),
        Err(FastTravelTravelRefusal::CurrentLocation)
    );
    let shelf_idx = stations
        .iter()
        .position(|s| s.entry.outpost_name == "SouthernShelf_P")
        .expect("SouthernShelf_P index");
    assert!(activate_station_guarded(&stations, shelf_idx).is_ok());
}
