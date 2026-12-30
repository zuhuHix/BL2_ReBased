//! End-to-end synthetic verification for Wave 9B #5:
//! Animated Elemental Affliction Screen-Edge FX (`Fire`, `Shock`, `Corrosive`, `Slag`)
//! and Maya Phaselock Siren Radial Edge Pulse across `ow_host::down` and `ow_host::overlay`.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Status: all procedural screen-edge aesthetics, palettes, timing curves, and keepout dimensions
//! exercised here remain **UNVERIFIED** against running `Borderlands2.exe` (`AGENTS.md` Rules 4 & 7).
//! Synthetic fixtures only (`AGENTS.md` Rule 9).

use ow_host::down::{
    CombatScreenFeedbackState, DownPhase, ElementalAfflictionChannel, ElementalScreenFxState,
    HostPlayDownConfig, HostPlayDownRuntime, PHASELOCK_ACTIVATION_FLOOR, PHASELOCK_PULSE_DECAY_SEC,
    PHASELOCK_PULSE_HZ, PhaselockEdgePulseState, ScreenFeedbackElement,
};
use ow_host::overlay::{
    MAX_ELEMENTAL_SCREEN_FX_RECTS, OverlayRenderer, Rect, SCREEN_EDGE_FX_CENTER_KEEPOUT_FRAC,
    paint, rect_overlaps_center_keepout, rects_elemental_screen_fx, screen_edge_fx_keepout_rect,
};

fn assert_screen_fx_invariants(label: &str, width: u32, height: u32, rects: &[Rect]) {
    assert!(
        rects.len() <= MAX_ELEMENTAL_SCREEN_FX_RECTS,
        "{label} ({width}x{height}) exceeded MAX_ELEMENTAL_SCREEN_FX_RECTS: {} > {}",
        rects.len(),
        MAX_ELEMENTAL_SCREEN_FX_RECTS
    );
    let w = width as f32;
    let h = height as f32;
    let keepout_margin = (1.0 - SCREEN_EDGE_FX_CENTER_KEEPOUT_FRAC) * 0.5;
    let kx0 = w * keepout_margin;
    let kx1 = w * (1.0 - keepout_margin);
    let ky0 = h * keepout_margin;
    let ky1 = h * (1.0 - keepout_margin);
    assert_eq!(screen_edge_fx_keepout_rect(width, height), (kx0, ky0, kx1, ky1));

    for (i, r) in rects.iter().enumerate() {
        assert!(
            r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite(),
            "{label} ({width}x{height}) rect {i} non-finite: {r:?}"
        );
        assert!(
            r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= w && r.y1 <= h,
            "{label} ({width}x{height}) rect {i} out of bounds: {r:?}"
        );
        assert!(
            r.x1 > r.x0 && r.y1 > r.y0,
            "{label} ({width}x{height}) rect {i} degenerate area: {r:?}"
        );
        assert!(
            r.srgb[3] > 0,
            "{label} ({width}x{height}) rect {i} zero alpha: {r:?}"
        );
        assert!(
            !rect_overlaps_center_keepout(r, width, height),
            "{label} ({width}x{height}) rect {i} overlapped center 55%x55% keepout: {r:?}"
        );
        assert!(
            !(r.x0 < kx1 && r.x1 > kx0 && r.y0 < ky1 && r.y1 > ky0),
            "{label} ({width}x{height}) rect {i} intruded into [{kx0:?}..{kx1:?}]x[{ky0:?}..{ky1:?}]: {r:?}"
        );
    }
}

fn average_rgb(rects: &[Rect]) -> [f64; 3] {
    assert!(!rects.is_empty(), "average_rgb requires non-empty rect slice");
    let mut sum = [0.0_f64; 3];
    for r in rects {
        sum[0] += f64::from(r.srgb[0]);
        sum[1] += f64::from(r.srgb[1]);
        sum[2] += f64::from(r.srgb[2]);
    }
    let n = rects.len() as f64;
    [sum[0] / n, sum[1] / n, sum[2] / n]
}

