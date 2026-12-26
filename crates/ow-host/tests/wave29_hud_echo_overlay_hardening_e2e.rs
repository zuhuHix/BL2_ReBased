// AI-assisted (Antigravity / swarm worker w29-hud-echo-ui).
//! Wave 29 pure-CPU hardening regression tests covering zero-panic, UTF-8 char-boundary safety,
//! non-finite (`NaN`/`±Inf`) sanitization, tiny viewports, and bounded queues across HUD,
//! ECHO tab modules, and `overlay.rs`.

use ow_host::challenges_movie::{
    BadassBonusStat, challenge_progress_percent, format_badass_bonus_stats_html,
    format_bonus_tenths, format_stat_bonus_tenths,
};
use ow_host::fast_travel_movie::{
    FastTravelConfirmPrompt, FastTravelLocationEntry, FastTravelMenuState,
    build_fast_travel_display_rows, format_fast_travel_confirm_prompt_html,
};
use ow_host::frame::Mat4;
use ow_host::hud_movie::combat_feedback::{
    DamageArcEntry, DirectionalDamageArcState as CombatDamageArcState, HudVitalsAlertState,
    MAX_BANNERS, MAX_DAMAGE_ARCS, MilestoneBannerEntry, MilestoneBannerKind, MilestoneBannerQueue,
};
use ow_host::hud_movie::{
    Bl2HudState, DamageNumberElement, DirectionalDamageArcState, FloatingDamageNumberFeed,
    HudToastKind, HudToastQueue, HudVaultHunterIcon, MAX_DIRECTIONAL_DAMAGE_ARCS,
    MAX_FLOATING_DAMAGE_NUMBERS, MAX_HUD_TOAST_QUEUE_CAPACITY, MinimapElevation, UsePromptState,
    action_skill_active_bar_frame, action_skill_cooldown_frame, action_skill_hud_cue,
    bar_frame_down, classify_minimap_elevation, compute_subtitle_page_end_secs,
    estimate_subtitle_duration_sec, paginate_subtitle_text, xp_frame,
};
use ow_host::inventory_movie::status_tabs::{
    BadassRankTabView, BadassStatBonusView, ChallengeRowView, MayaSkillTreeState,
};
use ow_host::loadout::WeaponFamily;
use ow_host::map_movie::{
    MapViewportState, clamp_map_scale, clamp_movie_point_to_bounds, compute_player_facing_cone,
    movie_point, normalize_heading_deg, normalize_zone_title, smooth_zoom_scale, step_zoom_scale,
    world_point_from_movie,
};
use ow_host::missions_movie::{
    MissionTextBounds, truncate_mission_text_word_safe, wrap_and_clamp_mission_text,
    wrap_mission_text_words,
};
use ow_host::overlay::{
    HudBuffIconEntry, HudBuffSkillKind, WorldMissionMarker, WorldMissionMarkerKind,
    XpBarGainPulse, paint, project_world_mission_marker, rects_milestone_banner,
    rects_skill_buff_strip, rects_xp_bar_gain_pulse,
};
use ow_host::sim::{HudSnapshot, PhaselockHudState};
use ow_host::skills_movie::{
    branch_progress_frame, branch_tween_pose, build_phaselock_summary_card,
    format_phaselock_preview_html,
};
use ow_host::vendor_movie::{
    MAX_BUY_BACK_LEDGER_ENTRIES, VendorBuyBackLedger, VendorIotdCountdown, VendorStockTier,
    format_cash_with_commas, format_vendor_price,
};
use ow_host::vendors::VendorRowView;
use ow_host::weapon::{ReticleFeedbackState, WeaponManufacturerFeel};

fn sample_vendor_row(title: &str, price: i32) -> VendorRowView {
    VendorRowView::synthetic(title, "Synthetic", "Common", [1.0, 1.0, 1.0], price, "$", false, false, true)
}

