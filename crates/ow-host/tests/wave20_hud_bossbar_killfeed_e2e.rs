//! Wave 20 #3 — Dedicated Boss Health/Shield/Status Bar (Incl. Dual Boom & Bewm!),
//! Active Maya Kill-Skill Buff Icon Strip, Smooth XP Gain Delta Pulse & Scaleform
//! `_root.__ow_boss_bar` Bridge E2E Suite.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9);
//! all host HUD layouts, colors, segment counts, skull glyph, icon badges, and trail/pulse decay
//! curves remain `UNVERIFIED` against running `Borderlands2.exe`.

use ow_host::hud_movie::Bl2HudDriver;
use ow_host::overlay::{
    BOSS_BAR_MAX_DT_SEC, BOSS_HEALTH_BAR_MAX_RECTS, BOSS_SKULL_LEVEL_DELTA, BOSS_TRAIL_HOLD_SEC,
    BossAfflictionKind, BossHealthBarView, HUD_BUFF_STRIP_MAX_RECTS, HudBuffIconEntry,
    HudBuffSkillKind, MAX_BOSS_HEALTH_BARS, MAX_HUD_BUFF_ICONS, OverlayRenderer, Rect,
    XP_BAR_GAIN_PULSE_MAX_RECTS, XP_LEVEL_UP_FLASH_DURATION_SEC, XP_PULSE_DURATION_SEC,
    XpBarGainPulse, boss_bar_is_skull_danger, rects_boss_health_bars, rects_skill_buff_strip,
    rects_xp_bar_gain_pulse,
};
use ow_host::ui::RuffleMoviePlayer;
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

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

fn assert_send_sync<T: Send + Sync>() {}

fn build_minimal_swf() -> Result<Vec<u8>, String> {
    let header = Header {
        compression: Compression::None,
        version: 8,
        stage_size: Rectangle {
            x_min: Twips::from_pixels(0.0),
            x_max: Twips::from_pixels(1280.0),
            y_min: Twips::from_pixels(0.0),
            y_max: Twips::from_pixels(720.0),
        },
        frame_rate: Fixed8::from_f32(30.0),
        num_frames: 1,
    };
    let tags = [Tag::FileAttributes(FileAttributes::empty()), Tag::ShowFrame];
    let mut bytes = Vec::new();
    swf::write_swf(&header, &tags, &mut bytes).map_err(|e| format!("write_swf failed: {e}"))?;
    Ok(bytes)
}

#[test]
fn all_wave20_public_types_are_send_and_sync() {
    assert_send_sync::<BossAfflictionKind>();
    assert_send_sync::<BossHealthBarView>();
    assert_send_sync::<HudBuffSkillKind>();
    assert_send_sync::<HudBuffIconEntry>();
    assert_send_sync::<XpBarGainPulse>();
    assert_send_sync::<OverlayRenderer>();
}

#[test]
fn single_boss_bar_renders_shield_health_and_nameplate_in_top_center() {
    let boss = BossHealthBarView::new("SYNTH CAPTAIN", 6, 0.72, 0.45, true);
    let rects = rects_boss_health_bars(1280, 720, 6, &[boss]);
    assert!(!rects.is_empty());
    assert!(rects.len() <= BOSS_HEALTH_BAR_MAX_RECTS);
    assert_all_rects_valid(&rects, 1280, 720, "single boss bar");

    // Top-center region: every rect stays above vertical midpoint.
    assert!(rects.iter().all(|r| r.y1 < 200.0));
    // Contains segmented blue shield fill and crimson health fill.
    assert!(
        rects.iter().any(|r| r.srgb == [54, 176, 242, 255]),
        "expected blue shield bar fill"
    );
    assert!(
        rects.iter().any(|r| r.srgb == [214, 34, 42, 255]),
        "expected crimson health bar fill"
    );
    // No skull danger badge at equal level.
    assert!(
        !rects.iter().any(|r| r.srgb == [152, 18, 22, 248]),
        "did not expect skull badge when boss_level == player_level"
    );

    // Horizontally centered around x = 640.
    let min_x = rects.iter().map(|r| r.x0).fold(f32::INFINITY, f32::min);
    let max_x = rects.iter().map(|r| r.x1).fold(f32::NEG_INFINITY, f32::max);
    let center_x = 0.5 * (min_x + max_x);
    assert!(
        (center_x - 640.0).abs() <= 4.0,
        "expected centered single boss bar, got center_x={center_x}"
    );
}