#[test]
fn wave9_all_four_elements_and_phaselock_emit_distinct_perimeter_fx_and_clear_center() {
    let (w, h) = (1280u32, 720u32);
    let t = 0.37_f32;

    let fire_state = ElementalScreenFxState::inactive()
        .with_element(ScreenFeedbackElement::Fire, 0.90, 0.85)
        .with_time_sec(t);
    let shock_state = ElementalScreenFxState::inactive()
        .with_element(ScreenFeedbackElement::Shock, 0.90, 0.85)
        .with_time_sec(t);
    let corr_state = ElementalScreenFxState::inactive()
        .with_element(ScreenFeedbackElement::Corrosive, 0.90, 0.85)
        .with_time_sec(t);
    let slag_state = ElementalScreenFxState::inactive()
        .with_element(ScreenFeedbackElement::Slag, 0.90, 0.85)
        .with_time_sec(t);
    let phaselock_state = ElementalScreenFxState::inactive()
        .with_phaselock(0.95, 0.75, 0.25)
        .with_time_sec(t);

    let fire_rects = rects_elemental_screen_fx(w, h, &fire_state);
    let shock_rects = rects_elemental_screen_fx(w, h, &shock_state);
    let corr_rects = rects_elemental_screen_fx(w, h, &corr_state);
    let slag_rects = rects_elemental_screen_fx(w, h, &slag_state);
    let pl_rects = rects_elemental_screen_fx(w, h, &phaselock_state);

    for (name, rs) in [
        ("Fire", &fire_rects),
        ("Shock", &shock_rects),
        ("Corrosive", &corr_rects),
        ("Slag", &slag_rects),
        ("Phaselock", &pl_rects),
    ] {
        assert!(!rs.is_empty(), "{name} must emit visible perimeter FX rects");
        assert_screen_fx_invariants(name, w, h, rs);
    }

    // Verify thematic colour signatures for each element and Maya's Phaselock Siren pulse.
    let fire_avg = average_rgb(&fire_rects);
    assert!(
        fire_avg[0] > fire_avg[1] && fire_avg[1] > fire_avg[2] && fire_avg[0] > 200.0,
        "Fire must be warm orange/gold (R > G > B), got {fire_avg:?}"
    );
    // Fire flame tongues must line the bottom & both side edges.
    assert!(fire_rects.iter().any(|r| r.y1 >= (h as f32) - 4.0));
    assert!(fire_rects.iter().any(|r| r.x0 <= 4.0));
    assert!(fire_rects.iter().any(|r| r.x1 >= (w as f32) - 4.0));

    let shock_avg = average_rgb(&shock_rects);
    assert!(
        shock_avg[2] > shock_avg[0] && shock_avg[1] > shock_avg[0] && shock_avg[2] > 200.0,
        "Shock must be electric cyan/blue (B, G > R), got {shock_avg:?}"
    );
    // Shock lightning must crackle near all four corners.
    assert!(shock_rects.iter().any(|r| r.x0 < 160.0 && r.y0 < 120.0));
    assert!(shock_rects.iter().any(|r| r.x1 > (w as f32) - 160.0 && r.y0 < 120.0));
    assert!(shock_rects.iter().any(|r| r.x0 < 160.0 && r.y1 > (h as f32) - 120.0));
    assert!(shock_rects.iter().any(|r| r.x1 > (w as f32) - 160.0 && r.y1 > (h as f32) - 120.0));

    let corr_avg = average_rgb(&corr_rects);
    assert!(
        corr_avg[1] > corr_avg[0] && corr_avg[1] > corr_avg[2] && corr_avg[1] > 170.0,
        "Corrosive must be toxic acid-green (G > R, B), got {corr_avg:?}"
    );

    let slag_avg = average_rgb(&slag_rects);
    assert!(
        slag_avg[2] > slag_avg[1] + 100.0 && slag_avg[0] > slag_avg[1] + 50.0,
        "Slag must be deep violet-purple (R, B >> G), got {slag_avg:?}"
    );

    let pl_avg = average_rgb(&pl_rects);
    assert!(
        pl_avg[0] > pl_avg[1] + 80.0 && pl_avg[2] > pl_avg[1] + 100.0 && pl_avg[0] > slag_avg[0] + 35.0,
        "Phaselock Siren pulse must be brighter magenta-violet than Slag: pl={pl_avg:?}, slag={slag_avg:?}"
    );
    // Phaselock shimmer must frame all 4 screen edges radially.
    assert!(pl_rects.iter().any(|r| r.y0 <= 4.0));
    assert!(pl_rects.iter().any(|r| r.y1 >= (h as f32) - 4.0));
    assert!(pl_rects.iter().any(|r| r.x0 <= 4.0));
    assert!(pl_rects.iter().any(|r| r.x1 >= (w as f32) - 4.0));

    // Combined worst-case stress: ALL 4 elements + Phaselock active simultaneously.
    let all_five = ElementalScreenFxState::inactive()
        .with_element(ScreenFeedbackElement::Fire, 1.0, 1.0)
        .with_element(ScreenFeedbackElement::Shock, 1.0, 1.0)
        .with_element(ScreenFeedbackElement::Corrosive, 1.0, 1.0)
        .with_element(ScreenFeedbackElement::Slag, 1.0, 1.0)
        .with_phaselock(1.0, 0.9, 0.25)
        .with_time_sec(t);
    let combined = rects_elemental_screen_fx(w, h, &all_five);
    assert!(combined.len() > fire_rects.len());
    assert_screen_fx_invariants("AllFiveCombined", w, h, &combined);

    // Pixel-level proof via `overlay::paint`: perimeter has drawn pixels while every single pixel
    // inside the centered 55% x 55% crosshair keepout stays completely untouched ([0, 0, 0, 0]).
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    paint(&mut rgba, w, h, &combined);

    let (kx0, ky0, kx1, ky1) = screen_edge_fx_keepout_rect(w, h);
    let x_start = kx0.ceil() as usize;
    let x_end = kx1.floor() as usize;
    let y_start = ky0.ceil() as usize;
    let y_end = ky1.floor() as usize;
    assert!(x_end > x_start && y_end > y_start);

    for y in y_start..y_end {
        for x in x_start..x_end {
            let idx = (y * (w as usize) + x) * 4;
            assert_eq!(
                &rgba[idx..idx + 4],
                &[0, 0, 0, 0],
                "center keepout pixel ({x}, {y}) was occluded!"
            );
        }
    }
    let painted_perimeter_pixels = rgba.chunks_exact(4).filter(|px| px[3] > 0).count();
    assert!(
        painted_perimeter_pixels > 5_000,
        "expected visible perimeter pixels painted around edges, got {painted_perimeter_pixels}"
    );
}

