//! End-to-end synthetic tests for first-hour progression (Lv 1 -> Lv 9),
//! iconic first-hour Badass Challenges (including Three Horns Divide vehicle roadkills),
//! and Angel VoG Bink 2 `.bik` stem resolution across `Glacial_P`, `SouthernShelf_P`,
//! `Ice_P`, and `Sanctuary_P`.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).
//!
//! Status: `UNVERIFIED` host stand-in tunings (synthetic fixtures only; zero game-derived payloads).

use ow_host::angel_vog::{AngelVogState, VogCaller, derive_vog_movie_stem};
use ow_host::challenges_movie::{
    CHALLENGE_TIER_COUNT, ChallengeTracker, DEFAULT_TIER_REWARD_POINTS, FirstHourChallengeKind,
    badass_tokens_earned_for_rank,
};
use ow_host::stats::{
    BadassRankBonuses, BadassStatKind, CombatStatInputs, CombatStatSheet, MAX_PLAYER_LEVEL,
    PlayerProgressionState, maya_base_max_health_at_level, skill_points_awarded_at_level,
    total_skill_points_for_level, xp_threshold_for_level, xp_to_next_level,
};

#[test]
fn first_hour_lv1_to_lv9_xp_skill_points_and_scaling() {
    // Verify strict monotonicity of XP thresholds across Lv 1 -> Lv 9 and exact skill points
    // starting at Lv 5 (`level.saturating_sub(4)`).
    let mut prev_xp = 0u64;
    let mut prev_hp = 0.0f32;
    assert_eq!(xp_threshold_for_level(1), 0);
    assert_eq!(total_skill_points_for_level(1), 0);

    for level in 1u8..=9u8 {
        let xp = xp_threshold_for_level(level);
        if level > 1 {
            assert!(
                xp > prev_xp,
                "XP threshold must strictly increase from Lv {} to Lv {level}: prev={prev_xp} cur={xp}",
                level - 1
            );
        }
        prev_xp = xp;

        assert!(xp_to_next_level(level, MAX_PLAYER_LEVEL).is_some());

        let expected_total_sp = u32::from(level.saturating_sub(4));
        assert_eq!(
            total_skill_points_for_level(level),
            expected_total_sp,
            "total skill points mismatch at Lv {level}"
        );
        let expected_at_level = if level >= 5 { 1 } else { 0 };
        assert_eq!(
            skill_points_awarded_at_level(level),
            expected_at_level,
            "per-level skill point award mismatch at Lv {level}"
        );

        let hp = maya_base_max_health_at_level(level);
        assert!(hp.is_finite() && hp > prev_hp, "HP must scale cleanly at Lv {level}");
        prev_hp = hp;
    }

    // Walk Maya through the iconic first-hour milestones:
    // Glacial Lv 1 -> Knuckle Dragger Lv 2 -> Liar's Berg & Boom Bewm Lv 3-4 ->
    // Phaselock unlock Lv 5 -> Captain Flynt Lv 6-7 -> Three Horns & Sanctuary Lv 8-9.
    let mut bar = BadassRankBonuses::default();
    bar.add_pct(BadassStatKind::MaxHealth, 5.0);
    bar.add_pct(BadassStatKind::ShieldCapacity, 10.0);
    bar.add_pct(BadassStatKind::GunDamage, 8.0);

    let mut prog = PlayerProgressionState::new_maya(1, 50.0, &bar);
    assert_eq!(prog.level, 1);
    assert_eq!(prog.unspent_skill_points, 0);

    // Knuckle Dragger defeat -> Lv 2 (0 SP).
    prog.health = 15.0;
    prog.shield = 0.0;
    let r2 = prog.award_xp(xp_threshold_for_level(2), &bar);
    assert_eq!(r2.new_level, 2);
    assert_eq!(r2.levels_gained, 1);
    assert_eq!(r2.skill_points_gained, 0);
    assert!(r2.refilled_health_and_shield);
    assert!((prog.health - prog.max_health).abs() < 1e-4);
    assert!((prog.shield - prog.max_shield).abs() < 1e-4);

    // Liar's Berg + Boom Bewm -> Lv 4 (still 0 SP before Phaselock unlock).
    let r4 = prog.award_xp(xp_threshold_for_level(4) - prog.total_xp, &bar);
    assert_eq!(r4.previous_level, 2);
    assert_eq!(r4.new_level, 4);
    assert_eq!(r4.levels_gained, 2);
    assert_eq!(r4.skill_points_gained, 0);
    assert_eq!(prog.unspent_skill_points, 0);

    // Level 5 Phaselock unlock!
    let r5 = prog.award_xp(xp_threshold_for_level(5) - prog.total_xp, &bar);
    assert_eq!(r5.new_level, 5);
    assert_eq!(r5.skill_points_gained, 1);
    assert_eq!(prog.unspent_skill_points, 1);

    // Captain Flynt -> Lv 7 (multi-level-up +2 SP -> 3 total).
    let r7 = prog.award_xp(xp_threshold_for_level(7) - prog.total_xp, &bar);
    assert_eq!(r7.previous_level, 5);
    assert_eq!(r7.new_level, 7);
    assert_eq!(r7.levels_gained, 2);
    assert_eq!(r7.skill_points_gained, 2);
    assert_eq!(prog.unspent_skill_points, 3);

    // Three Horns Divide & Sanctuary arrival -> Lv 9 (5 total SP).
    let r9 = prog.award_xp(xp_threshold_for_level(9) - prog.total_xp, &bar);
    assert_eq!(r9.new_level, 9);
    assert_eq!(r9.skill_points_gained, 2);
    assert_eq!(prog.unspent_skill_points, 5);

    // Combat stat sheet stays strictly finite and reflects Lv 9 scaling + BAR.
    let inputs = CombatStatInputs {
        base_shield_capacity: 50.0,
        base_gun_damage: 32.0,
        ..CombatStatInputs::default()
    };
    let sheet = CombatStatSheet::compute(&prog, &inputs, &bar);
    assert_eq!(sheet.level, 9);
    assert_eq!(sheet.unspent_skill_points, 5);
    assert!(sheet.effective_max_health.is_finite() && sheet.effective_max_health > 0.0);
    assert!((sheet.effective_shield_capacity - 55.0).abs() < 1e-3);
    assert!(sheet.effective_gun_damage > 32.0);
    let telem = sheet.format_telemetry_line();
    assert!(telem.contains("lvl=9/80"));
    assert!(telem.contains("sp=5"));
    assert!(!telem.contains("nan") && !telem.contains("inf"));

    // Overflow guard: saturating award at u64::MAX clamps cleanly to MAX_PLAYER_LEVEL.
    let r_cap = prog.award_xp(u64::MAX, &bar);
    assert_eq!(r_cap.new_level, MAX_PLAYER_LEVEL);
    assert_eq!(
        prog.unspent_skill_points,
        total_skill_points_for_level(MAX_PLAYER_LEVEL)
    );
}

