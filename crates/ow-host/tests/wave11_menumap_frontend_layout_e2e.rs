//! WAVE 11 #7: Front-End Menumap MOTD word-wrap/multiline, non-overlapping bottom-left layout
//! bands, and transparent `lobbyMenuDeco` / `bl2logo` backdrop guard (synthetic unit + layout E2E).
//!
//! Host UI layout geometry constants exercised here are **UNVERIFIED** against the running game.
//! AI-assisted (Antigravity / Gemini Helium).

use ow_host::pause_movie::{
    Bl2FrontEndMovieDriver, DEFAULT_HEADER_SPLIT_Y_RATIO, FRONT_END_MOTD_BODY_MAX_CHARS_PER_LINE,
    FRONT_END_MOTD_BODY_MAX_LINES, FRONT_END_MOTD_VISIBLE_FRAME, FrontEndMenuState, FrontEndPage,
    format_motd_body_html, wrap_and_clamp_motd_body,
};
use ow_host::play::ui_layer::{UiLayoutRect, front_end_column_layout};
use ow_host::ui::RuffleMoviePlayer;
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};

/// Builds a minimal clean-room SWF v8 movie initializing `menu.lobbyMenuDeco` (`logo`, `bl2logo`),
/// `menu.inner.messageOfTheDay` (`inner`, `motdHeader`, `motdBody`), `menu.inner.list`, and
/// `menu.inner.menuHeader` (AGENTS.md rule 9 — zero game payloads).
fn build_synthetic_frontend_layout_swf() -> Vec<u8> {
    let mut actions: Vec<u8> = Vec::new();
    let push_str = |buf: &mut Vec<u8>, s: &str| {
        buf.push(0x96);
        let len = (s.len() + 2) as u16;
        buf.extend_from_slice(&len.to_le_bytes());
        buf.push(0x00);
        buf.extend_from_slice(s.as_bytes());
        buf.push(0x00);
    };
    let push_i32 = |buf: &mut Vec<u8>, v: i32| {
        buf.push(0x96);
        buf.extend_from_slice(&5u16.to_le_bytes());
        buf.push(0x07);
        buf.extend_from_slice(&v.to_le_bytes());
    };
    let push_bool = |buf: &mut Vec<u8>, v: bool| {
        buf.push(0x96);
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.push(0x05);
        buf.push(u8::from(v));
    };
    let new_obj = |buf: &mut Vec<u8>| {
        push_i32(buf, 0);
        push_str(buf, "Object");
        buf.push(0x40); // ActionNewObject
    };
    let get_path = |buf: &mut Vec<u8>, parts: &[&str]| {
        push_str(buf, parts[0]);
        buf.push(0x1C); // ActionGetVariable
        for &p in &parts[1..] {
            push_str(buf, p);
            buf.push(0x4E); // ActionGetMember
        }
    };
    let set_child_obj = |buf: &mut Vec<u8>, parent: &[&str], name: &str| {
        if parent.is_empty() {
            push_str(buf, name);
            new_obj(buf);
            buf.push(0x1D); // ActionSetVariable
        } else {
            get_path(buf, parent);
            push_str(buf, name);
            new_obj(buf);
            buf.push(0x4F); // ActionSetMember
        }
    };
    let set_bool_prop = |buf: &mut Vec<u8>, parent: &[&str], prop: &str, val: bool| {
        get_path(buf, parent);
        push_str(buf, prop);
        push_bool(buf, val);
        buf.push(0x4F); // ActionSetMember
    };

    set_child_obj(&mut actions, &[], "menu");
    set_child_obj(&mut actions, &["menu"], "lobbyMenuDeco");
    set_child_obj(&mut actions, &["menu", "lobbyMenuDeco"], "logo");
    set_child_obj(&mut actions, &["menu", "lobbyMenuDeco"], "bl2logo");
    set_bool_prop(&mut actions, &["menu", "lobbyMenuDeco"], "_visible", true);
    set_bool_prop(
        &mut actions,
        &["menu", "lobbyMenuDeco", "logo"],
        "_visible",
        true,
    );
    set_bool_prop(
        &mut actions,
        &["menu", "lobbyMenuDeco", "bl2logo"],
        "_visible",
        true,
    );

    // Record menu.lobbyMenuDeco.gotoAndStop(frame) argument in `_root.rec_lobby_frame`.
    {
        get_path(&mut actions, &["menu", "lobbyMenuDeco"]);
        push_str(&mut actions, "gotoAndStop");
        actions.push(0x9B); // DefineFunction
        let mut fn_hdr = Vec::new();
        fn_hdr.push(0x00); // anonymous
        fn_hdr.extend_from_slice(&1u16.to_le_bytes()); // 1 param
        fn_hdr.extend_from_slice(b"frame\0");
        let mut fn_body = Vec::new();
        push_str(&mut fn_body, "rec_lobby_frame");
        push_str(&mut fn_body, "frame");
        fn_body.push(0x1C); // ActionGetVariable
        fn_body.push(0x1D); // ActionSetVariable
        fn_hdr.extend_from_slice(&(fn_body.len() as u16).to_le_bytes());
        actions.extend_from_slice(&(fn_hdr.len() as u16).to_le_bytes());
        actions.extend_from_slice(&fn_hdr);
        actions.extend_from_slice(&fn_body);
        actions.push(0x4F); // ActionSetMember
    }

    set_child_obj(&mut actions, &["menu"], "inner");
    set_child_obj(&mut actions, &["menu", "inner"], "menuHeader");
    set_child_obj(
        &mut actions,
        &["menu", "inner", "menuHeader"],
        "menuHeaderText",
    );
    set_child_obj(&mut actions, &["menu", "inner"], "list");
    set_child_obj(&mut actions, &["menu", "inner"], "messageOfTheDay");
    set_child_obj(&mut actions, &["menu", "inner", "messageOfTheDay"], "inner");
    set_child_obj(
        &mut actions,
        &["menu", "inner", "messageOfTheDay", "inner"],
        "motdHeader",
    );
    set_child_obj(
        &mut actions,
        &["menu", "inner", "messageOfTheDay", "inner"],
        "motdBody",
    );
    set_bool_prop(
        &mut actions,
        &["menu", "inner", "messageOfTheDay"],
        "_visible",
        false,
    );
    set_bool_prop(
        &mut actions,
        &["menu", "inner", "messageOfTheDay", "inner", "motdBody"],
        "multiline",
        false,
    );
    set_bool_prop(
        &mut actions,
        &["menu", "inner", "messageOfTheDay", "inner", "motdBody"],
        "wordWrap",
        false,
    );

    actions.push(0x00); // ActionEnd

    let mut body: Vec<u8> = Vec::new();
    // Minimal 1280x720 SWF RECT + 24fps + 1 frame.
    body.extend_from_slice(&[0x78, 0x00, 0x05, 0x5F, 0x00, 0x00, 0x0F, 0xA0, 0x00]);
    body.extend_from_slice(&[0x00, 0x18, 0x01, 0x00]);
    let hdr = ((12u16) << 6) | 0x3F;
    body.extend_from_slice(&hdr.to_le_bytes());
    body.extend_from_slice(&(actions.len() as u32).to_le_bytes());
    body.extend_from_slice(&actions);
    body.extend_from_slice(&((1u16) << 6).to_le_bytes());
    body.extend_from_slice(&0u16.to_le_bytes());

    let mut swf = Vec::with_capacity(body.len() + 8);
    swf.extend_from_slice(b"FWS");
    swf.push(8);
    swf.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
    swf.extend_from_slice(&body);
    swf
}

