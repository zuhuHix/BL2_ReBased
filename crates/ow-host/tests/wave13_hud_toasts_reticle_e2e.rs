//! Wave 13 #5 — Live `HudToastQueue` Scaleform Rendering (`_root.__ow_hud_toast`) &
//! `Bl2HudState::with_reticle_feedback(&ReticleFeedbackState)` E2E Suite.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). Synthetic fixtures only (`AGENTS.md` rule 9);
//! host-tuned timings, colors, and stage coordinates remain `UNVERIFIED` against the running game.

use ow_host::hud_movie::{
    Bl2HudDriver, Bl2HudState, HudToastKind, HudToastQueue, crosshair_spread_frame,
    weapon_hud_frames,
};
use ow_host::loadout::WeaponFamily;
use ow_host::overlay::{BossIntroCardTheme, BossIntroCardView};
use ow_host::ui::RuffleMoviePlayer;
use ow_host::weapon::{ReticleFeedbackState, WeaponManufacturerFeel};
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

// ------------------------------------------------------------------------------------------------ synthetic SWF helpers (AGENTS.md rule 9)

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
        self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
        self.0.extend_from_slice(&p);
    }
    fn define_fn(&mut self, params: &[&str], body: &[u8]) {
        let mut p = Vec::new();
        p.push(0);
        p.extend_from_slice(&(params.len() as u16).to_le_bytes());
        for param in params {
            p.extend_from_slice(param.as_bytes());
            p.push(0);
        }
        p.extend_from_slice(&(body.len() as u16).to_le_bytes());
        self.0.push(OP_DEFINE_FUNCTION);
        self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
        self.0.extend_from_slice(&p);
        self.0.extend_from_slice(body);
    }
    fn push_obj_path(&mut self, path: &[&str]) {
        self.push_str("_root");
        self.op(OP_GET_VAR);
        for part in path {
            self.push_str(part);
            self.op(OP_GET_MEMBER);
        }
    }
    fn init_child_obj(&mut self, parent: &[&str], child: &str) {
        self.push_obj_path(parent);
        self.push_str(child);
        self.push_i32(0);
        self.op(OP_INIT_OBJECT);
        self.op(OP_SET_MEMBER);
    }
    fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
        self.push_obj_path(path);
        let mut body = MiniAsm::new();
        body.push_str("this");
        body.op(OP_GET_VAR);
        body.push_str(field_name);
        body.push_str("arg");
        body.op(OP_GET_VAR);
        body.op(OP_SET_MEMBER);
        body.op(OP_RETURN);
        self.push_str(method_name);
        self.define_fn(&["arg"], &body.0);
        self.op(OP_SET_MEMBER);
    }
}

fn wrap_swf(actions: &[u8]) -> Vec<u8> {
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
        Tag::DoAction(actions),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("synthetic SWF must serialize");
    out
}

fn build_synthetic_hud_swf() -> Vec<u8> {
    let mut a = MiniAsm::new();
    a.push_i32(1);
    a.push_str("p1");
    a.push_i32(2);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("createEmptyMovieClip");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);

    a.init_child_obj(&["p1"], "crosshairs");
    a.init_child_obj(&["p1", "crosshairs"], "outer");
    a.attach_recorder(&["p1", "crosshairs", "outer"], "gotoAndStop", "frame");
    a.init_child_obj(&["p1", "crosshairs", "outer"], "weapon");
    a.attach_recorder(&["p1", "crosshairs", "outer", "weapon"], "gotoAndStop", "frame");

    a.op(OP_END);
    wrap_swf(&a.0)
}

fn new_hud_driver() -> (RuffleMoviePlayer, ow_ui::movie::MovieHandle, Bl2HudDriver) {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "UI_HUD/HUD.swf",
            build_synthetic_hud_swf(),
        ))
        .expect("synthetic HUD SWF loads");
    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    (player, handle, driver)
}

// ------------------------------------------------------------------------------------------------ tests