#[test]
fn first_hour_challenges_track_all_nine_hooks_with_bar_rewards() {
    assert_eq!(FirstHourChallengeKind::ALL.len(), 9);
    for kind in FirstHourChallengeKind::ALL {
        let thresholds = kind.default_tier_thresholds();
        assert_eq!(thresholds.len(), CHALLENGE_TIER_COUNT);
        let mut prev = 0u32;
        for t in thresholds {
            assert!(
                t > prev,
                "thresholds for {} must strictly increase: prev={prev} cur={t}",
                kind.id()
            );
            prev = t;
        }
    }

    let mut tracker = ChallengeTracker::new_first_hour("Three Horns Divide");
    assert_eq!(tracker.challenges().len(), 9);

    // Calling `add_first_hour_challenges` again must be idempotent (zero duplicate IDs).
    tracker.add_first_hour_challenges();
    assert_eq!(tracker.challenges().len(), 9);

    // Simulate iconic first-hour accomplishments across all 9 challenges:
    // - PistolKills Tier 1 (10 kills) -> +1 BAR
    // - BullymongKills Tier 2 (15 kills) -> +1 + 5 = +6 BAR
    // - BanditKills Tier 1 (10 kills) -> +1 BAR
    // - LootContainersOpened Tier 2 (15 containers) -> +1 + 5 = +6 BAR
    // - SecondWinds Tier 1 (1 second wind) -> +1 BAR
    // - CriticalHits Tier 1 (10 crits) -> +1 BAR
    // - IncendiaryDamage Tier 2 (500 dmg) -> +1 + 5 = +6 BAR
    // - ExplosiveDamage Tier 1 (100 dmg) -> +1 BAR
    // - VehicleRoadkills Tier 3 (15 roadkills in Three Horns Divide) -> +1 + 5 + 10 = +16 BAR
    let progress_plan: [(FirstHourChallengeKind, u32, u8, u32); 9] = [
        (FirstHourChallengeKind::PistolKills, 10, 1, 1),
        (FirstHourChallengeKind::BullymongKills, 15, 2, 6),
        (FirstHourChallengeKind::BanditKills, 10, 1, 1),
        (FirstHourChallengeKind::LootContainersOpened, 15, 2, 6),
        (FirstHourChallengeKind::SecondWinds, 1, 1, 1),
        (FirstHourChallengeKind::CriticalHits, 10, 1, 1),
        (FirstHourChallengeKind::IncendiaryDamage, 500, 2, 6),
        (FirstHourChallengeKind::ExplosiveDamage, 100, 1, 1),
        (FirstHourChallengeKind::VehicleRoadkills, 15, 3, 16),
    ];

    let mut expected_bar = 0u32;
    for (kind, delta, expected_tier, expected_pts) in progress_plan {
        let upd = tracker
            .record_first_hour_progress(kind, delta)
            .expect("first-hour challenge must exist");
        assert_eq!(upd.new_tier, expected_tier, "tier mismatch for {}", kind.id());
        assert_eq!(
            upd.rank_points_earned, expected_pts,
            "BAR reward mismatch for {}",
            kind.id()
        );
        expected_bar += expected_pts;
    }

    assert_eq!(tracker.badass_rank(), expected_bar);
    assert_eq!(
        tracker.badass_tokens_available(),
        badass_tokens_earned_for_rank(expected_bar)
    );
    assert!(tracker.badass_tokens_available() >= 3);

    // Max out VehicleRoadkills and ensure further roadkills do not double-award BAR.
    let roadkill_max = tracker
        .record_first_hour_progress(FirstHourChallengeKind::VehicleRoadkills, 200)
        .expect("roadkill challenge must exist");
    assert!(roadkill_max.completed);
    assert_eq!(roadkill_max.new_tier, CHALLENGE_TIER_COUNT as u8);
    let expected_extra = DEFAULT_TIER_REWARD_POINTS[3] + DEFAULT_TIER_REWARD_POINTS[4];
    assert_eq!(roadkill_max.rank_points_earned, expected_extra);

    let bar_after_max = tracker.badass_rank();
    let roadkill_over = tracker
        .record_first_hour_progress(FirstHourChallengeKind::VehicleRoadkills, 50)
        .expect("roadkill challenge must exist");
    assert_eq!(roadkill_over.tiers_unlocked, 0);
    assert_eq!(roadkill_over.rank_points_earned, 0);
    assert_eq!(tracker.badass_rank(), bar_after_max);

    let view = tracker.to_tab_view();
    assert_eq!(view.challenges_total, 9);
    assert_eq!(view.challenges_completed, 1);
    assert_eq!(view.stat_bonuses.len(), 14);
}

