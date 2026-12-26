//! Wave 37 Enemy Elemental Proc Icons E2E Suite (`p1.ring` & `p1.bossModule`).
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Pure-CPU synthetic CI tests (zero `wgpu`, zero raw trig, zero game-derived payloads,
//! zero `.unwrap()` / `.expect()` / `panic!` / `unsafe`).
//! Visual colors, vector glyph shapes, and stage anchors remain **UNVERIFIED** against running
//! `Borderlands2.exe`.

use ow_host::hud_movie::{
    Bl2HudDriver, Bl2HudState, BossEnemyHudState, ElementalProcKind, ElementalProcMask,
    EnemyBarHealthKind, EnemyBarThreatKind, HUD_BOSS_PROC_ICON_GAP, HUD_BOSS_PROC_ICON_ORIGIN,
    HUD_BOSS_PROC_ICON_SIZE, HUD_BOSS_PROC_ICONS_CLIP, HUD_RING_PROC_ICON_GAP,
    HUD_RING_PROC_ICON_ORIGIN, HUD_RING_PROC_ICON_SIZE, HUD_RING_PROC_ICONS_CLIP, HUD_STAGE_HEIGHT,
    HUD_STAGE_WIDTH, MAX_ELEMENTAL_PROC_ICONS, TargetEnemyHudState,
    compute_elemental_proc_badge_layouts,
};
use ow_host::overlay::BossHealthBarView;
use ow_host::ui::RuffleMoviePlayer;
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

type TestResult<T = ()> = Result<T, String>;

fn build_ring_and_boss_swf() -> TestResult<Vec<u8>> {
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

    struct Asm(Vec<u8>);
    impl Asm {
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
        fn new_clip(&mut self, parent: &str, name: &str, depth: i32) {
            self.push_i32(depth);
            self.push_str(name);
            self.push_i32(2);
            self.push_str(parent);
            self.op(OP_GET_VAR);
            self.push_str("createEmptyMovieClip");
            self.op(OP_CALL_METHOD);
            self.op(OP_POP);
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
        fn set_i32_field(&mut self, path: &[&str], field: &str, value: i32) {
            self.push_str("_root");
            self.op(OP_GET_VAR);
            for seg in path {
                self.push_str(seg);
                self.op(OP_GET_MEMBER);
            }
            self.push_str(field);
            self.push_i32(value);
            self.op(OP_SET_MEMBER);
        }
        fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
            let mut body = Asm::new();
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

    let mut a = Asm::new();
    a.new_clip("_root", "p1", 1);

    a.init_child_obj(&["p1"], "ring");
    a.attach_recorder(&["p1", "ring"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "ring"], "dangerous");
    a.attach_recorder(&["p1", "ring", "dangerous"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "ring", "dangerous"], "ename");
    a.set_i32_field(&["p1", "ring", "dangerous", "ename"], "textWidth", 110);
    a.init_child_obj(&["p1", "ring", "dangerous"], "elevel");
    a.init_child_obj(&["p1", "ring", "dangerous"], "TextBkgd");
    a.init_child_obj(&["p1", "ring"], "health");
    a.attach_recorder(&["p1", "ring", "health"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "ring"], "health_bar_unused");
    a.init_child_obj(&["p1", "ring", "health"], "bar");
    a.attach_recorder(&["p1", "ring", "health", "bar"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "ring"], "shield");
    a.attach_recorder(&["p1", "ring", "shield"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "ring"], "npc");
    a.init_child_obj(&["p1", "ring"], "minibar");

    a.init_child_obj(&["p1"], "bossModule");
    a.init_child_obj(&["p1", "bossModule"], "bossName");
    a.init_child_obj(&["p1", "bossModule"], "bossLevel");
    a.init_child_obj(&["p1", "bossModule"], "bossBar");
    a.attach_recorder(&["p1", "bossModule", "bossBar"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "bossModule"], "bossShield");
    a.attach_recorder(&["p1", "bossModule", "bossShield"], "gotoAndStop", "frame");

    a.op(OP_END);

    let header = Header {
        compression: Compression::None,
        version: 9,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(HUD_STAGE_WIDTH),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(HUD_STAGE_HEIGHT),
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
    swf::write_swf(&header, &tags, &mut out).map_err(|e| format!("write_swf failed: {e}"))?;
    Ok(out)
}

fn build_no_create_clip_swf() -> TestResult<Vec<u8>> {
    const OP_END: u8 = 0x00;
    const OP_POP: u8 = 0x17;
    const OP_GET_VAR: u8 = 0x1C;
    const OP_SET_MEMBER: u8 = 0x4F;
    const OP_CALL_METHOD: u8 = 0x52;
    const OP_PUSH: u8 = 0x96;

    let mut code = Vec::new();
    let push_str = |buf: &mut Vec<u8>, s: &str| {
        let mut p = Vec::with_capacity(s.len() + 2);
        p.push(0);
        p.extend_from_slice(s.as_bytes());
        p.push(0);
        buf.push(OP_PUSH);
        buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
        buf.extend_from_slice(&p);
    };
    let push_i32 = |buf: &mut Vec<u8>, v: i32| {
        let mut p = [0u8; 5];
        p[0] = 7;
        p[1..5].copy_from_slice(&v.to_le_bytes());
        buf.push(OP_PUSH);
        buf.extend_from_slice(&5u16.to_le_bytes());
        buf.extend_from_slice(&p);
    };

    // First create a real `p1` clip so `Bl2HudDriver::try_boot` sees `p1._name == "p1"`.
    push_i32(&mut code, 1);
    push_str(&mut code, "p1");
    push_i32(&mut code, 2);
    push_str(&mut code, "_root");
    code.push(OP_GET_VAR);
    push_str(&mut code, "createEmptyMovieClip");
    code.push(OP_CALL_METHOD);
    code.push(OP_POP);

    // Then shadow `createEmptyMovieClip` with a non-callable value so fallback variables trigger.
    push_str(&mut code, "_root");
    code.push(OP_GET_VAR);
    push_str(&mut code, "createEmptyMovieClip");
    push_i32(&mut code, 0);
    code.push(OP_SET_MEMBER);

    code.push(OP_END);

    let header = Header {
        compression: Compression::None,
        version: 9,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(HUD_STAGE_WIDTH),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(HUD_STAGE_HEIGHT),
        },
        frame_rate: Fixed8::from_f32(30.0),
        num_frames: 1,
    };
    let tags = vec![
        Tag::FileAttributes(FileAttributes::empty()),
        Tag::DoAction(&code),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).map_err(|e| format!("write_swf failed: {e}"))?;
    Ok(out)
}

fn synth_target(name: &str) -> TargetEnemyHudState {
    TargetEnemyHudState {
        display_name: name.to_string(),
        level: 8,
        health_frac: 0.72,
        shield_frac: 0.35,
        has_shield: true,
        health_kind: EnemyBarHealthKind::Flesh,
        threat: EnemyBarThreatKind::Normal,
    }
}

fn synth_boss(name: &str) -> BossEnemyHudState {
    BossEnemyHudState {
        display_name: name.to_string(),
        level: 10,
        health_frac: 0.55,
        shield_frac: 0.0,
        has_shield: false,
    }
}

fn get_bool(
    player: &mut RuffleMoviePlayer,
    handle: ow_ui::movie::MovieHandle,
    path: &str,
) -> TestResult<bool> {
    match player
        .get_variable(handle, path)
        .map_err(|e| format!("get_variable({path}): {e}"))?
    {
        AsValue::Bool(b) => Ok(b),
        other => Err(format!("expected Bool at {path}, got {other:?}")),
    }
}

fn get_num(
    player: &mut RuffleMoviePlayer,
    handle: ow_ui::movie::MovieHandle,
    path: &str,
) -> TestResult<f64> {
    match player
        .get_variable(handle, path)
        .map_err(|e| format!("get_variable({path}): {e}"))?
    {
        AsValue::Number(n) => Ok(n),
        other => Err(format!("expected Number at {path}, got {other:?}")),
    }
}

fn get_str(
    player: &mut RuffleMoviePlayer,
    handle: ow_ui::movie::MovieHandle,
    path: &str,
) -> TestResult<String> {
    match player
        .get_variable(handle, path)
        .map_err(|e| format!("get_variable({path}): {e}"))?
    {
        AsValue::String(s) => Ok(s),
        other => Err(format!("expected String at {path}, got {other:?}")),
    }
}

fn new_driver() -> TestResult<(RuffleMoviePlayer, ow_ui::movie::MovieHandle, Bl2HudDriver)> {
    let mut player = RuffleMoviePlayer::new_headless();
    let swf = build_ring_and_boss_swf()?;
    let handle = player
        .load(&MovieDescriptor::new("SynthPkg.Wave37ElemProcs", swf))
        .map_err(|e| format!("load SWF failed: {e}"))?;
    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    Ok((player, handle, driver))
}

#[test]
fn mask_algebra_colors_and_default_empty_backward_compat() -> TestResult {
    let empty = ElementalProcMask::default();
    assert!(empty.is_empty());
    assert_eq!(empty, ElementalProcMask::EMPTY);
    assert_eq!(empty.bits(), 0);
    assert_eq!(empty.count(), 0);
    assert!(empty.active_procs().is_empty());
    assert_eq!(empty.to_serialized_tokens(), "");

    let truncated = ElementalProcMask::from_bits_truncate(0xFF);
    assert_eq!(truncated.count(), MAX_ELEMENTAL_PROC_ICONS);
    assert_eq!(truncated.bits(), (1 << MAX_ELEMENTAL_PROC_ICONS) - 1);

    let mut mask = ElementalProcMask::SLAG | ElementalProcMask::FIRE;
    assert_eq!(mask.count(), 2);
    assert!(mask.contains(ElementalProcKind::Fire));
    assert!(mask.contains(ElementalProcKind::Slag));
    assert!(!mask.contains(ElementalProcKind::Shock));
    assert!(!mask.contains(ElementalProcKind::Corrosive));
    assert_eq!(
        mask.active_procs(),
        vec![ElementalProcKind::Fire, ElementalProcKind::Slag]
    );
    assert_eq!(mask.to_serialized_tokens(), "fire,slag");

    mask |= ElementalProcMask::SHOCK;
    mask.set(ElementalProcKind::Corrosive, true);
    mask.remove(ElementalProcKind::Slag);
    assert_eq!(mask.to_serialized_tokens(), "fire,shock,corrosive");

    let rebuilt = ElementalProcMask::from_boss_flags(true, false, true, true);
    assert_eq!(rebuilt.to_serialized_tokens(), "fire,corrosive,slag");
    assert_eq!(
        rebuilt.without(ElementalProcKind::Corrosive).to_serialized_tokens(),
        "fire,slag"
    );
    mask.clear();
    assert!(mask.is_empty());

    // Distinct color palette across all elemental kinds.
    let colors: Vec<u32> = ElementalProcKind::ALL
        .into_iter()
        .map(ElementalProcKind::color_rgb)
        .collect();
    for i in 0..colors.len() {
        for j in (i + 1)..colors.len() {
            assert_ne!(colors.get(i), colors.get(j));
        }
    }

    // Default Bl2HudState keeps both proc masks empty for full backward compatibility.
    let st = Bl2HudState::default();
    assert!(st.target_enemy_procs.is_empty());
    assert!(st.boss_enemy_procs.is_empty());

    // Layout math stays strictly non-overlapping and inside 1280x720 stage bounds.
    let ring_layouts = compute_elemental_proc_badge_layouts(
        truncated,
        HUD_RING_PROC_ICON_ORIGIN,
        HUD_RING_PROC_ICON_SIZE,
        HUD_RING_PROC_ICON_GAP,
    );
    assert_eq!(ring_layouts.len(), MAX_ELEMENTAL_PROC_ICONS);
    for pair in ring_layouts.windows(2) {
        if let (Some(a), Some(b)) = (pair.first(), pair.get(1)) {
            assert!(a.x + a.size <= b.x);
            assert!(b.x + b.size <= HUD_STAGE_WIDTH);
            assert!(b.y + b.size <= HUD_STAGE_HEIGHT);
        }
    }
    let boss_layouts = compute_elemental_proc_badge_layouts(
        truncated,
        HUD_BOSS_PROC_ICON_ORIGIN,
        f64::NAN,
        -10.0,
    );
    assert_eq!(boss_layouts.len(), MAX_ELEMENTAL_PROC_ICONS);
    for b in &boss_layouts {
        assert!(b.size.is_finite() && b.size > 0.0);
        assert!(b.x + b.size <= HUD_STAGE_WIDTH);
    }
    assert!(HUD_BOSS_PROC_ICON_SIZE > 0.0 && HUD_BOSS_PROC_ICON_GAP >= 0.0);

    Ok(())
}

#[test]
fn single_proc_icons_render_distinct_colors_and_glyph_metadata() -> TestResult {
    let (mut player, handle, mut driver) = new_driver()?;
    let cases = [
        (ElementalProcMask::FIRE, "fire", "FIR", "#FF6A1A", 0xFF6A1A),
        (ElementalProcMask::SHOCK, "shock", "SHK", "#38B6FF", 0x38B6FF),
        (
            ElementalProcMask::CORROSIVE,
            "corrosive",
            "COR",
            "#5CFF47",
            0x5CFF47,
        ),
        (ElementalProcMask::SLAG, "slag", "SLG", "#C05CFF", 0xC05CFF),
        (
            ElementalProcMask::EXPLOSIVE,
            "explosive",
            "EXP",
            "#FFD84D",
            0xFFD84D,
        ),
    ];

    for (mask, token, short_tag, hex, rgb) in cases {
        let mut st = Bl2HudState::default().with_target_enemy_procs(mask);
        st.target_enemy = Some(synth_target("Synth Marauder"));
        driver
            .tick(&mut player, &st, 1.0 / 30.0)
            .map_err(|e| format!("tick({token}): {e}"))?;

        assert!(get_bool(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}._visible")
        )?);
        assert_eq!(
            get_num(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.count")
            )?,
            1.0
        );
        assert_eq!(
            get_num(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.mask")
            )?,
            f64::from(mask.bits())
        );
        assert_eq!(
            get_str(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.serialized")
            )?,
            token
        );
        assert_eq!(
            get_str(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.target_bar")
            )?,
            "ring"
        );
        assert!(get_bool(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.s0_visible")
        )?);
        assert_eq!(
            get_str(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.s0_kind")
            )?,
            token
        );
        assert_eq!(
            get_str(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.s0_short_tag")
            )?,
            short_tag
        );
        assert_eq!(
            get_str(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.s0_color_hex")
            )?,
            hex
        );
        assert_eq!(
            get_num(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.s0_color_rgb")
            )?,
            f64::from(rgb)
        );
        assert!(get_bool(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.slot0._visible")
        )?);
        for i in 1..MAX_ELEMENTAL_PROC_ICONS {
            assert!(!get_bool(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.s{i}_visible")
            )?);
            assert!(!get_bool(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.slot{i}._visible")
            )?);
        }
    }

    Ok(())
}

#[test]
fn multi_proc_stacking_slag_plus_fire_and_all_four_with_diff_skip() -> TestResult {
    let (mut player, handle, mut driver) = new_driver()?;

    // Slag + Fire simultaneously -> canonical stacking order [fire, slag].
    let mut st =
        Bl2HudState::default().with_target_enemy_procs(ElementalProcMask::SLAG | ElementalProcMask::FIRE);
    st.target_enemy = Some(synth_target("Synth Bruiser"));
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick slag+fire: {e}"))?;

    assert_eq!(
        get_num(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.count")
        )?,
        2.0
    );
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.serialized")
        )?,
        "fire,slag"
    );
    let x0 = get_num(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}.s0_x"),
    )?;
    let x1 = get_num(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}.s1_x"),
    )?;
    assert!(x0 + HUD_RING_PROC_ICON_SIZE <= x1);
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.s0_kind")
        )?,
        "fire"
    );
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.s1_kind")
        )?,
        "slag"
    );
    assert!(!get_bool(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}.s2_visible")
    )?);

    // All 4 primary procs active simultaneously.
    let all_four = ElementalProcMask::FIRE
        | ElementalProcMask::SHOCK
        | ElementalProcMask::CORROSIVE
        | ElementalProcMask::SLAG;
    st.set_target_enemy_procs(all_four);
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick all four: {e}"))?;

    assert_eq!(
        get_num(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.count")
        )?,
        4.0
    );
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.serialized")
        )?,
        "fire,shock,corrosive,slag"
    );
    for (idx, tok) in ["fire", "shock", "corrosive", "slag"].iter().enumerate() {
        assert!(get_bool(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.s{idx}_visible")
        )?);
        assert_eq!(
            get_str(
                &mut player,
                handle,
                &format!("{HUD_RING_PROC_ICONS_CLIP}.s{idx}_kind")
            )?,
            *tok
        );
    }
    assert!(!get_bool(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}.s4_visible")
    )?);

    // Identical tick performs zero extra AVM1 calls.
    let calls_before = driver.avm_calls_total();
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick idle: {e}"))?;
    assert_eq!(driver.avm_calls_total(), calls_before);

    // Slag expires -> drops cleanly to 3 icons and hides slot3.
    st.set_target_enemy_procs(all_four.without(ElementalProcKind::Slag));
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick expire slag: {e}"))?;
    assert_eq!(
        get_num(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.count")
        )?,
        3.0
    );
    assert!(!get_bool(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}.s3_visible")
    )?);
    assert!(!get_bool(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}.slot3._visible")
    )?);

    Ok(())
}

