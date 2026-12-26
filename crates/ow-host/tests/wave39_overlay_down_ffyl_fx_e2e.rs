//! Wave 39 E2E synthetic CI verification for `ow-host` HUD overlay multi-resolution scaling,
//! minimap POIs / edge-arrows / elevation carets, hitmarker & directional damage arcs, elemental
//! screen-edge affliction FX, Maya Phaselock radial edge pulse, crosshair bloom, and
//! FFYL / Second-Wind / New-U respawn / elemental FX state hardening.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic data only (AGENTS.md rule 9); zero
//! `wgpu`, zero game files, zero raw trig (rule N3), zero N6 float formatters. Host visual
//! layouts and timing curves remain **UNVERIFIED** against running `Borderlands2.exe`.

use ow_core::units::Rotator;
use ow_host::down::{
    COMBAT_ELEMENT_MAX_ALPHA, CombatScreenFeedbackState, DownPhase, ElementalScreenFxState,
    FfylDiminishingReturns, HOST_PLAY_SECOND_WIND_INVULN_SEC, HostDownState, HostPlayDownConfig,
    HostPlayDownRuntime, MAX_DOWN_TIMING_SEC, PHASELOCK_ACTIVATION_FLOOR, PhaselockEdgePulseState,
    RespawnExitPoint, RespawnSpeedMode, RespawnStage, SECOND_WIND_HEALTH_FRACTION,
    ScreenFeedbackElement, SecondWindRecoveryPulse, compute_new_u_fee,
    compute_new_u_fee_floored_i64, compute_new_u_fee_floored_u32, compute_respawn_ammo_refill,
};
use ow_host::frame::{Mat4, perspective_reverse_z_infinite, view_matrix};
use ow_host::overlay::{
    DirectionalDamageArc, HitmarkerKind, HitmarkerOverlayState, MAX_ELEMENTAL_SCREEN_FX_RECTS,
    MAX_HITMARKER_RECTS, MinimapBlip, MinimapBlipKind, MinimapOverlayState, OverlayRect, Rect,
    rect_overlaps_center_keepout, rects_directional_damage, rects_down_state_overlay,
    rects_elemental_screen_fx, rects_first_person, rects_hitmarker, rects_hitmarker_with_kind,
    rects_minimap, screen_edge_fx_keepout_rect,
};
use ow_host::sim::HudSnapshot;

const VIEWPORTS: [(u32, u32); 6] = [
    (1280, 720),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
    (3440, 1440),
    (5120, 1440),
];

const DEGENERATE_VIEWPORTS: [(u32, u32); 4] = [(0, 0), (0, 720), (1280, 0), (1, 1)];

fn synth_vp(width: u32, height: u32) -> Mat4 {
    let aspect = if width > 0 && height > 0 {
        (width as f32) / (height as f32)
    } else {
        16.0 / 9.0
    };
    let Some(proj) = perspective_reverse_z_infinite(43.0, aspect, 10.0) else {
        return Mat4::IDENTITY;
    };
    let Some(view) = view_matrix([0.0; 3], Rotator::default()) else {
        return proj;
    };
    proj.mul(&view)
}

fn assert_rects_valid(rects: &[OverlayRect], width: u32, height: u32, label: &str) {
    let w = width as f32;
    let h = height as f32;
    for (i, r) in rects.iter().enumerate() {
        assert!(
            r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite(),
            "{label}: rect[{i}] non-finite at {width}x{height}: {r:?}"
        );
        assert!(
            r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= w && r.y1 <= h,
            "{label}: rect[{i}] out of bounds at {width}x{height}: {r:?}"
        );
        assert!(
            r.x1 > r.x0 && r.y1 > r.y0,
            "{label}: rect[{i}] degenerate area at {width}x{height}: {r:?}"
        );
    }
}

fn bbox_of(rects: &[Rect]) -> Option<(f32, f32, f32, f32)> {
    let first = rects.first()?;
    let mut x0 = first.x0;
    let mut y0 = first.y0;
    let mut x1 = first.x1;
    let mut y1 = first.y1;
    for r in rects.iter().skip(1) {
        x0 = x0.min(r.x0);
        y0 = y0.min(r.y0);
        x1 = x1.max(r.x1);
        y1 = y1.max(r.y1);
    }
    Some((x0, y0, x1, y1))
}