#[test]
fn wave9_deterministic_time_varying_motion_for_all_elements_and_phaselock() {
    let (w, h) = (1280u32, 720u32);
    let times = [0.0_f32, 0.13_f32, 0.41_f32];

    for elem in ScreenFeedbackElement::ALL {
        let frames: Vec<Vec<Rect>> = times
            .iter()
            .map(|&t| {
                let st = ElementalScreenFxState::inactive()
                    .with_element(elem, 0.85, 0.70)
                    .with_time_sec(t);
                let first = rects_elemental_screen_fx(w, h, &st);
                let second = rects_elemental_screen_fx(w, h, &st);
                assert_eq!(first, second, "{elem:?} must be bit-deterministic at t={t:?}");
                assert_screen_fx_invariants("MotionElement", w, h, &first);
                first
            })
            .collect();

        assert_ne!(
            frames[0], frames[1],
            "{elem:?} must animate deterministically between t=0.0 and t=0.13"
        );
        assert_ne!(
            frames[1], frames[2],
            "{elem:?} must animate deterministically between t=0.13 and t=0.41"
        );
    }

    // Maya Phaselock Siren radial pulse: step through an entire pulse period and verify smooth
    // deterministic oscillation and time-varying rect output.
    let mut fb = CombatScreenFeedbackState::new();
    let mut min_wave = f32::INFINITY;
    let mut max_wave = 0.0_f32;
    let mut prev_rects: Option<Vec<Rect>> = None;
    let mut motion_changes = 0u32;

    let steps = 40u32;
    let dt = (1.0 / PHASELOCK_PULSE_HZ) / 20.0;
    for step in 0..steps {
        let rem_frac = 1.0 - (step as f32 / steps as f32) * 0.85;
        let (_vig, fx) = fb.step_with_phaselock(dt, 0.95, 1.0, false, true, Some(rem_frac));
        assert!(fx.phaselock.active && fx.phaselock.is_active());
        assert!(fx.phaselock.intensity >= PHASELOCK_ACTIVATION_FLOOR);
        min_wave = min_wave.min(fx.phaselock.pulse_wave);
        max_wave = max_wave.max(fx.phaselock.pulse_wave);

        let rs = rects_elemental_screen_fx(w, h, &fx);
        assert!(!rs.is_empty());
        assert_screen_fx_invariants("PhaselockPulseStep", w, h, &rs);
        assert_eq!(rs, rects_elemental_screen_fx(w, h, &fx));
        if let Some(prev) = prev_rects.as_ref()
            && prev != &rs
        {
            motion_changes += 1;
        }
        prev_rects = Some(rs);
    }

    assert!(
        max_wave > 0.90 && min_wave < 0.10,
        "Phaselock pulse_wave must oscillate across a full rhythmic cycle: min={min_wave:?}, max={max_wave:?}"
    );
    assert!(
        motion_changes >= steps - 2,
        "Phaselock shimmer must visibly animate frame-to-frame, got {motion_changes}/{steps}"
    );
}