#[test]
fn dual_boom_and_bewm_boss_bars_render_side_by_side_and_cap_at_two() {
    let boom = BossHealthBarView::new("BOOM", 4, 0.85, 0.60, true)
        .with_afflictions(true, false, false, false);
    let bewm = BossHealthBarView::new("BEWM", 7, 0.62, 0.0, false)
        .with_afflictions(false, true, false, true);
    let extra = BossHealthBarView::new("THIRD IGNORED", 9, 1.0, 1.0, true);

    let dual_rects = rects_boss_health_bars(1280, 720, 4, &[boom.clone(), bewm.clone()]);
    let capped_rects = rects_boss_health_bars(1280, 720, 4, &[boom.clone(), bewm.clone(), extra]);

    assert_eq!(MAX_BOSS_HEALTH_BARS, 2);
    assert_eq!(
        dual_rects, capped_rects,
        "third boss must be capped at MAX_BOSS_HEALTH_BARS = 2"
    );
    assert_all_rects_valid(&dual_rects, 1280, 720, "dual Boom & Bewm");

    // Both left (BOOM) and right (BEWM) frame backdrops exist with a clear horizontal gap.
    let frame_bg: Vec<&Rect> = dual_rects
        .iter()
        .filter(|r| r.srgb == [10, 14, 20, 228])
        .collect();
    assert_eq!(frame_bg.len(), 2, "expected exactly 2 boss bar frame backdrops");
    assert!(
        frame_bg[0].x1 < frame_bg[1].x0,
        "dual boss frames must not overlap: left={:?} right={:?}",
        frame_bg[0],
        frame_bg[1]
    );

    // BEWM (Lv 7 vs player Lv 4 -> delta +3) triggers the skull badge; BOOM (Lv 4) does not.
    let skull_bgs: Vec<&Rect> = dual_rects
        .iter()
        .filter(|r| r.srgb == [152, 18, 22, 248])
        .collect();
    assert_eq!(skull_bgs.len(), 1, "expected exactly 1 skull badge on BEWM");
    assert!(
        skull_bgs[0].x0 >= frame_bg[1].x0,
        "skull badge must sit inside the second (BEWM) boss bar"
    );

    // Dead first boss is skipped cleanly so surviving second boss centers on screen.
    let dead_boom = BossHealthBarView::new("BOOM", 4, 0.0, 0.0, false);
    let survivor_rects = rects_boss_health_bars(1280, 720, 4, &[dead_boom, bewm]);
    let surv_frames: Vec<&Rect> = survivor_rects
        .iter()
        .filter(|r| r.srgb == [10, 14, 20, 228])
        .collect();
    assert_eq!(surv_frames.len(), 1);
    let surv_cx = 0.5 * (surv_frames[0].x0 + surv_frames[0].x1);
    assert!(
        (surv_cx - 640.0).abs() <= 4.0,
        "surviving boss bar should re-center cleanly, got {surv_cx}"
    );
}

#[test]
fn boss_skull_danger_threshold_and_overflow_guards() {
    assert_eq!(BOSS_SKULL_LEVEL_DELTA, 3);
    assert!(!boss_bar_is_skull_danger(5, 5));
    assert!(!boss_bar_is_skull_danger(7, 5));
    assert!(boss_bar_is_skull_danger(8, 5));
    assert!(boss_bar_is_skull_danger(12, 5));
    assert!(!boss_bar_is_skull_danger(u32::MAX, u32::MAX));
    assert!(!boss_bar_is_skull_danger(u32::MAX, u32::MAX - 2));
    assert!(boss_bar_is_skull_danger(u32::MAX, u32::MAX - 3));

    let b = BossHealthBarView::new("BOSS", 10, 0.5, 0.0, false);
    assert!(!b.is_skull_danger(8));
    assert!(b.is_skull_danger(7));
}