#[test]
fn boss_bar_vs_target_ring_sync_and_dedupe_suppression() -> TestResult {
    let (mut player, handle, mut driver) = new_driver()?;

    // Distinct target enemy and boss display independent proc strips simultaneously.
    let mut st = Bl2HudState::default()
        .with_target_enemy_procs(ElementalProcMask::FIRE)
        .with_boss_enemy_procs(ElementalProcMask::SLAG | ElementalProcMask::CORROSIVE);
    st.target_enemy = Some(synth_target("Synth Minion"));
    st.boss_enemy = Some(synth_boss("Synth Warden"));
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick independent: {e}"))?;

    assert!(get_bool(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}._visible")
    )?);
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.serialized")
        )?,
        "fire"
    );
    assert!(get_bool(
        &mut player,
        handle,
        &format!("{HUD_BOSS_PROC_ICONS_CLIP}._visible")
    )?);
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_BOSS_PROC_ICONS_CLIP}.target_bar")
        )?,
        "bossModule"
    );
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_BOSS_PROC_ICONS_CLIP}.serialized")
        )?,
        "corrosive,slag"
    );

    // When target_enemy matches boss_enemy name, `p1.ring` is suppressed -> ring proc strip clears
    // immediately while boss proc strip stays visible.
    st.target_enemy = Some(synth_target("Synth Warden"));
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick boss dedupe: {e}"))?;
    assert!(!get_bool(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}._visible")
    )?);
    assert_eq!(
        get_num(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.count")
        )?,
        0.0
    );
    assert!(get_bool(
        &mut player,
        handle,
        &format!("{HUD_BOSS_PROC_ICONS_CLIP}._visible")
    )?);
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_BOSS_PROC_ICONS_CLIP}.serialized")
        )?,
        "corrosive,slag"
    );

    // Boss dies / clears -> boss proc strip clears immediately even if mask is still set.
    st.boss_enemy = None;
    st.target_enemy = None;
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick boss cleared: {e}"))?;
    assert!(!get_bool(
        &mut player,
        handle,
        &format!("{HUD_BOSS_PROC_ICONS_CLIP}._visible")
    )?);
    assert_eq!(
        get_num(
            &mut player,
            handle,
            &format!("{HUD_BOSS_PROC_ICONS_CLIP}.count")
        )?,
        0.0
    );
    assert_eq!(
        get_num(
            &mut player,
            handle,
            &format!("{HUD_BOSS_PROC_ICONS_CLIP}.mask")
        )?,
        0.0
    );

    Ok(())
}

