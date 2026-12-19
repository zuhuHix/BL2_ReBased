//! Synthetic unit tests and ignored real-HUD GPU smoke test for [`super`] (`Bl2HudState`,
//! `Bl2HudDriver`, pure frame/text/3D-turn helpers).
//!
//! All non-ignored unit tests use synthetic invented values and synthetic in-memory SWF fixtures
//! (AGENTS.md rule 9; zero game bytes). The `#[ignore]` GPU smoke test loads the maintainer's locally
//! converted `local/ui/run/UI_HUD/HUD.swf` and virtual libraries when present.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

use super::*;
use crate::ui::{RuffleMoviePlayer, UiCompositor};

// ------------------------------------------------------------------------------------------------ pure formula tests

#[test]
fn frame_formulas_match_hud_parity_and_action_skill_records() {
    // 100-frame downward bars: 1 full .. 100 empty (HUD_PARITY.md, index.html).
    assert_eq!(bar_frame_down(1.0), 1);
    assert_eq!(bar_frame_down(0.0), 100);
    assert_eq!(bar_frame_down(0.5), 51);
    assert_eq!(bar_frame_down(1.5), 1);
    assert_eq!(bar_frame_down(-0.25), 100);
    assert_eq!(bar_frame_down(f32::NAN), 100);

    // XP bar: 1..=100 upward (index.html).
    assert_eq!(xp_frame(0.0), 1);
    assert_eq!(xp_frame(0.004), 1);
    assert_eq!(xp_frame(0.5), 50);
    assert_eq!(xp_frame(1.0), 100);
    assert_eq!(xp_frame(f32::INFINITY), 1);

    // Action skill cooldown icon (ACTION_SKILL_HUD.md): 100 ready, 2 active, 3..=99 receding veil.
    assert_eq!(action_skill_cooldown_frame(0.0), 100);
    assert_eq!(action_skill_cooldown_frame(1.0), 2);
    assert_eq!(action_skill_cooldown_frame(0.5), 51);
    assert_eq!(action_skill_cooldown_frame(0.98), 3);
    assert_eq!(action_skill_cooldown_frame(0.001), 99);
    assert_eq!(action_skill_cooldown_frame(-1.0), 100);
    assert_eq!(action_skill_cooldown_frame(2.0), 2);

    // Action skill active emblem bar (ACTION_SKILL_HUD.md): 1 full .. 100 empty.
    assert_eq!(action_skill_active_bar_frame(1.0), 1);
    assert_eq!(action_skill_active_bar_frame(0.5), 50);
    assert_eq!(action_skill_active_bar_frame(0.0), 100);
    assert_eq!(action_skill_active_bar_frame(f32::NAN), 100);
}

#[test]
fn text_encoding_and_formatting_match_hud_fields() {
    assert!(!needs_html_text("250"));
    assert!(!needs_html_text("08"));
    let ammo = format_ratio_nbsp(12, 340);
    assert!(needs_html_text(&ammo));
    assert_eq!(encode_html_text(&ammo), "12&#160;/&#160;340");

    // Markup characters and non-BMP codepoints become single numeric entities (hud_fields.js).
    assert_eq!(encode_html_text("<A & B>"), "&#60;A &#38; B&#62;");
    assert_eq!(encode_html_text("ok \u{1F600}"), "ok &#128512;");

    // Rounded health/shield pools and 2-digit zero-padded level (HUD_PARITY.md).
    assert_eq!(format_rounded_pool(250.4), "250");
    assert_eq!(format_rounded_pool(250.6), "251");
    assert_eq!(format_rounded_pool(-10.0), "0");
    assert_eq!(format_rounded_pool(f32::NAN), "0");
    assert_eq!(format_level_text(7), "07");
    assert_eq!(format_level_text(8), "08");
    assert_eq!(format_level_text(72), "72");
}

#[test]
fn from_play_snapshots_streams_live_exp_level_and_clamps_minimum_to_one() {
    let fallback = Bl2HudState::from_play_snapshots(None, None);
    assert_eq!(fallback.level, PLAY_FALLBACK_LEVEL);

    let hud_none = HudSnapshot::default();
    assert_eq!(
        Bl2HudState::from_play_snapshots(Some(&hud_none), None).level,
        PLAY_FALLBACK_LEVEL
    );

    let hud_lv1 = HudSnapshot {
        exp_level: Some(1),
        ..HudSnapshot::default()
    };
    assert_eq!(Bl2HudState::from_play_snapshots(Some(&hud_lv1), None).level, 1);
    assert_eq!(
        Bl2HudState::from_snapshots(Some(&hud_lv1), None, WeaponFamily::Pistol).level,
        1
    );

    let hud_zero = HudSnapshot {
        exp_level: Some(0),
        ..HudSnapshot::default()
    };
    assert_eq!(Bl2HudState::from_play_snapshots(Some(&hud_zero), None).level, 1);

    let hud_neg = HudSnapshot {
        exp_level: Some(-5),
        ..HudSnapshot::default()
    };
    assert_eq!(Bl2HudState::from_play_snapshots(Some(&hud_neg), None).level, 1);

    let hud_lv72 = HudSnapshot {
        exp_level: Some(72),
        ..HudSnapshot::default()
    };
    assert_eq!(Bl2HudState::from_play_snapshots(Some(&hud_lv72), None).level, 72);
}

#[test]
fn weapon_hud_frames_and_bloom_widening() {
    let pistol = weapon_hud_frames(WeaponFamily::Pistol);
    assert_eq!(pistol.outer_frame, 3);
    assert_eq!(pistol.spread_frame, 9);
    assert_eq!(pistol.ammo_icon_frame, 3);
    assert!(pistol.verified_live);

    let shotgun = weapon_hud_frames(WeaponFamily::Shotgun);
    assert_eq!(shotgun.outer_frame, 7);
    assert_eq!(shotgun.spread_frame, 17);
    assert_eq!(shotgun.ammo_icon_frame, 5);
    assert!(shotgun.verified_live);

    for family in [
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ] {
        let f = weapon_hud_frames(family);
        assert!(!f.verified_live, "{family:?} must stay UNVERIFIED");
        assert!(f.outer_frame >= 1 && f.spread_frame >= 1 && f.ammo_icon_frame >= 1);
    }

    assert_eq!(crosshair_spread_frame(9, 0.0), 9);
    assert!(crosshair_spread_frame(9, 1.0) > 9);
    assert_eq!(crosshair_spread_frame(9, f32::NAN), 9);
}

#[test]
fn hud_3d_projection_matches_hud3d_js_model() {
    let focal = hud_3d_focal_px();
    assert!((focal - 914.015).abs() < 0.05, "focal={focal}");

    // Left cluster (+25 deg) and mirrored right cluster (-25 deg) yield finite, symmetric scales.
    let left = project_turned_clip(25.0, 220.0, 620.0, 0.0, 260.0);
    let right = project_turned_clip(-25.0, HUD_STAGE_WIDTH - 220.0, 620.0, -260.0, 0.0);
    assert!(left.sx.is_finite() && left.sy.is_finite() && left.sx > 0.5 && left.sy > 0.5);
    assert!((left.sx - right.sx).abs() < 1e-6);
    assert!((left.sy - right.sy).abs() < 1e-6);
    assert!((left.y0 - right.y0).abs() < 1e-6);
    assert!(((left.x0 + right.x0) - HUD_STAGE_WIDTH).abs() < 1e-6);
}

// ------------------------------------------------------------------------------------------------ synthetic driver tests

/// Builds a minimal synthetic 1-frame SWF whose frame-1 script creates a mock `p1` object tree with
/// recording `gotoAndStop` / `gotoAndPlay` / `loadMovie` methods so [`Bl2HudDriver`] can be tested
/// deterministically without any game SWF bytes.
fn build_synthetic_mock_hud_swf() -> Vec<u8> {
    // Minimal AVM1 bytecode assembler for this test fixture only.
    const OP_END: u8 = 0x00;
    const OP_POP: u8 = 0x17;
    const OP_GET_VAR: u8 = 0x1C;
    const OP_RETURN: u8 = 0x3E;
    const OP_INIT_OBJECT: u8 = 0x43;
    const OP_GET_MEMBER: u8 = 0x4E;
    const OP_SET_MEMBER: u8 = 0x4F;
    const OP_CALL_METHOD: u8 = 0x52;
    const OP_PUSH: u8 = 0x96;
    const OP_DEFINE_FUNCTION: u8 = 0x9B;

    struct MiniAsm(Vec<u8>);
    impl MiniAsm {
        fn new() -> Self {
            Self(Vec::new())
        }
        fn op(&mut self, c: u8) {
            self.0.push(c);
        }
        fn push_str(&mut self, s: &str) {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            self.0.push(OP_PUSH);
            self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
            self.0.extend_from_slice(&p);
        }
        fn push_i32(&mut self, v: i32) {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            self.0.push(OP_PUSH);
            self.0.extend_from_slice(&5u16.to_le_bytes());
            self.0.extend_from_slice(&p);
        }
        fn define_fn(&mut self, params: &[&str], body: &[u8]) {
            let mut p = Vec::new();
            p.push(0);
            p.extend_from_slice(&(params.len() as u16).to_le_bytes());
            for name in params {
                p.extend_from_slice(name.as_bytes());
                p.push(0);
            }
            p.extend_from_slice(&(body.len() as u16).to_le_bytes());
            self.0.push(OP_DEFINE_FUNCTION);
            self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
            self.0.extend_from_slice(&p);
            self.0.extend_from_slice(body);
        }
        fn init_child_obj(&mut self, parent_path: &[&str], name: &str) {
            self.push_str("_root");
            self.op(OP_GET_VAR);
            for seg in parent_path {
                self.push_str(seg);
                self.op(OP_GET_MEMBER);
            }
            self.push_str(name);
            self.push_i32(0);
            self.op(OP_INIT_OBJECT);
            self.op(OP_SET_MEMBER);
        }
        fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
            let mut body = MiniAsm::new();
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str(field_name);
            body.push_str("arg");
            body.op(OP_GET_VAR);
            body.op(OP_SET_MEMBER);
            body.op(OP_RETURN);

            self.push_str("_root");
            self.op(OP_GET_VAR);
            for seg in path {
                self.push_str(seg);
                self.op(OP_GET_MEMBER);
            }
            self.push_str(method_name);
            self.define_fn(&["arg"], &body.0);
            self.op(OP_SET_MEMBER);
        }
    }

    let mut a = MiniAsm::new();
    // Create real MovieClip `p1` so `p1._name == "p1"` works cleanly.
    a.push_i32(1);
    a.push_str("p1");
    a.push_i32(2);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("createEmptyMovieClip");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);

    // Populate mock child objects mirroring UI_HUD.HUD paths.
    for clip in [
        "bossModule",
        "minimapEcho",
        "health",
        "shield",
        "bullets",
        "grenades",
        "crosshairs",
        "xpbar",
        "levelClassMod",
        "character",
        "activeAbility",
        "dying1",
        "secondwind",
        "MissionNotifications",
        "tools",
        "dmg_u",
        "levelup",
        "triggeredSkills",
        "shielddown",
    ] {
        a.init_child_obj(&["p1"], clip);
        a.attach_recorder(&["p1", clip], "gotoAndStop", "frame");
        a.attach_recorder(&["p1", clip], "gotoAndPlay", "playFrame");
    }

    a.init_child_obj(&["p1", "health"], "health_disp");
    a.init_child_obj(&["p1", "shield"], "shield_disp");
    a.init_child_obj(&["p1", "bullets"], "bullet_c");
    a.init_child_obj(&["p1", "bullets"], "bullet_icon");
    a.attach_recorder(&["p1", "bullets", "bullet_icon"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "grenades"], "grenadesDisp");
    a.init_child_obj(&["p1", "crosshairs"], "outer");
    a.attach_recorder(&["p1", "crosshairs", "outer"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "crosshairs", "outer"], "weapon");
    a.attach_recorder(&["p1", "crosshairs", "outer", "weapon"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "levelClassMod"], "level");
    a.init_child_obj(&["p1", "levelClassMod"], "comm");
    a.init_child_obj(&["p1", "character"], "cooldown");
    a.attach_recorder(&["p1", "character", "cooldown"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "character", "cooldown"], "icon");
    a.init_child_obj(&["p1", "character", "cooldown", "icon"], "placeholderTexture");
    a.attach_recorder(
        &["p1", "character", "cooldown", "icon", "placeholderTexture"],
        "loadMovie",
        "loadedUrl",
    );
    a.init_child_obj(&["p1", "activeAbility"], "bar");
    a.attach_recorder(&["p1", "activeAbility", "bar"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "activeAbility"], "placeholderTexture");
    a.attach_recorder(
        &["p1", "activeAbility", "placeholderTexture"],
        "gotoAndStop",
        "frame",
    );
    for slot in 1..=MAX_HUD_SKILL_BUFF_SLOTS {
        let rush = format!("rush{slot}");
        a.init_child_obj(&["p1", "triggeredSkills"], &rush);
        a.attach_recorder(&["p1", "triggeredSkills", &rush], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "triggeredSkills", &rush], "cooldown");
        a.attach_recorder(
            &["p1", "triggeredSkills", &rush, "cooldown"],
            "gotoAndStop",
            "frame",
        );
        a.init_child_obj(&["p1", "triggeredSkills", &rush], "stackingText");
        a.init_child_obj(&["p1", "triggeredSkills", &rush], "placeholderTexture");
        a.attach_recorder(
            &["p1", "triggeredSkills", &rush, "placeholderTexture"],
            "loadMovie",
            "loadedUrl",
        );
    }
    a.init_child_obj(&["p1", "dying1"], "bleedout");
    a.attach_recorder(&["p1", "dying1", "bleedout"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "dying1"], "fight");
    a.init_child_obj(&["p1", "dying1"], "suicide");
    a.init_child_obj(&["p1", "secondwind"], "inner");
    a.init_child_obj(&["p1", "secondwind", "inner"], "text1");
    a.init_child_obj(&["p1", "secondwind", "inner"], "text2");
    a.init_child_obj(&["p1", "dmg_u"], "inner");
    a.attach_recorder(&["p1", "dmg_u", "inner"], "gotoAndStop", "frame");

    for k in 1..=TRACKER_MODULE_COUNT {
        let m = format!("Module{k}");
        a.init_child_obj(&["p1", "MissionNotifications"], &m);
        a.attach_recorder(&["p1", "MissionNotifications", &m], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "MissionNotifications", &m], "inner");
        a.attach_recorder(
            &["p1", "MissionNotifications", &m, "inner"],
            "gotoAndStop",
            "frame",
        );
        a.init_child_obj(&["p1", "MissionNotifications", &m, "inner"], "text");
    }
    a.op(OP_END);

    let header = Header {
        compression: Compression::None,
        version: 9,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(1280.0),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(720.0),
        },
        frame_rate: Fixed8::from_f32(30.0),
        num_frames: 1,
    };
    let tags = vec![
        Tag::FileAttributes(FileAttributes::empty()),
        Tag::DoAction(&a.0),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("synthetic mock HUD SWF must serialize");
    out
}