#[test]
fn motd_body_enables_word_wrap_and_multiline_and_clamps_overflow() {
    let swf = build_synthetic_frontend_layout_swf();
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
            swf,
        ))
        .expect("load synthetic SWF");
    let mut driver = Bl2FrontEndMovieDriver::new(handle);

    let mut fe = FrontEndMenuState::new(false);
    fe.page = FrontEndPage::Main;
    // Deliberately oversized single-line MOTD (>> 74 chars) to verify wrap + clamp.
    fe.motd_body = "Live 3D Menumap active with extended status text that would otherwise overflow horizontally across the viewport and collide directly with the bottom-left logo and footer text.".to_string();

    driver
        .sync_front_end(&mut player, &fe)
        .expect("sync front-end main");

    assert_eq!(
        player
            .get_variable(
                handle,
                "menu.inner.messageOfTheDay.inner.motdBody.multiline"
            )
            .unwrap(),
        AsValue::Bool(true),
        "motdBody must enable multiline = true"
    );
    assert_eq!(
        player
            .get_variable(
                handle,
                "menu.inner.messageOfTheDay.inner.motdBody.wordWrap"
            )
            .unwrap(),
        AsValue::Bool(true),
        "motdBody must enable wordWrap = true"
    );
    assert_eq!(
        player
            .get_variable(
                handle,
                "menu.inner.messageOfTheDay.inner.motdBody.embedFonts"
            )
            .unwrap(),
        AsValue::Bool(true),
        "motdBody must keep embedFonts = true"
    );
    assert_eq!(
        player
            .get_variable(handle, "menu.inner.messageOfTheDay._visible")
            .unwrap(),
        AsValue::Bool(true)
    );
    assert_eq!(
        player
            .get_variable(handle, "menu.inner.messageOfTheDay.inner._alpha")
            .unwrap(),
        AsValue::Number(100.0)
    );
    let _ = FRONT_END_MOTD_VISIBLE_FRAME;

    let wrapped = wrap_and_clamp_motd_body(
        &fe.motd_body,
        FRONT_END_MOTD_BODY_MAX_CHARS_PER_LINE,
        FRONT_END_MOTD_BODY_MAX_LINES,
    );
    let lines: Vec<&str> = wrapped.lines().collect();
    assert!(
        lines.len() <= FRONT_END_MOTD_BODY_MAX_LINES,
        "wrapped MOTD must clamp to <= {FRONT_END_MOTD_BODY_MAX_LINES} lines, got {}",
        lines.len()
    );
    for (i, line) in lines.iter().enumerate() {
        assert!(
            line.chars().count() <= FRONT_END_MOTD_BODY_MAX_CHARS_PER_LINE,
            "MOTD line {i} exceeds {FRONT_END_MOTD_BODY_MAX_CHARS_PER_LINE} chars: {line:?}"
        );
    }
    assert!(
        lines.last().unwrap_or(&"").ends_with("..."),
        "truncated MOTD body must end with ellipsis, got {lines:?}"
    );

    // Extremely long single unbroken token must also break cleanly without overflow.
    let unbroken = "A".repeat(200);
    let unbroken_wrapped = wrap_and_clamp_motd_body(
        &unbroken,
        FRONT_END_MOTD_BODY_MAX_CHARS_PER_LINE,
        FRONT_END_MOTD_BODY_MAX_LINES,
    );
    for line in unbroken_wrapped.lines() {
        assert!(line.chars().count() <= FRONT_END_MOTD_BODY_MAX_CHARS_PER_LINE);
    }
    assert_eq!(
        unbroken_wrapped.lines().count(),
        FRONT_END_MOTD_BODY_MAX_LINES
    );

    let html = format_motd_body_html(&fe.motd_body);
    assert!(html.contains("<br/>"), "wrapped MOTD HTML must contain <br/>");
    assert!(html.contains("font face=\"$WillowBody\" size=\"13\""));
}