#[test]
fn instant_clear_on_target_switch_expiry_and_pre_echo_gating() -> TestResult {
    let (mut player, handle, mut driver) = new_driver()?;

    // Pre-ECHO state hides proc icons cleanly.
    let mut st = Bl2HudState::default()
        .with_hud_booted(false)
        .with_target_enemy_procs(ElementalProcMask::SHOCK);
    st.target_enemy = Some(synth_target("Synth Bandit"));
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick pre-echo: {e}"))?;
    assert!(matches!(
        player.get_variable(handle, &format!("{HUD_RING_PROC_ICONS_CLIP}._visible")),
        Ok(AsValue::Undefined | AsValue::Bool(false))
    ));

    // Boot HUD -> Shock icon appears immediately.
    st.hud_booted = true;
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick booted: {e}"))?;
    assert!(get_bool(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}._visible")
    )?);
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.serialized")
        )?,
        "shock"
    );

    // Switch target to unprocced enemy -> clears immediately.
    st.target_enemy = Some(synth_target("Synth Skag"));
    st.clear_target_enemy_procs();
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick switch clean: {e}"))?;
    assert!(!get_bool(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}._visible")
    )?);
    assert_eq!(
        get_num(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.count")
        )?,
        0.0
    );

    // Apply Fire + Corrosive, then drop target without clearing mask -> still clears immediately.
    st.set_target_enemy_procs(ElementalProcMask::FIRE | ElementalProcMask::CORROSIVE);
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick re-apply: {e}"))?;
    assert_eq!(
        get_num(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.count")
        )?,
        2.0
    );

    st.target_enemy = None;
    driver
        .tick(&mut player, &st, 1.0 / 30.0)
        .map_err(|e| format!("tick drop target: {e}"))?;
    assert!(!get_bool(
        &mut player,
        handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}._visible")
    )?);
    assert_eq!(
        get_str(
            &mut player,
            handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}.serialized")
        )?,
        ""
    );

    Ok(())
}