fn boxes_overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1
}

fn synth_hud_critical() -> HudSnapshot {
    let mut hud = HudSnapshot::default();
    hud.health = Some(20.0);
    hud.max_health = Some(100.0);
    hud.shield = Some(50.0);
    hud.max_shield = Some(100.0);
    hud.down_phase = DownPhase::Alive;
    hud.target_prompt = None;
    hud
}

fn synth_minimap() -> MinimapOverlayState {
    let blips = vec![
        MinimapBlip { world_pos: [400.0, 0.0, 0.0], kind: MinimapBlipKind::Enemy, host_label: None },
        MinimapBlip { world_pos: [200.0, 200.0, 260.0], kind: MinimapBlipKind::Enemy, host_label: None },
        MinimapBlip { world_pos: [200.0, -200.0, -260.0], kind: MinimapBlipKind::FriendlyNpc, host_label: None },
        MinimapBlip { world_pos: [0.0, 350.0, 0.0], kind: MinimapBlipKind::Vendor, host_label: None },
        MinimapBlip { world_pos: [-350.0, 0.0, 0.0], kind: MinimapBlipKind::FastTravel, host_label: None },
        MinimapBlip { world_pos: [8000.0, 0.0, 250.0], kind: MinimapBlipKind::MissionObjective, host_label: None },
        MinimapBlip { world_pos: [0.0, 8000.0, -250.0], kind: MinimapBlipKind::MissionTurnIn, host_label: None },
        MinimapBlip { world_pos: [-8000.0, -8000.0, 0.0], kind: MinimapBlipKind::MissionAvailable, host_label: None },
        MinimapBlip { world_pos: [0.0, -8000.0, 0.0], kind: MinimapBlipKind::LevelTransition, host_label: None },
        MinimapBlip { world_pos: [150.0, -150.0, 0.0], kind: MinimapBlipKind::LootRare, host_label: None },
        MinimapBlip { world_pos: [-150.0, 150.0, 0.0], kind: MinimapBlipKind::LootLegendary, host_label: None },
        MinimapBlip { world_pos: [100.0, 100.0, 0.0], kind: MinimapBlipKind::TurretOrCompanion, host_label: None },
        MinimapBlip { world_pos: [500.0, -400.0, 220.0], kind: MinimapBlipKind::CatchARide, host_label: None },
        MinimapBlip { world_pos: [-450.0, 350.0, 0.0], kind: MinimapBlipKind::BountyBoard, host_label: None },
        MinimapBlip { world_pos: [-250.0, -450.0, 0.0], kind: MinimapBlipKind::QuickChange, host_label: None },
        MinimapBlip { world_pos: [f32::NAN, 0.0, 0.0], kind: MinimapBlipKind::Enemy, host_label: None },
        MinimapBlip { world_pos: [0.0, f32::INFINITY, 0.0], kind: MinimapBlipKind::Vendor, host_label: None },
    ];
    MinimapOverlayState {
        visible: true,
        player_pos: [0.0, 0.0, 0.0],
        player_yaw_rad: 0.35,
        radar_range_uu: 1800.0,
        area_label: "Synthetic".to_string(),
        blips,
    }
}