#[test]
fn frontend_column_layout_has_zero_pairwise_overlap_across_resolutions() {
    let resolutions = [
        (1280u32, 720u32),
        (1920u32, 1080u32),
        (2560u32, 1440u32),
        (3840u32, 2160u32),
    ];

    for (w, h) in resolutions {
        let layout = front_end_column_layout((w, h), DEFAULT_HEADER_SPLIT_Y_RATIO);
        let named: [(&str, UiLayoutRect); 6] = [
            ("header", layout.header),
            ("menu_list", layout.menu_list),
            ("motd", layout.motd),
            ("logo", layout.logo),
            ("footer", layout.footer),
            ("tooltips", layout.tooltips),
        ];

        // Every band has positive area and stays strictly inside viewport bounds.
        for (name, rect) in named {
            assert!(
                !rect.is_empty(),
                "{w}x{h} band `{name}` must be non-empty, got {rect:?}"
            );
            assert!(
                rect.right() <= w && rect.bottom() <= h,
                "{w}x{h} band `{name}` exceeds viewport bounds: {rect:?}"
            );
        }

        // Strict vertical ordering in the left column: a.bottom <= b.top.
        assert!(
            layout.header.bottom() <= layout.menu_list.y,
            "{w}x{h}: header overlaps menu_list"
        );
        assert!(
            layout.menu_list.bottom() <= layout.motd.y,
            "{w}x{h}: menu_list overlaps motd"
        );
        assert!(
            layout.motd.bottom() <= layout.logo.y,
            "{w}x{h}: motd overlaps logo"
        );
        assert!(
            layout.logo.bottom() <= layout.footer.y,
            "{w}x{h}: logo overlaps footer"
        );

        // Zero pairwise intersection across all 6 bands.
        for i in 0..named.len() {
            for j in (i + 1)..named.len() {
                let (na, a) = named[i];
                let (nb, b) = named[j];
                assert!(
                    !a.intersects(b),
                    "{w}x{h}: `{na}` ({a:?}) must NOT intersect `{nb}` ({b:?})"
                );
            }
        }
    }

    // Degenerate zero viewport returns all zero rects safely.
    let zero = front_end_column_layout((0, 0), DEFAULT_HEADER_SPLIT_Y_RATIO);
    assert_eq!(zero.menu_list, UiLayoutRect::ZERO);
    assert_eq!(zero.motd, UiLayoutRect::ZERO);
    assert_eq!(zero.logo, UiLayoutRect::ZERO);
    assert_eq!(zero.footer, UiLayoutRect::ZERO);
    assert_eq!(zero.tooltips, UiLayoutRect::ZERO);

    // Hostile NaN / Inf / out-of-range header ratios still yield non-overlapping bounds.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 2.0] {
        let l = front_end_column_layout((1920, 1080), bad);
        assert!(l.header.bottom() <= l.menu_list.y);
        assert!(l.menu_list.bottom() <= l.motd.y);
        assert!(l.motd.bottom() <= l.logo.y);
        assert!(l.logo.bottom() <= l.footer.y);
        assert!(!l.motd.intersects(l.logo));
        assert!(!l.logo.intersects(l.footer));
        assert!(!l.footer.intersects(l.tooltips));
    }
}