#[test]
fn driver_diff_skips_when_unchanged_and_pushes_all_hud_sections() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.MockHud",
            build_synthetic_mock_hud_swf(),
        ))
        .unwrap();

    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);

    let mut state = Bl2HudState::default();
    state.health = 250.6;
    state.max_health = 320.0;
    state.shield = Some(90.0);
    state.max_shield = Some(180.0);
    state.ammo_in_clip = 12;
    state.ammo_clip_size = 16;
    state.ammo_reserve = Some(240);
    state.grenades = 3;
    state.grenades_max = 4;
    state.level = 8;
    state.xp_fraction = 0.65;
    state.class_mod_text = "Cat".to_string();

    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert!(driver.is_booted());

    // Boss module and minimap hidden on boot.
    assert_eq!(
        player.get_variable(handle, "p1.bossModule._visible").unwrap(),
        AsValue::Bool(false)
    );
    assert_eq!(
        player.get_variable(handle, "p1.minimapEcho._visible").unwrap(),
        AsValue::Bool(false)
    );

    // Character, icon, vitals, ammo (with &#160; HTML escaping), level, XP, Phaselock ready.
    assert_eq!(
        player.get_variable(handle, "p1.character.frame").unwrap(),
        AsValue::Number(6.0)
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.character.cooldown.icon.placeholderTexture.loadedUrl")
            .unwrap(),
        AsValue::String(MAYA_SKILL_ICON_PATH.to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.health.health_disp.text").unwrap(),
        AsValue::String("251".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.shield.frame").unwrap(),
        AsValue::Number(f64::from(bar_frame_down(0.5)))
    );
    assert_eq!(
        player.get_variable(handle, "p1.bullets.bullet_c.htmlText").unwrap(),
        AsValue::String("12&#160;/&#160;240".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.crosshairs.outer.frame").unwrap(),
        AsValue::Number(3.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.crosshairs.outer.weapon.frame").unwrap(),
        AsValue::Number(9.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.bullets.bullet_icon.frame").unwrap(),
        AsValue::Number(3.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.levelClassMod.level.text").unwrap(),
        AsValue::String("08".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.xpbar.frame").unwrap(),
        AsValue::Number(65.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.frame").unwrap(),
        AsValue::String("none".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown.frame").unwrap(),
        AsValue::Number(100.0)
    );

    // Diff-skipping: syncing an identical state issues ZERO additional AVM1 bridge calls!
    let calls_after_first = driver.avm_calls_total();
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        driver.avm_calls_total(),
        calls_after_first,
        "unchanged Bl2HudState must issue 0 AVM1 calls"
    );

    // Phaselock active, Shotgun swap, FFYL, mission tracker, use prompt, hit arrow, level-up banner.
    state.weapon_family = WeaponFamily::Shotgun;
    state.skill_active_remaining = Some(0.5);
    state.skill_cooldown_remaining = 1.0;
    state.down_phase = DownPhase::BleedingOut;
    state.bleedout_remaining = 0.25;
    state.injured_title = Some("FIGHT FOR YOUR LIFE".to_string());
    state.second_wind_count = 1;
    state.mission_tracker = Some(MissionTrackerState::new(
        "Synth Mission",
        vec![
            MissionTrackerLine::new("Objective A", true, false),
            MissionTrackerLine::new("Objective B", false, true),
        ],
    ));
    state.use_prompt = Some(UsePromptState::new("talk", "Talk to Marcus"));
    state.hit_count = 1;
    state.hit_side = Some('u');
    state.level_up_count = 1;

    driver.sync_state(&mut player, &state).unwrap();

    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.frame").unwrap(),
        AsValue::String("siren_action".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.bar.frame").unwrap(),
        AsValue::Number(50.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown.frame").unwrap(),
        AsValue::Number(2.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.crosshairs.outer.frame").unwrap(),
        AsValue::Number(7.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.bullets.bullet_icon.frame").unwrap(),
        AsValue::Number(5.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.dying1.frame").unwrap(),
        AsValue::String("fight".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.dying1.bleedout.frame").unwrap(),
        AsValue::Number(f64::from(bar_frame_down(0.25)))
    );
    assert_eq!(
        player.get_variable(handle, "p1.secondwind.playFrame").unwrap(),
        AsValue::String("go".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.MissionNotifications.Module1.inner.frame")
            .unwrap(),
        AsValue::String("MissionName".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.MissionNotifications.Module2.inner.frame")
            .unwrap(),
        AsValue::String("Complete".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.MissionNotifications.Module3.inner.frame")
            .unwrap(),
        AsValue::String("Optional".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.MissionNotifications.Module4.frame")
            .unwrap(),
        AsValue::String("Off".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools.frame").unwrap(),
        AsValue::String("talk".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools.desc").unwrap(),
        AsValue::String("Talk to Marcus".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.dmg_u.playFrame").unwrap(),
        AsValue::Number(2.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.levelup.playFrame").unwrap(),
        AsValue::String("go".to_string())
    );
}

#[test]
fn from_play_snapshots_supplies_maya_level_8_fallback_and_prefers_live_world() {
    use crate::sim::{HudSnapshot, LoadoutHudView, PhaselockHudState};

    // 1. Fallback mode (`GameplayWorld` absent): Maya Level 8 defaults + fallback reserve + bloom + Phaselock.
    let mut active_pl = PhaselockHudState::default();
    active_pl.lifted = true;
    active_pl.duration_seconds = Some(3.0);
    let pistol_loadout = LoadoutHudView {
        slot_index: 0,
        slot_count: 4,
        title: "Synth Pistol".to_string(),
        manufacturer: "Vladof".to_string(),
        weapon_type: "Pistol".to_string(),
        weapon_family: WeaponFamily::Pistol,
        rarity_name: "Rare".to_string(),
        rarity_color: [0.2, 0.56, 0.96],
        ammo_in_clip: Some(29),
        ammo_clip_size: Some(32),
        ammo_reserve: None,
        reloading: false,
        crosshair_bloom: 0.5,
        phaselock_label: "Phaselock ACTIVE (3.0s)".to_string(),
        phaselock: active_pl,
    };
    let fb = Bl2HudState::from_play_snapshots(None, Some(&pistol_loadout));
    assert_eq!(fb.health, PLAY_FALLBACK_HEALTH);
    assert_eq!(fb.max_health, PLAY_FALLBACK_HEALTH);
    assert_eq!(fb.shield, Some(PLAY_FALLBACK_SHIELD));
    assert_eq!(fb.max_shield, Some(PLAY_FALLBACK_SHIELD));
    assert_eq!(fb.grenades, PLAY_FALLBACK_GRENADES);
    assert_eq!(fb.grenades_max, PLAY_FALLBACK_GRENADES);
    assert_eq!(fb.level, PLAY_FALLBACK_LEVEL);
    assert!((fb.xp_fraction - PLAY_FALLBACK_XP_FRACTION).abs() < 1e-6);
    assert_eq!(fb.weapon_family, WeaponFamily::Pistol);
    assert_eq!(fb.ammo_in_clip, 29);
    assert_eq!(fb.ammo_clip_size, 32);
    assert_eq!(fb.ammo_reserve, Some(fallback_ammo_reserve(WeaponFamily::Pistol)));
    assert!((fb.crosshair_bloom - 0.5).abs() < 1e-6);
    assert!((fb.skill_active_remaining.unwrap() - 0.6).abs() < 1e-4);
    assert_eq!(fb.skill_cooldown_remaining, 1.0);

    // 2. Live `GameplayWorld` HUD overrides fallback vitals, reserve ammo, down state, prompt, mission, and cooldown.
    let mut cd_pl = PhaselockHudState::default();
    cd_pl.on_cooldown = true;
    cd_pl.cooldown_remaining = Some(6.5);
    cd_pl.cooldown_max = Some(13.0);
    let mut live_hud = HudSnapshot::default();
    live_hud.health = Some(145.0);
    live_hud.max_health = Some(260.0);
    live_hud.shield = Some(92.0);
    live_hud.max_shield = Some(150.0);
    live_hud.ammo_in_clip = Some(4);
    live_hud.ammo_clip_size = Some(6);
    live_hud.ammo_total = Some(64);
    live_hud.down_phase = DownPhase::BleedingOut;
    live_hud.bleedout_remaining = 6.0;
    live_hud.target_prompt = Some("Talk to Claptrap".to_string());
    live_hud.mission_status = Some("Plan B".to_string());
    live_hud.phaselock = Some(cd_pl);

    let shotgun_loadout = LoadoutHudView {
        weapon_family: WeaponFamily::Shotgun,
        weapon_type: "Shotgun".to_string(),
        ammo_in_clip: Some(4),
        ammo_clip_size: Some(6),
        ammo_reserve: None,
        crosshair_bloom: 0.85,
        ..pistol_loadout
    };
    let live = Bl2HudState::from_play_snapshots(Some(&live_hud), Some(&shotgun_loadout));
    assert_eq!(live.health, 145.0);
    assert_eq!(live.max_health, 260.0);
    assert_eq!(live.shield, Some(92.0));
    assert_eq!(live.max_shield, Some(150.0));
    assert_eq!(live.weapon_family, WeaponFamily::Shotgun);
    assert_eq!(live.ammo_in_clip, 4);
    assert_eq!(live.ammo_clip_size, 6);
    assert_eq!(live.ammo_reserve, Some(60));
    assert_eq!(live.down_phase, DownPhase::BleedingOut);
    assert!((live.bleedout_remaining - 0.5).abs() < 1e-6);
    assert_eq!(live.use_prompt.as_ref().map(|u| u.text.as_str()), Some("TALK"));
    assert_eq!(live.mission_tracker.as_ref().map(|m| m.mission.as_str()), Some("Plan B"));
    assert_eq!(live.skill_active_remaining, None);
    assert!((live.skill_cooldown_remaining - 0.5).abs() < 1e-4);

    // 3. Live world with health but no equipped shield hides shield bar cleanly.
    live_hud.shield = None;
    live_hud.max_shield = None;
    let no_shield = Bl2HudState::from_play_snapshots(Some(&live_hud), Some(&shotgun_loadout));
    assert_eq!(no_shield.shield, None);
    assert_eq!(no_shield.max_shield, None);
}

#[test]
fn phaselock_miss_fizzle_drives_scaleform_cooldown_red_veil_frames_then_snaps_to_ready_100() {
    use crate::loadout::{PHASELOCK_RELEASE_BUFFER_SECONDS, PhaselockCastResult, PhaselockPlayState};
    use crate::sim::HudSnapshot;

    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.MockHudPhaselockFizzle",
            build_synthetic_mock_hud_swf(),
        ))
        .unwrap();
    let mut driver = Bl2HudDriver::new(handle);

    let mut pl = PhaselockPlayState::new();
    let push_pl = |driver: &mut Bl2HudDriver, player: &mut RuffleMoviePlayer, pl: &PhaselockPlayState| {
        let mut hud = HudSnapshot::default();
        hud.phaselock = Some(pl.to_hud_state());
        let state = Bl2HudState::from_play_snapshots(Some(&hud), None);
        let _ = player.advance(handle, 1.0 / 30.0).unwrap();
        let _ = driver.sync_after_advance(player, &state, 1.0 / 30.0).unwrap();
        state
    };

    // 1. Ready before cast -> cooldown icon frame 100 (green READY), activeAbility "none".
    let s_ready = push_pl(&mut driver, &mut player, &pl);
    assert_eq!(s_ready.skill_active_remaining, None);
    assert_eq!(s_ready.skill_cooldown_remaining, 0.0);
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown.frame").unwrap(),
        AsValue::Number(100.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.frame").unwrap(),
        AsValue::String("none".to_string())
    );

    // 2. Miss (`FizzleOut`) at t = 0.0 s -> pool = 13.0/13.0 -> frame 2, emblem stays "none".
    assert_eq!(pl.try_cast([0.0, 0.0, 70.0], [1.0, 0.0, 0.0], None, &[]), PhaselockCastResult::NoTarget);
    let s_t0 = push_pl(&mut driver, &mut player, &pl);
    assert_eq!(s_t0.skill_active_remaining, None);
    assert!((s_t0.skill_cooldown_remaining - 1.0).abs() < 1e-4);
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown.frame").unwrap(),
        AsValue::Number(2.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.frame").unwrap(),
        AsValue::String("none".to_string())
    );

    // 3. Mid-fizzle t = 0.5 s -> pool = 12.5/13.0 -> red veil frame 5 (inside 2..=9), emblem stays "none".
    pl.step(0.5);
    let s_mid = push_pl(&mut driver, &mut player, &pl);
    assert_eq!(s_mid.skill_active_remaining, None);
    assert!((s_mid.skill_cooldown_remaining - (12.5 / 13.0)).abs() < 1e-4);
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown.frame").unwrap(),
        AsValue::Number(5.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.frame").unwrap(),
        AsValue::String("none".to_string())
    );

    // 4. Late-fizzle t = 0.99 s -> pool = 12.01/13.0 -> red veil frame 9 (inside 2..=9), emblem stays "none".
    pl.step(0.49);
    let _s_late = push_pl(&mut driver, &mut player, &pl);
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown.frame").unwrap(),
        AsValue::Number(9.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.frame").unwrap(),
        AsValue::String("none".to_string())
    );

    // 5. EndSkill at t >= 1.0 s (`ReleaseBufferTime`) -> snaps immediately to frame 100 (green READY)!
    pl.step(PHASELOCK_RELEASE_BUFFER_SECONDS - 0.99);
    let s_end = push_pl(&mut driver, &mut player, &pl);
    assert_eq!(s_end.skill_active_remaining, None);
    assert_eq!(s_end.skill_cooldown_remaining, 0.0);
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown.frame").unwrap(),
        AsValue::Number(100.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.frame").unwrap(),
        AsValue::String("none".to_string())
    );
}

#[test]
fn driver_sync_after_advance_applies_3d_turn_after_time_threshold() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.MockHudSettle",
            build_synthetic_mock_hud_swf(),
        ))
        .unwrap();

    let mut driver = Bl2HudDriver::new(handle);
    let state = Bl2HudState::default();

    // Advance externally and sync via `sync_after_advance` (mirrors `WindowedUiLayer::encode_with_bl2_hud`).
    for _ in 0..4 {
        let _ = player.advance(handle, 1.0 / 30.0).unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
    }
    assert!(driver.is_booted());
    assert!(!driver.is_3d_turn_applied(), "synthetic empty objects have no MovieClip bounds yet");

    // Once HUD_3D_SETTLE_SECONDS elapses, fallback time settle applies the 3D cluster turn cleanly.
    let _ = player.advance(handle, HUD_3D_SETTLE_SECONDS).unwrap();
    assert!(
        driver
            .sync_after_advance(&mut player, &state, HUD_3D_SETTLE_SECONDS)
            .unwrap()
    );
    assert!(driver.is_3d_turn_applied());
}

#[test]
fn use_prompt_infer_from_prompt_classifies_all_interaction_categories() {
    // Fast Travel / Terminal -> `"computer"` (frame 11; matches 01_real_fast_travel_station.png).
    assert_eq!(
        UsePromptState::infer_from_prompt("[E] TRAVEL"),
        UsePromptState::new("computer", "[E] TRAVEL")
    );
    assert_eq!(
        UsePromptState::infer_from_prompt("  [E]   Fast Travel  "),
        UsePromptState::new("computer", "[E] TRAVEL")
    );

    // Shop / Vendor -> `"shop"` (confirmed live CONTROLS.md:156), displayed in uppercase BL2 style.
    for prompt in [
        "[E] SHOP",
        "[E] Buy",
        "[E] Vending Machine",
        "[E] Marcus Munitions",
        "[E] Ammo Dump",
        "[E] Dr. Zed's Meds",
        "[E] Crazy Earl's Black Market",
    ] {
        let inferred = UsePromptState::infer_from_prompt(prompt);
        assert_eq!(inferred.frame, "shop", "prompt={prompt:?}");
        assert_eq!(inferred.text, prompt.to_ascii_uppercase());
    }

    // Talk / NPC / Turn-In -> `"talk"` (confirmed live CONTROLS.md:156; outranks `"MARCUS"` / `"ZED"`).
    for (prompt, expected_text) in [
        ("[E] TALK", "[E] TALK"),
        ("[E] Talk to Marcus", "[E] TALK"),
        ("[E] Talk to Dr. Zed", "[E] TALK"),
        ("[E] Speak with Synth NPC", "[E] SPEAK WITH SYNTH NPC"),
        ("[E] Turn In Mission", "[E] TURN IN MISSION"),
        ("[E] Accept Mission", "[E] ACCEPT MISSION"),
    ] {
        let inferred = UsePromptState::infer_from_prompt(prompt);
        assert_eq!(inferred.frame, "talk", "prompt={prompt:?}");
        assert_eq!(inferred.text, expected_text);
    }

    // Loot containers -> `"open"` (chest icon, confirmed live CONTROLS.md:157).
    for prompt in ["[E] OPEN", "[E] Open Golden Chest", "[E] Loot Locker"] {
        let inferred = UsePromptState::infer_from_prompt(prompt);
        assert_eq!(inferred.frame, "open", "prompt={prompt:?}");
        assert_eq!(inferred.text, prompt.to_ascii_uppercase());
    }

    // Doors / gates -> `"use"` (pointing hand icon, NOT loot-chest `"open"`).
    for (prompt, expected_text) in [
        ("[E] Open Door", "[E] OPEN"),
        ("[E] Close Door", "[E] CLOSE"),
        ("[E] Open Sanctuary Door", "[E] OPEN SANCTUARY DOOR"),
        ("[E] Close Sanctuary Door", "[E] CLOSE SANCTUARY DOOR"),
    ] {
        let inferred = UsePromptState::infer_from_prompt(prompt);
        assert_eq!(inferred.frame, "use", "prompt={prompt:?}");
        assert_eq!(inferred.text, expected_text);
    }

    // Pickups -> `"pickup"` (frame 55; outranks `"AMMO"` so ammo pickups stay `"pickup"`), Equip -> `"guns"` (frame 8).
    for prompt in [
        "[E] Pick up Synth Pistol",
        "[E] Pick up Pistol Ammo",
        "[E] Take Synth Crystal",
    ] {
        let inferred = UsePromptState::infer_from_prompt(prompt);
        assert_eq!(inferred.frame, "pickup", "prompt={prompt:?}");
        assert_eq!(inferred.text, prompt.to_ascii_uppercase());
    }
    assert_eq!(
        UsePromptState::infer_from_prompt("[E] Equip Synth Rifle"),
        UsePromptState::new("guns", "[E] EQUIP SYNTH RIFLE")
    );

    // Generic use / default -> `"use"` (word boundaries prevent `"ZED"` in `"Customized"` or `"EARL"` in `"Pearl"`).
    for prompt in ["[E] USE", "[E] Activate Switch", "[E] Customized Station", "[E] Inspect Pearl"] {
        let inferred = UsePromptState::infer_from_prompt(prompt);
        assert_eq!(inferred.frame, "use", "prompt={prompt:?}");
        assert_eq!(inferred.text, prompt.to_ascii_uppercase());
    }

    // Empty / whitespace -> `"none"`, empty text.
    assert_eq!(
        UsePromptState::infer_from_prompt(""),
        UsePromptState::new("none", "")
    );
    assert_eq!(
        UsePromptState::infer_from_prompt("   \t\n  "),
        UsePromptState::new("none", "")
    );

    // Bl2HudState builder & mutator helpers.
    let built = Bl2HudState::default().with_use_prompt(Some(UsePromptState::infer_from_prompt("[E] SHOP")));
    assert_eq!(built.use_prompt, Some(UsePromptState::new("shop", "[E] SHOP")));

    let mut st = Bl2HudState::default();
    st.set_interact_prompt_text(Some("[E] TRAVEL"));
    assert_eq!(st.use_prompt, Some(UsePromptState::new("computer", "[E] TRAVEL")));
    st.set_interact_prompt_text(Some("   "));
    assert_eq!(st.use_prompt, None);
    st.set_interact_prompt_text(Some("[E] OPEN"));
    assert_eq!(st.use_prompt, Some(UsePromptState::new("open", "[E] OPEN")));
    st.set_interact_prompt_text(None);
    assert_eq!(st.use_prompt, None);
}

#[test]
fn driver_sync_state_drives_use_prompt_frames_text_visibility_and_clears_to_none() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.MockHudUsePrompts",
            build_synthetic_mock_hud_swf(),
        ))
        .unwrap();

    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);

    // Initial boot with `use_prompt: None` leaves `p1.tools` on `"none"`, empty desc, hidden.
    let mut state = Bl2HudState::default();
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert_eq!(
        player.get_variable(handle, "p1.tools.frame").unwrap(),
        AsValue::String("none".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools.desc").unwrap(),
        AsValue::String(String::new())
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools._visible").unwrap(),
        AsValue::Bool(false)
    );

    // Cycle through every native interaction category and verify frame, text, visibility, and diff-skip.
    for (raw, expected_frame) in [
        ("[E] TRAVEL", "computer"),
        ("[E] SHOP", "shop"),
        ("[E] OPEN", "open"),
        ("[E] TALK", "talk"),
        ("[E] Pick up Synth Pistol", "pickup"),
        ("[E] Equip Synth Shotgun", "guns"),
        ("[E] USE", "use"),
    ] {
        state.set_interact_prompt_text(Some(raw));
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String(expected_frame.to_string()),
            "raw={raw}"
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String(raw.to_ascii_uppercase()),
            "raw={raw}"
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(true),
            "raw={raw}"
        );

        let calls = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            driver.avm_calls_total(),
            calls,
            "unchanged use_prompt must diff-skip with 0 AVM1 calls"
        );
    }

    // Clearing back to `None` resets `p1.tools` to `"none"`, clears `desc`, and hides the clip.
    state.set_interact_prompt_text(None);
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player.get_variable(handle, "p1.tools.frame").unwrap(),
        AsValue::String("none".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools.desc").unwrap(),
        AsValue::String(String::new())
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools._visible").unwrap(),
        AsValue::Bool(false)
    );

    // Explicit `"none"` or blank frame also clears cleanly.
    state = state.with_use_prompt(Some(UsePromptState::new("shop", "[E] SHOP")));
    driver.sync_state(&mut player, &state).unwrap();
    state = state.with_use_prompt(Some(UsePromptState::new("none", "")));
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player.get_variable(handle, "p1.tools.frame").unwrap(),
        AsValue::String("none".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools.desc").unwrap(),
        AsValue::String(String::new())
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools._visible").unwrap(),
        AsValue::Bool(false)
    );
}

// ------------------------------------------------------------------------------------------------ real BL2 HUD GPU test

fn find_local_ui_run_dir() -> Option<PathBuf> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent()?.parent()?;
    let run_dir = repo_root.join("local").join("ui").join("run");
    if run_dir.join("UI_HUD").join("HUD.swf").is_file() {
        Some(run_dir)
    } else {
        None
    }
}

fn read_texture_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
) -> Vec<u8> {
    let width = texture.width();
    let height = texture.height();
    let bytes_per_pixel = 4u32;
    let unpadded_bpr = width * bytes_per_pixel;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bpr = unpadded_bpr.div_ceil(align) * align;
    let buf_size = u64::from(padded_bpr) * u64::from(height);

    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("hud_movie test readback"),
        size: buf_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("hud_movie test copy"),
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bpr),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);

    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().expect("staging buffer map failed");

    let mapped = slice.get_mapped_range().expect("staging buffer mapped range");
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for y in 0..height as usize {
        let src_start = y * padded_bpr as usize;
        let dst_start = y * unpadded_bpr as usize;
        rgba[dst_start..dst_start + unpadded_bpr as usize]
            .copy_from_slice(&mapped[src_start..src_start + unpadded_bpr as usize]);
    }
    drop(mapped);
    staging.unmap();
    rgba
}

fn composite_hud_over_backdrop(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    compositor: &UiCompositor,
    hud_view: &wgpu::TextureView,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hud_movie composite target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("hud_movie composite pass"),
    });
    {
        // Clear to a dark Sanctuary-like slate background so HUD colors and semi-transparent glows read clearly.
        let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("hud_movie backdrop clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.06,
                        g: 0.08,
                        b: 0.11,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
    }
    compositor.encode(device, &mut encoder, &target_view, hud_view);
    queue.submit([encoder.finish()]);
    read_texture_rgba(device, queue, &target)
}

fn load_virtual_hud_assets(run_dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut assets = BTreeMap::new();
    for rel in [
        "SharedWillowComponents/SharedWillowComponents.swf",
        "SharedComponents/ConsoleComponents.swf",
        "gfxfontlib.swf",
        "UI_HUD/gfxfontlib.swf",
        "UI_HUD_AAIcons/AA-Siren.swf",
    ] {
        let full = run_dir.join(rel);
        if full.is_file() {
            assets.insert(
                rel.to_string(),
                std::fs::read(&full).expect("failed to read local UI SWF"),
            );
        }
    }
    assets
}

/// Offscreen GPU smoke test driving the REAL converted Borderlands 2 `UI_HUD/HUD.swf` + virtual
/// component/font/icon libraries in `RuffleMoviePlayer::new_wgpu` at 1280x720.
///
/// Run with:
/// `cargo test -p ow-host --locked -j 8 -- --ignored hud_movie::tests`
///
/// Optionally set `OW_DUMP_HUD_PNG=<temp-dir-outside-git>` to save composited 1280x720 PNG frames
/// for visual inspection.
#[test]
#[ignore]
fn real_bl2_hud_renders_maya_level_8_phaselock_on_wgpu() {
    use crate::executor::block_on;

    let Some(run_dir) = find_local_ui_run_dir() else {
        eprintln!("skipping real_bl2_hud_renders_maya_level_8_phaselock_on_wgpu: local/ui/run/UI_HUD/HUD.swf missing");
        return;
    };

    let hud_bytes = std::fs::read(run_dir.join("UI_HUD").join("HUD.swf"))
        .expect("failed to read local/ui/run/UI_HUD/HUD.swf");
    let virtual_assets = load_virtual_hud_assets(&run_dir);
    assert!(
        virtual_assets.len() >= 4,
        "expected HUD virtual libraries in {}",
        run_dir.display()
    );

    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()
    .or_else(|| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })
    .expect("no GPU or fallback adapter available");

    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ow-host real hud smoke test"),
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .expect("failed to request wgpu device");

    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));

    let (w, h) = (1280u32, 720u32);
    let mut player = RuffleMoviePlayer::new_wgpu(
        instance,
        adapter,
        device.clone(),
        queue.clone(),
        (w, h),
    )
    .expect("new_wgpu must succeed");
    player
        .register_virtual_assets(virtual_assets)
        .expect("register_virtual_assets must succeed");

    let handle = player
        .load(&MovieDescriptor::new("UI_HUD/HUD.swf", hud_bytes))
        .expect("UI_HUD/HUD.swf must load cleanly");

    let mut driver = Bl2HudDriver::new(handle);
    let mut state = Bl2HudState::default();
    state.health = 248.0;
    state.max_health = 320.0;
    state.shield = Some(142.0);
    state.max_shield = Some(180.0);
    state.weapon_family = WeaponFamily::Pistol;
    state.ammo_in_clip = 14;
    state.ammo_clip_size = 18;
    state.ammo_reserve = Some(260);
    state.grenades = 3;
    state.grenades_max = 4;
    state.level = 8;
    state.xp_fraction = 0.68;
    state.class_mod_text = "Siren".to_string();
    state.mission_tracker = Some(MissionTrackerState::new(
        "Plan B",
        vec![MissionTrackerLine::new("Talk to Scooter", false, false)],
    ));

    // Step 55 frames (~1.83 s at 30 fps) so boot-in intro animations, 1.5 s 3D-turn settle delay,
    // and AA-Siren.swf loadMovie settle completely.
    for _ in 0..HUD_PREWARM_FRAMES {
        driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
    }
    assert!(driver.is_booted(), "UI_HUD.HUD must boot to 16_9 / p1");
    assert!(driver.is_3d_turn_applied(), "3D cluster turn must apply after boot");

    // Verify real AVM1 clip frames and text readbacks inside UI_HUD.HUD!
    assert_eq!(
        player.get_variable(handle, "p1._name").unwrap(),
        AsValue::String("p1".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.character._currentframe").unwrap(),
        AsValue::Number(6.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.health._currentframe").unwrap(),
        AsValue::Number(f64::from(bar_frame_down(248.0 / 320.0)))
    );
    assert_eq!(
        player.get_variable(handle, "p1.shield._currentframe").unwrap(),
        AsValue::Number(f64::from(bar_frame_down(142.0 / 180.0)))
    );
    assert_eq!(
        player.get_variable(handle, "p1.bullets._currentframe").unwrap(),
        AsValue::Number(f64::from(bar_frame_down(14.0 / 18.0)))
    );
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown._currentframe").unwrap(),
        AsValue::Number(100.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility._currentframe").unwrap(),
        AsValue::Number(1.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.levelClassMod.level.text").unwrap(),
        AsValue::String("08".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.health.health_disp.text").unwrap(),
        AsValue::String("248".to_string())
    );

    let compositor = UiCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);

    // Render Shot 1: Maya Level 8, Phaselock Ready.
    let raw_tex_ready = player.render_to_texture(handle).unwrap();
    let raw_rgba_ready = read_texture_rgba(&device, &queue, &raw_tex_ready);
    let non_transparent_ready = raw_rgba_ready
        .chunks_exact(4)
        .filter(|px| px[3] > 16)
        .count();
    assert!(
        non_transparent_ready > 5_000,
        "expected substantial rendered HUD pixels, got {non_transparent_ready}"
    );
    let view_ready = raw_tex_ready.create_view(&wgpu::TextureViewDescriptor::default());
    let comp_ready = composite_hud_over_backdrop(&device, &queue, &compositor, &view_ready, w, h);

    // Switch to Shot 2: Phaselock ACTIVE (emblem frame 3, bar draining, gold flame icon frame 2) + Shotgun!
    state.weapon_family = WeaponFamily::Shotgun;
    state.ammo_in_clip = 6;
    state.ammo_clip_size = 8;
    state.ammo_reserve = Some(84);
    state.skill_active_remaining = Some(0.60);
    state.skill_cooldown_remaining = 1.0;
    for _ in 0..3 {
        driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
    }
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility._currentframe").unwrap(),
        AsValue::Number(3.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.bar._currentframe").unwrap(),
        AsValue::Number(f64::from(action_skill_active_bar_frame(0.60)))
    );
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown._currentframe").unwrap(),
        AsValue::Number(2.0)
    );
    let view_active = player.render_to_texture_view(handle).unwrap();
    let comp_active = composite_hud_over_backdrop(&device, &queue, &compositor, &view_active, w, h);

    // Verify Shot 2 actually differs visually from Shot 1 (Phaselock emblem + gold icon + shotgun HUD).
    let diff_pixels = comp_ready
        .chunks_exact(4)
        .zip(comp_active.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        diff_pixels > 2_000,
        "expected Phaselock active HUD render to differ from ready state, got {diff_pixels} changed pixels"
    );

    // Optional visual dump outside git when requested via OW_DUMP_HUD_PNG.
    if let Ok(dump_dir) = std::env::var("OW_DUMP_HUD_PNG") {
        let dir = PathBuf::from(dump_dir);
        std::fs::create_dir_all(&dir).expect("create dump dir");
        let p1 = dir.join("bl2_hud_ready.png");
        let p2 = dir.join("bl2_hud_phaselock_active.png");
        std::fs::write(&p1, ow_assets::png::encode(w, h, &comp_ready).unwrap()).unwrap();
        std::fs::write(&p2, ow_assets::png::encode(w, h, &comp_active).unwrap()).unwrap();
        eprintln!("wrote HUD inspection PNGs: {} and {}", p1.display(), p2.display());
    }

    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    assert!(
        errors.lock().unwrap().is_empty(),
        "unexpected wgpu validation errors: {:?}",
        errors.lock().unwrap()
    );
}

#[test]
#[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
fn real_bl2_hud_p1_tools_frame_labels_and_text_render() {
    use crate::executor::block_on;

    let Some(run_dir) = find_local_ui_run_dir() else {
        panic!("local/ui/run/UI_HUD/HUD.swf missing");
    };
    let hud_bytes = std::fs::read(run_dir.join("UI_HUD").join("HUD.swf")).unwrap();
    let virtual_assets = load_virtual_hud_assets(&run_dir);

    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()
    .or_else(|| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })
    .expect("no GPU or fallback adapter available");

    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ow-host p1.tools test"),
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .unwrap();

    let (w, h) = (1280u32, 720u32);
    let mut player = RuffleMoviePlayer::new_wgpu(
        instance,
        adapter,
        device.clone(),
        queue.clone(),
        (w, h),
    )
    .unwrap();
    player.register_virtual_assets(virtual_assets).unwrap();
    let handle = player
        .load(&MovieDescriptor::new("UI_HUD/HUD.swf", hud_bytes))
        .unwrap();

    let mut driver = Bl2HudDriver::new(handle);
    let mut state = Bl2HudState::default();
    for _ in 0..HUD_PREWARM_FRAMES {
        driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
    }
    assert!(driver.is_booted());

    // 1. Verify every p1.tools frame label in real UI_HUD.HUD.
    let expected_labels: &[(&str, f64)] = &[
        ("none", 1.0),
        ("use", 2.0),
        ("smash", 3.0),
        ("objective", 4.0),
        ("open", 5.0),
        ("drive", 6.0),
        ("flip", 7.0),
        ("guns", 8.0),
        ("talk", 9.0),
        ("bountyboard", 10.0),
        ("computer", 11.0),
        ("heal", 12.0),
        ("shop", 13.0),
        ("cannotUse", 14.0),
        ("full", 15.0),
        ("pickup", 55.0),
        ("full_static", 56.0),
        ("full_ammo", 57.0),
        ("full_weapon", 58.0),
        ("trade", 59.0),
    ];
    for &(label, expected_frame) in expected_labels {
        let _ = player
            .invoke(handle, "p1.tools.gotoAndStop", &[AsValue::String(label.to_string())])
            .unwrap();
        let cur = player.get_variable(handle, "p1.tools._currentframe").unwrap();
        eprintln!("label={label} -> _currentframe={cur:?}");
        assert_eq!(cur, AsValue::Number(expected_frame), "label {label}");
    }

    // Check position & 3D turn properties
    let p1x = player.get_variable(handle, "p1._x").unwrap();
    let p1y = player.get_variable(handle, "p1._y").unwrap();
    let p1xs = player.get_variable(handle, "p1._xscale").unwrap();
    let tx = player.get_variable(handle, "p1.tools._x").unwrap();
    let ty = player.get_variable(handle, "p1.tools._y").unwrap();
    let tyrot = player.get_variable(handle, "p1.tools._yrotation").unwrap();
    let tvis = player.get_variable(handle, "p1.tools._visible").unwrap();
    let tb = player.get_bounds(handle, "p1.tools").unwrap();
    eprintln!("p1=({p1x:?}, {p1y:?}, xs={p1xs:?}) tools=({tx:?}, {ty:?}, yrot={tyrot:?}, vis={tvis:?}, bounds={tb:?})");

    // Return `p1.tools` to `"none"` after the direct label-enumeration loop so the driver's cache
    // matches the clip state before testing `Bl2HudDriver::sync_state` transitions.
    let _ = player
        .invoke(handle, "p1.tools.gotoAndStop", &[AsValue::String("none".to_string())])
        .unwrap();

    // 2. Capture clean baseline with `use_prompt: None`.
    let compositor = UiCompositor::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb);
    state.set_interact_prompt_text(None);
    driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
    assert_eq!(
        player.get_variable(handle, "p1.tools._currentframe").unwrap(),
        AsValue::Number(1.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools._visible").unwrap(),
        AsValue::Bool(false)
    );
    let none_tex = player.render_to_texture(handle).unwrap();
    let none_rgba = read_texture_rgba(&device, &queue, &none_tex);

    let cases: &[(&str, &str, f64)] = &[
        ("[E] TRAVEL", "computer", 11.0),
        ("[E] USE", "use", 2.0),
        ("[E] SHOP", "shop", 13.0),
        ("[E] OPEN", "open", 5.0),
        ("[E] TALK", "talk", 9.0),
        ("[E] Pick up Synth Pistol", "pickup", 55.0),
        ("[E] Equip Synth Rifle", "guns", 8.0),
    ];
    let dump_dir = std::env::var("OW_DUMP_TOOLS_PNG").ok().map(PathBuf::from);
    if let Some(ref d) = dump_dir {
        std::fs::create_dir_all(d).unwrap();
    }

    let count_tools_diff = |rgba: &[u8]| -> (usize, usize) {
        let mut icon_diff = 0usize;
        let mut text_diff = 0usize;
        for y in 410..500u32 {
            for x in 650..1080u32 {
                let idx = ((y * w + x) * 4) as usize;
                if rgba[idx..idx + 4] != none_rgba[idx..idx + 4] {
                    if x < 704 {
                        icon_diff += 1;
                    } else {
                        text_diff += 1;
                    }
                }
            }
        }
        (icon_diff, text_diff)
    };

    for &(prompt_text, expected_label, expected_frame) in cases {
        state.set_interact_prompt_text(Some(prompt_text));
        assert_eq!(
            state.use_prompt.as_ref().map(|p| p.frame.as_str()),
            Some(expected_label)
        );
        // Single tick MUST immediately render BOTH the glowing blue icon AND crisp white text
        // (including on `"use"` where Frame 2 DoAction would otherwise wait a frame).
        driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.tools._currentframe").unwrap(),
            AsValue::Number(expected_frame),
            "prompt={prompt_text}"
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String(prompt_text.to_string()),
            "prompt={prompt_text}"
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(true),
            "prompt={prompt_text}"
        );

        let raw_tex = player.render_to_texture(handle).unwrap();
        let raw_rgba = read_texture_rgba(&device, &queue, &raw_tex);
        let (icon_diff, text_diff) = count_tools_diff(&raw_rgba);
        eprintln!(
            "case ({expected_label}, {prompt_text:?}): frame={expected_frame} icon_diff={icon_diff} text_diff={text_diff}"
        );
        assert!(
            icon_diff > 400,
            "expected visible glowing blue icon for {expected_label} on frame 0, got {icon_diff} px"
        );
        assert!(
            text_diff > 400,
            "expected visible white desc text for {prompt_text:?} on frame 0, got {text_diff} px"
        );

        if let Some(ref d) = dump_dir {
            let view = raw_tex.create_view(&wgpu::TextureViewDescriptor::default());
            let comp = composite_hud_over_backdrop(&device, &queue, &compositor, &view, w, h);
            let path = d.join(format!("tools_{expected_label}.png"));
            std::fs::write(&path, ow_assets::png::encode(w, h, &comp).unwrap()).unwrap();
        }
    }

    // Clear back to None: frame 1, empty desc, hidden, and zero residual pixels in `p1.tools` box.
    state.set_interact_prompt_text(None);
    driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
    assert_eq!(
        player.get_variable(handle, "p1.tools._currentframe").unwrap(),
        AsValue::Number(1.0)
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools.desc").unwrap(),
        AsValue::String(String::new())
    );
    assert_eq!(
        player.get_variable(handle, "p1.tools._visible").unwrap(),
        AsValue::Bool(false)
    );
    let cleared_tex = player.render_to_texture(handle).unwrap();
    let cleared_rgba = read_texture_rgba(&device, &queue, &cleared_tex);
    let (icon_rem, text_rem) = count_tools_diff(&cleared_rgba);
    assert_eq!(
        (icon_rem, text_rem),
        (0, 0),
        "clearing use_prompt must leave zero residual p1.tools pixels"
    );

    // Re-show after clearing (`None -> Some("[E] USE")`) to confirm re-entry renders icon + text immediately.
    state.set_interact_prompt_text(Some("[E] USE"));
    driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
    let reuse_tex = player.render_to_texture(handle).unwrap();
    let reuse_rgba = read_texture_rgba(&device, &queue, &reuse_tex);
    let (reuse_icon, reuse_text) = count_tools_diff(&reuse_rgba);
    assert!(
        reuse_icon > 400 && reuse_text > 400,
        "re-showing [E] USE after None must render icon ({reuse_icon}) and text ({reuse_text}) immediately"
    );
}

// ------------------------------------------------------------------------------------------------ Lane WD7: 6-Vault-Hunter icons, active drain & kill-skill buff slots

#[test]
fn vault_hunter_icon_maps_all_six_classes_and_defaults_to_siren() {
    assert_eq!(HudVaultHunterIcon::default(), HudVaultHunterIcon::Siren);
    assert_eq!(HudVaultHunterIcon::all().len(), 6);

    let expected: &[(HudVaultHunterIcon, u32, &str, &str, &str, u32, Option<&str>)] = &[
        (
            HudVaultHunterIcon::Siren,
            6,
            "aa",
            MAYA_SKILL_ICON_PATH,
            "siren_action",
            3,
            Some("p1.activeAbility.bar"),
        ),
        (
            HudVaultHunterIcon::Commando,
            2,
            "soldier",
            COMMANDO_SKILL_ICON_PATH,
            "soldier_action",
            5,
            Some("p1.activeAbility.bar"),
        ),
        (
            HudVaultHunterIcon::Gunzerker,
            3,
            "merc",
            GUNZERKER_SKILL_ICON_PATH,
            "merc_action",
            9,
            Some("p1.activeAbility.bar"),
        ),
        (
            HudVaultHunterIcon::Assassin,
            4,
            "assassin",
            ASSASSIN_SKILL_ICON_PATH,
            "assassin_action",
            7,
            None,
        ),
        (
            HudVaultHunterIcon::Mechromancer,
            6,
            "aa",
            MECHROMANCER_SKILL_ICON_PATH,
            "dlc",
            11,
            Some("p1.activeAbility.placeholderTexture"),
        ),
        (
            HudVaultHunterIcon::Psycho,
            6,
            "aa",
            PSYCHO_SKILL_ICON_PATH,
            "dlc",
            11,
            Some("p1.activeAbility.placeholderTexture"),
        ),
    ];

    for &(icon, char_frame, char_label, icon_path, active_label, active_frame, bar_path) in expected {
        assert_eq!(icon.character_frame(), char_frame, "{icon:?}");
        assert_eq!(icon.character_label(), char_label, "{icon:?}");
        assert_eq!(icon.skill_icon_path(), icon_path, "{icon:?}");
        assert_eq!(icon.active_ability_label(), active_label, "{icon:?}");
        assert_eq!(icon.active_ability_frame(), active_frame, "{icon:?}");
        assert_eq!(icon.active_ability_bar_path(), bar_path, "{icon:?}");
    }
    assert_eq!(
        HudVaultHunterIcon::Mechromancer.dlc_active_bar_swf_path(),
        Some("UI_Tulip_HUD_AABar/Mechromancer.swf")
    );
    assert_eq!(
        HudVaultHunterIcon::Psycho.dlc_active_bar_swf_path(),
        Some("UI_Lilac_HUD_AABar/Psycho.swf")
    );
    assert_eq!(HudVaultHunterIcon::Siren.dlc_active_bar_swf_path(), None);
}

#[test]
fn skill_class_overlay_drives_all_six_classes_active_drain_and_nan_safety() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.MockHud6Classes",
            build_synthetic_mock_hud_swf(),
        ))
        .unwrap();

    let mut driver: Bl2HudMovieDriver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    let state = Bl2HudState::default();
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert_eq!(driver.class_icon(), HudVaultHunterIcon::Siren);
    assert_eq!(driver.class_icon_frame(), MAYA_CHARACTER_FRAME);
    assert_eq!(driver.active_buff_count(), 0);

    // Cycle through all 6 Vault Hunters with active-duration drain & verify frame/icon/bar readback.
    for icon in HudVaultHunterIcon::all() {
        let overlay = Bl2HudSkillClassOverlay {
            class_icon: icon,
            action_skill_active_frac: Some(0.60),
            active_buffs: Vec::new(),
            shield_breaking_pulse: false,
        };
        driver.apply_skill_class_state(&overlay);
        assert_eq!(driver.class_icon(), icon);
        assert_eq!(driver.class_icon_frame(), icon.character_frame());
        driver.sync_state(&mut player, &state).unwrap();

        assert_eq!(
            player.get_variable(handle, "p1.character.frame").unwrap(),
            AsValue::Number(f64::from(icon.character_frame())),
            "{icon:?}"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.character.cooldown.icon.placeholderTexture.loadedUrl")
                .unwrap(),
            AsValue::String(icon.skill_icon_path().to_string()),
            "{icon:?}"
        );
        assert_eq!(
            player.get_variable(handle, "p1.activeAbility.frame").unwrap(),
            AsValue::String(icon.active_ability_label().to_string()),
            "{icon:?}"
        );
        assert_eq!(
            player.get_variable(handle, "p1.character.cooldown.frame").unwrap(),
            AsValue::Number(2.0),
            "active action skill must hold gold/flame cooldown frame 2 for {icon:?}"
        );
        if let Some(bar_path) = icon.active_ability_bar_path() {
            assert_eq!(
                player.get_variable(handle, &format!("{bar_path}.frame")).unwrap(),
                AsValue::Number(f64::from(action_skill_active_bar_frame(0.60))),
                "{icon:?} bar_path={bar_path}"
            );
        }

        // Unchanged overlay + state must diff-skip with 0 extra AVM1 bridge calls.
        let calls_before = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            driver.avm_calls_total(),
            calls_before,
            "unchanged overlay for {icon:?} must issue 0 AVM1 calls"
        );
    }

    // Active-duration clamping & NaN / +/-Infinity safety on Gunzerker (`p1.activeAbility.bar`).
    for (raw_frac, expected_bar_frame) in [
        (1.75_f32, 1.0_f64),
        (0.50_f32, 50.0_f64),
        (-0.25_f32, 100.0_f64),
        (f32::NAN, 100.0_f64),
        (f32::INFINITY, 100.0_f64),
        (f32::NEG_INFINITY, 100.0_f64),
    ] {
        driver.apply_skill_class_state(&Bl2HudSkillClassOverlay {
            class_icon: HudVaultHunterIcon::Gunzerker,
            action_skill_active_frac: Some(raw_frac),
            active_buffs: Vec::new(),
            shield_breaking_pulse: false,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.activeAbility.bar.frame").unwrap(),
            AsValue::Number(expected_bar_frame),
            "raw_frac={raw_frac:?}"
        );
    }

    // Ending active duration (`None`) clears `p1.activeAbility` back to `"none"` and shows cooldown recharge.
    let mut cd_state = Bl2HudState::default();
    cd_state.skill_cooldown_remaining = 0.5;
    driver.apply_skill_class_state(&Bl2HudSkillClassOverlay {
        class_icon: HudVaultHunterIcon::Commando,
        action_skill_active_frac: None,
        active_buffs: Vec::new(),
        shield_breaking_pulse: false,
    });
    driver.sync_state(&mut player, &cd_state).unwrap();
    assert_eq!(
        player.get_variable(handle, "p1.activeAbility.frame").unwrap(),
        AsValue::String("none".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "p1.character.cooldown.frame").unwrap(),
        AsValue::Number(f64::from(action_skill_cooldown_frame(0.5)))
    );

    // Clearing the overlay returns control cleanly to `Bl2HudState` (backwards compatibility).
    driver.clear_skill_class_state();
    let custom_state = Bl2HudState::default().with_class_icon(HudVaultHunterIcon::Assassin);
    driver.sync_state(&mut player, &custom_state).unwrap();
    assert_eq!(driver.class_icon(), HudVaultHunterIcon::Assassin);
    assert_eq!(driver.class_icon_frame(), 4);
    assert_eq!(
        player.get_variable(handle, "p1.character.frame").unwrap(),
        AsValue::Number(4.0)
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.character.cooldown.icon.placeholderTexture.loadedUrl")
            .unwrap(),
        AsValue::String(ASSASSIN_SKILL_ICON_PATH.to_string())
    );
}

