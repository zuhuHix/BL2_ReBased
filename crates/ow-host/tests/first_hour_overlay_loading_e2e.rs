//! End-to-end synthetic verification for first-hour overlays, boss/character titlecards,
//! 4-map loading screen progress/reset, and Badass Challenges scroll/token redemption.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).
//! Synthetic fixtures only (`AGENTS.md` rule 9). Host UI tunings are **UNVERIFIED** in the running game.

use std::path::Path;

use ow_host::challenges_movie::{
    BadassBonusStat, ChallengeTracker, FirstHourChallengeKind, MAX_BADASS_STAT_BONUS_TENTHS,
    badass_bonus_tenths_for_redemptions, badass_rank_bar_frame, badass_tokens_earned_for_rank,
    build_challenge_rows, challenge_progress_percent, challenge_window_top,
    format_badass_bonus_stats_html, sanitize_bonus_percent_to_tenths,
};
use ow_host::down::DownPhase;
use ow_host::frame::Mat4;
use ow_host::loading_screen::{
    DEFAULT_LOADING_TIP_ROTATE_SEC, LoadingPhase, LoadingProgress, LoadingTipCarousel,
    MapLoadingCard, VerticalSliceLoadingMap, compute_backdrop_framing, compute_backdrop_uv_rect,
    smooth_progress_step,
};
use ow_host::overlay::{
    BossIntroCardView, Rect, early_game_boss_intro_spec, rects, rects_boss_intro_card,
    rects_down_state_overlay, rects_interact_prompt, rects_reconstruction_notice_overlay,
    rects_status_toast, rects_with_hud,
};
use ow_host::sim::HudSnapshot;
use ow_host::titlecard_textures::{
    compute_choreography, eval_backdrop_right_fade, eval_dxt1_mask_alpha,
    eval_titlecard_dissolve_opacity, load_boss_titlecard, normalize_boss_slug,
};
use ow_host::ui::{Menu3dTilt, clamp_scissor_rect, recommended_ui_render_size};