#[test]
fn fallback_root_vars_and_dual_boss_bar_proc_mask_sync() -> TestResult {
    // 1. Minimal SWF without `createEmptyMovieClip` falls back cleanly to root variables.
    let mut fallback_player = RuffleMoviePlayer::new_headless();
    let fb_handle = fallback_player
        .load(&MovieDescriptor::new(
            "SynthPkg.Wave37NoClip",
            build_no_create_clip_swf()?,
        ))
        .map_err(|e| format!("load fallback SWF: {e}"))?;
    let mut fb_driver = Bl2HudDriver::new(fb_handle);
    fb_driver.set_apply_3d_turn(false);

    let mut st = Bl2HudState::default()
        .with_target_enemy_procs(ElementalProcMask::FIRE | ElementalProcMask::SLAG)
        .with_boss_enemy_procs(ElementalProcMask::CORROSIVE);
    st.target_enemy = Some(synth_target("Synth Psycho"));
    st.boss_enemy = Some(synth_boss("Synth Titan"));
    fb_driver
        .tick(&mut fallback_player, &st, 1.0 / 30.0)
        .map_err(|e| format!("fallback tick: {e}"))?;

    assert!(get_bool(
        &mut fallback_player,
        fb_handle,
        &format!("{HUD_RING_PROC_ICONS_CLIP}_visible")
    )?);
    assert_eq!(
        get_num(
            &mut fallback_player,
            fb_handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}_count")
        )?,
        2.0
    );
    assert_eq!(
        get_str(
            &mut fallback_player,
            fb_handle,
            &format!("{HUD_RING_PROC_ICONS_CLIP}_serialized")
        )?,
        "fire,slag"
    );
    assert_eq!(
        get_str(
            &mut fallback_player,
            fb_handle,
            &format!("{HUD_BOSS_PROC_ICONS_CLIP}_serialized")
        )?,
        "corrosive"
    );

    // 2. Dual boss bar `sync_boss_bars` writes unified `proc_mask` & `proc_tokens` and clears cleanly.
    let (mut player, handle, mut driver) = new_driver()?;
    let boss = BossHealthBarView::new("Synth Duo A", 9, 0.65, 0.0, false)
        .with_afflictions(true, false, true, true);
    let count = driver
        .sync_boss_bars(&mut player, 8, &[boss])
        .map_err(|e| format!("sync_boss_bars: {e}"))?;
    assert_eq!(count, 1);
    let expected = ElementalProcMask::FIRE | ElementalProcMask::CORROSIVE | ElementalProcMask::SLAG;
    assert_eq!(
        get_num(&mut player, handle, "__ow_boss_bar.s0_proc_mask")?,
        f64::from(expected.bits())
    );
    assert_eq!(
        get_str(&mut player, handle, "__ow_boss_bar.s0_proc_tokens")?,
        "fire,corrosive,slag"
    );

    driver
        .clear_boss_bars(&mut player)
        .map_err(|e| format!("clear_boss_bars: {e}"))?;
    assert_eq!(
        get_num(&mut player, handle, "__ow_boss_bar.s0_proc_mask")?,
        0.0
    );
    assert_eq!(
        get_str(&mut player, handle, "__ow_boss_bar.s0_proc_tokens")?,
        ""
    );

    Ok(())
}