#[test]
fn kill_skill_buff_slots_cap_at_five_clamp_nan_and_drive_shield_break_pulse() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.MockHudBuffsAndShield",
            build_synthetic_mock_hud_swf(),
        ))
        .unwrap();

    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    let state = Bl2HudState::default();
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

    // Push 7 synthetic buffs -> must cap cleanly at MAX_HUD_SKILL_BUFF_SLOTS (5).
    let seven_buffs = vec![
        HudSkillBuffSlot::new("SynthBuff1", 1.0, 0, false),
        HudSkillBuffSlot::new("SynthBuff2", 0.5, 3, false),
        HudSkillBuffSlot::new("SynthDebuff3", 0.25, 1, true),
        HudSkillBuffSlot::new("SynthBuff4", f32::NAN, 12, false),
        HudSkillBuffSlot::new("SynthBuff5", 1.8, 99, true),
        HudSkillBuffSlot::new("SynthOverflow6", 0.9, 5, false),
        HudSkillBuffSlot::new("SynthOverflow7", 0.4, 2, false),
    ];
    let overlay = Bl2HudSkillClassOverlay {
        class_icon: HudVaultHunterIcon::Mechromancer,
        action_skill_active_frac: None,
        active_buffs: seven_buffs,
        shield_breaking_pulse: true,
    };
    driver.apply_skill_class_state(&overlay);
    assert_eq!(driver.active_buff_count(), MAX_HUD_SKILL_BUFF_SLOTS);
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(driver.active_buff_count(), 5);

    let expected_slots: &[(usize, &str, u32, &str)] = &[
        (1, "triggeredSkills", 1, ""),
        (2, "triggeredSkills", bar_frame_down(0.5), "3"),
        (3, "flaskBuff", bar_frame_down(0.25), "1"),
        (4, "triggeredSkills", 100, "12"), // NaN clamps to 0.0 -> frame 100
        (5, "flaskBuff", 1, "99"),         // 1.8 clamps to 1.0 -> frame 1
    ];
    for &(slot_idx, expected_label, expected_cd, expected_stacks) in expected_slots {
        let base = format!("p1.triggeredSkills.rush{slot_idx}");
        assert_eq!(
            player.get_variable(handle, &format!("{base}.frame")).unwrap(),
            AsValue::String(expected_label.to_string()),
            "slot {slot_idx}"
        );
        assert_eq!(
            player.get_variable(handle, &format!("{base}._visible")).unwrap(),
            AsValue::Bool(true),
            "slot {slot_idx}"
        );
        assert_eq!(
            player.get_variable(handle, &format!("{base}.cooldown.frame")).unwrap(),
            AsValue::Number(f64::from(expected_cd)),
            "slot {slot_idx}"
        );
        assert_eq!(
            player.get_variable(handle, &format!("{base}.stackingText.text")).unwrap(),
            AsValue::String(expected_stacks.to_string()),
            "slot {slot_idx}"
        );
    }

    // Shield-breaking pulse fired on rising edge (`false -> true`).
    assert_eq!(
        player.get_variable(handle, "p1.shielddown.playFrame").unwrap(),
        AsValue::String("go".to_string())
    );

    // Steady overlay with `shield_breaking_pulse: true` must diff-skip (0 AVM1 calls).
    let calls_steady = driver.avm_calls_total();
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(driver.avm_calls_total(), calls_steady);

    // Shrink from 5 buffs down to 1 buff -> slots 2..=5 reset to `"none"` & `_visible = false`.
    driver.apply_skill_class_state(&Bl2HudSkillClassOverlay {
        class_icon: HudVaultHunterIcon::Mechromancer,
        action_skill_active_frac: None,
        active_buffs: vec![HudSkillBuffSlot::new("SynthBuff1", 0.75, 2, false)],
        shield_breaking_pulse: false,
    });
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(driver.active_buff_count(), 1);
    assert_eq!(
        player.get_variable(handle, "p1.triggeredSkills.rush1._visible").unwrap(),
        AsValue::Bool(true)
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush1.cooldown.frame")
            .unwrap(),
        AsValue::Number(f64::from(bar_frame_down(0.75)))
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush1.stackingText.text")
            .unwrap(),
        AsValue::String("2".to_string())
    );
    for cleared_idx in 2..=MAX_HUD_SKILL_BUFF_SLOTS {
        let base = format!("p1.triggeredSkills.rush{cleared_idx}");
        assert_eq!(
            player.get_variable(handle, &format!("{base}.frame")).unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, &format!("{base}._visible")).unwrap(),
            AsValue::Bool(false)
        );
    }

    // Backwards compatibility: `Bl2HudState::default()` + `apply_skill_class_overlay` caps buffs at 5
    // and preserves explicit legacy `character_frame` / `skill_icon_path` when `class_icon` stays Siren.
    let mut legacy_state = Bl2HudState::default();
    assert_eq!(legacy_state.class_icon, HudVaultHunterIcon::Siren);
    assert_eq!(legacy_state.character_frame, MAYA_CHARACTER_FRAME);
    assert_eq!(legacy_state.skill_icon_path.as_deref(), Some(MAYA_SKILL_ICON_PATH));
    assert!(legacy_state.active_buffs.is_empty());
    assert!(!legacy_state.shield_breaking_pulse);

    legacy_state.apply_skill_class_overlay(&overlay);
    assert_eq!(legacy_state.class_icon, HudVaultHunterIcon::Mechromancer);
    assert_eq!(legacy_state.character_frame, 6);
    assert_eq!(legacy_state.active_buffs.len(), MAX_HUD_SKILL_BUFF_SLOTS);
    assert!(legacy_state.shield_breaking_pulse);
}