#[test]
fn hud_numeric_helpers_sanitize_non_finite_inputs() {
    for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 5.0] {
        let down = bar_frame_down(v);
        assert!((1..=100).contains(&down));
        let xp = xp_frame(v);
        assert!((1..=100).contains(&xp));
        let cd = action_skill_cooldown_frame(v);
        assert!((2..=100).contains(&cd));
        let act = action_skill_active_bar_frame(v);
        assert!((1..=100).contains(&act));
        let cue = action_skill_hud_cue(HudVaultHunterIcon::Siren, 8, v, Some(v));
        assert!((2..=100).contains(&cue.cooldown_frame));
    }

    assert_eq!(classify_minimap_elevation(f64::NAN), MinimapElevation::Level);
    assert_eq!(
        classify_minimap_elevation(f64::INFINITY),
        MinimapElevation::Level
    );
    assert_eq!(
        classify_minimap_elevation(f64::NEG_INFINITY),
        MinimapElevation::Level
    );

    let dur = estimate_subtitle_duration_sec("a\u{00e9}\u{1f600}\u{4e2d}");
    assert!(dur.is_finite() && dur >= 3.2 && dur <= 8.5);
    let pages = paginate_subtitle_text("Alpha \u{00e9}\u{0301} Beta \u{1f600} Gamma", 8);
    assert!(!pages.is_empty());
    let ends = compute_subtitle_page_end_secs(&pages, f32::NAN);
    assert_eq!(ends.len(), pages.len());
    assert!(ends.iter().all(|t| t.is_finite()));
}

#[test]
fn hud_state_from_snapshots_and_reticle_feedback_reject_non_finite() {
    let mut hud = HudSnapshot::default();
    hud.health = Some(f32::NAN);
    hud.max_health = Some(f32::INFINITY);
    hud.shield = Some(f32::NEG_INFINITY);
    hud.max_shield = Some(f32::NAN);
    hud.bleedout_remaining = f32::NAN;
    hud.ammo_in_clip = Some(10);
    hud.ammo_total = Some(i32::MIN);
    let mut pl_lifted = PhaselockHudState::default();
    pl_lifted.lifted = true;
    pl_lifted.duration_seconds = Some(f32::NAN);
    pl_lifted.cooldown_remaining = Some(f32::INFINITY);
    pl_lifted.cooldown_max = Some(f32::NAN);
    hud.phaselock = Some(pl_lifted);

    let st = Bl2HudState::from_snapshots(Some(&hud), None, WeaponFamily::Pistol);
    assert!(st.health.is_finite());
    assert!(st.max_health.is_finite() && st.max_health > 0.0);
    assert!(st.shield.is_none());
    assert!(st.max_shield.is_none());
    assert!(st.bleedout_remaining.is_finite() && (0.0..=1.0).contains(&st.bleedout_remaining));
    assert_eq!(st.ammo_reserve, Some(0));
    assert!(
        st.skill_active_remaining
            .is_some_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
    );

    let mut pl_cd = PhaselockHudState::default();
    pl_cd.on_cooldown = true;
    pl_cd.cooldown_remaining = Some(f32::NAN);
    pl_cd.cooldown_max = Some(f32::NAN);
    hud.phaselock = Some(pl_cd);
    let st_cd = Bl2HudState::from_snapshots(Some(&hud), None, WeaponFamily::Smg);
    assert!(
        st_cd.skill_cooldown_remaining.is_finite()
            && (0.0..=1.0).contains(&st_cd.skill_cooldown_remaining)
    );

    let st_play = Bl2HudState::from_play_snapshots(Some(&hud), None);
    assert_eq!(st_play.ammo_reserve, Some(0));
    assert!(st_play.skill_cooldown_remaining.is_finite());

    let mut st_ret = Bl2HudState::default();
    let mut bad_fb = ReticleFeedbackState::default();
    bad_fb.manufacturer = WeaponManufacturerFeel::Hyperion;
    bad_fb.bloom_degrees = f64::NAN;
    bad_fb.spread_degrees = f64::INFINITY;
    bad_fb.base_spread_degrees = f64::NEG_INFINITY;
    bad_fb.hyperion_stabilization = f64::NAN;
    st_ret.apply_reticle_feedback(&bad_fb);
    assert!(st_ret.crosshair_bloom.is_finite() && (0.0..=1.0).contains(&st_ret.crosshair_bloom));
    assert!(st_ret.crosshair_spread_frame.is_some_and(|f| (1..=30).contains(&f)));
}