#[test]
fn multi_res_minimap_hitmarker_damage_arcs_and_down_banner_are_finite_and_non_overlapping() {
    let minimap = synth_minimap();
    let hm_states = [
        (HitmarkerKind::Normal, HitmarkerOverlayState { alpha: 1.0, is_crit: false, is_kill: false, element_rgb: None }),
        (HitmarkerKind::Crit, HitmarkerOverlayState { alpha: 0.9, is_crit: true, is_kill: true, element_rgb: Some([1.0, 0.35, 0.05]) }),
        (HitmarkerKind::Shield, HitmarkerOverlayState { alpha: 0.85, is_crit: false, is_kill: true, element_rgb: None }),
        (HitmarkerKind::Blocked, HitmarkerOverlayState { alpha: 0.8, is_crit: false, is_kill: true, element_rgb: None }),
    ];
    let arcs = [
        DirectionalDamageArc { relative_yaw_rad: 0.0, alpha: 1.0, is_shield_hit: false },
        DirectionalDamageArc { relative_yaw_rad: std::f32::consts::FRAC_PI_2, alpha: 0.8, is_shield_hit: true },
        DirectionalDamageArc { relative_yaw_rad: std::f32::consts::PI, alpha: 0.65, is_shield_hit: false },
        DirectionalDamageArc { relative_yaw_rad: -std::f32::consts::FRAC_PI_2, alpha: 0.9, is_shield_hit: true },
        DirectionalDamageArc { relative_yaw_rad: f32::NAN, alpha: 1.0, is_shield_hit: false },
        DirectionalDamageArc { relative_yaw_rad: 0.5, alpha: f32::INFINITY, is_shield_hit: true },
    ];

    for (w, h) in VIEWPORTS {
        let mm = rects_minimap(w, h, &minimap);
        assert!(!mm.is_empty(), "minimap should render at {w}x{h}");
        assert_rects_valid(&mm, w, h, "minimap");

        for (kind, state) in &hm_states {
            let hm = rects_hitmarker_with_kind(w, h, state, *kind);
            assert!(!hm.is_empty(), "hitmarker {kind:?} should render at {w}x{h}");
            assert!(hm.len() <= MAX_HITMARKER_RECTS, "hitmarker {kind:?} exceeded cap at {w}x{h}");
            assert_rects_valid(&hm, w, h, "hitmarker");
        }

        let da = rects_directional_damage(w, h, &arcs);
        assert!(!da.is_empty(), "damage arcs should render at {w}x{h}");
        assert_rects_valid(&da, w, h, "directional_damage");

        let ffyl = rects_down_state_overlay(w, h, DownPhase::Downed, Some(0.62), false);
        assert!(!ffyl.is_empty(), "FFYL banner should render at {w}x{h}");
        assert_rects_valid(&ffyl, w, h, "ffyl_banner");

        let sw = rects_down_state_overlay(w, h, DownPhase::Alive, None, true);
        assert!(!sw.is_empty(), "Second Wind banner should render at {w}x{h}");
        assert_rects_valid(&sw, w, h, "second_wind_banner");

        // Verify non-overlap between FFYL banner, minimap, and directional damage ring across 720p..4K & ultrawide.
        if let (Some(mm_box), Some(ffyl_box), Some(da_box)) = (bbox_of(&mm), bbox_of(&ffyl), bbox_of(&da)) {
            assert!(
                !boxes_overlap(mm_box, ffyl_box),
                "minimap {mm_box:?} overlaps FFYL banner {ffyl_box:?} at {w}x{h}"
            );
            assert!(
                !boxes_overlap(da_box, ffyl_box),
                "damage arcs {da_box:?} overlap FFYL banner {ffyl_box:?} at {w}x{h}"
            );
        }

        // Verify crit hitmarker stays strictly inside the directional damage ring radius.
        let crit_hm = rects_hitmarker_with_kind(w, h, &hm_states[1].1, HitmarkerKind::Crit);
        let cx = (w as f32) * 0.5;
        let cy = (h as f32) * 0.5;
        let max_hm_r = crit_hm
            .iter()
            .flat_map(|r| [(r.x0 - cx).abs(), (r.x1 - cx).abs(), (r.y0 - cy).abs(), (r.y1 - cy).abs()])
            .fold(0.0_f32, f32::max);
        let top_arc_min_dist = da
            .iter()
            .filter(|r| (r.x0 + r.x1) * 0.5 > cx - 20.0 && (r.x0 + r.x1) * 0.5 < cx + 20.0 && r.y1 < cy)
            .map(|r| cy - r.y1)
            .fold(f32::INFINITY, f32::min);
        assert!(
            max_hm_r < top_arc_min_dist,
            "crit hitmarker radius {max_hm_r} collided with damage ring inner gap {top_arc_min_dist} at {w}x{h}"
        );
    }

    // Degenerate viewports must never panic or emit invalid rects.
    for (w, h) in DEGENERATE_VIEWPORTS {
        assert_rects_valid(&rects_minimap(w, h, &minimap), w, h, "minimap_degen");
        assert_rects_valid(&rects_hitmarker(w, h, &hm_states[0].1), w, h, "hitmarker_degen");
        assert_rects_valid(&rects_directional_damage(w, h, &arcs), w, h, "arcs_degen");
        assert_rects_valid(&rects_down_state_overlay(w, h, DownPhase::Downed, Some(f32::NAN), false), w, h, "ffyl_degen");
        if w == 0 || h == 0 {
            assert!(rects_minimap(w, h, &minimap).is_empty());
            assert!(rects_hitmarker(w, h, &hm_states[0].1).is_empty());
            assert!(rects_directional_damage(w, h, &arcs).is_empty());
            assert!(rects_down_state_overlay(w, h, DownPhase::Downed, Some(0.5), false).is_empty());
        }
    }

    // Non-finite minimap player state or zero range must safely omit projection / return empty.
    let mut bad_mm = minimap.clone();
    bad_mm.player_pos[0] = f32::NAN;
    assert!(rects_minimap(1280, 720, &bad_mm).is_empty());
    bad_mm.player_pos = [0.0, 0.0, 0.0];
    bad_mm.radar_range_uu = 0.0;
    assert_rects_valid(&rects_minimap(1280, 720, &bad_mm), 1280, 720, "minimap_zero_range");
}

