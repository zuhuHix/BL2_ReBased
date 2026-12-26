//! Wave 44 Opening Fix #2 end-to-end pure-CPU tests (zero `wgpu`, zero game payloads):
//! - `Hud3dWarp::clears_stage_rect` proves mathematically zero overlap between the relocated
//!   subtitle box (`x = 190..1090, y = 526..594`, 1-line `y = 546..614`, +4 px stroke pad
//!   `y <= 618`) and all 5 regions of `Hud3dWarp::default_bl2_gameplay()` (including Region 4
//!   `[0, 560, 180, 618]`), while clearing `p1.init`'s `518.0 px` progress bar (`526.0 > 518.0`).
//! - Opening 208-char speech paginates cleanly into `>= 2` compact pages of
//!   `<= SUBTITLE_MAX_PAGE_CHARS` (`104`) chars on clean sentence/word boundaries, and all 9
//!   subtitle `TextField`s lock `autoSize = "none"` and `_width = 900.0`.
//! - Fresh Level 1 (`0 XP`) HUD snapshots yield `xp_fraction == 0.0` (frame 1, empty bar) instead
//!   of inheriting `PLAY_FALLBACK_XP_FRACTION` (`0.35`).
//! - Pre-ECHO (`!hud_booted`) and active `p1.init` `"health"` bootup keep `Hud3dWarp` flat,
//!   force active/every-frame HUD cadence (never stalling on `HudCache`), scale `p1.init` at
//!   `1.25x` (`30/24`) when enabled, and keep `p1.health`, `p1.xpbar`, `p1.minimapEcho.minimap`,
//!   and `p1.MissionNotifications` hidden until `p1.init` completes.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only (AGENTS.md rule 9).

use ow_host::hud_movie::{
    Bl2HudDriver, Bl2HudState, HUD_BOOTUP_HEALTH_SWF_RATE_SCALE, HUD_XP_BAR_TOP_Y,
    HudBootupHudState, HudBootupModule, P1_INIT_CYAN_BAR_BOTTOM_Y, PLAY_FALLBACK_XP_FRACTION,
    SUBTITLE_BOTTOM_Y, SUBTITLE_BOX_H, SUBTITLE_BOX_TOP_Y, SUBTITLE_BOX_W, SUBTITLE_BOX_X,
    SUBTITLE_FONT_SIZE_PX, SUBTITLE_MAX_PAGE_CHARS, SUBTITLE_MAX_TEXT_HEIGHT_PX,
    SUBTITLE_MAX_VISIBLE_LINES, SUBTITLE_MIN_TOP_Y, SUBTITLE_SINGLE_LINE_HEIGHT_PX,
    SUBTITLE_STROKE_CARDINAL_OFFSET_PX, normalize_subtitle_whitespace, paginate_subtitle_text,
    xp_frame,
};
use ow_host::play::ui_layer::{
    WindowedUiLayer, bl2_hud_state_from_sim_snapshot, hud_bootup_forces_every_frame,
    hud_has_active_animation, should_use_flat_hud_warp,
};
use ow_host::sim::{HudSnapshot, Snapshot};
use ow_host::ui::{Hud3dWarp, RuffleMoviePlayer};
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

/// Synthetic 1-frame `UI_HUD/HUD.swf` exposing `p1` with `health`, `shield`, `bullets`,
/// `xpbar`, `levelClassMod`, `triggeredSkills`, `character`, `grenades`, `minimapEcho.minimap`,
/// `MissionNotifications`, and `init` with AVM1 method recorders (AGENTS.md rule 9; zero game
/// bytes).
fn build_synthetic_opening_hud_swf() -> Vec<u8> {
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
    a.push_i32(1);
    a.push_str("p1");
    a.push_i32(2);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("createEmptyMovieClip");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);

    for core_clip in [
        "health",
        "shield",
        "bullets",
        "xpbar",
        "levelClassMod",
        "triggeredSkills",
        "character",
        "grenades",
    ] {
        a.init_child_obj(&["p1"], core_clip);
    }

    a.init_child_obj(&["p1"], "minimapEcho");
    a.init_child_obj(&["p1", "minimapEcho"], "minimap");
    a.init_child_obj(&["p1", "minimapEcho"], "echo");
    a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndPlay", "playFrame");
    a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndStop", "stopFrame");

    a.init_child_obj(&["p1"], "MissionNotifications");
    for m in ["Module1", "Module2", "Module3", "Module4", "Module5", "Module6"] {
        a.init_child_obj(&["p1", "MissionNotifications"], m);
        a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndStop", "stopFrame");
        a.init_child_obj(&["p1", "MissionNotifications", m], "inner");
        a.attach_recorder(
            &["p1", "MissionNotifications", m, "inner"],
            "gotoAndStop",
            "stopFrame",
        );
    }

    a.init_child_obj(&["p1"], "init");
    a.attach_recorder(&["p1", "init"], "gotoAndPlay", "playFrame");
    a.attach_recorder(&["p1", "init"], "gotoAndStop", "stopFrame");
    a.init_child_obj(&["p1", "init"], "titleText");
    a.init_child_obj(&["p1", "init", "titleText"], "text");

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
    swf::write_swf(&header, &tags, &mut out).expect("synthetic opening HUD SWF must serialize");
    out
}