#[test]
fn hud_prompt_utf8_and_unclosed_tokens_never_panic() {
    let inputs = [
        "",
        "   ",
        "[E] \u{00e9}\u{00e9}\u{00e9} Open \u{1f600} Chest",
        "[LOCKED] \u{4e2d}\u{6587} Door $<StringAliasMap:Use",
        "[Q] TALK TO \u{00c9}L\u{00c9}NA",
        "[] [[]] \u{200d}\u{0301}\u{00df}",
        "PICK UP $<StringAliasMap:Use> \u{1f52b} Pistol",
    ];
    for input in inputs {
        let _ = UsePromptState::infer_from_prompt(input);
    }
}

#[test]
fn hud_queues_and_combat_feedback_are_bounded_and_finite() {
    let mut toasts = HudToastQueue::new();
    assert!(toasts.capacity() >= 1 && toasts.capacity() <= MAX_HUD_TOAST_QUEUE_CAPACITY);
    for i in 0..100 {
        let _ = toasts.push_with_timing(
            HudToastKind::EridiumPickup,
            format!("Toast \u{00e9} {i}"),
            Some("detail \u{4e2d}".to_string()),
            f32::NAN,
            f32::INFINITY,
        );
    }
    assert!(toasts.total_len() <= toasts.capacity());

    let mut banners = MilestoneBannerQueue::new();
    for i in 0..(MAX_BANNERS + 12) {
        let mut entry = MilestoneBannerEntry::new(
            MilestoneBannerKind::LevelUp,
            format!("LVL {i} \u{1f389}"),
            "SUB",
        );
        entry.duration_sec = f32::NAN;
        let _ = banners.enqueue(entry);
    }
    assert!(banners.total_len() <= MAX_BANNERS);
    assert!(banners.active().is_some_and(|b| b.alpha().is_finite()));

    let mut arcs_old = DirectionalDamageArcState::new();
    for _ in 0..(MAX_DAMAGE_ARCS + 10) {
        arcs_old.push_hit(f32::NAN, 0.8, f32::INFINITY);
    }
    assert!(arcs_old.active().len() <= MAX_DIRECTIONAL_DAMAGE_ARCS);
    assert!(arcs_old.active().iter().all(|a| a.angle_deg.is_finite() && a.alpha().is_finite()));

    let mut arcs_new = CombatDamageArcState::new();
    assert!(!arcs_new.push_hit(f32::NAN, false, 1.0));
    assert!(!arcs_new.push_hit(0.0, true, f32::INFINITY));
    for i in 0..(MAX_DAMAGE_ARCS + 10) {
        assert!(arcs_new.push_hit((i as f32) * 0.5, i % 2 == 0, 0.9));
    }
    assert!(arcs_new.len() <= MAX_DAMAGE_ARCS);
    let _ = DamageArcEntry {
        bearing_rad: f32::NAN,
        is_shield_hit: false,
        intensity: f32::NAN,
        remaining_sec: f32::NAN,
    }
    .alpha();

    let mut dmg = FloatingDamageNumberFeed::new();
    for i in 0..(MAX_FLOATING_DAMAGE_NUMBERS + 20) {
        dmg.push((i + 1) as u32, i % 3 == 0, DamageNumberElement::Normal, f64::NAN, f64::INFINITY, f32::NAN);
    }
    assert!(dmg.active().len() <= MAX_FLOATING_DAMAGE_NUMBERS);
    assert!(dmg.active().iter().all(|d| {
        let p = d.current_stage_pos();
        p[0].is_finite() && p[1].is_finite() && d.alpha().is_finite()
    }));

    let mut alerts = HudVitalsAlertState::new();
    alerts.update_vitals(0, 0, f32::NAN, f32::INFINITY, true, 10.0, 100.0);
    alerts.phase_sec = -2.75;
    let a = alerts.low_hp_vignette_alpha();
    assert!(a.is_finite() && (0.0..=1.0).contains(&a));
    alerts.step(f32::NAN);
    alerts.step(f32::INFINITY);
    alerts.step(-1.0);
    assert!(alerts.shield_recharging_pulse_alpha().is_finite());
}