#[test]
fn boss_damage_drain_trail_holds_smooths_heals_and_guards_nan() {
    let mut boss = BossHealthBarView::new("TRAIL BOSS", 10, 1.0, 1.0, true);
    assert!((boss.trail_frac - 1.0).abs() < 1.0e-5);
    assert!((boss.shield_trail_frac - 1.0).abs() < 1.0e-5);

    // Take heavy shield + health damage; trails stay high during hold window.
    boss.apply_health_shield(0.45, 0.25, true);
    assert!((boss.health_frac - 0.45).abs() < 1.0e-5);
    assert!((boss.trail_frac - 1.0).abs() < 1.0e-5);
    assert!((boss.shield_trail_frac - 1.0).abs() < 1.0e-5);
    assert!((boss.trail_hold_sec - BOSS_TRAIL_HOLD_SEC).abs() < 1.0e-5);

    // NaN / negative / infinite dt do not corrupt state.
    boss.step_trail(f32::NAN);
    boss.step_trail(-1.0);
    boss.step_trail(f32::INFINITY);
    assert!((boss.trail_frac - 1.0).abs() < 1.0e-5);

    // Step partially through hold window: trail has not started draining yet.
    boss.step_trail(BOSS_TRAIL_HOLD_SEC * 0.5);
    assert!((boss.trail_frac - 1.0).abs() < 1.0e-5);

    // Yellow-white trail rect is rendered while trail > health.
    let mid_rects = rects_boss_health_bars(1280, 720, 10, &[boss.clone()]);
    assert!(
        mid_rects.iter().any(|r| r.srgb == [255, 244, 172, 238]),
        "expected yellow-white delayed damage-drain trail rect"
    );

    // Advance past hold window; trail drains smoothly strictly between live and 1.0.
    boss.step_trail(BOSS_TRAIL_HOLD_SEC);
    assert!(boss.trail_frac < 1.0 && boss.trail_frac > boss.health_frac);
    assert!(boss.shield_trail_frac < 1.0 && boss.shield_trail_frac > boss.shield_frac);

    // Hitch dt (999 s) is capped at BOSS_BAR_MAX_DT_SEC so trail steps smoothly, not explosively.
    let before = boss.trail_frac;
    boss.step_trail(999.0);
    assert!(
        (before - boss.trail_frac) <= BOSS_BAR_MAX_DT_SEC + 1.0e-4,
        "huge dt must be clamped by BOSS_BAR_MAX_DT_SEC"
    );

    // Continue stepping until settled at live fraction.
    for _ in 0..20 {
        boss.step_trail(0.2);
    }
    assert!((boss.trail_frac - boss.health_frac).abs() < 1.0e-5);
    assert!((boss.shield_trail_frac - boss.shield_frac).abs() < 1.0e-5);

    // Healing above current trail snaps trail upward so trail never lags below live health.
    boss.apply_health_shield(0.90, 0.80, true);
    assert!((boss.trail_frac - 0.90).abs() < 1.0e-5);
    assert!((boss.shield_trail_frac - 0.80).abs() < 1.0e-5);

    // Non-finite health/shield inputs leave previous safe values intact.
    boss.apply_health_shield(f32::NAN, f32::INFINITY, true);
    assert!(boss.health_frac.is_finite() && boss.shield_frac.is_finite());
    assert!((boss.health_frac - 0.90).abs() < 1.0e-5);
}

#[test]
fn boss_all_four_elemental_affliction_chips_and_phaselock_render() {
    let boss = BossHealthBarView::new("ELEM BOSS", 12, 0.55, 0.2, true)
        .with_afflictions(true, true, true, true)
        .with_phaselocked(true);

    let affs = boss.active_afflictions();
    assert_eq!(
        affs,
        vec![
            BossAfflictionKind::Burn,
            BossAfflictionKind::Shock,
            BossAfflictionKind::Corrode,
            BossAfflictionKind::Slag,
        ]
    );

    let rects = rects_boss_health_bars(1280, 720, 12, &[boss.clone()]);
    assert_all_rects_valid(&rects, 1280, 720, "all affliction chips");
    for aff in affs {
        let col = aff.color_srgb();
        assert!(
            rects.iter().any(|r| r.srgb == col),
            "expected chip color {col:?} for {aff:?}"
        );
    }
    let token = boss.to_serialized_token(12);
    assert!(token.contains("af=BURN,SHOCK,CORRODE,SLAG"));
    assert!(token.contains("pl=1"));
}