#[test]
#[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
fn real_bl2_hud_six_vault_hunter_icons_active_drain_and_kill_skill_buffs() {
    let Some(run_dir) = find_local_ui_run_dir() else {
        panic!("local/ui/run/UI_HUD/HUD.swf missing");
    };
    let hud_bytes = std::fs::read(run_dir.join("UI_HUD").join("HUD.swf")).unwrap();
    let virtual_assets = load_virtual_hud_assets(&run_dir);

    let mut player = RuffleMoviePlayer::new_headless();
    player.register_virtual_assets(virtual_assets).unwrap();
    let handle = player
        .load(&MovieDescriptor::new("UI_HUD/HUD.swf", hud_bytes))
        .unwrap();

    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    let state = Bl2HudState::default();
    for _ in 0..10 {
        if driver.tick(&mut player, &state, 1.0 / 30.0).unwrap() {
            break;
        }
    }
    assert!(driver.is_booted(), "real UI_HUD/HUD.swf must boot cleanly");

    // 1. Verify authored `p1.character` frame labels in real UI_HUD.HUD.
    let character_labels: &[(&str, f64)] = &[
        ("none", 1.0),
        ("soldier", 2.0),
        ("merc", 3.0),
        ("assassin", 4.0),
        ("siren", 5.0),
        ("aa", 6.0),
    ];
    for &(label, expected_frame) in character_labels {
        let _ = player
            .invoke(handle, "p1.character.gotoAndStop", &[AsValue::String(label.to_string())])
            .unwrap();
        let cur = player.get_variable(handle, "p1.character._currentframe").unwrap();
        eprintln!("p1.character label={label} -> _currentframe={cur:?}");
        assert_eq!(cur, AsValue::Number(expected_frame), "p1.character label {label}");
    }

    // 2. Verify authored `p1.activeAbility` frame labels in real UI_HUD.HUD.
    let active_labels: &[(&str, f64)] = &[
        ("none", 1.0),
        ("siren_action", 3.0),
        ("soldier_action", 5.0),
        ("assassin_action", 7.0),
        ("merc_action", 9.0),
        ("dlc", 11.0),
    ];
    for &(label, expected_frame) in active_labels {
        let _ = player
            .invoke(
                handle,
                "p1.activeAbility.gotoAndStop",
                &[AsValue::String(label.to_string())],
            )
            .unwrap();
        let cur = player
            .get_variable(handle, "p1.activeAbility._currentframe")
            .unwrap();
        eprintln!("p1.activeAbility label={label} -> _currentframe={cur:?}");
        assert_eq!(
            cur,
            AsValue::Number(expected_frame),
            "p1.activeAbility label {label}"
        );
    }

    // 3. Verify authored `p1.triggeredSkills.rush1` frame labels in real UI_HUD.HUD.
    let rush_labels: &[(&str, f64)] = &[
        ("none", 1.0),
        ("on", 2.0),
        ("none_triggered", 3.0),
        ("respondSkills", 4.0),
        ("triggeredSkills", 5.0),
        ("flaskBuff", 6.0),
        ("purchased", 7.0),
    ];
    for &(label, expected_frame) in rush_labels {
        let _ = player
            .invoke(
                handle,
                "p1.triggeredSkills.rush1.gotoAndStop",
                &[AsValue::String(label.to_string())],
            )
            .unwrap();
        let cur = player
            .get_variable(handle, "p1.triggeredSkills.rush1._currentframe")
            .unwrap();
        eprintln!("p1.triggeredSkills.rush1 label={label} -> _currentframe={cur:?}");
        assert_eq!(
            cur,
            AsValue::Number(expected_frame),
            "p1.triggeredSkills.rush1 label {label}"
        );
    }

    // Reset clips back to baseline before testing `Bl2HudDriver::apply_skill_class_state`.
    let _ = player
        .invoke(handle, "p1.character.gotoAndStop", &[AsValue::Number(6.0)])
        .unwrap();
    let _ = player
        .invoke(handle, "p1.activeAbility.gotoAndStop", &[AsValue::String("none".to_string())])
        .unwrap();
    let _ = player
        .invoke(
            handle,
            "p1.triggeredSkills.rush1.gotoAndStop",
            &[AsValue::String("none".to_string())],
        )
        .unwrap();

    // 4. Drive all 6 Vault Hunter icons, active-duration drain, 5 kill-skill buffs & shield break pulse.
    let sample_buffs = vec![
        HudSkillBuffSlot::new("KillSkill1", 0.90, 0, false),
        HudSkillBuffSlot::new("KillSkill2", 0.60, 4, false),
        HudSkillBuffSlot::new("FlaskDebuff3", 0.40, 2, true),
        HudSkillBuffSlot::new("KillSkill4", 0.20, 10, false),
        HudSkillBuffSlot::new("KillSkill5", 0.05, 1, false),
        HudSkillBuffSlot::new("Overflow6", 1.0, 9, false),
    ];
    for (idx, icon) in HudVaultHunterIcon::all().into_iter().enumerate() {
        let overlay = Bl2HudSkillClassOverlay {
            class_icon: icon,
            action_skill_active_frac: Some(0.65),
            active_buffs: sample_buffs.clone(),
            shield_breaking_pulse: idx == 0,
        };
        driver.apply_skill_class_state(&overlay);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        let cur_char = player
            .get_variable(handle, "p1.character._currentframe")
            .unwrap();
        let cur_cd = player
            .get_variable(handle, "p1.character.cooldown._currentframe")
            .unwrap();
        let cur_aa = player
            .get_variable(handle, "p1.activeAbility._currentframe")
            .unwrap();
        eprintln!(
            "driver {icon:?}: character={cur_char:?} cooldown={cur_cd:?} activeAbility={cur_aa:?} buffs={}",
            driver.active_buff_count()
        );
        assert_eq!(cur_char, AsValue::Number(f64::from(icon.character_frame())));
        assert_eq!(cur_cd, AsValue::Number(2.0));
        assert_eq!(cur_aa, AsValue::Number(f64::from(icon.active_ability_frame())));
        assert_eq!(driver.class_icon_frame(), icon.character_frame());
        assert_eq!(driver.active_buff_count(), 5);

        if let Some(bar_path) = icon.active_ability_bar_path() {
            let cur_bar = player
                .get_variable(handle, &format!("{bar_path}._currentframe"))
                .unwrap();
            assert_eq!(
                cur_bar,
                AsValue::Number(f64::from(action_skill_active_bar_frame(0.65))),
                "{icon:?} bar {bar_path}"
            );
        }
    }

    // Verify rush1..=rush5 real Ruffle frames, cooldown bars, and stackingText readbacks.
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush1._currentframe")
            .unwrap(),
        AsValue::Number(5.0) // "triggeredSkills"
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush2.cooldown._currentframe")
            .unwrap(),
        AsValue::Number(f64::from(bar_frame_down(0.60)))
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush2.stackingText.text")
            .unwrap(),
        AsValue::String("4".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush3._currentframe")
            .unwrap(),
        AsValue::Number(6.0) // "flaskBuff"
    );

    // Clear active skill + buffs and confirm clean return to idle frames.
    driver.apply_skill_class_state(&Bl2HudSkillClassOverlay {
        class_icon: HudVaultHunterIcon::Siren,
        action_skill_active_frac: None,
        active_buffs: Vec::new(),
        shield_breaking_pulse: false,
    });
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert_eq!(driver.active_buff_count(), 0);
    assert_eq!(
        player
            .get_variable(handle, "p1.activeAbility._currentframe")
            .unwrap(),
        AsValue::Number(1.0)
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.character.cooldown._currentframe")
            .unwrap(),
        AsValue::Number(100.0)
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush1._currentframe")
            .unwrap(),
        AsValue::Number(1.0)
    );
}