#[test]
fn subtitle_box_clears_all_five_gameplay_hud3d_warp_regions() {
    assert!((SUBTITLE_BOX_X - 190.0).abs() < 1e-6);
    assert!((SUBTITLE_BOX_W - 900.0).abs() < 1e-6);
    assert!((SUBTITLE_BOX_H - 68.0).abs() < 1e-6);
    assert_eq!(SUBTITLE_FONT_SIZE_PX, 20);
    assert!((SUBTITLE_SINGLE_LINE_HEIGHT_PX - 26.0).abs() < 1e-6);
    assert!((SUBTITLE_BOTTOM_Y - 572.0).abs() < 1e-6);
    assert!((SUBTITLE_BOX_TOP_Y - 546.0).abs() < 1e-6);
    assert!((P1_INIT_CYAN_BAR_BOTTOM_Y - 518.0).abs() < 1e-6);
    assert!((SUBTITLE_MIN_TOP_Y - 526.0).abs() < 1e-6);
    assert_eq!(SUBTITLE_MAX_VISIBLE_LINES, 2);
    assert!((SUBTITLE_MAX_TEXT_HEIGHT_PX - 58.0).abs() < 1e-6);
    assert_eq!(SUBTITLE_MAX_PAGE_CHARS, 104);

    // Centered horizontally at x = 640.0 with 190 px margins on both sides, 10 px clearance from
    // Region 4 (x1 = 180.0), and 8 px strict vertical clearance below `p1.init`'s 518.0 px bar.
    assert!(((SUBTITLE_BOX_X + SUBTITLE_BOX_W * 0.5) - 640.0).abs() < 1e-6);
    assert!(
        SUBTITLE_MIN_TOP_Y > P1_INIT_CYAN_BAR_BOTTOM_Y
            && SUBTITLE_MIN_TOP_Y - P1_INIT_CYAN_BAR_BOTTOM_Y >= 8.0,
        "SUBTITLE_MIN_TOP_Y ({SUBTITLE_MIN_TOP_Y}) must clear P1_INIT_CYAN_BAR_BOTTOM_Y ({P1_INIT_CYAN_BAR_BOTTOM_Y}) by >= 8 px"
    );
    assert!(SUBTITLE_MIN_TOP_Y + SUBTITLE_BOX_H < HUD_XP_BAR_TOP_Y);

    let warp = Hud3dWarp::default_bl2_gameplay();
    assert_eq!(warp.regions().len(), 5);

    // Full 2-line subtitle box: x = 190..1090, y = 526..594.
    let subtitle_rect = [
        SUBTITLE_BOX_X,
        SUBTITLE_MIN_TOP_Y,
        SUBTITLE_BOX_X + SUBTITLE_BOX_W,
        SUBTITLE_MIN_TOP_Y + SUBTITLE_BOX_H,
    ];
    assert!(
        warp.clears_stage_rect(subtitle_rect),
        "2-line subtitle box {subtitle_rect:?} must have zero overlap with all 5 Hud3dWarp regions"
    );

    // Default 1-line subtitle box (`y = 546..614`) and both cardinal & full 4 px stroke-padded
    // 1-line and 2-line boxes also clear all 5 Hud3dWarp regions (`546 + 68 + 4 = 618 <= 618`).
    let one_line_rect = [
        SUBTITLE_BOX_X,
        SUBTITLE_BOX_TOP_Y,
        SUBTITLE_BOX_X + SUBTITLE_BOX_W,
        SUBTITLE_BOX_TOP_Y + SUBTITLE_BOX_H,
    ];
    assert!(
        warp.clears_stage_rect(one_line_rect),
        "1-line subtitle box {one_line_rect:?} must clear all 5 Hud3dWarp regions"
    );
    for pad in [SUBTITLE_STROKE_CARDINAL_OFFSET_PX, 4.0] {
        let two_line_padded = [
            SUBTITLE_BOX_X - pad,
            SUBTITLE_MIN_TOP_Y - pad,
            SUBTITLE_BOX_X + SUBTITLE_BOX_W + pad,
            SUBTITLE_MIN_TOP_Y + SUBTITLE_BOX_H + pad,
        ];
        assert!(
            warp.clears_stage_rect(two_line_padded),
            "2-line +{pad} px padded subtitle box {two_line_padded:?} must clear all 5 Hud3dWarp regions"
        );
        let one_line_padded = [
            SUBTITLE_BOX_X - pad,
            SUBTITLE_BOX_TOP_Y - pad,
            SUBTITLE_BOX_X + SUBTITLE_BOX_W + pad,
            SUBTITLE_BOX_TOP_Y + SUBTITLE_BOX_H + pad,
        ];
        assert!(
            warp.clears_stage_rect(one_line_padded),
            "1-line +{pad} px padded subtitle box {one_line_padded:?} must clear all 5 Hud3dWarp regions"
        );
    }

    // Regression check: the old `x = 110..1170, y = 512..624` box collided with Region 4
    // (`[0, 560, 180, 618]`) and bottom Regions 0/1 (`y >= 618`), so `clears_stage_rect` MUST
    // reject it.
    assert!(
        !warp.clears_stage_rect([110.0, 512.0, 1170.0, 624.0]),
        "legacy x=110..1170 subtitle rect must fail clears_stage_rect"
    );
    assert!(
        !warp.clears_stage_rect([110.0, 560.0, 180.0, 596.0]),
        "Region 4 overlap must fail clears_stage_rect"
    );

    // Degenerate or non-finite rects return false; identity warp clears every valid rect.
    assert!(!warp.clears_stage_rect([200.0, 520.0, 200.0, 580.0]));
    assert!(!warp.clears_stage_rect([200.0, 580.0, 400.0, 520.0]));
    assert!(!warp.clears_stage_rect([f64::NAN, 512.0, 1090.0, 596.0]));
    assert!(!warp.clears_stage_rect([190.0, 512.0, f64::INFINITY, 596.0]));
    assert!(Hud3dWarp::identity().clears_stage_rect([0.0, 0.0, 1280.0, 720.0]));
}