#[test]
fn scaleform_boss_bar_sync_and_clear_round_trip() -> Result<(), String> {
    let swf_bytes = build_minimal_swf()?;
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new("wave20_boss_bar", swf_bytes))
        .map_err(|e| format!("load failed: {e:?}"))?;
    let mut driver = Bl2HudDriver::new(handle);

    let boom = BossHealthBarView::new("BOOM|BAD;NAME", 4, 0.80, 0.50, true)
        .with_trail_frac(0.95)
        .with_afflictions(true, false, false, false);
    let bewm = BossHealthBarView::new("BEWM", 8, 0.40, 0.0, false)
        .with_afflictions(false, true, true, true)
        .with_phaselocked(true);
    let third = BossHealthBarView::new("OVERFLOW", 12, 1.0, 1.0, true);
    let dead = BossHealthBarView::new("DEAD", 12, 0.0, 0.0, false);

    let count = driver
        .sync_boss_bars(&mut player, 5, &[dead, boom, bewm, third])
        .map_err(|e| format!("sync_boss_bars failed: {e:?}"))?;
    assert_eq!(count, 2);

    let vis = player
        .get_variable(handle, "__ow_boss_bar._visible")
        .map_err(|e| format!("get _visible failed: {e:?}"))?;
    let synced_count = player
        .get_variable(handle, "__ow_boss_bar.count")
        .map_err(|e| format!("get count failed: {e:?}"))?;
    let s0_name = player
        .get_variable(handle, "__ow_boss_bar.s0_name")
        .map_err(|e| format!("get s0_name failed: {e:?}"))?;
    let s0_skull = player
        .get_variable(handle, "__ow_boss_bar.s0_skull")
        .map_err(|e| format!("get s0_skull failed: {e:?}"))?;
    let s1_skull = player
        .get_variable(handle, "__ow_boss_bar.s1_skull")
        .map_err(|e| format!("get s1_skull failed: {e:?}"))?;
    let s1_affs = player
        .get_variable(handle, "__ow_boss_bar.s1_afflictions")
        .map_err(|e| format!("get s1_afflictions failed: {e:?}"))?;
    let s1_locked = player
        .get_variable(handle, "__ow_boss_bar.s1_phaselocked")
        .map_err(|e| format!("get s1_phaselocked failed: {e:?}"))?;
    let serialized = player
        .get_variable(handle, "__ow_boss_bar.serialized")
        .map_err(|e| format!("get serialized failed: {e:?}"))?;

    assert_eq!(vis, AsValue::Bool(true));
    assert_eq!(synced_count, AsValue::Number(2.0));
    assert_eq!(s0_name, AsValue::String("BOOM BAD NAME".to_string()));
    assert_eq!(s0_skull, AsValue::Bool(false));
    assert_eq!(s1_skull, AsValue::Bool(true));
    assert_eq!(s1_affs, AsValue::String("SHOCK,CORRODE,SLAG".to_string()));
    assert_eq!(s1_locked, AsValue::Bool(true));
    if let AsValue::String(s) = serialized {
        assert!(s.contains("BEWM"));
        assert!(!s.contains("OVERFLOW"));
        assert!(!s.contains("DEAD"));
    } else {
        return Err("expected serialized string".to_string());
    }

    driver
        .clear_boss_bars(&mut player)
        .map_err(|e| format!("clear_boss_bars failed: {e:?}"))?;
    assert_eq!(
        player
            .get_variable(handle, "__ow_boss_bar._visible")
            .map_err(|e| format!("get cleared _visible failed: {e:?}"))?,
        AsValue::Bool(false)
    );
    assert_eq!(
        player
            .get_variable(handle, "__ow_boss_bar.count")
            .map_err(|e| format!("get cleared count failed: {e:?}"))?,
        AsValue::Number(0.0)
    );

    // Viewport bounds helper guards degenerate inputs cleanly.
    for (vw, vh) in [(0.0, 0.0), (-10.0, 50.0), (f64::NAN, f64::INFINITY), (1.0, 1.0)] {
        let b = Bl2HudDriver::boss_bar_viewport_bounds(vw, vh);
        assert!(b.iter().all(|v| v.is_finite()));
        assert!(b[0] <= b[2] && b[1] <= b[3]);
    }
    let stage = Bl2HudDriver::boss_bar_stage_bounds();
    assert!(stage[0] < stage[2] && stage[1] < stage[3]);
    let b4k = Bl2HudDriver::boss_bar_viewport_bounds(3840.0, 2160.0);
    assert!(b4k[0] >= 0.0 && b4k[2] <= 3840.0 && b4k[1] >= 0.0 && b4k[3] <= 2160.0);
    Ok(())
}