// ------------------------------------------------------------------------------------------------ Lane WE4: 6-class AA icons & zero magenta buff placeholders

#[test]
fn kill_skill_buff_slots_load_class_icon_into_placeholder_texture_and_hide_when_none() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.MockHudBuffPlaceholder",
            build_synthetic_mock_hud_swf(),
        ))
        .unwrap();

    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    let mut state = Bl2HudState::default();
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

    // 1. Active buffs on Commando load `UI_HUD_AAIcons/AA-Commando.swf` into `rush1..=rush2.placeholderTexture`.
    driver.apply_skill_class_state(&Bl2HudSkillClassOverlay {
        class_icon: HudVaultHunterIcon::Commando,
        action_skill_active_frac: None,
        active_buffs: vec![
            HudSkillBuffSlot::new("SynthKill1", 0.85, 0, false),
            HudSkillBuffSlot::new("SynthDebuff2", 0.50, 3, true),
        ],
        shield_breaking_pulse: false,
    });
    driver.sync_state(&mut player, &state).unwrap();
    for slot_idx in 1..=2 {
        let ph = format!("p1.triggeredSkills.rush{slot_idx}.placeholderTexture");
        assert_eq!(
            player.get_variable(handle, &format!("{ph}._visible")).unwrap(),
            AsValue::Bool(true),
            "slot {slot_idx}"
        );
        assert_eq!(
            player.get_variable(handle, &format!("{ph}.loadedUrl")).unwrap(),
            AsValue::String(COMMANDO_SKILL_ICON_PATH.to_string()),
            "slot {slot_idx}"
        );
    }

    // Steady-state diff-skipping issues ZERO additional AVM1 calls.
    let calls_after_commando = driver.avm_calls_total();
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(driver.avm_calls_total(), calls_after_commando);

    // 2. Switching class to Assassin while buffs remain active refreshes `rush1.placeholderTexture` to AA-Assassin.
    driver.apply_skill_class_state(&Bl2HudSkillClassOverlay {
        class_icon: HudVaultHunterIcon::Assassin,
        action_skill_active_frac: Some(0.70),
        active_buffs: vec![HudSkillBuffSlot::new("SynthKill1", 0.85, 1, false)],
        shield_breaking_pulse: false,
    });
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush1.placeholderTexture.loadedUrl")
            .unwrap(),
        AsValue::String(ASSASSIN_SKILL_ICON_PATH.to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush2._visible")
            .unwrap(),
        AsValue::Bool(false)
    );

    // 3. With no icon SWF path (`skill_icon_path: None`), `rush1.placeholderTexture` is explicitly hidden
    //    so the baked magenta placeholder square never renders.
    driver.clear_skill_class_state();
    state.skill_icon_path = None;
    state.active_buffs = vec![HudSkillBuffSlot::new("SynthNoIcon", 0.60, 2, false)];
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush1._visible")
            .unwrap(),
        AsValue::Bool(true)
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.triggeredSkills.rush1.placeholderTexture._visible")
            .unwrap(),
        AsValue::Bool(false)
    );
}