#[test]
fn wave9_clean_zero_rect_decay_ffyl_suppression_and_second_wind_reset() {
    let (w, h) = (1280u32, 720u32);

    // 1. Fresh neutral state produces exact 0 rects.
    let mut fb = CombatScreenFeedbackState::new();
    assert!(!fb.screen_fx_state().is_active());
    assert!(rects_elemental_screen_fx(w, h, &fb.screen_fx_state()).is_empty());

    // 2. Every single element decays monotonically to exact 0.0 and emits exact 0 rects at expiry.
    for elem in ScreenFeedbackElement::ALL {
        let mut elem_fb = CombatScreenFeedbackState::new();
        elem_fb.notify_player_hit(0.65, Some(elem));
        let mut prev_intensity = elem_fb.screen_fx_state().channel(elem).intensity;
        assert!(prev_intensity > 0.4);
        assert!(!rects_elemental_screen_fx(w, h, &elem_fb.screen_fx_state()).is_empty());

        let dur = elem.default_duration_sec();
        let mut elapsed = 0.0_f32;
        while elapsed < dur + 0.25 {
            let _ = elem_fb.step(0.10, 0.85, 0.60, false);
            elapsed += 0.10;
            let fx = elem_fb.screen_fx_state();
            let cur_i = fx.channel(elem).intensity;
            assert!(
                cur_i <= prev_intensity + 1e-6,
                "{elem:?} intensity must decay monotonically: prev={prev_intensity:?}, cur={cur_i:?}"
            );
            prev_intensity = cur_i;
            let rs = rects_elemental_screen_fx(w, h, &fx);
            assert_screen_fx_invariants("DecayTick", w, h, &rs);
            if elapsed < dur - 0.15 {
                assert!(!rs.is_empty(), "{elem:?} should remain visible at t={elapsed:?}");
            }
        }

        let done = elem_fb.screen_fx_state();
        assert!(!done.is_active(), "{elem:?} must be inactive after {dur:?} s");
        assert_eq!(done.channel(elem).intensity, 0.0);
        assert_eq!(done.channel(elem).remaining_frac, 0.0);
        assert_eq!(done.channel(elem).remaining_sec, 0.0);
        assert!(
            rects_elemental_screen_fx(w, h, &done).is_empty(),
            "{elem:?} must emit exact 0 rects after decay"
        );
    }

    // 3. Phaselock ramps to 1.0 while active and decays cleanly to exact 0 rects once deactivated.
    let (_v0, fx_on) = fb.step_with_phaselock(0.20, 1.0, 1.0, false, true, Some(0.8));
    assert!((fx_on.phaselock.intensity - 1.0).abs() < 1e-5);
    assert!(!rects_elemental_screen_fx(w, h, &fx_on).is_empty());

    let (_v1, fx_fading) = fb.step_with_phaselock(
        PHASELOCK_PULSE_DECAY_SEC * 0.5,
        1.0,
        1.0,
        false,
        false,
        None,
    );
    assert!(!fx_fading.phaselock.active);
    assert!(fx_fading.phaselock.intensity > 0.2 && fx_fading.phaselock.intensity < 0.8);
    assert!(!rects_elemental_screen_fx(w, h, &fx_fading).is_empty());

    let (_v2, fx_off) = fb.step_with_phaselock(
        PHASELOCK_PULSE_DECAY_SEC * 0.6,
        1.0,
        1.0,
        false,
        false,
        None,
    );
    assert!(!fx_off.phaselock.is_active());
    assert_eq!(fx_off.phaselock.intensity, 0.0);
    assert!(rects_elemental_screen_fx(w, h, &fx_off).is_empty());

    // 4. HostPlayDownRuntime integration: alive FX render cleanly, FFYL suppresses to 0 rects,
    //    and Second Wind keeps combat alerts cleanly reset to 0 rects.
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::combat_polish_ffyl_curve());
    rt.combat_feedback_mut()
        .notify_elemental_affliction(ScreenFeedbackElement::Corrosive, 0.9, Some(2.0));
    let (_v_alive, fx_alive) = rt.step_combat_feedback_with_phaselock(0.05, 0.8, 0.7, true, Some(0.9));
    assert!(fx_alive.is_active());
    assert_eq!(rt.elemental_screen_fx_state(), fx_alive);
    assert!(!rects_elemental_screen_fx(w, h, &fx_alive).is_empty());

    let mut hp = 100.0_f32;
    assert!(rt.force_down(&mut hp).entered_ffyl);
    assert_eq!(rt.phase(), DownPhase::Downed);
    assert!(!rt.elemental_screen_fx_state().is_active());
    assert!(rects_elemental_screen_fx(w, h, &rt.elemental_screen_fx_state()).is_empty());

    let (_v_down, fx_down) = rt.step_combat_feedback_with_phaselock(0.05, 0.0, 0.0, true, Some(0.5));
    assert!(!fx_down.is_active());
    assert!(rects_elemental_screen_fx(w, h, &fx_down).is_empty());

    // Second Wind recovers cleanly with 0 stale FX rects.
    assert!(rt.notify_enemy_killed().second_wind.is_some());
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert!(!rt.elemental_screen_fx_state().is_active());
    assert!(rects_elemental_screen_fx(w, h, &rt.elemental_screen_fx_state()).is_empty());
}

