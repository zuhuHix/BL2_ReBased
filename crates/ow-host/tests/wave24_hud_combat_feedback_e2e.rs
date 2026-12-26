//! Wave 24 #3 — First-Hour Combat HUD Juice E2E Suite:
//! - Directional incoming-damage arc ring (`DirectionalDamageArcState`, cap 8, `0.85 s` fadeout)
//! - Floating damage number styles, colors, badges, and scale-pop curves (`DamagePopupStyle`)
//! - Low-ammo / empty-mag reload flash / shield-break / shield-recharge / low-HP heartbeat alerts
//!   (`HudVitalsAlertState`)
//! - Non-overlapping FIFO milestone banner queue (`MilestoneBannerQueue`, cap 8)
//! - Overlay rect builders, `OverlayRenderer` push helpers, degenerate viewports, NaN/Inf/zero-dt
//!   safety, and `Send + Sync` bounds.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9);
//! all host HUD timings, thresholds, colors, curves, and layouts remain `UNVERIFIED` against
//! running `Borderlands2.exe`.

use std::collections::BTreeSet;
use std::f32::consts::PI;

use ow_host::hud_movie::combat_feedback::DirectionalDamageArcState;
use ow_host::hud_movie::{
    BANNER_MAX_DT_SEC, DAMAGE_ARC_HEALTH_TINT_SRGB, DAMAGE_ARC_LIFETIME_SEC, DAMAGE_ARC_MAX_DT_SEC,
    DAMAGE_ARC_SHIELD_TINT_SRGB, DAMAGE_POPUP_DEFAULT_LIFETIME_SEC, DamageArcEntry,
    DamagePopupStyle, FormattedDamagePopup, HudVitalsAlertState, LOW_AMMO_RATIO_THRESHOLD,
    LOW_HP_HEARTBEAT_THRESHOLD, LOW_HP_VIGNETTE_MAX_ALPHA, MAX_BANNERS, MAX_DAMAGE_ARCS,
    MilestoneBannerEntry, MilestoneBannerKind, MilestoneBannerQueue,
    SHIELD_BREAK_PULSE_DURATION_SEC, VITALS_ALERT_MAX_DT_SEC, wrap_bearing_rad,
};
use ow_host::overlay::{
    FloatingDamageCallout, MILESTONE_BANNER_MAX_RECTS, OverlayRenderer, Rect,
    VITALS_ALERTS_MAX_RECTS, rects_directional_damage_state, rects_milestone_banner,
    rects_vitals_alerts,
};

fn assert_send_sync<T: Send + Sync>() {}

fn assert_all_rects_valid(rects: &[Rect], w: u32, h: u32, context: &str) {
    let wf = w as f32;
    let hf = h as f32;
    for r in rects {
        assert!(
            r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite(),
            "{context}: non-finite rect {r:?}"
        );
        assert!(
            r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= wf && r.y1 <= hf,
            "{context}: rect out of {w}x{h} bounds: {r:?}"
        );
        assert!(
            r.x1 > r.x0 && r.y1 > r.y0,
            "{context}: degenerate rect {r:?}"
        );
    }
}

#[test]
fn wave24_public_types_are_send_and_sync() {
    assert_send_sync::<DamageArcEntry>();
    assert_send_sync::<DirectionalDamageArcState>();
    assert_send_sync::<DamagePopupStyle>();
    assert_send_sync::<FormattedDamagePopup>();
    assert_send_sync::<HudVitalsAlertState>();
    assert_send_sync::<MilestoneBannerKind>();
    assert_send_sync::<MilestoneBannerEntry>();
    assert_send_sync::<MilestoneBannerQueue>();
    assert_send_sync::<OverlayRenderer>();
}