fn find_real_bl2_cooked_dir() -> Option<PathBuf> {
    let root = std::env::var_os("OW_BL2_ROOT")
        .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| {
            [
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
            ]
            .into_iter()
            .find(|p| p.is_dir())
        })?;
    let cooked = ow_core::install::cooked_or_join(&root).ok()?;
    cooked.is_dir().then_some(cooked)
}

fn count_pure_magenta_pixels(rgba: &[u8]) -> usize {
    rgba.chunks_exact(4)
        .filter(|px| px[3] > 16 && px[0] > 220 && px[1] < 40 && px[2] > 220)
        .count()
}

fn crop_region_rgba(rgba: &[u8], width: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for y in y0..y1 {
        let row_start = ((y * width + x0) * 4) as usize;
        let row_end = ((y * width + x1) * 4) as usize;
        out.extend_from_slice(&rgba[row_start..row_end]);
    }
    out
}

/// Real-install wgpu verification for Lane WE4:
/// 1. Converts the HUD bundle via `ow_assets::swf_movie::convert_hud_bundle` (staging all 4 base
///    Vault Hunter AA icons + optional Tulip/Lilac DLC icons).
/// 2. Renders Commando, Assassin, Gunzerker, Siren (plus DLC classes when installed) with active
///    `p1.triggeredSkills.rush1..=rush3` buffs on `wgpu` at 1280x720.
/// 3. Verifies:
///    - ZERO pure-magenta placeholder pixels (`R > 220 && G < 40 && B > 220`) anywhere on the HUD.
///    - Each class loads its real `AA-*.swf` into `p1.character.cooldown.icon.placeholderTexture`
///      and `p1.triggeredSkills.rush1.placeholderTexture`.
///    - Distinct classes produce distinct rendered `p1.character` icon pixels (no shared fallback).
///    - Missing/unset icon SWF hides `rush1.placeholderTexture` with 0 magenta pixels.
#[test]
#[ignore = "requires installed Borderlands 2 packages (Startup.upk, WillowGame.upk, optional DLCs)"]
fn real_bl2_hud_renders_six_classes_and_active_buffs_with_zero_magenta_placeholders() {
    use crate::executor::block_on;

    let cooked = find_real_bl2_cooked_dir()
        .expect("Borderlands 2 CookedPCConsole not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");
    let bundle = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
        .expect("convert_hud_bundle must succeed on local BL2 install");

    let expected_base = [
        HudVaultHunterIcon::Siren,
        HudVaultHunterIcon::Commando,
        HudVaultHunterIcon::Gunzerker,
        HudVaultHunterIcon::Assassin,
    ];
    for icon in expected_base {
        assert!(
            bundle.virtual_assets.contains_key(icon.skill_icon_path()),
            "convert_hud_bundle must stage {}",
            icon.skill_icon_path()
        );
    }

    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()
    .or_else(|| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })
    .expect("no GPU or fallback adapter available");

    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ow-host we4 6-class hud pixel test"),
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .expect("failed to request wgpu device");

    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));

    let (w, h) = (1280u32, 720u32);
    let mut player = RuffleMoviePlayer::new_wgpu(
        instance,
        adapter,
        device.clone(),
        queue.clone(),
        (w, h),
    )
    .expect("new_wgpu must succeed");
    player
        .register_virtual_assets(bundle.virtual_assets.clone())
        .expect("register_virtual_assets must succeed");

    let handle = player
        .load(&MovieDescriptor::new("UI_HUD/HUD.swf", bundle.hud_swf.clone()))
        .expect("UI_HUD/HUD.swf must load cleanly");

    let mut driver = Bl2HudDriver::new(handle);
    let mut state = Bl2HudState::default();
    state.health = 248.0;
    state.max_health = 320.0;
    state.shield = Some(142.0);
    state.max_shield = Some(180.0);
    state.level = 8;
    state.xp_fraction = 0.68;

    for _ in 0..HUD_PREWARM_FRAMES {
        driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
    }
    assert!(driver.is_booted(), "UI_HUD.HUD must boot");
    assert!(driver.is_3d_turn_applied(), "3D turn must apply after prewarm");

    let sample_buffs = vec![
        HudSkillBuffSlot::new("KillSkill1", 0.85, 0, false),
        HudSkillBuffSlot::new("KillSkill2", 0.60, 3, false),
        HudSkillBuffSlot::new("FlaskBuff3", 0.40, 2, true),
    ];

    let mut classes_to_test: Vec<HudVaultHunterIcon> = expected_base.to_vec();
    for dlc_icon in [HudVaultHunterIcon::Mechromancer, HudVaultHunterIcon::Psycho] {
        if bundle.virtual_assets.contains_key(dlc_icon.skill_icon_path()) {
            classes_to_test.push(dlc_icon);
        }
    }

    let mut char_crops: Vec<(HudVaultHunterIcon, Vec<u8>)> = Vec::new();
    for &icon in &classes_to_test {
        driver.apply_skill_class_state(&Bl2HudSkillClassOverlay {
            class_icon: icon,
            action_skill_active_frac: None,
            active_buffs: sample_buffs.clone(),
            shield_breaking_pulse: false,
        });
        for _ in 0..3 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }

        let char_url = player
            .get_variable(handle, "p1.character.cooldown.icon.placeholderTexture._url")
            .unwrap();
        let rush1_url = player
            .get_variable(handle, "p1.triggeredSkills.rush1.placeholderTexture._url")
            .unwrap();
        let expected_leaf = icon
            .skill_icon_path()
            .rsplit('/')
            .next()
            .unwrap()
            .to_ascii_lowercase();

        let raw_tex = player.render_to_texture(handle).unwrap();
        let raw_rgba = read_texture_rgba(&device, &queue, &raw_tex);
        let magenta_total = count_pure_magenta_pixels(&raw_rgba);
        // Bottom-left region covering `p1.character` and bottom-center covering `p1.triggeredSkills`.
        let char_crop = crop_region_rgba(&raw_rgba, w, 0, 520, 360, 720);
        let buff_crop = crop_region_rgba(&raw_rgba, w, 300, 520, 980, 720);
        let magenta_char = count_pure_magenta_pixels(&char_crop);
        let magenta_buff = count_pure_magenta_pixels(&buff_crop);

        println!(
            "WE4 wgpu {icon:?}: char_url={char_url:?} rush1_url={rush1_url:?} magenta(total={magenta_total}, char={magenta_char}, buff={magenta_buff})"
        );

        match &char_url {
            AsValue::String(u) => assert!(
                u.to_ascii_lowercase().ends_with(&expected_leaf),
                "{icon:?} p1.character icon did not load {expected_leaf}, got {u}"
            ),
            other => panic!("{icon:?} unexpected char_url {other:?}"),
        }
        match &rush1_url {
            AsValue::String(u) => assert!(
                u.to_ascii_lowercase().ends_with(&expected_leaf),
                "{icon:?} rush1 icon did not load {expected_leaf}, got {u}"
            ),
            other => panic!("{icon:?} unexpected rush1_url {other:?}"),
        }
        assert_eq!(
            magenta_total, 0,
            "{icon:?} rendered {magenta_total} pure-magenta placeholder pixels!"
        );
        char_crops.push((icon, char_crop));
    }

    // Verify base classes produce genuinely distinct action-skill icon pixels (no shared fallback).
    for i in 0..expected_base.len() {
        for j in (i + 1)..expected_base.len() {
            let (icon_a, crop_a) = &char_crops[i];
            let (icon_b, crop_b) = &char_crops[j];
            let diff = crop_a
                .chunks_exact(4)
                .zip(crop_b.chunks_exact(4))
                .filter(|(a, b)| a != b)
                .count();
            println!("WE4 icon diff {icon_a:?} vs {icon_b:?}: {diff} differing pixels");
            assert!(
                diff > 100,
                "expected distinct action-skill icon pixels for {icon_a:?} vs {icon_b:?}, got only {diff}"
            );
        }
    }

    // Verify missing/unstaged icon SWF fallback hides `rush1.placeholderTexture` with 0 magenta pixels.
    driver.clear_skill_class_state();
    let mut missing_state = state.clone();
    missing_state.skill_icon_path = Some("UI_HUD_AAIcons/AA-NonExistent.swf".to_string());
    missing_state.active_buffs = vec![HudSkillBuffSlot::new("MissingIconBuff", 0.75, 1, false)];
    for _ in 0..3 {
        driver.tick(&mut player, &missing_state, 1.0 / 30.0).unwrap();
    }
    let missing_tex = player.render_to_texture(handle).unwrap();
    let missing_rgba = read_texture_rgba(&device, &queue, &missing_tex);
    let missing_magenta = count_pure_magenta_pixels(&missing_rgba);
    println!("WE4 wgpu missing-icon fallback: magenta_total={missing_magenta}");
    assert_eq!(
        missing_magenta, 0,
        "missing-icon buff fallback must render 0 pure-magenta pixels"
    );

    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    assert!(
        errors.lock().unwrap().is_empty(),
        "unexpected wgpu validation errors: {:?}",
        errors.lock().unwrap()
    );
}

// ------------------------------------------------------------------------------------------------ Lane WD-1: In-world Weapon_Card ground loot popup & rich minimap overlays