#[test]
fn opening_208_char_speech_paginates_into_compact_pages_and_locks_autosize_none() {
    // 100% synthetic 208-char opening transmission (zero game dialogue).
    let speech = "Signal relay online across the northern tundra ridge while cold winds sweep over the silent outpost. \
        Follow the glowing beacon markers toward the shelter entrance. \
        Stay alert until your wrist readout settles.";
    let normalized = normalize_subtitle_whitespace(speech);
    assert_eq!(
        normalized.chars().count(),
        208,
        "synthetic opening speech must be exactly 208 chars"
    );

    let pages = paginate_subtitle_text(&normalized, SUBTITLE_MAX_PAGE_CHARS);
    assert!(
        pages.len() >= 2,
        "208-char opening speech must split into >= 2 compact pages, got {pages:?}"
    );
    for page in &pages {
        let len = page.chars().count();
        assert!(
            len > 0 && len <= SUBTITLE_MAX_PAGE_CHARS,
            "every subtitle page must be <= {SUBTITLE_MAX_PAGE_CHARS} chars, got {len}: {page:?}"
        );
        assert!(
            page.ends_with('.'),
            "multi-sentence opening speech should split cleanly on sentence boundaries, got {page:?}"
        );
    }
    assert_eq!(
        pages.join(" "),
        normalized,
        "pagination must preserve 100% of words in exact order"
    );

    // Drive through headless Ruffle + Bl2HudDriver and verify all 9 subtitle fields lock
    // `autoSize = "none"` and `_width = SUBTITLE_BOX_W` (`900.0`).
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "UI_HUD/HUD.swf",
            build_synthetic_opening_hud_swf(),
        ))
        .expect("synthetic opening HUD SWF loads");
    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);

    let mut state = Bl2HudState::default();
    state.hud_booted = false;
    state.dialog_subtitle = Some(("SynthGuide".to_string(), normalized.clone()));
    state.dialog_subtitle_duration_sec = Some(9.0);
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).expect("boot + subtitle tick"));

    assert_eq!(driver.active_subtitle_page_count(), pages.len());
    assert_eq!(driver.active_subtitle_page_index(), Some(0));
    assert!(driver.has_active_subtitle_pagination());

    const ALL_NINE_SUBTITLE_FIELDS: [&str; 9] = [
        "__ow_sub_fg",
        "__ow_sub_shadow",
        "__ow_sub_outline_n",
        "__ow_sub_outline_s",
        "__ow_sub_outline_w",
        "__ow_sub_outline_e",
        "__ow_sub_outline_ul",
        "__ow_sub_outline_ur",
        "__ow_sub_outline_dl",
    ];
    for field in ALL_NINE_SUBTITLE_FIELDS {
        assert_eq!(
            player
                .get_variable(handle, &format!("{field}.autoSize"))
                .expect("read autoSize"),
            AsValue::String("none".to_string()),
            "{field}.autoSize must be locked to \"none\""
        );
        let width = match player
            .get_variable(handle, &format!("{field}._width"))
            .expect("read _width")
        {
            AsValue::Number(v) => v,
            other => panic!("expected Number for {field}._width, got {other:?}"),
        };
        assert!(
            (width - SUBTITLE_BOX_W).abs() < 0.5,
            "{field}._width must stay locked to {SUBTITLE_BOX_W}, got {width}"
        );
        assert_eq!(
            player
                .get_variable(handle, &format!("{field}._visible"))
                .expect("read _visible"),
            AsValue::Bool(true),
            "{field} must be visible while subtitle is active"
        );
    }

    let fg_x = match player
        .get_variable(handle, "__ow_sub_fg._x")
        .expect("read __ow_sub_fg._x")
    {
        AsValue::Number(v) => v,
        other => panic!("expected Number for __ow_sub_fg._x, got {other:?}"),
    };
    assert!((fg_x - SUBTITLE_BOX_X).abs() < 0.5);
    assert!(fg_x >= 180.0, "foreground subtitle X must stay strictly right of Region 4 (180 px)");
    assert!(fg_x + SUBTITLE_BOX_W <= 1091.0, "foreground subtitle right edge must stay <= 1090 px");
}