#[test]
fn maya_skill_buff_strip_covers_all_ten_skills_caps_at_eight_and_filters_expired() {
    let all_ten = [
        HudBuffSkillKind::Wreck,
        HudBuffSkillKind::Accelerate,
        HudBuffSkillKind::Inertia,
        HudBuffSkillKind::KineticReflection,
        HudBuffSkillKind::LifeTap,
        HudBuffSkillKind::Elated,
        HudBuffSkillKind::Reaper,
        HudBuffSkillKind::ChainReaction,
        HudBuffSkillKind::BlightPhoenix,
        HudBuffSkillKind::CloudKill,
    ];
    for skill in all_ten {
        assert_eq!(
            HudBuffSkillKind::from_token(skill.display_name()),
            Some(skill),
            "display_name round-trip failed for {skill:?}"
        );
        assert_eq!(
            HudBuffSkillKind::from_token(skill.short_tag()),
            Some(skill),
            "short_tag round-trip failed for {skill:?}"
        );
        assert!(!skill.tree_name().is_empty());
    }

    // Build 10 active entries plus expired, inactive, and NaN entries.
    let mut buffs: Vec<HudBuffIconEntry> = vec![
        HudBuffIconEntry::new(HudBuffSkillKind::Wreck, 0.0, 0, 5), // expired
        HudBuffIconEntry::new(HudBuffSkillKind::Elated, f32::NAN, 1, 5), // NaN
        HudBuffIconEntry::new(HudBuffSkillKind::Reaper, 0.8, 1, 5).with_active(false), // inactive
    ];
    for (i, skill) in all_ten.iter().enumerate() {
        let stacks = if i == 0 { 3 } else { 1 };
        buffs.push(HudBuffIconEntry::new(*skill, 0.75, stacks, 5));
    }

    let rects = rects_skill_buff_strip(1280, 720, &buffs);
    assert!(!rects.is_empty());
    assert!(rects.len() <= HUD_BUFF_STRIP_MAX_RECTS);
    assert_all_rects_valid(&rects, 1280, 720, "skill buff strip");

    // Exactly 8 tile track bars (capped at MAX_HUD_BUFF_ICONS = 8).
    assert_eq!(MAX_HUD_BUFF_ICONS, 8);
    let tracks: Vec<&Rect> = rects
        .iter()
        .filter(|r| r.srgb == [26, 32, 42, 236])
        .collect();
    assert_eq!(tracks.len(), MAX_HUD_BUFF_ICONS);

    // Every tile sits in the bottom half above the XP bar (y1 <= 650 on 720p).
    assert!(tracks.iter().all(|r| r.y0 > 500.0 && r.y1 < 650.0));

    // Stack vs rank badge formatting.
    let stacked = HudBuffIconEntry::new(HudBuffSkillKind::Inertia, 0.6, 3, 5);
    assert_eq!(stacked.badge_text().as_deref(), Some("X3"));
    let ranked = HudBuffIconEntry::new(HudBuffSkillKind::Wreck, 0.6, 1, 5);
    assert_eq!(ranked.badge_text().as_deref(), Some("R5"));
    let plain = HudBuffIconEntry::new(HudBuffSkillKind::CloudKill, 0.6, 0, 0);
    assert_eq!(plain.badge_text(), None);

    // Decreasing remaining_frac_01 visibly narrows the bottom fill bar.
    let full = rects_skill_buff_strip(
        1280,
        720,
        &[HudBuffIconEntry::new(HudBuffSkillKind::Wreck, 1.0, 1, 5)],
    );
    let quarter = rects_skill_buff_strip(
        1280,
        720,
        &[HudBuffIconEntry::new(HudBuffSkillKind::Wreck, 0.25, 1, 5)],
    );
    let accent = HudBuffSkillKind::Wreck.accent_srgb();
    let max_bar_w = |rs: &[Rect]| {
        rs.iter()
            .filter(|r| r.srgb == accent && (r.y1 - r.y0) >= 3.0 && (r.y1 - r.y0) <= 10.0)
            .map(|r| r.x1 - r.x0)
            .fold(0.0_f32, f32::max)
    };
    assert!(max_bar_w(&quarter) < max_bar_w(&full) * 0.5);
}