#[test]
fn hud_toast_queue_priority_order_and_fade_alpha() {
    let mut queue = HudToastQueue::with_capacity(6);
    assert!(queue.is_empty());

    // Push in ascending importance; first becomes active, rest sort by priority_rank.
    assert!(queue.push_eridium(5).is_some());
    assert!(queue.push_challenge_completed("Synthetic Shot", Some("Rank 1")).is_some());
    assert!(queue.push_area_discovery("Synthetic Outpost").is_some());
    assert!(queue.push_badass_rank(12, 1).is_some());
    assert!(queue.push_level_up(10).is_some());

    assert_eq!(queue.active().unwrap().kind, HudToastKind::EridiumPickup);

    // Fade check near end of EridiumPickup (2.2s duration, 0.35s fade).
    queue.tick(1.0);
    assert!((queue.active().unwrap().alpha() - 1.0).abs() < 1e-5);
    queue.tick(1.025);
    let mid_alpha = queue.active().unwrap().alpha();
    assert!((mid_alpha - 0.5).abs() < 0.03, "expected ~0.5 fade alpha, got {mid_alpha}");

    // Expire active -> LevelUp promotes first, then BadassRank, AreaDiscovery, ChallengeCompleted.
    queue.tick(0.5);
    assert_eq!(queue.active().unwrap().kind, HudToastKind::LevelUp);

    queue.tick(5.0);
    assert_eq!(queue.active().unwrap().kind, HudToastKind::BadassRank);

    queue.tick(5.0);
    assert_eq!(queue.active().unwrap().kind, HudToastKind::AreaDiscovery);

    queue.tick(5.0);
    assert_eq!(queue.active().unwrap().kind, HudToastKind::ChallengeCompleted);

    queue.tick(5.0);
    assert!(queue.is_empty());
    assert!(queue.active().is_none());
}

#[test]
fn live_hud_toast_syncs_fade_priority_sanitizes_and_hides_cleanly() {
    let (mut player, handle, mut driver) = new_hud_driver();
    let state = Bl2HudState::default();

    // Boot HUD with empty queue -> no toast visible.
    driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap();
    assert_eq!(driver.active_hud_toast(&mut player).unwrap(), None);

    // Enqueue Eridium + LevelUp; Eridium becomes active, LevelUp waits to promote.
    assert!(driver.hud_toast_queue_mut().push_eridium(8).is_some());
    assert!(driver.hud_toast_queue_mut().push_level_up(11).is_some());
    driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap();

    let (kind, title, detail, alpha, rem) = driver
        .active_hud_toast(&mut player)
        .unwrap()
        .expect("eridium toast visible on _root.__ow_hud_toast");
    assert_eq!(kind, "eridium_pickup");
    assert_eq!(title, "+8 ERIDIUM");
    assert!(detail.is_empty());
    assert!((alpha - 1.0).abs() < 1e-3);
    assert!(rem > 1.8 && rem <= 2.2);
    assert_eq!(
        player.get_variable(handle, "__ow_hud_toast.createdCount").unwrap(),
        AsValue::Number(1.0)
    );
    assert_eq!(
        player.get_variable(handle, "__ow_hud_toast.accentHex").unwrap(),
        AsValue::String(HudToastKind::EridiumPickup.accent_color_hex().to_string())
    );

    // Idle frame with unchanged alpha/id should emit zero AVM1 calls from toast sync.
    let before_calls = driver.avm_calls_total();
    driver.sync_hud_toast_queue(&mut player, true).unwrap();
    assert_eq!(driver.avm_calls_total(), before_calls);

    // Advance into trailing fade-out window (2.2s duration, 0.35s fade).
    driver.sync_after_advance(&mut player, &state, 2.0).unwrap();
    let (_, _, _, faded_alpha, _) = driver
        .active_hud_toast(&mut player)
        .unwrap()
        .expect("eridium toast still fading");
    assert!(faded_alpha > 0.0 && faded_alpha < 0.7, "expected fade alpha, got {faded_alpha}");

    // Expire Eridium -> LevelUp promotes in-place (createdCount stays 1).
    driver.sync_after_advance(&mut player, &state, 0.4).unwrap();
    let (kind2, title2, detail2, alpha2, _) = driver
        .active_hud_toast(&mut player)
        .unwrap()
        .expect("level up toast promoted");
    assert_eq!(kind2, "level_up");
    assert_eq!(title2, "LEVEL UP!");
    assert_eq!(detail2, "LEVEL 11");
    assert!((alpha2 - 1.0).abs() < 1e-3);
    assert_eq!(
        player.get_variable(handle, "__ow_hud_toast.createdCount").unwrap(),
        AsValue::Number(1.0)
    );

    // Expire LevelUp -> hides cleanly.
    driver.sync_after_advance(&mut player, &state, 4.5).unwrap();
    assert_eq!(driver.active_hud_toast(&mut player).unwrap(), None);
    assert_eq!(
        player.get_variable(handle, "__ow_hud_toast._visible").unwrap(),
        AsValue::Bool(false)
    );

    // Push toast with control chars + HTML + very long detail -> sanitized & bounded.
    let long_detail = "X".repeat(200);
    assert!(
        driver
            .push_hud_toast(
                HudToastKind::ChallengeCompleted,
                "Badass\n<Tag>\tTest",
                Some(long_detail),
            )
            .is_some()
    );
    driver.sync_hud_toast_queue(&mut player, true).unwrap();
    let (kind3, title3, detail3, _, _) = driver
        .active_hud_toast(&mut player)
        .unwrap()
        .expect("sanitized toast visible");
    assert_eq!(kind3, "challenge_completed");
    assert_eq!(title3, "Badass <Tag> Test");
    assert_eq!(detail3.chars().count(), 96);
    let header_html = match player
        .get_variable(handle, "__ow_hud_toast.header_tf.htmlText")
        .unwrap()
    {
        AsValue::String(s) => s,
        other => panic!("expected htmlText string, got {other:?}"),
    };
    assert!(header_html.contains("&lt;Tag&gt;"));

    // Clear hides cleanly.
    driver.clear_hud_toast(&mut player).unwrap();
    assert_eq!(driver.active_hud_toast(&mut player).unwrap(), None);
}