#[test]
fn directional_damage_arc_ring_caps_at_8_wraps_bearing_tints_and_fades_over_085s() {
    assert_eq!(MAX_DAMAGE_ARCS, 8);
    assert!((DAMAGE_ARC_LIFETIME_SEC - 0.85).abs() < 1.0e-5);

    // Bearing wrapping strictly lands in [-PI, PI].
    assert!((wrap_bearing_rad(0.0) - 0.0).abs() < 1.0e-5);
    assert!((wrap_bearing_rad(3.0 * PI) - PI).abs() < 1.0e-4 || (wrap_bearing_rad(3.0 * PI) + PI).abs() < 1.0e-4);
    assert!((wrap_bearing_rad(-2.5 * PI) + 0.5 * PI).abs() < 1.0e-4);
    assert_eq!(wrap_bearing_rad(f32::NAN), 0.0);
    assert_eq!(wrap_bearing_rad(f32::INFINITY), 0.0);
    assert_eq!(wrap_bearing_rad(f32::NEG_INFINITY), 0.0);

    let mut state = DirectionalDamageArcState::new();
    assert!(state.is_empty());

    // Invalid inputs rejected cleanly.
    assert!(!state.push_hit(f32::NAN, false, 1.0));
    assert!(!state.push_hit(0.0, false, f32::INFINITY));
    assert!(!state.push_hit(0.0, true, 0.0));
    assert!(!state.push_hit(0.0, true, -0.5));
    assert!(!state.push_scaled_hit(0.0, false, f32::NAN, 100.0));
    assert!(!state.push_scaled_hit(0.0, false, 20.0, 0.0));
    assert!(state.is_empty());

    // Push 12 hits: ring retains only the 8 most recent entries (oldest 4 evicted).
    for i in 0..12_u32 {
        let bearing = (i as f32) * 0.9 - 1.5;
        let is_shield = i % 2 == 0;
        let intensity = if i == 11 { 0.45 } else { 1.0 };
        assert!(state.push_hit(bearing, is_shield, intensity));
    }
    assert_eq!(state.len(), MAX_DAMAGE_ARCS);
    for entry in state.iter() {
        assert!(entry.bearing_rad >= -PI && entry.bearing_rad <= PI);
        assert!(entry.bearing_rad.is_finite());
        let col = entry.color_srgb();
        if entry.is_shield_hit {
            assert_eq!(&col[..3], &DAMAGE_ARC_SHIELD_TINT_SRGB[..3]);
        } else {
            assert_eq!(&col[..3], &DAMAGE_ARC_HEALTH_TINT_SRGB[..3]);
        }
    }

    // Intensity scaling: last hit (0.45) has lower initial alpha than previous full hit (1.0).
    let entries: Vec<DamageArcEntry> = state.iter().copied().collect();
    assert!(entries[7].alpha() < entries[6].alpha());
    assert!((entries[7].alpha() - 0.45).abs() < 1.0e-5);

    // Overlay conversion produces matching rects inside viewport bounds.
    let rects = rects_directional_damage_state(1280, 720, &state);
    assert!(!rects.is_empty());
    assert_all_rects_valid(&rects, 1280, 720, "directional damage ring");

    // NaN / negative / zero dt do not change state.
    let snap = state.clone();
    state.step(0.0);
    state.step(-0.25);
    state.step(f32::NAN);
    state.step(f32::INFINITY);
    assert_eq!(state, snap);

    // Step halfway (~0.425 s): all 8 still alive with reduced alpha.
    state.step(0.425);
    assert_eq!(state.len(), MAX_DAMAGE_ARCS);
    for e in state.iter() {
        assert!(e.alpha() > 0.0 && e.alpha() < e.intensity);
    }

    // Single huge dt is clamped to DAMAGE_ARC_MAX_DT_SEC so arcs finish smoothly instead of NaN.
    state.step(999.0);
    assert!(state.is_empty(), "0.425 + 0.50 >= 0.85 expires all arcs");
    assert!(rects_directional_damage_state(1280, 720, &state).is_empty());
    assert!((DAMAGE_ARC_MAX_DT_SEC - 0.50).abs() < 1.0e-5);

    // Scaled hit helper clamps weak hits to a visible floor and strong hits to 1.0.
    assert!(state.push_scaled_hit(0.25, true, 1.0, 500.0));
    assert!(state.push_scaled_hit(-0.25, false, 9999.0, 100.0));
    let scaled: Vec<DamageArcEntry> = state.iter().copied().collect();
    assert!((scaled[0].intensity - 0.20).abs() < 1.0e-5);
    assert!((scaled[1].intensity - 1.0).abs() < 1.0e-5);
}