const FOUR_RESOLUTIONS: [(u32, u32); 4] = [
    (1280, 720),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

const TINY_VIEWPORTS: [(u32, u32); 2] = [(0, 0), (1, 1)];

fn assert_rects_bounded(label: &str, width: u32, height: u32, rs: &[Rect]) {
    let w = width as f32;
    let h = height as f32;
    for (i, r) in rs.iter().enumerate() {
        assert!(
            r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite(),
            "{label} ({width}x{height}) rect {i} non-finite: {r:?}"
        );
        assert!(
            r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= w && r.y1 <= h,
            "{label} ({width}x{height}) rect {i} out of viewport: {r:?}"
        );
        assert!(
            r.x1 > r.x0 && r.y1 > r.y0,
            "{label} ({width}x{height}) rect {i} empty or inverted: {r:?}"
        );
    }
}

#[test]
fn overlay_four_resolutions_and_tiny_viewports_are_strictly_bounded() {
    let vp = Mat4::IDENTITY;
    let mut hud = HudSnapshot::default();
    hud.health = Some(20.0);
    hud.max_health = Some(100.0);
    hud.shield = Some(50.0);
    hud.max_shield = Some(100.0);
    hud.down_phase = DownPhase::Alive;
    hud.target_prompt = Some("[E] Open Supply Crate".to_string());

    for &(w, h) in FOUR_RESOLUTIONS.iter().chain(TINY_VIEWPORTS.iter()) {
        let base = rects(w, h, None, &vp);
        assert_rects_bounded("rects", w, h, &base);

        let with_hud = rects_with_hud(w, h, None, Some(&hud), &vp);
        assert_rects_bounded("rects_with_hud", w, h, &with_hud);

        let prompt = rects_interact_prompt(w, h, "[E] Open Synthetic Chest");
        assert_rects_bounded("rects_interact_prompt", w, h, &prompt);

        let toast = rects_status_toast(w, h, "Mission Updated: Check Relay");
        assert_rects_bounded("rects_status_toast", w, h, &toast);

        let ffyl = rects_down_state_overlay(w, h, DownPhase::Downed, Some(0.5), false);
        assert_rects_bounded("rects_down_state_overlay_ffyl", w, h, &ffyl);

        let ffyl_nan = rects_down_state_overlay(w, h, DownPhase::Downed, Some(f32::NAN), false);
        assert_rects_bounded("rects_down_state_overlay_nan", w, h, &ffyl_nan);

        let sw = rects_down_state_overlay(w, h, DownPhase::Alive, None, true);
        assert_rects_bounded("rects_down_state_overlay_sw", w, h, &sw);

        let recon = rects_reconstruction_notice_overlay(
            w,
            h,
            "Reconstruction",
            "Synthetic revival notice body text for wrapping check.",
            15,
            250,
            false,
        );
        assert_rects_bounded("rects_reconstruction_notice_overlay", w, h, &recon);

        if let Some(spec) = early_game_boss_intro_spec("knuckle_dragger") {
            let card = BossIntroCardView {
                boss_id: spec.boss_id,
                title: spec.title,
                tagline: "SYNTHETIC TAGLINE".to_string(),
                theme: spec.theme,
                progress: 0.5,
                freeze_alpha: 0.8,
            };
            let boss_rects = rects_boss_intro_card(w, h, &card);
            assert_rects_bounded("rects_boss_intro_card", w, h, &boss_rects);
            if w >= 1280 && h >= 720 {
                assert!(!boss_rects.is_empty(), "boss card should emit rects at {w}x{h}");
            }
        }

        // UI compositor & tilt safety
        let render_sz = recommended_ui_render_size(w, h, false);
        assert!(render_sz.0 >= 1 && render_sz.1 >= 1);
        assert!(render_sz.0 <= 2560 && render_sz.1 <= 1440);
        let scissor = clamp_scissor_rect([0, 0, w.saturating_add(50), h.saturating_add(50)], (w, h));
        if w == 0 || h == 0 {
            assert!(scissor.is_none());
        } else {
            assert_eq!(scissor, Some([0, 0, w, h]));
        }
    }

    // Minimized / zero viewport yields empty overlay lists
    assert!(rects(0, 0, None, &vp).is_empty());
    assert!(rects_interact_prompt(0, 0, "[E] Test").is_empty());
    assert!(rects_interact_prompt(1, 1, "[E] Test").is_empty());
    assert!(rects_status_toast(0, 0, "Test").is_empty());
    assert!(rects_down_state_overlay(0, 0, DownPhase::Downed, Some(0.5), false).is_empty());

    // Menu3dTilt rejects non-finite poses cleanly
    let safe_tilt = Menu3dTilt::from_movie_pose(f64::NAN, f64::INFINITY, 0.0);
    assert_eq!(safe_tilt, Menu3dTilt::identity());
    assert!(!safe_tilt.is_active());
}

#[test]
fn loading_screen_four_map_resets_monotonic_clamping_and_tips() {
    let maps = [
        ("Glacial_P", VerticalSliceLoadingMap::Glacial),
        ("SouthernShelf_P", VerticalSliceLoadingMap::SouthernShelf),
        ("Ice_P", VerticalSliceLoadingMap::ThreeHornsDivide),
        ("Sanctuary_P", VerticalSliceLoadingMap::Sanctuary),
    ];

    let progress = LoadingProgress::for_map(maps[0].0);
    for (idx, &(map_name, expected_enum)) in maps.iter().enumerate() {
        if idx > 0 {
            progress.reset_for_map(map_name);
        }
        assert_eq!(VerticalSliceLoadingMap::from_map_name(map_name), Some(expected_enum));
        let card = MapLoadingCard::for_map(map_name);
        assert_eq!(card.package_stem, expected_enum.package_stem());

        let snap0 = progress.snapshot();
        assert_eq!(snap0.fraction, 0.0);
        assert_eq!(progress.permille(), 0);
        assert!(!progress.is_ready());
        assert!(!progress.is_cancelled());

        // Non-finite and negative inputs stay clamped and monotonic
        assert_eq!(progress.advance_stage_monotonic(f32::NAN, "bad nan"), 0.0);
        assert_eq!(progress.advance_stage_monotonic(-0.5, "bad neg"), 0.0);

        let p1 = progress.advance_stage_monotonic(0.35, "stage 1");
        assert!((p1 - 0.35).abs() < 1e-4);
        // Attempting to regress must keep the higher monotonic fraction
        let p_regress = progress.advance_stage_monotonic(0.10, "regress attempt");
        assert!((p_regress - 0.35).abs() < 1e-4);

        let p_inf = progress.advance_stage_monotonic(f32::INFINITY, "inf attempt");
        assert!((p_inf - 0.35).abs() < 1e-4);

        let _ = progress.set_phase(LoadingPhase::Ready);
        assert!(progress.is_ready());
        assert_eq!(progress.permille(), 1000);
        assert!((progress.fraction() - 1.0).abs() < 1e-4);
    }

    // Smooth progress step monotonicity & clamping
    let s1 = smooth_progress_step(0.0, 1.0, 0.1);
    assert!(s1 > 0.0 && s1 <= 1.0);
    assert_eq!(smooth_progress_step(f32::NAN, f32::INFINITY, -1.0), 0.0);

    // Backdrop framing across 4 resolutions + tiny/zero viewports
    for &(w, h) in &FOUR_RESOLUTIONS {
        let uv = compute_backdrop_uv_rect((w, h), 16.0 / 9.0);
        assert!(uv.iter().all(|v| v.is_finite()));
        assert!(compute_backdrop_framing((w, h), (2048, 1024)).is_some());
    }
    assert_eq!(compute_backdrop_uv_rect((0, 0), f32::NAN), [0.0, 0.0, 1.0, 1.0]);
    assert!(compute_backdrop_framing((0, 0), (2048, 1024)).is_none());
    let tiny_framing = compute_backdrop_framing((1, 1), (2048, 1024));
    assert!(tiny_framing.is_some());

    // Tip rotation & edge cases
    let empty = LoadingTipCarousel::from_owned_tips(Vec::new());
    assert_eq!(empty.tip_index_for_elapsed(10.0), 0);
    assert_eq!(empty.tip_for_elapsed(10.0), "");

    let carousel = LoadingTipCarousel::from_owned_tips(vec![
        "Synthetic tip one.".to_string(),
        "Synthetic tip two.".to_string(),
        "Synthetic tip three.".to_string(),
    ])
    .with_rotate_every_sec(DEFAULT_LOADING_TIP_ROTATE_SEC);
    assert_eq!(carousel.len(), 3);
    let t0 = carousel.tip_index_for_elapsed(0.0);
    let t1 = carousel.tip_index_for_elapsed(DEFAULT_LOADING_TIP_ROTATE_SEC + 0.1);
    let t3 = carousel.tip_index_for_elapsed(DEFAULT_LOADING_TIP_ROTATE_SEC * 3.0 + 0.1);
    assert_ne!(t0, t1);
    assert_eq!(t0, t3);
    assert_eq!(carousel.tip_index_for_elapsed(f32::NAN), t0);
}

#[test]
fn first_hour_six_titlecard_slugs_and_safe_fallback() {
    let cases = [
        ("Knuckle Dragger", "knuckle_dragger"),
        ("Sir Hammerlock", "sir_hammerlock"),
        ("Boom & Bewm", "boom_bewm"),
        ("Captain Flynt", "captain_flynt"),
        ("Claptrap", "claptrap"),
        ("Maya", "maya"),
    ];

    let missing_dir = Path::new("nonexistent_bl2_install_dir_for_synthetic_test");
    for (display, slug) in cases {
        assert_eq!(normalize_boss_slug(display), slug);
        let spec = early_game_boss_intro_spec(slug);
        assert!(spec.is_some(), "missing early_game_boss_intro_spec for {slug}");
        // Absent texture directory falls back safely to None without panicking
        assert!(load_boss_titlecard(missing_dir, Some("Glacial_P"), display).is_none());
    }

    // Choreography & shader math non-finite guards
    let c_nan = compute_choreography(f32::NAN);
    assert_eq!(c_nan.title_alpha, 0.0);
    assert_eq!(c_nan.flavor_alpha, 0.0);
    let c_mid = compute_choreography(0.5);
    assert!(c_mid.title_visible && c_mid.flavor_visible);
    assert_eq!(eval_dxt1_mask_alpha(f32::NAN), 0.0);
    assert_eq!(eval_titlecard_dissolve_opacity(f32::INFINITY, 0.5), 0.0);
    assert_eq!(eval_backdrop_right_fade(f32::NAN, 0.5, 0.5), 0.0);
}

#[test]
fn badass_challenges_scroll_clamping_nan_guards_and_token_redemption() {
    let mut tracker = ChallengeTracker::new_first_hour("Windshear Waste");
    assert_eq!(tracker.challenges().len(), FirstHourChallengeKind::ALL.len());

    // NaN / Inf / overflow bonus percentage guards
    assert_eq!(sanitize_bonus_percent_to_tenths(f64::NAN), 0);
    assert_eq!(sanitize_bonus_percent_to_tenths(f64::INFINITY), 0);
    assert_eq!(sanitize_bonus_percent_to_tenths(f64::NEG_INFINITY), 0);
    assert_eq!(
        sanitize_bonus_percent_to_tenths(1_000_000.0),
        MAX_BADASS_STAT_BONUS_TENTHS
    );
    assert_eq!(
        sanitize_bonus_percent_to_tenths(-1_000_000.0),
        -MAX_BADASS_STAT_BONUS_TENTHS
    );

    // Progress first-hour challenges to earn Badass Rank & Tokens
    let u1 = tracker.record_first_hour_progress(FirstHourChallengeKind::BullymongKills, 40);
    assert!(u1.is_some());
    assert!(tracker.badass_rank() >= 16);
    assert_eq!(
        tracker.badass_tokens_available(),
        badass_tokens_earned_for_rank(tracker.badass_rank())
    );
    assert!(tracker.badass_tokens_available() >= 1);

    // 5-choice Badass Token redemption modal flow
    let tokens_before = tracker.badass_tokens_available();
    assert!(tracker.open_redeem_token());
    assert_eq!(tracker.redeem_choices().len(), 5);
    assert!(!tracker.move_redeem_choice(-10)); // already at 0, clamped
    assert!(tracker.move_redeem_choice(10)); // clamped to last choice (4)
    assert_eq!(tracker.selected_redeem_choice(), 4);
    let chosen = tracker.confirm_redeem_choice();
    assert!(chosen.is_some());
    assert_eq!(tracker.badass_tokens_available(), tokens_before - 1);
    assert_eq!(badass_bonus_tenths_for_redemptions(1), 10);

    if let Some(stat) = chosen {
        assert_eq!(tracker.raw_stat_bonus_tenths(stat), 10);
    }

    // Direct redemption when tokens are exhausted returns None
    while tracker.badass_tokens_available() > 0 {
        assert!(tracker.redeem_token(BadassBonusStat::GunDamage).is_some());
    }
    assert!(tracker.redeem_token(BadassBonusStat::GunDamage).is_none());
    assert!(!tracker.open_redeem_token());

    // List grouping, scrolling clamps (including out-of-bounds selected & zero entries)
    let view = tracker.to_tab_view();
    let rows = build_challenge_rows(&view.challenges);
    assert!(rows.len() > view.challenges.len());
    assert_eq!(challenge_window_top(0, 5, 3, 10), 0);
    assert_eq!(challenge_window_top(rows.len(), 2, 0, 0), 0);
    let max_top = rows.len().saturating_sub(4);
    assert_eq!(challenge_window_top(rows.len(), 999, 0, 4), max_top);
    assert_eq!(challenge_window_top(rows.len(), 0, 999, 4), 0);

    let bar_frame = badass_rank_bar_frame(&view);
    assert!((1..=100).contains(&bar_frame));
    for ch in &view.challenges {
        assert!(challenge_progress_percent(ch) <= 100);
    }
    let html = format_badass_bonus_stats_html(&view);
    assert!(!html.is_empty());
}