#[test]
fn map_skills_missions_challenges_vendor_fast_travel_hardening() {
    // Map
    assert_eq!(normalize_zone_title("\u{00e9}_P"), "\u{00e9}");
    let mp = movie_point(f64::NAN, f64::INFINITY, [f64::NEG_INFINITY, f64::NAN]);
    assert!(mp[0].is_finite() && mp[1].is_finite());
    let wp = world_point_from_movie([f64::NAN, f64::INFINITY], [0.0, f64::NAN]);
    assert!(wp[0].is_finite() && wp[1].is_finite());
    assert!(normalize_heading_deg(f64::NAN).is_finite());
    assert!(clamp_map_scale(f64::NAN).is_finite());
    assert!(step_zoom_scale(f64::NAN, f64::INFINITY).is_finite());
    assert!(smooth_zoom_scale(f64::NAN, f64::INFINITY, f64::NAN).is_finite());
    let (pt, _) = clamp_movie_point_to_bounds([f64::NAN, f64::INFINITY], None);
    assert!(pt[0].is_finite() && pt[1].is_finite());
    let cone = compute_player_facing_cone([f64::NAN, f64::INFINITY], f64::NAN, f64::INFINITY, f64::NAN);
    assert!(cone.origin[0].is_finite() && cone.center_tip[1].is_finite());
    let mut vp = MapViewportState::new(None);
    assert!(vp.set_zoom(f64::NAN).is_finite());
    assert!(vp.set_target_zoom(f64::INFINITY).is_finite());
    assert!(vp.zoom_by(f64::NEG_INFINITY).is_finite());

    // Missions UTF-8 & bounds
    let bounds = MissionTextBounds {
        panel_width_px: f32::NAN,
        char_width_px: 0.0,
        max_lines: 3,
    };
    let wrapped = wrap_and_clamp_mission_text("Mission \u{00e9}\u{0301} \u{4e2d}\u{6587} \u{1f600} target", bounds);
    assert!(!wrapped.is_empty());
    let _ = truncate_mission_text_word_safe("\u{4e2d}\u{6587}\u{1f600}\u{00e9}", 3);
    let _ = truncate_mission_text_word_safe("\u{4e2d}\u{6587}\u{1f600}\u{00e9}", 0);
    let _ = wrap_mission_text_words("a\u{00e9}b\u{1f600}c", 0);

    // Skills Maya 30-skill layout math
    let skills = MayaSkillTreeState::new_maya_fallback(8);
    for off in [i32::MIN, -100, -1, 0, 1, 100, i32::MAX] {
        let pose = branch_tween_pose(off);
        assert!(pose.x.is_finite() && pose.y.is_finite() && pose.scale_x.is_finite() && pose.alpha.is_finite());
    }
    for b in 0..5 {
        assert!(branch_progress_frame(&skills, b) >= 1);
    }
    let card = build_phaselock_summary_card(&skills);
    assert!(card.duration_sec.is_finite() && card.cooldown_sec.is_finite());
    let _ = format_phaselock_preview_html(&skills);

    // Challenges Badass 14-stat formatting
    for raw in [i32::MIN, -10, -1, 0, 1, 15, i32::MAX] {
        let s = format_bonus_tenths(raw);
        assert!(s.ends_with('%'));
        for stat in BadassBonusStat::ALL {
            let formatted = format_stat_bonus_tenths(stat, raw);
            assert!(formatted.ends_with('%'));
        }
    }
    let tab = BadassRankTabView {
        badass_rank: u32::MAX,
        badass_tokens: u32::MAX,
        bonus_stats_enabled: true,
        stat_bonuses: vec![BadassStatBonusView {
            stat_name: "<script>\u{00e9}\u{1f600}".to_string(),
            bonus_percent_tenths: i32::MIN,
        }],
        challenges_completed: 0,
        challenges_total: 1,
        challenges: vec![ChallengeRowView {
            title: "Ch \u{4e2d}".to_string(),
            category: "Cat".to_string(),
            description: "Desc \u{00e9}".to_string(),
            current_tier: 1,
            max_tiers: 5,
            progress: u32::MAX,
            goal: 0,
            reward_points: 5,
            completed: false,
        }],
    };
    let html = format_badass_bonus_stats_html(&tab);
    assert!(html.contains("&lt;script&gt;"));
    assert!(challenge_progress_percent(&tab.challenges[0]) <= 100);

    // Vendor pricing, IOTD timer & buyback cap
    assert_eq!(format_cash_with_commas(u32::MAX), "$99,999,999");
    let neg_row = sample_vendor_row("Gun \u{00e9}", i32::MIN);
    assert_eq!(format_vendor_price(&neg_row), "$0");
    assert!(VendorStockTier::buy_price_from_monetary_value(i32::MAX, 80) > 0);
    assert!(VendorStockTier::scale_stock_price(i32::MAX, 80) > 0);
    let mut iotd = VendorIotdCountdown::default();
    assert!(!iotd.tick(f32::NAN));
    assert!(!iotd.tick(f32::INFINITY));
    assert!(!iotd.tick(-5.0));
    assert!(iotd.remaining_secs().is_finite());
    assert_eq!(iotd.formatted_mm_ss().len(), 5);
    let mut ledger = VendorBuyBackLedger::new();
    for i in 0..(MAX_BUY_BACK_LEDGER_ENTRIES + 10) {
        ledger.record_sale(sample_vendor_row(&format!("Item {i}"), -10), None);
    }
    assert!(ledger.len() <= MAX_BUY_BACK_LEDGER_ENTRIES);

    // Fast Travel selection & UTF-8 prompt
    let mut ft = FastTravelMenuState::default();
    ft.selected = usize::MAX;
    assert!(ft.selected_location().is_none());
    let _ = ft.cycle_sort_mode();
    ft.locations.push(FastTravelLocationEntry {
        id: "loc_1".to_string(),
        display_name: "C\u{00f4}te \u{4e2d}\u{6587} \u{1f680}".to_string(),
        outpost_name: "Sanctuary".to_string(),
        category: "Borderlands 2".to_string(),
        is_current: false,
        is_waypoint: false,
        missions: Vec::new(),
    });
    ft.selected = 999;
    assert!(ft.selected_location().is_some());
    let _ = build_fast_travel_display_rows(&ft, true);
    let prompt_html = format_fast_travel_confirm_prompt_html(&FastTravelConfirmPrompt {
        location_index: 0,
        location_id: "loc_1".to_string(),
        display_name: "<B>Z\u{00e9}n</B>".to_string(),
        outpost_name: "Sanctuary".to_string(),
    });
    assert!(prompt_html.contains("&lt;B&gt;"));
}