#[test]
fn wave9_viewport_edge_cases_4k_nan_and_overlay_renderer_safety() {
    let all_active = ElementalScreenFxState::inactive()
        .with_element(ScreenFeedbackElement::Fire, 1.0, 1.0)
        .with_element(ScreenFeedbackElement::Shock, 1.0, 1.0)
        .with_element(ScreenFeedbackElement::Corrosive, 1.0, 1.0)
        .with_element(ScreenFeedbackElement::Slag, 1.0, 1.0)
        .with_phaselock(1.0, 0.15, 0.62)
        .with_time_sec(1.23);

    // Zero and tiny degenerate viewports must never panic and must emit exact 0 rects.
    for (w, h) in [(0, 0), (0, 720), (1280, 0), (1, 1), (1, 720), (1280, 1), (7, 7)] {
        let rs = rects_elemental_screen_fx(w, h, &all_active);
        assert!(
            rs.is_empty(),
            "degenerate viewport ({w}x{h}) must emit 0 rects, got {}",
            rs.len()
        );
    }

    // Full resolution sweep including minimal drawable, extreme aspect ratios, 720p, 1080p, 1440p, and 4K (3840x2160).
    for (w, h) in [
        (8, 8),
        (8, 720),
        (1280, 8),
        (32, 32),
        (64, 64),
        (160, 90),
        (1280, 720),
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
    ] {
        let rs = rects_elemental_screen_fx(w, h, &all_active);
        assert!(
            !rs.is_empty(),
            "active screen FX must emit rects on {w}x{h}"
        );
        assert_screen_fx_invariants("ResolutionSweep", w, h, &rs);
    }

    // Poisoned NaN / Inf / negative / extreme descriptors must never panic or emit invalid rects.
    let poisoned_all_nan = ElementalScreenFxState {
        channels: [
            ElementalAfflictionChannel {
                element: ScreenFeedbackElement::Fire,
                intensity: f32::NAN,
                remaining_frac: f32::NAN,
                remaining_sec: f32::INFINITY,
            },
            ElementalAfflictionChannel {
                element: ScreenFeedbackElement::Shock,
                intensity: f32::NEG_INFINITY,
                remaining_frac: -5.0,
                remaining_sec: f32::NAN,
            },
            ElementalAfflictionChannel {
                element: ScreenFeedbackElement::Corrosive,
                intensity: -0.25,
                remaining_frac: f32::INFINITY,
                remaining_sec: -1.0,
            },
            ElementalAfflictionChannel {
                element: ScreenFeedbackElement::Slag,
                intensity: f32::INFINITY,
                remaining_frac: f32::NAN,
                remaining_sec: f32::NAN,
            },
        ],
        phaselock: PhaselockEdgePulseState {
            active: true,
            intensity: f32::NAN,
            pulse_wave: f32::INFINITY,
            remaining_frac: f32::NEG_INFINITY,
            phase_cycle: f32::NAN,
        },
        time_sec: f32::NAN,
    };
    assert!(
        rects_elemental_screen_fx(1280, 720, &poisoned_all_nan).is_empty(),
        "non-finite/negative intensities must sanitize to 0 rects"
    );
    assert!(
        rects_elemental_screen_fx(3840, 2160, &poisoned_all_nan).is_empty(),
        "non-finite/negative intensities on 4K must sanitize to 0 rects"
    );

    // Valid intensity paired with NaN time_sec / NaN pulse_wave / NaN phase_cycle / negative time.
    let poisoned_clock = ElementalScreenFxState {
        channels: [
            ElementalAfflictionChannel {
                element: ScreenFeedbackElement::Fire,
                intensity: 999.0,
                remaining_frac: f32::NAN,
                remaining_sec: f32::INFINITY,
            },
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Shock),
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Corrosive),
            ElementalAfflictionChannel::inactive(ScreenFeedbackElement::Slag),
        ],
        phaselock: PhaselockEdgePulseState {
            active: true,
            intensity: 50.0,
            pulse_wave: f32::NAN,
            remaining_frac: f32::NAN,
            phase_cycle: f32::INFINITY,
        },
        time_sec: f32::NAN,
    };
    let rs_poison_clock = rects_elemental_screen_fx(3840, 2160, &poisoned_clock);
    assert!(!rs_poison_clock.is_empty());
    assert_screen_fx_invariants("PoisonedClock4K", 3840, 2160, &rs_poison_clock);

    // Negative finite time_sec also works cleanly with zero panics.
    let neg_time = all_active.with_time_sec(-42.5);
    let rs_neg = rects_elemental_screen_fx(1280, 720, &neg_time);
    assert!(!rs_neg.is_empty());
    assert_screen_fx_invariants("NegativeTime", 1280, 720, &rs_neg);

    // CombatScreenFeedbackState handles NaN / Inf / huge dt spikes cleanly without poisoning.
    let mut fb = CombatScreenFeedbackState::new();
    fb.notify_elemental_affliction(ScreenFeedbackElement::Fire, f32::NAN, Some(f32::NAN));
    fb.notify_elemental_affliction(ScreenFeedbackElement::Shock, f32::INFINITY, Some(-2.0));
    fb.notify_elemental_affliction(ScreenFeedbackElement::Slag, 0.75, Some(f32::INFINITY));
    let (_v_bad, fx_bad) =
        fb.step_with_phaselock(f32::NAN, f32::NAN, f32::NEG_INFINITY, false, true, Some(f32::NAN));
    assert!(fx_bad.time_sec.is_finite());
    assert!(fx_bad.channel(ScreenFeedbackElement::Slag).is_active());
    assert!(!fx_bad.channel(ScreenFeedbackElement::Fire).is_active());
    assert!(!fx_bad.channel(ScreenFeedbackElement::Shock).is_active());
    let rs_bad = rects_elemental_screen_fx(1280, 720, &fx_bad);
    assert_screen_fx_invariants("FeedbackNaNStep", 1280, 720, &rs_bad);

    // Huge finite dt spike cleanly expires all timers to exact 0.0 without NaN or Inf.
    let (_v_huge, fx_huge) = fb.step_with_phaselock(f32::MAX, 1.0, 1.0, false, false, None);
    assert!(!fx_huge.is_active());
    assert!(fx_huge.time_sec.is_finite());
    assert!(rects_elemental_screen_fx(1280, 720, &fx_huge).is_empty());

    // OverlayRenderer integration matches direct helper and preserves existing prefix rects.
    let prefix = Rect::new(10.0, 10.0, 20.0, 20.0, [240, 240, 240, 255]);
    let mut renderer = OverlayRenderer::with_capacity(600);
    renderer.push_rect(prefix);
    renderer.push_elemental_screen_fx((1920, 1080), &all_active);
    let mut expected = vec![prefix];
    expected.extend(rects_elemental_screen_fx(1920, 1080, &all_active));
    assert_eq!(renderer.rects(), expected.as_slice());
}