#[test]
fn elemental_screen_fx_and_phaselock_pulse_keep_center_clear_across_all_viewports() {
    let active_all = ElementalScreenFxState::inactive()
        .with_element(ScreenFeedbackElement::Fire, 0.95, 0.9)
        .with_element(ScreenFeedbackElement::Shock, 0.85, 0.8)
        .with_element(ScreenFeedbackElement::Corrosive, 0.9, 0.85)
        .with_element(ScreenFeedbackElement::Slag, 0.8, 0.75)
        .with_phaselock(1.0, 0.2, 0.37)
        .with_time_sec(12.34);

    assert!(rects_elemental_screen_fx(1280, 720, &ElementalScreenFxState::inactive()).is_empty());
    for (w, h) in [(0, 0), (1, 1), (7, 7), (7, 720), (1280, 7)] {
        assert!(rects_elemental_screen_fx(w, h, &active_all).is_empty());
    }

    for (w, h) in VIEWPORTS {
        let fx = rects_elemental_screen_fx(w, h, &active_all);
        assert!(!fx.is_empty(), "elemental + phaselock FX must render at {w}x{h}");
        assert!(
            fx.len() <= MAX_ELEMENTAL_SCREEN_FX_RECTS,
            "FX rect count {} exceeded cap {MAX_ELEMENTAL_SCREEN_FX_RECTS} at {w}x{h}",
            fx.len()
        );
        assert_rects_valid(&fx, w, h, "elemental_fx");

        let (kx0, ky0, kx1, ky1) = screen_edge_fx_keepout_rect(w, h);
        assert!(kx0 < kx1 && ky0 < ky1);
        for (i, r) in fx.iter().enumerate() {
            assert!(
                !rect_overlaps_center_keepout(r, w, h),
                "FX rect[{i}] {r:?} intruded center keepout ({kx0},{ky0})-({kx1},{ky1}) at {w}x{h}"
            );
        }
    }

    // Extreme time & non-finite inputs sanitize safely without panicking.
    let hostile = ElementalScreenFxState::inactive()
        .with_element(ScreenFeedbackElement::Fire, f32::INFINITY, f32::NAN)
        .with_element(ScreenFeedbackElement::Shock, f32::NAN, f32::INFINITY)
        .with_phaselock(f32::INFINITY, f32::NAN, f32::INFINITY)
        .with_time_sec(f32::NAN);
    assert!(rects_elemental_screen_fx(1920, 1080, &hostile).is_empty());
}

#[test]
fn first_person_fallback_hud_clamps_across_standard_ultrawide_and_tiny_viewports() {
    let hud = synth_hud_critical();
    for (w, h) in VIEWPORTS.into_iter().chain(DEGENERATE_VIEWPORTS) {
        let out_3d = rects_first_person(w, h, None, Some(&hud), None, true, true, &synth_vp(w, h));
        assert_rects_valid(&out_3d, w, h, "fp_3d_viewmodel");
        let out_ph = rects_first_person(w, h, None, Some(&hud), None, false, true, &synth_vp(w, h));
        assert_rects_valid(&out_ph, w, h, "fp_placeholder");
        if w == 0 || h == 0 {
            assert!(out_3d.is_empty());
            assert!(out_ph.is_empty());
        } else {
            assert!(!out_3d.is_empty());
        }
    }
}