#[test]
fn damage_popup_styles_have_distinct_colors_badges_pop_curves_and_safe_formatting() {
    let mut colors = BTreeSet::new();
    let life = DAMAGE_POPUP_DEFAULT_LIFETIME_SEC;

    for style in DamagePopupStyle::ALL {
        let col = style.color_srgb();
        assert!(colors.insert(col), "duplicate color {col:?} for {style:?}");
        assert!(!style.label().is_empty());

        // Scale-pop rises sharply to peak, settles, then shrinks slightly on exit.
        let s_start = style.scale_at(0.0, life);
        let s_peak = style.scale_at(life * 0.10, life);
        let s_hold = style.scale_at(life * 0.50, life);
        let s_end = style.scale_at(life, life);
        assert!(s_peak > s_start, "{style:?}: expected pop-in rise");
        assert!(s_peak >= s_hold, "{style:?}: expected settle from peak");
        assert!(s_hold > s_end, "{style:?}: expected shrink near expiry");

        // Alpha holds then fades cleanly to 0 at lifetime.
        assert!((style.alpha_at(0.0, life) - 1.0).abs() < 1.0e-5);
        assert!((style.alpha_at(life * 0.5, life) - 1.0).abs() < 1.0e-5);
        let a_fade = style.alpha_at(life * 0.85, life);
        assert!(a_fade > 0.0 && a_fade < 1.0);
        assert_eq!(style.alpha_at(life, life), 0.0);

        // Non-finite / zero-lifetime safety.
        assert!(style.scale_at(f32::NAN, life).is_finite());
        assert!(style.scale_at(0.2, 0.0).is_finite());
        assert_eq!(style.alpha_at(f32::NAN, life), 0.0);
        assert_eq!(style.alpha_at(0.2, 0.0), 0.0);
        assert_eq!(style.alpha_at(-0.1, life), 0.0);

        // FloatingDamageView bridge preserves finite fields and callout mapping.
        let view = style.to_floating_damage_view([10.0, 20.0, 30.0], f32::NAN, false, -1.0);
        assert_eq!(view.amount, 0.0);
        assert_eq!(view.age_sec, 0.0);
        assert_eq!(view.color_srgb, col);
        assert_eq!(view.callout, style.to_overlay_callout());
    }

    // Specific iconic BL2 badges & callouts.
    assert_eq!(DamagePopupStyle::Critical.badge_text(), Some("CRITICAL!"));
    assert_eq!(DamagePopupStyle::Critical.to_overlay_callout(), FloatingDamageCallout::Critical);
    assert_eq!(DamagePopupStyle::Resist.badge_text(), Some("RESIST"));
    assert_eq!(DamagePopupStyle::Resist.to_overlay_callout(), FloatingDamageCallout::Resist);
    assert_eq!(DamagePopupStyle::Immune.badge_text(), Some("IMMUNE"));
    assert_eq!(DamagePopupStyle::Immune.to_overlay_callout(), FloatingDamageCallout::Blocked);
    assert_eq!(DamagePopupStyle::Fire.badge_text(), None);
    assert_eq!(DamagePopupStyle::Shock.badge_text(), None);
    assert_eq!(DamagePopupStyle::Corrosive.badge_text(), None);
    assert_eq!(DamagePopupStyle::Slag.badge_text(), None);
    assert_eq!(DamagePopupStyle::Explosive.badge_text(), None);
    assert_eq!(DamagePopupStyle::Normal.badge_text(), None);

    // Critical peaks significantly higher than Normal & Resist.
    assert!(DamagePopupStyle::Critical.peak_scale() > DamagePopupStyle::Normal.peak_scale());
    assert!(DamagePopupStyle::Normal.peak_scale() > DamagePopupStyle::Resist.peak_scale());

    // Formatting rules: rounded integers, IMMUNE text, no decimals, NaN/neg -> "0".
    assert_eq!(DamagePopupStyle::Normal.format_damage_number(123.6), "124");
    assert_eq!(DamagePopupStyle::Critical.format_damage_number(4821.2), "4821");
    assert_eq!(DamagePopupStyle::Immune.format_damage_number(500.0), "IMMUNE");
    assert_eq!(DamagePopupStyle::Fire.format_damage_number(f32::NAN), "0");
    assert_eq!(DamagePopupStyle::Shock.format_damage_number(-42.0), "0");

    let popup = DamagePopupStyle::Critical.format_popup(2499.9, life * 0.1, life);
    assert_eq!(popup.value_text, "2500");
    assert_eq!(popup.badge_text, Some("CRITICAL!"));
    assert!(popup.rise_px > 0.0 && popup.alpha > 0.99);
}