#[test]
fn first_hour_angel_vog_stems_across_all_four_maps_and_graceful_fallback() {
    // Representative synthetic ECHO / Wwise event names across all 4 first-hour maps:
    // Glacial_P, SouthernShelf_P, Ice_P (Three Horns Divide), Sanctuary_P.
    let cases: [(&str, &str, &str); 8] = [
        (
            "Glacial_P",
            "Ak_Play_VO_Synth_Glacial_01_echo_Angel",
            "VO_Synth_Glacial_01_echo_Angel",
        ),
        (
            "Glacial_P",
            "Movies/VO_Synth_Glacial_02_echo_Angel.bik",
            "VO_Synth_Glacial_02_echo_Angel",
        ),
        (
            "SouthernShelf_P",
            "ak_play_VO_Synth_Shelf_01_echo_Angel.bik",
            "VO_Synth_Shelf_01_echo_Angel",
        ),
        (
            "SouthernShelf_P",
            "Movies\\VO_Synth_Shelf_Flynt_echo_Angel.BIK",
            "VO_Synth_Shelf_Flynt_echo_Angel",
        ),
        (
            "Ice_P",
            "Ak_Play_VO_Synth_Ice_01_echo_Angel",
            "VO_Synth_Ice_01_echo_Angel",
        ),
        (
            "Ice_P",
            "VO_Synth_Ice_CatchARide_echo_Angel.bik",
            "VO_Synth_Ice_CatchARide_echo_Angel",
        ),
        (
            "Sanctuary_P",
            "Ak_Play_VO_Synth_Sanctuary_01_echo_Angel.BIK",
            "VO_Synth_Sanctuary_01_echo_Angel",
        ),
        (
            "Sanctuary_P",
            "  Ak_Play_VO_Synth_Sanctuary_02_echo_Angel.bik  ",
            "VO_Synth_Sanctuary_02_echo_Angel",
        ),
    ];

    // Missing movies root ensures graceful flipbook fallback (never panics or spawns bogus players).
    let missing_root = std::env::temp_dir().join("ow_nonexistent_movies_root_for_vog_e2e");
    let mut state = AngelVogState::new();
    state.set_movies_root(&missing_root);

    for (map_name, raw_event, expected_stem) in cases {
        let stem = derive_vog_movie_stem(Some(raw_event))
            .unwrap_or_else(|| panic!("failed to derive stem for {map_name}: {raw_event}"));
        assert_eq!(stem, expected_stem, "stem mismatch on {map_name}");

        state.begin_call_with_movie(VogCaller::Angel, Some("Normal"), stem.clone());
        state.advance_with_voice_rms(0.5, 0.65);

        assert_eq!(state.active_caller(), Some(VogCaller::Angel));
        assert_eq!(state.requested_movie(), Some(expected_stem));
        assert_eq!(state.active_movie(), Some(expected_stem));
        assert!(state.is_visible());
        assert!(!state.has_live_bink_player());
        assert!(state.is_using_flipbook_fallback());
    }

    // Invalid / traversal / bare extension inputs must return None without panicking.
    for bad in ["", "   ", ".", "..", "dir/..", "Ak_Play_..", ".bik", "Ak_Play_.bik"] {
        assert_eq!(
            derive_vog_movie_stem(Some(bad)),
            None,
            "expected None for invalid stem {bad:?}"
        );
    }

    // UTF-8 multibyte safety check.
    assert_eq!(
        derive_vog_movie_stem(Some("Ak_Play_café_echo_Angel.bik")),
        Some("café_echo_Angel".to_string())
    );
    assert_eq!(
        derive_vog_movie_stem(Some("ünicode_stem")),
        Some("ünicode_stem".to_string())
    );
}