#[test]
fn transparent_front_end_backdrop_hides_black_plate_and_duplicate_bl2logo() {
    let swf = build_synthetic_frontend_layout_swf();
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
            swf,
        ))
        .expect("load synthetic SWF");
    let mut driver = Bl2FrontEndMovieDriver::new(handle);
    let fe = FrontEndMenuState::new(true);

    driver
        .sync_front_end(&mut player, &fe)
        .expect("sync front-end main");

    assert_eq!(
        player.get_variable(handle, "rec_lobby_frame").unwrap(),
        AsValue::String("off".to_string()),
        "lobbyMenuDeco must switch to transparent 'off' frame"
    );
    assert_eq!(
        player
            .get_variable(handle, "menu.lobbyMenuDeco._visible")
            .unwrap(),
        AsValue::Bool(false),
        "lobbyMenuDeco must be hidden so live 3D Menumap stays unobstructed"
    );
    assert_eq!(
        player
            .get_variable(handle, "menu.lobbyMenuDeco.logo._visible")
            .unwrap(),
        AsValue::Bool(false),
        "lobbyMenuDeco.logo (opaque black Shape 77) must be hidden"
    );
    assert_eq!(
        player
            .get_variable(handle, "menu.lobbyMenuDeco.bl2logo._visible")
            .unwrap(),
        AsValue::Bool(false),
        "direct lobbyMenuDeco.bl2logo must be hidden so it cannot double-draw over footer/MOTD"
    );
}