#[test]
fn xp_bar_gain_pulse_decays_smoothly_and_flashes_gold_on_level_up() {
    let mut pulse = XpBarGainPulse::new();
    assert!(!pulse.is_active());
    assert!(rects_xp_bar_gain_pulse(1280, 720, &pulse).is_empty());

    // Normal XP gain: highlights [0.35, 0.62] without golden level-up flash.
    pulse.trigger_gain(0.35, 0.62, 250, false, 5);
    assert!(pulse.is_active());
    assert!((pulse.pulse_intensity() - 1.0).abs() < 1.0e-5);
    assert_eq!(pulse.level_up_flash_intensity(), 0.0);
    assert_eq!(pulse.chunk_span(), (0.35, 0.62));

    let initial_rects = rects_xp_bar_gain_pulse(1280, 720, &pulse);
    assert!(!initial_rects.is_empty());
    assert!(initial_rects.len() <= XP_BAR_GAIN_PULSE_MAX_RECTS);
    assert_all_rects_valid(&initial_rects, 1280, 720, "xp pulse");
    assert!(
        initial_rects
            .iter()
            .any(|r| r.srgb[0] == 235 && r.srgb[1] == 252 && r.srgb[2] == 255),
        "expected white-cyan XP delta pulse highlight"
    );
    assert!(
        !initial_rects
            .iter()
            .any(|r| r.srgb[0] == 255 && r.srgb[1] == 212 && r.srgb[2] == 62),
        "did not expect golden flash on normal XP gain"
    );

    // NaN / negative dt leave pulse unchanged.
    pulse.step(f32::NAN);
    pulse.step(-0.5);
    assert!((pulse.pulse_intensity() - 1.0).abs() < 1.0e-5);

    // Decay monotonically across pulse duration (single large dt is clamped by BOSS_BAR_MAX_DT_SEC).
    pulse.step(XP_PULSE_DURATION_SEC * 0.4);
    let mid_i = pulse.pulse_intensity();
    assert!(mid_i > 0.0 && mid_i < 1.0);
    pulse.step(XP_PULSE_DURATION_SEC);
    assert!(
        pulse.pulse_intensity() > 0.0 && pulse.pulse_intensity() < mid_i,
        "single large dt must be clamped by BOSS_BAR_MAX_DT_SEC"
    );
    for _ in 0..4 {
        pulse.step(0.4);
    }
    assert_eq!(pulse.pulse_intensity(), 0.0);
    assert!(!pulse.is_active());

    // Level-up threshold crossing triggers radiant golden flash spanning full bar.
    pulse.trigger_gain(0.92, 0.14, 1_200, true, 6);
    assert!(pulse.level_up_active);
    assert_eq!(pulse.chunk_span(), (0.0, 0.14));
    assert!((pulse.level_up_flash_intensity() - 1.0).abs() < 1.0e-5);

    let lu_rects = rects_xp_bar_gain_pulse(1280, 720, &pulse);
    assert_all_rects_valid(&lu_rects, 1280, 720, "xp level up flash");
    assert!(
        lu_rects
            .iter()
            .any(|r| r.srgb[0] == 255 && r.srgb[1] == 212 && r.srgb[2] == 62),
        "expected golden XP bar flash on level-up"
    );

    for _ in 0..8 {
        pulse.step(XP_LEVEL_UP_FLASH_DURATION_SEC * 0.25);
    }
    assert!(!pulse.level_up_active);
    assert_eq!(pulse.level_up_flash_intensity(), 0.0);
}

#[test]
fn degenerate_viewports_and_overlay_renderer_prefix_preservation() {
    let boss = BossHealthBarView::new("SYNTH", 8, 0.6, 0.4, true)
        .with_trail_frac(0.9)
        .with_afflictions(true, true, true, true);
    let buff = HudBuffIconEntry::new(HudBuffSkillKind::KineticReflection, 0.8, 2, 5);
    let mut pulse = XpBarGainPulse::new();
    pulse.trigger_gain(0.2, 0.7, 500, true, 8);

    for vp in [(0, 0), (0, 720), (1280, 0), (1, 1), (3, 3)] {
        assert!(rects_boss_health_bars(vp.0, vp.1, 5, &[boss.clone()]).is_empty());
        assert!(rects_skill_buff_strip(vp.0, vp.1, &[buff.clone()]).is_empty());
        assert!(rects_xp_bar_gain_pulse(vp.0, vp.1, &pulse).is_empty());
    }

    // OverlayRenderer push helpers match standalone builders and preserve prior rects.
    let prefix = Rect::new(4.0, 4.0, 12.0, 12.0, [255, 255, 255, 255]);
    let mut renderer = OverlayRenderer::with_capacity(512);
    renderer.push_rect(prefix);
    renderer.push_boss_health_bars((1280, 720), 5, &[boss.clone()]);
    renderer.push_skill_buff_strip((1280, 720), &[buff.clone()]);
    renderer.push_xp_bar_gain_pulse((1280, 720), &pulse);

    let mut expected = vec![prefix];
    expected.extend(rects_boss_health_bars(1280, 720, 5, &[boss]));
    expected.extend(rects_skill_buff_strip(1280, 720, &[buff]));
    expected.extend(rects_xp_bar_gain_pulse(1280, 720, &pulse));
    assert_eq!(renderer.rects(), expected.as_slice());
}