#[test]
fn vitals_alert_thresholds_shield_break_recharge_and_low_hp_heartbeat() {
    assert!((LOW_AMMO_RATIO_THRESHOLD - 0.25).abs() < 1.0e-5);
    assert!((LOW_HP_HEARTBEAT_THRESHOLD - 0.30).abs() < 1.0e-5);

    let mut alerts = HudVitalsAlertState::new();
    assert!(!alerts.any_active());
    assert!(rects_vitals_alerts(1280, 720, &alerts).is_empty());

    // Healthy state above every threshold produces no alerts.
    alerts.update_vitals(10, 20, 100.0, 100.0, false, 100.0, 100.0);
    assert!(!alerts.any_active());
    assert_eq!(alerts.reticle_prompt_text(), None);

    // Exactly 25% ammo triggers low-ammo pulse (not reload flash).
    alerts.update_vitals(5, 20, 100.0, 100.0, false, 100.0, 100.0);
    assert!(alerts.low_ammo_active);
    assert!(!alerts.reload_flash_active);
    assert_eq!(alerts.reticle_prompt_text(), Some("LOW AMMO"));
    assert!(alerts.low_ammo_pulse_alpha() >= 0.35);

    // Empty mag triggers reload flash taking priority over low-ammo prompt.
    alerts.update_vitals(0, 20, 100.0, 100.0, false, 100.0, 100.0);
    assert!(alerts.reload_flash_active);
    assert_eq!(alerts.reticle_prompt_text(), Some("RELOAD"));
    assert!(alerts.reload_flash_alpha() >= 0.25);

    // Crossing from positive shield to 0 triggers shield-break pulse.
    alerts.update_vitals(20, 20, 0.0, 100.0, false, 100.0, 100.0);
    assert!(alerts.shield_depleted);
    assert!((alerts.shield_break_pulse_alpha() - 1.0).abs() < 1.0e-5);

    // Recharging shimmer activates while recharging below full shield.
    alerts.update_vitals(20, 20, 35.0, 100.0, true, 100.0, 100.0);
    assert!(alerts.shield_recharging);
    assert!(alerts.shield_recharging_pulse_alpha() > 0.0);

    // Low HP (<= 30% alive) activates heartbeat vignette bounded by LOW_HP_VIGNETTE_MAX_ALPHA.
    alerts.update_vitals(20, 20, 100.0, 100.0, false, 30.0, 100.0);
    assert!(alerts.low_hp_active);
    let vig_30 = alerts.low_hp_vignette_alpha();
    assert!(vig_30 > 0.0 && vig_30 <= LOW_HP_VIGNETTE_MAX_ALPHA);

    alerts.update_vitals(20, 20, 100.0, 100.0, false, 5.0, 100.0);
    let vig_5 = alerts.low_hp_vignette_alpha();
    assert!(vig_5 > 0.0 && vig_5 <= LOW_HP_VIGNETTE_MAX_ALPHA);
    assert!(vig_5 > vig_30, "critical HP should escalate vignette intensity");

    // Step across several ticks and verify rects stay valid and bounded.
    alerts.update_vitals(0, 20, 0.0, 100.0, true, 12.0, 100.0);
    alerts.trigger_shield_break();
    let rects = rects_vitals_alerts(1280, 720, &alerts);
    assert!(!rects.is_empty());
    assert!(rects.len() <= VITALS_ALERTS_MAX_RECTS);
    assert_all_rects_valid(&rects, 1280, 720, "vitals alerts");

    // NaN / zero / negative dt safety and hitch clamp on shield-break decay.
    let before_sb = alerts.shield_break_pulse_sec;
    alerts.step(0.0);
    alerts.step(-1.0);
    alerts.step(f32::NAN);
    alerts.step(f32::INFINITY);
    assert!((alerts.shield_break_pulse_sec - before_sb).abs() < 1.0e-5);
    alerts.step(999.0);
    assert!(
        (before_sb - alerts.shield_break_pulse_sec - VITALS_ALERT_MAX_DT_SEC).abs() < 1.0e-4,
        "huge dt must clamp to VITALS_ALERT_MAX_DT_SEC"
    );
    alerts.step(SHIELD_BREAK_PULSE_DURATION_SEC);
    assert_eq!(alerts.shield_break_pulse_alpha(), 0.0);

    // Dead (0 HP) suppresses low-HP heartbeat; zero max_shield/mag_capacity stay safe.
    alerts.update_vitals(0, 0, f32::NAN, 0.0, true, 0.0, 100.0);
    assert!(!alerts.low_ammo_active);
    assert!(!alerts.reload_flash_active);
    assert!(!alerts.shield_depleted);
    assert!(!alerts.shield_recharging);
    assert!(!alerts.low_hp_active);
}