#[test]
fn down_state_ffyl_second_wind_new_u_respawn_and_nan_inf_fuzz() {
    // 1. HostDownState bleedout helpers must never yield Inf/NaN.
    for (total, elapsed) in [
        (f32::INFINITY, 0.0),
        (f32::NEG_INFINITY, 0.0),
        (f32::NAN, 1.0),
        (12.0, f32::NAN),
        (12.0, f32::INFINITY),
        (f32::MAX, -f32::MAX),
        (-5.0, 0.0),
        (0.0, 0.0),
    ] {
        let mut st = HostDownState::default();
        st.bleedout_total = total;
        st.bleedout_elapsed = elapsed;
        let rem = st.bleedout_remaining();
        let frac = st.bleedout_fraction();
        assert!(rem.is_finite() && rem >= 0.0, "non-finite rem {rem} for ({total}, {elapsed})");
        assert!(frac.is_finite() && (0.0..=1.0).contains(&frac), "bad frac {frac} for ({total}, {elapsed})");
    }

    // 2. FFYL diminishing returns (BL2 12/12/8 cadence + floor + upright recovery reset).
    let mut dr = FfylDiminishingReturns::bl2_classic();
    let d1 = dr.register_down();
    let d2 = dr.register_down();
    let d3 = dr.register_down();
    let d4 = dr.register_down();
    assert!((d1 - 12.0).abs() < 1e-4);
    assert!((d2 - 12.0).abs() < 1e-4);
    assert!((d3 - 8.0).abs() < 1e-4);
    assert!((d4 - 4.0).abs() < 1e-4);
    dr.tick_upright(f32::NAN);
    dr.tick_upright(f32::INFINITY);
    dr.tick_upright(-10.0);
    dr.tick_upright(30.0);
    assert_eq!(dr.consecutive_downs(), 0);
    assert!((dr.current_bleedout_duration_sec() - 12.0).abs() < 1e-4);

    // 3. Second Wind surge + invulnerability grace frame blocks lethal hits until expiry.
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::for_speed_mode(RespawnSpeedMode::FastWarp));
    rt.set_respawn_exit_points([
        RespawnExitPoint::new([100.0, 0.0, 0.0], Rotator::default()),
        RespawnExitPoint::new([200.0, 50.0, 0.0], Rotator::new(0, 16384, 0)),
    ]);
    rt.set_respawn_cash_before_fee(1000);

    let (mut sh, mut hp, max_sh, max_hp) = (50.0_f32, 100.0_f32, 50.0_f32, 100.0_f32);
    let down_ev = rt.apply_incoming_damage(200.0, &mut sh, &mut hp, max_hp);
    assert!(down_ev.entered_ffyl);
    assert_eq!(rt.phase(), DownPhase::Downed);

    let sw_ev = rt.apply_second_wind_recovery(&mut hp, max_hp, &mut sh, max_sh);
    assert!(sw_ev.second_wind.is_some());
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert!((hp - max_hp * SECOND_WIND_HEALTH_FRACTION).abs() < 1e-4);
    assert!((sh - max_sh).abs() < 1e-4);
    assert!(rt.is_second_wind_invulnerable());
    assert!((rt.second_wind_invuln_remaining_sec() - HOST_PLAY_SECOND_WIND_INVULN_SEC).abs() < 1e-4);

    // Follow-up lethal hit during invulnerability must be ignored.
    let blocked = rt.apply_incoming_damage(999.0, &mut sh, &mut hp, max_hp);
    assert!(!blocked.entered_ffyl);
    assert_eq!(rt.phase(), DownPhase::Alive);

    // SecondWindRecoveryPulse sanity under hostile dt.
    let mut pulse = SecondWindRecoveryPulse::new();
    pulse.trigger();
    pulse.tick(f32::NAN);
    pulse.tick(-1.0);
    assert!(pulse.is_invulnerable());
    assert!(pulse.pulse_intensity() > 0.0);
    pulse.tick(10.0);
    assert!(!pulse.is_invulnerable());
    assert_eq!(pulse.pulse_intensity(), 0.0);

    // 4. Advance past invulnerability, bleed out -> New-U respawn -> ReMaterializing bloom NOT suppressed.
    rt.step(HOST_PLAY_SECOND_WIND_INVULN_SEC + 0.05);
    assert!(!rt.is_second_wind_invulnerable());
    let down2 = rt.force_down(&mut hp);
    assert!(down2.entered_ffyl);
    // Fuzz hostile dt values while downed.
    rt.step(f32::NAN);
    rt.step(f32::INFINITY);
    rt.step(-5.0);
    assert_eq!(rt.phase(), DownPhase::Downed);

    // Step across Downed (12s) + BleedingOut (0.85s) + Respawning (0.65s) in one clean jump into ReMaterializing.
    let resp_ev = rt.step(12.0 + 0.85 + 0.65 + 0.05);
    assert!(resp_ev.bled_out);
    let Some(handoff) = resp_ev.respawn_handoff else {
        panic!("expected respawn handoff after FastWarp bleed-out");
    };
    // First respawn with 2 exit points selects index 1.
    assert_eq!(handoff.exit_point_index, 1);
    assert_eq!(handoff.respawn_fee, Some(i64::from(compute_new_u_fee(1000))));
    assert!(matches!(rt.respawn_stage(), RespawnStage::ReMaterializing { .. }));
    assert!(!rt.is_second_wind_invulnerable());
    assert_eq!(rt.second_wind_flash_sec(), 0.0);
    let pp = rt.down_post_process_params(0.1);
    assert!(pp.rerez_flash_alpha > 0.0 && pp.rerez_flash_alpha.is_finite());

    // Fee helper overflow guards.
    assert_eq!(compute_new_u_fee(0), 0);
    assert!(compute_new_u_fee(u32::MAX) < u32::MAX);
    assert!(compute_new_u_fee_floored_u32(u32::MAX) < u32::MAX);
    assert_eq!(compute_new_u_fee_floored_i64(-100), 0);
    assert_eq!(compute_new_u_fee_floored_i64(i64::MIN), 0);
    assert!(compute_new_u_fee_floored_i64(i64::MAX) > 0);
    assert_eq!(compute_respawn_ammo_refill(10, 100), 42);
    assert_eq!(compute_respawn_ammo_refill(95, 100), 100);
    assert_eq!(compute_respawn_ammo_refill(120, 100), 120);

    // 5. Elemental affliction & Phaselock channel decay under NaN/Inf/negative/huge dt.
    let mut fb = CombatScreenFeedbackState::new();
    for elem in ScreenFeedbackElement::ALL {
        fb.notify_elemental_affliction(elem, 99.0, Some(f32::INFINITY));
    }
    let (v0, fx0) = fb.step_with_phaselock(0.016, 0.4, 0.5, false, true, Some(0.8));
    assert!(v0.element_vignette_alpha <= COMBAT_ELEMENT_MAX_ALPHA);
    assert!(fx0.phaselock.intensity >= PHASELOCK_ACTIVATION_FLOOR);
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -3.0, 0.0] {
        let (vb, fxb) = fb.step_with_phaselock(bad_dt, f32::NAN, f32::INFINITY, false, true, Some(f32::NAN));
        assert!(vb.element_vignette_alpha.is_finite() && vb.element_vignette_alpha <= COMBAT_ELEMENT_MAX_ALPHA);
        assert!(fxb.time_sec.is_finite() && fxb.phaselock.intensity.is_finite());
    }
    let (_vh, fxh) = fb.step_with_phaselock(f32::MAX.min(MAX_DOWN_TIMING_SEC * 10.0), 1.0, 1.0, false, false, None);
    assert!(!fxh.is_active());
    assert_eq!(fxh.phaselock, PhaselockEdgePulseState::inactive());
    for elem in ScreenFeedbackElement::ALL {
        assert_eq!(fxh.channel(elem).intensity, 0.0);
    }
}