/// Builds a minimal synthetic 1-frame SWF with real nested `MovieClip`s `p1`, `p1.minimapEcho`,
/// and `p1.minimapEcho.minimap` so `_root.__ow_weapon_card` and
/// `p1.minimapEcho.minimap.__ow_mm_extra` vector drawing can be verified headlessly in Ruffle
/// without any game bytes (AGENTS.md rule 9).
fn build_synthetic_wd1_minimap_and_card_swf() -> Vec<u8> {
    const OP_END: u8 = 0x00;
    const OP_POP: u8 = 0x17;
    const OP_GET_VAR: u8 = 0x1C;
    const OP_GET_MEMBER: u8 = 0x4E;
    const OP_CALL_METHOD: u8 = 0x52;
    const OP_PUSH: u8 = 0x96;

    struct MiniAsm(Vec<u8>);
    impl MiniAsm {
        fn new() -> Self {
            Self(Vec::new())
        }
        fn op(&mut self, c: u8) {
            self.0.push(c);
        }
        fn push_str(&mut self, s: &str) {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            self.0.push(OP_PUSH);
            self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
            self.0.extend_from_slice(&p);
        }
        fn push_i32(&mut self, v: i32) {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            self.0.push(OP_PUSH);
            self.0.extend_from_slice(&5u16.to_le_bytes());
            self.0.extend_from_slice(&p);
        }
        fn create_mc(&mut self, parent: &[&str], name: &str, depth: i32) {
            self.push_i32(depth);
            self.push_str(name);
            self.push_i32(2);
            self.push_str("_root");
            self.op(OP_GET_VAR);
            for seg in parent {
                self.push_str(seg);
                self.op(OP_GET_MEMBER);
            }
            self.push_str("createEmptyMovieClip");
            self.op(OP_CALL_METHOD);
            self.op(OP_POP);
        }
    }

    let mut a = MiniAsm::new();
    a.create_mc(&[], "p1", 1);
    a.create_mc(&["p1"], "minimapEcho", 2);
    a.create_mc(&["p1", "minimapEcho"], "minimap", 3);
    a.create_mc(&["p1", "minimapEcho", "minimap"], "DirArrow", 4);
    a.create_mc(&["p1", "minimapEcho", "minimap"], "north", 5);
    a.create_mc(&["p1", "minimapEcho", "minimap"], "flash", 6);
    a.op(OP_END);

    let header = Header {
        compression: Compression::None,
        version: 9,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(1280.0),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(720.0),
        },
        frame_rate: Fixed8::from_f32(30.0),
        num_frames: 1,
    };
    let tags = vec![
        Tag::FileAttributes(FileAttributes::empty()),
        Tag::DoAction(&a.0),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("WD-1 synthetic SWF must serialize");
    out
}

#[test]
fn wd1_ground_loot_card_rarity_tiers_compare_arrows_and_hold_clamping() {
    // 1. All 7 BL2 rarity tiers (0=White .. 6=Pearlescent) map to distinct non-zero colors & hexes.
    let expected: &[(u8, &str, u32, &str)] = &[
        (0, "Common", 0xE8EEF2, "#E8EEF2"),
        (1, "Uncommon", 0x3CE04A, "#3CE04A"),
        (2, "Rare", 0x3C9BFF, "#3C9BFF"),
        (3, "Epic", 0xB45CFF, "#B45CFF"),
        (4, "Legendary", 0xFF9C20, "#FF9C20"),
        (5, "E-Tech", 0xFF42C4, "#FF42C4"),
        (6, "Pearlescent", 0x42F0FF, "#42F0FF"),
    ];
    let mut seen_rgbs = std::collections::BTreeSet::new();
    for &(tier, name, rgb, hex) in expected {
        let style = ground_loot_rarity_style(tier);
        assert_eq!(style.tier, tier);
        assert_eq!(style.name, name);
        assert_eq!(style.rgb_u32, rgb);
        assert_eq!(style.hex, hex);
        assert!(seen_rgbs.insert(rgb), "duplicate rarity RGB for tier {tier}");
    }
    // Out-of-range rarity tiers clamp cleanly to Pearlescent (6).
    for overflow in [7u8, 42, u8::MAX] {
        let clamped = ground_loot_rarity_style(overflow);
        assert_eq!(clamped, ground_loot_rarity_style(GROUND_LOOT_MAX_RARITY_TIER));
    }

    // 2. Compare delta normalization (+1 green up, -1 red down, 0 neutral).
    assert_eq!(normalize_compare_delta(1), 1);
    assert_eq!(normalize_compare_delta(12), 1);
    assert_eq!(normalize_compare_delta(0), 0);
    assert_eq!(normalize_compare_delta(-1), -1);
    assert_eq!(normalize_compare_delta(-99), -1);
    assert_eq!(compare_delta_to_arrow(1), HudLootCompareArrow::Better);
    assert_eq!(compare_delta_to_arrow(-1), HudLootCompareArrow::Worse);
    assert_eq!(compare_delta_to_arrow(0), HudLootCompareArrow::Equal);

    // 3. Hold-to-equip progress clamping (0.0..=1.0, NaN/Inf-safe) & full snapshot sanitization.
    let mut raw_stats = Vec::new();
    for i in 0..8 {
        raw_stats.push(GroundLootStatRow {
            label: format!("  Stat {i}  "),
            value_text: format!("  {i}5  "),
            compare_delta: match i % 3 {
                0 => 5,
                1 => -7,
                _ => 0,
            },
        });
    }
    let raw = GroundLootCardSnapshot {
        title: "  Synth <Blaster> & Co  ".to_string(),
        manufacturer: "  Hyperion  ".to_string(),
        item_type: "  Pistol  ".to_string(),
        rarity_tier: 99,
        required_level: 200,
        cash_value: u32::MAX,
        stat_rows: raw_stats,
        element_label: Some("  Shock  ".to_string()),
        element_rgb: Some(0xFF_58CEFF),
        red_flavor_text: Some("  Synth crimson flavor line.  ".to_string()),
        primary_prompt: "  [E]   Pick   Up  ".to_string(),
        hold_prompt: Some("  Hold   [E]   Equip  ".to_string()),
        hold_progress_0_to_1: f32::NAN,
    };
    let clean = raw.sanitized();
    assert_eq!(clean.title, "Synth <Blaster> & Co");
    assert_eq!(clean.manufacturer, "Hyperion");
    assert_eq!(clean.item_type, "Pistol");
    assert_eq!(clean.rarity_tier, GROUND_LOOT_MAX_RARITY_TIER);
    assert_eq!(clean.required_level, 99);
    assert_eq!(clean.cash_value, 99_999_999);
    assert_eq!(clean.stat_rows.len(), GROUND_LOOT_CARD_MAX_STAT_ROWS);
    assert_eq!(clean.stat_rows[0].compare_delta, 1);
    assert_eq!(clean.stat_rows[1].compare_delta, -1);
    assert_eq!(clean.stat_rows[2].compare_delta, 0);
    assert_eq!(clean.element_label.as_deref(), Some("Shock"));
    assert_eq!(clean.element_rgb, Some(0x58CEFF));
    assert_eq!(clean.resolved_element_rgb(), Some(0x58CEFF));
    assert_eq!(clean.red_flavor_text.as_deref(), Some("Synth crimson flavor line."));
    assert_eq!(clean.primary_prompt, "[E] Pick Up");
    assert_eq!(clean.hold_prompt.as_deref(), Some("Hold [E] Equip"));
    assert_eq!(clean.hold_progress_0_to_1, 0.0);

    for (raw_progress, expected_progress) in [
        (f32::NAN, 0.0f32),
        (f32::INFINITY, 0.0),
        (f32::NEG_INFINITY, 0.0),
        (-0.5, 0.0),
        (0.0, 0.0),
        (0.42, 0.42),
        (1.0, 1.0),
        (2.5, 1.0),
    ] {
        let snap = GroundLootCardSnapshot {
            hold_progress_0_to_1: raw_progress,
            ..GroundLootCardSnapshot::default()
        };
        assert!(
            (snap.sanitized_hold_progress() - expected_progress).abs() < 1e-6,
            "raw_progress={raw_progress:?} expected={expected_progress:?} got={:?}",
            snap.sanitized_hold_progress()
        );
    }

    // Default element RGB inference when `element_rgb` is None.
    let fire_inferred = GroundLootCardSnapshot {
        element_label: Some("Incendiary".to_string()),
        element_rgb: None,
        ..GroundLootCardSnapshot::default()
    };
    assert_eq!(fire_inferred.resolved_element_rgb(), Some(0xFF7624));
    let none_elem = GroundLootCardSnapshot {
        element_label: Some("None".to_string()),
        element_rgb: None,
        ..GroundLootCardSnapshot::default()
    };
    assert_eq!(none_elem.sanitized().element_label, None);
    assert_eq!(none_elem.resolved_element_rgb(), None);
}

#[test]
fn wd1_weapon_card_overlay_renders_updates_hold_progress_diff_skips_and_hides_cleanly() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.Wd1WeaponCard",
            build_synthetic_mock_hud_swf(),
        ))
        .unwrap();

    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    let mut state = Bl2HudState::default();

    // 1. Idle HUD without a ground loot card must NOT allocate `__ow_weapon_card`.
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert_eq!(driver.ground_loot_card(), None);
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}._visible"))
            .unwrap(),
        AsValue::Undefined
    );

    // 2. Show a complete Legendary Weapon_Card with 5 stat rows, element + RGB, red flavor text,
    //    primary prompt, and `Hold [E] Equip` at progress 0.0.
    let mut card = GroundLootCardSnapshot {
        title: "Synth <Hornet> Prototype".to_string(),
        manufacturer: "Dahl".to_string(),
        item_type: "Pistol".to_string(),
        rarity_tier: 4,
        required_level: 12,
        cash_value: 1250,
        stat_rows: vec![
            GroundLootStatRow::new("Damage", "88", 1),
            GroundLootStatRow::new("Accuracy", "92.4", -1),
            GroundLootStatRow::new("Fire Rate", "7.2", 0),
            GroundLootStatRow::new("Reload Speed", "1.6", 1),
            GroundLootStatRow::new("Magazine Size", "24", -1),
        ],
        element_label: Some("Corrosive".to_string()),
        element_rgb: Some(0x6CEE42),
        red_flavor_text: Some("Synth red text line.".to_string()),
        primary_prompt: "[E] Pick Up".to_string(),
        hold_prompt: Some("Hold [E] Equip".to_string()),
        hold_progress_0_to_1: 0.0,
    };
    driver.set_ground_loot_card(Some(&card));
    assert!(driver.ground_loot_card().is_some());
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}._visible"))
            .unwrap(),
        AsValue::Bool(true)
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.rarityTier"))
            .unwrap(),
        AsValue::Number(4.0)
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.rarityHex"))
            .unwrap(),
        AsValue::String("#FF9C20".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.statCount"))
            .unwrap(),
        AsValue::Number(5.0)
    );

    let header_html = match player
        .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.header_tf.htmlText"))
        .unwrap()
    {
        AsValue::String(s) => s,
        other => panic!("expected header_tf.htmlText String, got {other:?}"),
    };
    assert!(
        header_html.contains("$WillowCompact")
            && header_html.contains("#FF9C20")
            && header_html.contains("Synth &lt;Hornet&gt; Prototype"),
        "unexpected header_html={header_html:?}"
    );
    let flavor_html = match player
        .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.flavor_tf.htmlText"))
        .unwrap()
    {
        AsValue::String(s) => s,
        other => panic!("expected flavor_tf.htmlText String, got {other:?}"),
    };
    assert!(
        flavor_html.contains("#FF3B3B") && flavor_html.contains("Synth red text line."),
        "unexpected flavor_html={flavor_html:?}"
    );
    let elem_html = match player
        .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.elem_tf.htmlText"))
        .unwrap()
    {
        AsValue::String(s) => s,
        other => panic!("expected elem_tf.htmlText String, got {other:?}"),
    };
    assert!(
        elem_html.contains("#6CEE42") && elem_html.contains("CORROSIVE"),
        "unexpected elem_html={elem_html:?}"
    );
    let prompt_html = match player
        .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.prompt_tf.htmlText"))
        .unwrap()
    {
        AsValue::String(s) => s,
        other => panic!("expected prompt_tf.htmlText String, got {other:?}"),
    };
    assert!(
        prompt_html.contains("[E] Pick Up") && prompt_html.contains("Hold [E] Equip"),
        "unexpected prompt_html={prompt_html:?}"
    );

    // Compare arrow value coloring: +1 green (#68FF82), -1 red (#FF6E6E), 0 white (#FFFFFF).
    let stat0_val = match player
        .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.stat0_val.htmlText"))
        .unwrap()
    {
        AsValue::String(s) => s,
        other => panic!("expected stat0_val String, got {other:?}"),
    };
    let stat1_val = match player
        .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.stat1_val.htmlText"))
        .unwrap()
    {
        AsValue::String(s) => s,
        other => panic!("expected stat1_val String, got {other:?}"),
    };
    let stat2_val = match player
        .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.stat2_val.htmlText"))
        .unwrap()
    {
        AsValue::String(s) => s,
        other => panic!("expected stat2_val String, got {other:?}"),
    };
    assert!(stat0_val.contains("#68FF82"), "got {stat0_val:?}");
    assert!(stat1_val.contains("#FF6E6E"), "got {stat1_val:?}");
    assert!(stat2_val.contains("#FFFFFF"), "got {stat2_val:?}");

    // Drawn vector geometry exists on `bg` and `arrows`; hold bar track visible, fill hidden at 0.0.
    let bg_bounds = player
        .get_bounds(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.bg"))
        .unwrap()
        .expect("weapon card bg must have drawn vector bounds");
    assert!(
        bg_bounds.x_max > bg_bounds.x_min + 200.0 && bg_bounds.y_max > bg_bounds.y_min + 150.0,
        "unexpected bg_bounds={bg_bounds:?}"
    );
    let arr_bounds = player
        .get_bounds(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.arrows"))
        .unwrap()
        .expect("weapon card arrows must have drawn vector bounds");
    assert!(
        arr_bounds.y_max > arr_bounds.y_min + 50.0,
        "unexpected arr_bounds={arr_bounds:?}"
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.hold_track._visible"))
            .unwrap(),
        AsValue::Bool(true)
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.hold_fill._visible"))
            .unwrap(),
        AsValue::Bool(false)
    );

    // 3. Steady tick with unchanged card emits ZERO extra AVM1 calls.
    let calls_steady = driver.avm_calls_total();
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(driver.avm_calls_total(), calls_steady);

    // 4. Hold-to-equip progress update (0.0 -> 0.5 -> 1.75 clamped -> NaN clamped) updates ONLY
    //    hold bar without redrawing card body.
    let calls_before_hold = driver.avm_calls_total();
    card.hold_progress_0_to_1 = 0.5;
    driver.set_ground_loot_card(Some(&card));
    driver.sync_state(&mut player, &state).unwrap();
    let hold_only_calls = driver.avm_calls_total() - calls_before_hold;
    assert!(
        hold_only_calls <= 4,
        "hold-progress-only update must not redraw whole card (calls={hold_only_calls})"
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.hold_fill._visible"))
            .unwrap(),
        AsValue::Bool(true)
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.hold_fill._xscale"))
            .unwrap(),
        AsValue::Number(50.0)
    );

    card.hold_progress_0_to_1 = 1.75;
    driver.set_ground_loot_card(Some(&card));
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.hold_fill._xscale"))
            .unwrap(),
        AsValue::Number(100.0)
    );

    card.hold_progress_0_to_1 = f32::NAN;
    driver.set_ground_loot_card(Some(&card));
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.hold_fill._visible"))
            .unwrap(),
        AsValue::Bool(false)
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.hold_fill._xscale"))
            .unwrap(),
        AsValue::Number(0.0)
    );

    // 5. Cycle through all 7 rarity tiers reusing the exact same persistent clip cleanly.
    for tier in 0..=GROUND_LOOT_MAX_RARITY_TIER {
        card.rarity_tier = tier;
        driver.set_ground_loot_card(Some(&card));
        driver.sync_state(&mut player, &state).unwrap();
        let style = ground_loot_rarity_style(tier);
        assert_eq!(
            player
                .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.rarityHex"))
                .unwrap(),
            AsValue::String(style.hex.to_string())
        );
    }

    // 6. Hiding via `None`, pre-ECHO (`hud_booted = false`), or boss intro card hides cleanly.
    driver.set_ground_loot_card(None);
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}._visible"))
            .unwrap(),
        AsValue::Bool(false)
    );
    let calls_hidden = driver.avm_calls_total();
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(driver.avm_calls_total(), calls_hidden);

    // Re-show and confirm boss intro hides it, then clears back to visible.
    driver.set_ground_loot_card(Some(&card));
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}._visible"))
            .unwrap(),
        AsValue::Bool(true)
    );
    state.boss_intro_card = Some(crate::overlay::BossIntroCardView {
        boss_id: "synth_boss".to_string(),
        title: "SYNTH BOSS".to_string(),
        tagline: String::new(),
        theme: crate::overlay::BossIntroCardTheme::ArcticBeast,
        progress: 0.4,
        freeze_alpha: 1.0,
    });
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}._visible"))
            .unwrap(),
        AsValue::Bool(false)
    );
    state.boss_intro_card = None;
    state.hud_booted = false;
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}._visible"))
            .unwrap(),
        AsValue::Bool(false)
    );
    state.hud_booted = true;
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}._visible"))
            .unwrap(),
        AsValue::Bool(true)
    );
}