#[test]
fn live_hud_toast_suppressed_during_boss_intro_and_unbooted_and_reads_state_queue() {
    let (mut player, _handle, mut driver) = new_hud_driver();
    let mut state = Bl2HudState::default();
    assert!(
        state
            .push_hud_toast(
                HudToastKind::BadassRank,
                "BADASS RANK UP",
                Some("RANK 5 (+1 TOKEN)".into()),
            )
            .is_some()
    );

    // Pre-ECHO (!hud_booted) hides toast cleanly.
    state.hud_booted = false;
    driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap();
    assert_eq!(driver.active_hud_toast(&mut player).unwrap(), None);

    // Booted HUD displays state.hud_toasts active item.
    state.hud_booted = true;
    driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap();
    let (kind, title, _, _, _) = driver
        .active_hud_toast(&mut player)
        .unwrap()
        .expect("state toast visible once booted");
    assert_eq!(kind, "badass_rank");
    assert_eq!(title, "BADASS RANK UP");

    // Boss intro card suppresses _root.__ow_hud_toast cleanly.
    state.boss_intro_card = Some(BossIntroCardView {
        boss_id: "synth_boss".to_string(),
        title: "SYNTHETIC BOSS".to_string(),
        tagline: String::new(),
        theme: BossIntroCardTheme::ArcticBeast,
        progress: 0.3,
        freeze_alpha: 1.0,
    });
    driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap();
    assert_eq!(driver.active_hud_toast(&mut player).unwrap(), None);
}