#[test]
fn fresh_level_one_hud_snapshot_starts_with_empty_xp_bar() {
    // Live fresh Level 1 snapshot (`exp_level: Some(1)`, 0 XP).
    let mut hud = HudSnapshot::default();
    hud.health = Some(80.0);
    hud.max_health = Some(80.0);
    hud.exp_level = Some(1);

    let direct = Bl2HudState::from_play_snapshots(Some(&hud), None);
    assert_eq!(direct.level, 1);
    assert_eq!(
        direct.xp_fraction, 0.0,
        "fresh Level 1 HudSnapshot must produce empty xp_fraction 0.0, not 0.35"
    );
    assert_eq!(xp_frame(direct.xp_fraction), 1, "0.0 XP must map to empty frame 1");

    let mut snap = Snapshot::default();
    snap.hud = Some(hud);
    snap.hud_booted = true;
    let folded = bl2_hud_state_from_sim_snapshot(&snap);
    assert_eq!(folded.level, 1);
    assert_eq!(
        folded.xp_fraction, 0.0,
        "bl2_hud_state_from_sim_snapshot must yield xp_fraction 0.0 for fresh Level 1 campaign"
    );
    assert_eq!(xp_frame(folded.xp_fraction), 1);

    // Pre-ECHO snapshot without `HudSnapshot` also resets XP bar to empty (`0.0`).
    let mut pre_echo_snap = Snapshot::default();
    pre_echo_snap.hud_booted = false;
    let pre_echo_folded = bl2_hud_state_from_sim_snapshot(&pre_echo_snap);
    assert_eq!(pre_echo_folded.xp_fraction, 0.0);

    // Legacy fallback (`hud: None`) preserves Level 8 fallback XP (`0.35`).
    let fallback = Bl2HudState::from_play_snapshots(None, None);
    assert!((fallback.xp_fraction - PLAY_FALLBACK_XP_FRACTION).abs() < 1e-6);
}