#[test]
fn overlay_pure_cpu_renderers_handle_nan_and_tiny_viewports() {
    let mut bad_buff = HudBuffIconEntry::new(HudBuffSkillKind::Wreck, 0.5, 2, 5);
    bad_buff.remaining_frac_01 = f32::NAN;
    let buff_rects = rects_skill_buff_strip(640, 360, &[bad_buff]);
    assert!(buff_rects.iter().all(|r| r.x0.is_finite() && r.x1.is_finite() && r.y0.is_finite() && r.y1.is_finite()));

    let mut pulse = XpBarGainPulse::new();
    pulse.trigger_gain(f32::NAN, f32::INFINITY, 250, true, 9);
    pulse.step(f32::NAN);
    let xp_rects = rects_xp_bar_gain_pulse(640, 360, &pulse);
    assert!(xp_rects.iter().all(|r| r.x0.is_finite() && r.y0.is_finite()));

    let mut queue = MilestoneBannerQueue::new();
    queue.enqueue(MilestoneBannerEntry::new(
        MilestoneBannerKind::LevelUp,
        "LEVEL UP \u{1f389}",
        "SKILL POINT",
    ));
    queue.step(0.5);
    // Tiny viewport widths 16..=20 previously yielded negative banner_w (`w - 20.0 < 0`).
    for (w, h) in [(0, 0), (16, 16), (18, 18), (20, 20), (320, 180)] {
        let rects = rects_milestone_banner(w, h, &queue);
        assert!(rects.iter().all(|r| {
            r.x0.is_finite() && r.y0.is_finite() && r.x1 >= r.x0 && r.y1 >= r.y0
        }));
    }

    let marker = WorldMissionMarker {
        kind: WorldMissionMarkerKind::ActiveObjective,
        world_pos: [f32::NAN, 0.0, 0.0],
        distance_uu: 100.0,
        bob_phase_sec: f32::NAN,
        label: Some("Obj \u{00e9}\u{1f600}".to_string()),
    };
    assert!(project_world_mission_marker(1280, 720, &Mat4::IDENTITY, &marker).is_none());

    let mut rgba = vec![0u8; 32 * 32 * 4];
    let rects = rects_milestone_banner(32, 32, &queue);
    paint(&mut rgba, 32, 32, &rects);
}