#[test]
fn reticle_feedback_bloom_widens_hyperion_tightens_and_clamps_non_finite() {
    let mut base_state = Bl2HudState::default();
    base_state.weapon_family = WeaponFamily::Pistol;
    let base_frame = weapon_hud_frames(WeaponFamily::Pistol).spread_frame;

    // 1. Standard / Jakobs bloom widens crosshair_bloom and crosshair_spread_frame.
    let mut idle_fb = ReticleFeedbackState::default();
    idle_fb.manufacturer = WeaponManufacturerFeel::Jakobs;
    idle_fb.base_spread_degrees = 1.5;
    idle_fb.spread_degrees = 1.5;
    idle_fb.bloom_degrees = 0.0;

    let mut bloom_fb = idle_fb;
    bloom_fb.bloom_degrees = 9.0;
    bloom_fb.spread_degrees = 10.5;

    let idle_state = base_state.clone().with_reticle_feedback(&idle_fb);
    let bloom_state = base_state.clone().with_reticle_feedback(&bloom_fb);

    assert_eq!(idle_state.crosshair_bloom, 0.0);
    assert_eq!(idle_state.crosshair_spread_frame, Some(base_frame));
    assert!(bloom_state.crosshair_bloom > 0.7);
    assert!(bloom_state.crosshair_spread_frame.unwrap() > idle_state.crosshair_spread_frame.unwrap());
    assert_eq!(
        bloom_state.crosshair_spread_frame.unwrap(),
        crosshair_spread_frame(base_frame, bloom_state.crosshair_bloom)
    );

    // 2. Hyperion reverse-bloom tightens crosshair_spread_frame as stabilization climbs 0.0 -> 1.0.
    let mut hyp_cold = ReticleFeedbackState::default();
    hyp_cold.manufacturer = WeaponManufacturerFeel::Hyperion;
    hyp_cold.base_spread_degrees = 2.0;
    hyp_cold.spread_degrees = 6.0;
    hyp_cold.bloom_degrees = 4.0;
    hyp_cold.hyperion_stabilization = 0.0;

    let mut hyp_hot = hyp_cold;
    hyp_hot.hyperion_stabilization = 1.0;

    let cold_state = base_state.clone().with_reticle_feedback(&hyp_cold);
    let hot_state = base_state.clone().with_reticle_feedback(&hyp_hot);

    assert!(hot_state.crosshair_bloom < cold_state.crosshair_bloom);
    assert!(
        hot_state.crosshair_spread_frame.unwrap() < cold_state.crosshair_spread_frame.unwrap(),
        "expected Hyperion stabilized frame ({:?}) < cold frame ({:?})",
        hot_state.crosshair_spread_frame,
        cold_state.crosshair_spread_frame
    );

    // 3. NaN / Inf / negative inputs clamp safely without panics or non-finite values.
    let mut bad_fb = ReticleFeedbackState::default();
    bad_fb.spread_degrees = f64::NAN;
    bad_fb.base_spread_degrees = f64::NEG_INFINITY;
    bad_fb.bloom_degrees = f64::INFINITY;
    bad_fb.ads_blend = f32::NAN;
    bad_fb.hyperion_stabilization = f64::INFINITY;
    bad_fb.manufacturer = WeaponManufacturerFeel::Hyperion;

    let clamped_state = base_state.clone().with_reticle_feedback(&bad_fb);
    assert!(clamped_state.crosshair_bloom.is_finite());
    assert!((0.0..=1.0).contains(&clamped_state.crosshair_bloom));
    let cf = clamped_state.crosshair_spread_frame.expect("frame set");
    assert!((1..=30).contains(&cf));

    // 4. Verify live Ruffle sync pushes crosshair_spread_frame to p1.crosshairs.outer.weapon.
    let (mut player, handle, mut driver) = new_hud_driver();
    driver.sync_after_advance(&mut player, &hot_state, 1.0 / 30.0).unwrap();
    let pushed_hot = player
        .get_variable(handle, "p1.crosshairs.outer.weapon.frame")
        .unwrap();
    assert_eq!(
        pushed_hot,
        AsValue::Number(f64::from(hot_state.crosshair_spread_frame.unwrap()))
    );

    driver.sync_after_advance(&mut player, &cold_state, 1.0 / 30.0).unwrap();
    let pushed_cold = player
        .get_variable(handle, "p1.crosshairs.outer.weapon.frame")
        .unwrap();
    assert_eq!(
        pushed_cold,
        AsValue::Number(f64::from(cold_state.crosshair_spread_frame.unwrap()))
    );
}