#[test]
fn wd1_minimap_elevation_thresholds_and_loot_priority_cap() {
    // 1. Exact +/-180 uu elevation thresholds (strictly > +180 Above, strictly < -180 Below, |dz| <= 180 Level).
    assert_eq!(classify_minimap_elevation(180.01), MinimapElevation::Above);
    assert_eq!(classify_minimap_elevation(500.0), MinimapElevation::Above);
    assert_eq!(classify_minimap_elevation(180.0), MinimapElevation::Level);
    assert_eq!(classify_minimap_elevation(0.0), MinimapElevation::Level);
    assert_eq!(classify_minimap_elevation(-180.0), MinimapElevation::Level);
    assert_eq!(classify_minimap_elevation(-180.01), MinimapElevation::Below);
    assert_eq!(classify_minimap_elevation(-420.0), MinimapElevation::Below);
    assert_eq!(classify_minimap_elevation(f64::NAN), MinimapElevation::Level);
    assert_eq!(classify_minimap_elevation(f64::INFINITY), MinimapElevation::Level);
    assert_eq!(classify_minimap_elevation(f64::NEG_INFINITY), MinimapElevation::Level);

    // 2. Loot priority (higher rarity tiers beat nearby White drops) and strict cap <= 16.
    let mut markers = Vec::new();
    // 12 very close White drops (tier 0)
    for i in 0..12 {
        markers.push(MinimapExtraMarker::loot(100.0 + (i as f64) * 20.0, 0.0, 0.0, 0));
    }
    // 6 Green drops (tier 1)
    for i in 0..6 {
        markers.push(MinimapExtraMarker::loot(1200.0 + (i as f64) * 50.0, 100.0, 250.0, 1));
    }
    // 4 Blue drops (tier 2)
    for i in 0..4 {
        markers.push(MinimapExtraMarker::loot(2000.0 + (i as f64) * 50.0, -100.0, -250.0, 2));
    }
    // 3 Purple drops (tier 3)
    for i in 0..3 {
        markers.push(MinimapExtraMarker::loot(2800.0 + (i as f64) * 50.0, 200.0, 0.0, 3));
    }
    // 2 Legendary drops (tier 4)
    markers.push(MinimapExtraMarker::loot(3600.0, 0.0, 300.0, 4));
    markers.push(MinimapExtraMarker::loot(3400.0, 0.0, -300.0, 4));
    // 1 Pearlescent drop (tier 6)
    markers.push(MinimapExtraMarker::loot(4000.0, 0.0, 0.0, 6));
    // Out-of-radar Legendary & NaN drop must be ignored cleanly.
    markers.push(MinimapExtraMarker::loot(12_000.0, 0.0, 0.0, 4));
    markers.push(MinimapExtraMarker::loot(f64::NAN, 0.0, 0.0, 6));

    // Also include Enemy, NPC, and on-radar Objective with Above/Level/Below elevations.
    markers.push(MinimapExtraMarker::enemy(500.0, 0.0, 240.0));
    markers.push(MinimapExtraMarker::enemy(600.0, 0.0, 0.0));
    markers.push(MinimapExtraMarker::npc(700.0, 0.0, -240.0));
    markers.push(MinimapExtraMarker::objective(800.0, 0.0, 300.0));

    let layout = compute_hud_minimap_extra_layout(0.0, 0.0, 0.0, 0.0, &markers);
    assert_eq!(layout.loot_dots.len(), MINIMAP_MAX_LOOT_MARKERS);
    // All 16 slots go to Green+ drops (1 Pearl + 2 Orange + 3 Purple + 4 Blue + 6 Green = 16; 0 White).
    assert_eq!(layout.loot_dots[0].rarity_tier, 6);
    assert_eq!(layout.loot_dots[0].color_rgb, ground_loot_rarity_style(6).rgb_u32);
    assert_eq!(layout.loot_dots[1].rarity_tier, 4);
    assert_eq!(layout.loot_dots[2].rarity_tier, 4);
    // Closer Legendary (3400 uu -> y = -27.2) sorts ahead of farther Legendary (3600 uu -> y = -28.8).
    assert!(
        layout.loot_dots[1].y > layout.loot_dots[2].y,
        "closer Legendary must sort first: {:?}",
        (layout.loot_dots[1].y, layout.loot_dots[2].y)
    );
    assert_eq!(layout.loot_dots[1].elevation, MinimapElevation::Below);
    assert_eq!(layout.loot_dots[2].elevation, MinimapElevation::Above);
    assert!(
        layout.loot_dots.iter().all(|l| l.rarity_tier >= 1),
        "Green+ drops must outrank White trash when capping at 16"
    );

    // Elevation markers preserve Above / Level / Below across Enemy, NPC, and Objective.
    assert_eq!(layout.elevation_markers.len(), 4);
    assert_eq!(layout.elevation_markers[0].kind, MinimapExtraMarkerKind::Enemy);
    assert_eq!(layout.elevation_markers[0].elevation, MinimapElevation::Above);
    assert_eq!(layout.elevation_markers[1].kind, MinimapExtraMarkerKind::Enemy);
    assert_eq!(layout.elevation_markers[1].elevation, MinimapElevation::Level);
    assert_eq!(layout.elevation_markers[2].kind, MinimapExtraMarkerKind::Npc);
    assert_eq!(layout.elevation_markers[2].elevation, MinimapElevation::Below);
    assert_eq!(layout.elevation_markers[3].kind, MinimapExtraMarkerKind::Objective);
    assert_eq!(layout.elevation_markers[3].elevation, MinimapElevation::Above);
    assert!(layout.edge_objectives.is_empty());

    // 3. Tie-breaking by nearest distance when 24 equal-rarity Green drops compete for 16 slots.
    let mut same_tier = Vec::new();
    for i in (1..=24).rev() {
        same_tier.push(MinimapExtraMarker::loot((i as f64) * 200.0, 0.0, 0.0, 1));
    }
    let nearest_layout = compute_hud_minimap_extra_layout(0.0, 0.0, 0.0, 0.0, &same_tier);
    assert_eq!(nearest_layout.loot_dots.len(), MINIMAP_MAX_LOOT_MARKERS);
    // Nearest drop is at x = 200 uu -> iy = -1.6; 16th nearest is at x = 3200 uu -> iy = -25.6.
    assert!((nearest_layout.loot_dots[0].y - (-1.6)).abs() < 0.06);
    assert!((nearest_layout.loot_dots[15].y - (-25.6)).abs() < 0.06);
}

#[test]
fn wd1_minimap_edge_objective_clamping_and_pointing_angles_all_directions() {
    // At yaw = 0 (facing North +X), check N/S/E/W + NE/SE/SW/NW perimeter clamping & atan2_f64 angles.
    let cases: &[(&str, f64, f64, f64, f64, f64)] = &[
        ("N", 12_000.0, 0.0, 0.0, -48.0, -90.0),
        ("S", -12_000.0, 0.0, 0.0, 48.0, 90.0),
        ("E", 0.0, 12_000.0, 58.0, 0.0, 0.0),
        ("W", 0.0, -12_000.0, -58.0, 0.0, 180.0),
        ("NE", 12_000.0, 12_000.0, 48.0, -48.0, -45.0),
        ("SE", -12_000.0, 12_000.0, 48.0, 48.0, 45.0),
        ("SW", -12_000.0, -12_000.0, -48.0, 48.0, 135.0),
        ("NW", 12_000.0, -12_000.0, -48.0, -48.0, -135.0),
    ];
    for &(dir, wx, wy, exp_x, exp_y, exp_deg) in cases {
        let layout = compute_hud_minimap_extra_layout(
            0.0,
            0.0,
            0.0,
            0.0,
            &[MinimapExtraMarker::objective(wx, wy, 260.0)],
        );
        assert_eq!(layout.edge_objectives.len(), 1, "dir={dir}");
        let edge = layout.edge_objectives[0];
        assert!(
            (edge.x - exp_x).abs() < 0.06 && (edge.y - exp_y).abs() < 0.06,
            "dir={dir} clamped=({:?}, {:?}) expected=({:?}, {:?})",
            edge.x,
            edge.y,
            exp_x,
            exp_y
        );
        assert!(
            (edge.angle_deg - exp_deg).abs() < 0.05,
            "dir={dir} angle_deg={:?} expected={:?}",
            edge.angle_deg,
            exp_deg
        );
        assert_eq!(edge.elevation, MinimapElevation::Above, "dir={dir}");
    }

    // Rotated player yaw = +90 deg (facing East +Y):
    // - East objective lies straight ahead -> top center (0, -48), angle -90 deg.
    // - North objective lies to player's left -> left center (-58, 0), angle +180 deg.
    let rot_layout = compute_hud_minimap_extra_layout(
        0.0,
        0.0,
        0.0,
        90.0,
        &[
            MinimapExtraMarker::objective(0.0, 12_000.0, 0.0),
            MinimapExtraMarker::objective(12_000.0, 0.0, -300.0),
        ],
    );
    assert_eq!(rot_layout.edge_objectives.len(), 2);
    let ahead = rot_layout.edge_objectives[0];
    assert!((ahead.x - 0.0).abs() < 0.06 && (ahead.y - (-48.0)).abs() < 0.06);
    assert!((ahead.angle_deg - (-90.0)).abs() < 0.05, "ahead={ahead:?}");
    let left = rot_layout.edge_objectives[1];
    assert!((left.x - (-58.0)).abs() < 0.06 && (left.y - 0.0).abs() < 0.06);
    assert!((left.angle_deg - 180.0).abs() < 0.05, "left={left:?}");
    assert_eq!(left.elevation, MinimapElevation::Below);
}

#[test]
fn wd1_minimap_extra_overlay_driver_draws_loot_chevrons_edge_arrows_and_hides_cleanly() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.Wd1MinimapOverlay",
            build_synthetic_wd1_minimap_and_card_swf(),
        ))
        .unwrap();

    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    let mut state = Bl2HudState::default();
    state.show_minimap = true;
    state.minimap = Some(HudMinimapState {
        player_x: 0.0,
        player_y: 0.0,
        yaw_deg: 0.0,
        icons: Vec::new(),
    });

    // 1. Idle minimap with no extra markers does not allocate `__ow_mm_extra`.
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    let overlay_path = format!("p1.minimapEcho.minimap.{HUD_MINIMAP_OVERLAY_CLIP}");
    assert_eq!(
        player
            .get_variable(handle, &format!("{overlay_path}._visible"))
            .unwrap(),
        AsValue::Undefined
    );

    // 2. Push 20 synthetic loot drops + elevated enemy/NPC + off-radar NE objective.
    let mut markers = Vec::new();
    for i in 0..20 {
        let tier = if i < 2 { 4 } else if i < 8 { 2 } else { 0 };
        let z = if i == 0 { 300.0 } else { 0.0 };
        markers.push(MinimapExtraMarker::loot(400.0 + (i as f64) * 120.0, 200.0, z, tier));
    }
    markers.push(MinimapExtraMarker::enemy(1000.0, -500.0, 260.0));
    markers.push(MinimapExtraMarker::npc(-800.0, 400.0, -260.0));
    markers.push(MinimapExtraMarker::objective(10_000.0, 10_000.0, 260.0));

    let extra = HudMinimapExtraMarkers::new(0.0, markers);
    driver.set_minimap_extra_markers(Some(&extra));
    assert!(driver.minimap_extra_markers().is_some());
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

    assert_eq!(
        player
            .get_variable(handle, &format!("{overlay_path}._visible"))
            .unwrap(),
        AsValue::Bool(true)
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{overlay_path}.lootCount"))
            .unwrap(),
        AsValue::Number(MINIMAP_MAX_LOOT_MARKERS as f64)
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{overlay_path}.edgeArrowCount"))
            .unwrap(),
        AsValue::Number(1.0)
    );
    assert_eq!(
        player
            .get_variable(handle, &format!("{overlay_path}.chevronCount"))
            .unwrap(),
        AsValue::Number(4.0) // 1 elevated loot + 1 elevated enemy + 1 below NPC + 1 elevated edge objective
    );
    let angle = match player
        .get_variable(handle, &format!("{overlay_path}.edgeArrow0Angle"))
        .unwrap()
    {
        AsValue::Number(v) => v,
        other => panic!("expected Number for edgeArrow0Angle, got {other:?}"),
    };
    assert!((angle - (-45.0)).abs() < 0.05, "angle={angle:?}");

    let bounds = player
        .get_bounds(handle, &overlay_path)
        .unwrap()
        .expect("minimap extra overlay must have drawn vector bounds");
    assert!(
        bounds.x_max > bounds.x_min + 20.0 && bounds.y_max > bounds.y_min + 20.0,
        "unexpected minimap overlay bounds={bounds:?}"
    );

    // 3. Unchanged frame diff-skips with 0 extra AVM1 calls.
    let calls_steady = driver.avm_calls_total();
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(driver.avm_calls_total(), calls_steady);

    // 4. Clearing extra markers or hiding minimap hides `__ow_mm_extra` cleanly.
    driver.set_minimap_extra_markers(None);
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{overlay_path}._visible"))
            .unwrap(),
        AsValue::Bool(false)
    );

    driver.set_minimap_extra_markers(Some(&extra));
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{overlay_path}._visible"))
            .unwrap(),
        AsValue::Bool(true)
    );
    state.show_minimap = false;
    driver.sync_state(&mut player, &state).unwrap();
    assert_eq!(
        player
            .get_variable(handle, &format!("{overlay_path}._visible"))
            .unwrap(),
        AsValue::Bool(false)
    );
}