#[test]
fn milestone_banner_queue_is_strictly_fifo_non_overlapping_and_capped_at_8() {
    assert_eq!(MAX_BANNERS, 8);
    let mut queue = MilestoneBannerQueue::new();
    assert!(queue.is_empty());
    assert!(rects_milestone_banner(1280, 720, &queue).is_empty());

    // Simultaneous boss-kill milestones enqueue in exact FIFO order without overwriting active.
    assert!(queue.enqueue_level_up(10, true));
    assert!(queue.enqueue_badass_rank_up(42));
    assert!(queue.enqueue_area_discovered("SYNTH RIDGE|BAD;CHAR"));
    assert!(queue.enqueue_challenge_completed("SHIELD BREAKER", 3));
    assert!(queue.enqueue(MilestoneBannerEntry::new(MilestoneBannerKind::LevelUp, "BONUS 5", "").with_duration(1.0)));
    assert!(queue.enqueue(MilestoneBannerEntry::new(MilestoneBannerKind::BadassRankUp, "BONUS 6", "").with_duration(1.0)));
    assert!(queue.enqueue(MilestoneBannerEntry::new(MilestoneBannerKind::AreaDiscovered, "BONUS 7", "").with_duration(1.0)));
    assert!(queue.enqueue(MilestoneBannerEntry::new(MilestoneBannerKind::ChallengeCompleted, "BONUS 8", "").with_duration(1.0)));
    assert_eq!(queue.total_len(), MAX_BANNERS);
    assert_eq!(queue.pending_len(), MAX_BANNERS - 1);

    // 9th simultaneous milestone is rejected cleanly without mutating active or pending entries.
    assert!(!queue.enqueue_level_up(99, true));
    assert_eq!(queue.total_len(), MAX_BANNERS);
    assert_eq!(queue.active().map(|b| b.title.as_str()), Some("LEVEL 10"));

    // Mid-display alpha is 1.0 and emits valid rects strictly within cap.
    queue.step(0.0);
    queue.step(-1.0);
    queue.step(f32::NAN);
    queue.step(f32::INFINITY);
    assert_eq!(queue.active().map(|b| b.elapsed_sec), Some(0.0));

    queue.step(0.5);
    let active = queue.active().expect("level-up banner must stay active");
    assert_eq!(active.kind, MilestoneBannerKind::LevelUp);
    assert!((active.alpha() - 1.0).abs() < 1.0e-5);
    let rects = rects_milestone_banner(1280, 720, &queue);
    assert!(!rects.is_empty());
    assert!(rects.len() <= MILESTONE_BANNER_MAX_RECTS);
    assert_all_rects_valid(&rects, 1280, 720, "milestone banner");

    // Advance past LevelUp duration (3.0 s) using clamped steps; BadassRankUp promotes next.
    for _ in 0..6 {
        queue.step(BANNER_MAX_DT_SEC);
    }
    assert_eq!(queue.active().map(|b| b.kind), Some(MilestoneBannerKind::BadassRankUp));
    assert_eq!(queue.active().map(|b| b.title.as_str()), Some("RANK 42"));
    assert_eq!(queue.total_len(), 7);

    // Skip to AreaDiscovered and confirm control delimiters were sanitized cleanly.
    queue.skip_active();
    assert_eq!(queue.active().map(|b| b.kind), Some(MilestoneBannerKind::AreaDiscovered));
    assert_eq!(queue.active().map(|b| b.title.as_str()), Some("SYNTH RIDGE BAD CHAR"));

    // Skip to ChallengeCompleted.
    queue.skip_active();
    assert_eq!(queue.active().map(|b| b.kind), Some(MilestoneBannerKind::ChallengeCompleted));
    assert_eq!(queue.active().map(|b| b.title.as_str()), Some("SHIELD BREAKER"));

    // Invalid custom duration safely falls back to default.
    let bad = MilestoneBannerEntry::new(MilestoneBannerKind::LevelUp, "SAFE", "").with_duration(f32::NAN);
    assert!(bad.duration_sec.is_finite() && bad.duration_sec > 0.0);

    queue.clear();
    assert!(queue.is_empty());
    assert_eq!(queue.total_len(), 0);
}