#[test]
fn pre_echo_and_health_bootup_keep_hud_warp_flat_cadence_active_and_modules_hidden() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "UI_HUD/HUD.swf",
            build_synthetic_opening_hud_swf(),
        ))
        .expect("synthetic opening HUD SWF loads");
    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    driver.set_use_scaled_health_bootup(true);

    let layer = WindowedUiLayer::new();

    // 1. Pre-ECHO (`!hud_booted`): warp MUST be flat (identity) even before any bootup plays.
    let mut state = Bl2HudState::default();
    state.level = 1;
    state.xp_fraction = 0.0;
    state.hud_booted = false;
    state.show_minimap = true;
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).expect("pre-ECHO tick"));

    assert!(
        should_use_flat_hud_warp(false, Some(&state), Some(&driver)),
        "pre-ECHO (!hud_booted) must force flat Hud3dWarp"
    );
    assert!(
        !layer.effective_hud_warp_for_state(Some(&state)).is_active(),
        "WindowedUiLayer::effective_hud_warp_for_state must return flat identity when !hud_booted"
    );

    // 2. ECHO hand-off (`hud_booted: false -> true` WITH `HudBootupModule::Health`):
    //    - `p1.init._visible = true` playing `"health"`
    //    - `p1.health`, `p1.xpbar`, `p1.minimapEcho.minimap`, `p1.MissionNotifications` stay hidden
    //    - `should_use_flat_hud_warp` stays `true` (flat)
    //    - `hud_bootup_forces_every_frame` & `hud_has_active_animation` stay `true` (never stalls)
    //    - `effective_swf_advance_dt` scales at 1.25x (`30/24`)
    state.hud_booted = true;
    state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).expect("bootup start tick"));

    assert!(driver.is_health_bootup_playing());
    assert!(driver.is_hud_bootup_playing());
    assert!(
        should_use_flat_hud_warp(false, Some(&state), Some(&driver)),
        "active p1.init health bootup must keep Hud3dWarp flat"
    );
    assert!(
        hud_bootup_forces_every_frame(Some(&state), Some(&driver)),
        "active p1.init bootup must force EveryFrame cadence so HudCache never stalls"
    );
    assert!(
        hud_has_active_animation(Some(&state), Some(&state), None, None, Some(&driver), false, 0.0),
        "active p1.init bootup must keep hud_has_active_animation true"
    );

    let base_dt = 1.0_f32 / 30.0;
    let scaled_dt = driver.effective_swf_advance_dt(base_dt);
    assert!(
        (scaled_dt - base_dt * HUD_BOOTUP_HEALTH_SWF_RATE_SCALE).abs() < 1e-6,
        "scaled health bootup must advance at {HUD_BOOTUP_HEALTH_SWF_RATE_SCALE}x, got {scaled_dt}"
    );

    assert_eq!(
        player.get_variable(handle, "p1.init._visible").expect("p1.init._visible"),
        AsValue::Bool(true)
    );
    assert_eq!(
        player.get_variable(handle, "p1.init.playFrame").expect("p1.init.playFrame"),
        AsValue::String("health".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.init.titleText.text.text")
            .expect("opening title text"),
        AsValue::String("BOOT SEQUENCE INITIATED".to_string())
    );
    for hidden_path in [
        "p1.health._visible",
        "p1.xpbar._visible",
        "p1.minimapEcho.minimap._visible",
        "p1.MissionNotifications._visible",
    ] {
        assert_eq!(
            player.get_variable(handle, hidden_path).expect(hidden_path),
            AsValue::Bool(false),
            "{hidden_path} must remain hidden until p1.init reveals it progressively"
        );
    }

    // Even if simulation clears `state.hud_bootup` early, driver keeps playing and cadence stays
    // EveryFrame + warp stays flat until `p1.init` completes.
    state.hud_bootup = None;
    assert!(driver.tick(&mut player, &state, 0.25).expect("mid-bootup tick"));
    assert!(driver.is_health_bootup_playing());
    assert!(should_use_flat_hud_warp(false, Some(&state), Some(&driver)));
    assert!(hud_bootup_forces_every_frame(Some(&state), Some(&driver)));

    // 3. Complete `p1.init` `"health"` bootup -> warp restores, cadence leaves EveryFrame,
    //    `p1.init` hides, and core HUD modules restore cleanly.
    let finish_dt = HudBootupModule::Health.scaled_duration_sec() + 0.2;
    assert!(driver.tick(&mut player, &state, finish_dt).expect("bootup completion tick"));

    assert!(!driver.is_health_bootup_playing());
    assert!(!driver.is_hud_bootup_playing());
    assert!(
        !should_use_flat_hud_warp(false, Some(&state), Some(&driver)),
        "completed bootup with hud_booted=true must restore gameplay Hud3dWarp"
    );
    assert!(
        !hud_bootup_forces_every_frame(Some(&state), Some(&driver)),
        "completed bootup must release EveryFrame override"
    );
    assert!(
        layer.effective_hud_warp_for_state(Some(&state)).is_active(),
        "WindowedUiLayer::effective_hud_warp_for_state must restore 5-region gameplay warp"
    );
    assert_eq!(
        player.get_variable(handle, "p1.init._visible").expect("p1.init._visible"),
        AsValue::Bool(false)
    );
    for restored_path in [
        "p1.health._visible",
        "p1.xpbar._visible",
        "p1.minimapEcho.minimap._visible",
        "p1.MissionNotifications._visible",
    ] {
        assert_eq!(
            player.get_variable(handle, restored_path).expect(restored_path),
            AsValue::Bool(true),
            "{restored_path} must restore visible once p1.init completes"
        );
    }
}