#[test]
fn degenerate_viewports_and_overlay_renderer_prefix_preservation() {
    let mut arcs = DirectionalDamageArcState::new();
    arcs.push_hit(0.6, true, 0.9);
    arcs.push_hit(-1.8, false, 0.7);

    let mut alerts = HudVitalsAlertState::new();
    alerts.update_vitals(0, 12, 0.0, 100.0, true, 15.0, 100.0);
    alerts.trigger_shield_break();

    let mut queue = MilestoneBannerQueue::new();
    queue.enqueue_level_up(12, true);
    queue.step(0.6);

    for vp in [(0, 0), (0, 720), (1280, 0), (2, 2), (7, 7)] {
        assert!(rects_vitals_alerts(vp.0, vp.1, &alerts).is_empty());
        assert!(rects_milestone_banner(vp.0, vp.1, &queue).is_empty());
    }
    assert!(rects_directional_damage_state(0, 720, &arcs).is_empty());
    assert!(rects_directional_damage_state(1280, 0, &arcs).is_empty());

    let prefix = Rect::new(2.0, 2.0, 10.0, 10.0, [255, 255, 255, 255]);
    let mut renderer = OverlayRenderer::with_capacity(512);
    renderer.push_rect(prefix);
    renderer.push_directional_damage_state((1280, 720), &arcs);
    renderer.push_vitals_alerts((1280, 720), &alerts);
    renderer.push_milestone_banner((1280, 720), &queue);

    let mut expected = vec![prefix];
    expected.extend(rects_directional_damage_state(1280, 720, &arcs));
    expected.extend(rects_vitals_alerts(1280, 720, &alerts));
    expected.extend(rects_milestone_banner(1280, 720, &queue));
    assert_eq!(renderer.rects(), expected.as_slice());
}
