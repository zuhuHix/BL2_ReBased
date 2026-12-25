//! Wave 8A #5 — Full-Backpack / Ammo-Full HUD Denied Toast & Ground-Loot Compare Card
//! Readability Polish E2E Suite.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). Synthetic fixtures only (`AGENTS.md` rule 9);
//! host-tuned timings, colors, and stage coordinates remain `UNVERIFIED` against the running game.
//!
//! Covers:
//! 1. Full-backpack and ammo-full HUD denied toast lifecycle on [`Bl2HudDriver`] (appear, refresh
//!    and coalesce without stacking or visibility flicker, trailing fade-out, clean expiration,
//!    live [`Bl2HudState::status_toast`] auto-forwarding, boss-intro/pre-ECHO suppression, and
//!    zero AVM1 churn when idle).
//! 2. Ground-loot & inventory compare card stat-delta arrows (`▲` green upgrade / `▼` red downgrade
//!    / `=` equal) across weapon, shield, grenade, and class mod stats — strictly enforcing
//!    lower-is-better polarity for `ReloadTime`, `RechargeDelay`, and `FuseTime` and scrubbing
//!    `NaN` / `Inf` inputs so cards NEVER print `"NaN"` or `"inf"`.
//! 3. Hold-`[E]` Equip / Take All progress & backpack slot counter (`"Backpack 12/12 — FULL"`) on
//!    both the ground-loot comparison card (`_root.__ow_weapon_card` / `p1.outerequip.equipcard`)
//!    and inventory storage header (`Bl2InventoryDriver`, `CurrencyAndSduReadout`).
//! 4. 4-resolution viewport bounds (`1280x720`, `1920x1080`, `2560x1440`, `3840x2160`) plus
//!    degenerate `0x0`, `1x1`, negative, `NaN`, and `Inf` zero-panic safety.

use ow_host::hud_movie::{
    Bl2HudDriver, Bl2HudState, GroundLootCardSnapshot, GroundLootStatRow, HUD_STAGE_HEIGHT,
    HUD_STAGE_WIDTH, HUD_WEAPON_CARD_ROOT_CLIP, HudGroundLootCardView, HudGroundLootStatRow,
    HudLootCompareArrow, compute_hud_viewport_layout,
};
use ow_host::inventory::{
    CompareArrow, GearItem, GearSlotKind, GearStatRow, InventoryOverlayView, InventoryPanelFocus,
    InventoryState, InventoryStatRowView,
};
use ow_host::inventory_movie::{
    Bl2InventoryDriver, COMPARE_BETTER_HEX, COMPARE_EQUAL_HEX, COMPARE_WORSE_HEX, CompareStatKind,
    CurrencyAndSduReadout, STATUS_MENU_STAGE_HEIGHT, STATUS_MENU_STAGE_WIDTH,
    build_side_by_side_compare_deltas, compare_arrow_glyph,
    compute_inventory_header_viewport_bounds, format_backpack_capacity_header,
    format_backpack_plate_text, format_stat_compare_delta, scrub_card_stat_value_text,
    sdu_backpack_capacity_for_tier,
};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::overlay::{BossIntroCardTheme, BossIntroCardView};
use ow_host::ui::RuffleMoviePlayer;
use ow_host::weapon::WeaponStats;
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
    fn set_num(&mut self, path: &[&str], field: &str, val: i32) {
        self.push_str("_root");
        self.op(OP_GET_VAR);
        for seg in path {
            self.push_str(seg);
            self.op(OP_GET_MEMBER);
        }
        self.push_str(field);
        self.push_i32(val);
        self.op(OP_SET_MEMBER);
    }
    fn attach_recorder_n(&mut self, path: &[&str], method_name: &str, bindings: &[(&str, &str)]) {
        let mut body = MiniAsm::new();
        for &(param, field) in bindings {
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str(field);
            body.push_str(param);
            body.op(OP_GET_VAR);
            body.op(OP_SET_MEMBER);
        }
        body.op(OP_RETURN);

        let params: Vec<&str> = bindings.iter().map(|&(p, _)| p).collect();
        self.push_str("_root");
        self.op(OP_GET_VAR);
        for seg in path {
            self.push_str(seg);
            self.op(OP_GET_MEMBER);
        }
        self.push_str(method_name);
        self.define_fn(&params, &body.0);
        self.op(OP_SET_MEMBER);
    }
    fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
        self.attach_recorder_n(path, method_name, &[("arg", field_name)]);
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

    a.init_child_obj(&["p1"], "outerequip");
    a.attach_recorder(&["p1", "outerequip"], "gotoAndPlay", "playFrame");
    a.attach_recorder(&["p1", "outerequip"], "gotoAndStop", "stopFrame");
    a.init_child_obj(&["p1", "outerequip"], "equipcard");
    a.init_child_obj(&["p1", "outerequip", "equipcard"], "bkgd");
    a.init_child_obj(&["p1", "outerequip", "equipcard"], "manufacturer");
    a.attach_recorder_n(
        &["p1", "outerequip", "equipcard", "manufacturer"],
        "SetManufacturer",
        &[("m", "maker"), ("t", "tint")],
    );
    for s in ["stat1", "stat2", "stat3", "stat4", "stat5", "stat6", "stat7"] {
        a.init_child_obj(&["p1", "outerequip", "equipcard"], s);
        a.init_child_obj(&["p1", "outerequip", "equipcard", s], "arrow");
        a.attach_recorder_n(
            &["p1", "outerequip", "equipcard", s],
            "SetTopStat",
            &[
                ("lbl", "recLabel"),
                ("val", "recMain"),
                ("arr", "recArrow"),
                ("aux", "recAux"),
                ("ico", "recIcon"),
            ],
        );
    }

    a.init_child_obj(&["p1"], "tools");
    a.init_child_obj(&["p1", "tools"], "use");
    a.attach_recorder(&["p1", "tools"], "gotoAndStop", "frame");
    a.op(OP_END);
    wrap_swf(&a.0)
}

fn build_synthetic_status_menu_swf() -> Vec<u8> {
    let mut a = MiniAsm::new();
    for top in ["ring", "scanlines", "header", "tooltips", "inventory"] {
        a.init_child_obj(&[], top);
    }
    a.init_child_obj(&["tooltips"], "tooltips");
    for nav in ["nav1", "nav2", "nav3", "nav4", "nav5"] {
        a.init_child_obj(&["header"], nav);
        a.attach_recorder(&["header", nav], "gotoAndStop", "frame");
    }
    for inv_child in [
        "storagePanel",
        "equippedPanel",
        "ammo",
        "currencyPanel",
        "storageCount",
        "mainCard",
        "compareCard",
        "arrowLeft",
        "arrowRight",
    ] {
        a.init_child_obj(&["inventory"], inv_child);
        a.set_num(&["inventory", inv_child], "_totalframes", 1);
    }
    a.init_child_obj(&["inventory", "storageCount"], "capacity");
    a.attach_recorder(&["inventory"], "ConfigureForPlayer", "playerIndex");
    a.attach_recorder(&["inventory"], "SetPortrait", "portraitPath");
    a.attach_recorder(&["inventory"], "SetComparingTweenInfo", "compareTween");
    a.attach_recorder(&["inventory"], "SetFocusUnfocusedCompareTweenPositions", "panelTween");
    a.attach_recorder(&["inventory"], "TweenPanel", "tweenedPanel");
    a.attach_recorder(&["inventory"], "SetLeftRightArrowVisibility", "arrows");
    a.attach_recorder(&["inventory"], "TweenCards", "tweened");
    a.attach_recorder(&["inventory"], "SetStorageInfoCardTitle", "storageTitle");
    a.attach_recorder(&["inventory"], "SetStorageInfoCardData", "storageData");
    a.attach_recorder(&["inventory", "storagePanel"], "SetBackground", "bg");
    a.attach_recorder(&["inventory", "storagePanel"], "SetSortLabel", "sortLabel");

    a.attach_recorder(&["inventory", "equippedPanel"], "SetCellInfo", "cellInfo");
    a.init_child_obj(&["inventory", "equippedPanel"], "gunzerker1");
    a.init_child_obj(&["inventory", "equippedPanel"], "gunzerker2");
    a.init_child_obj(&["inventory", "equippedPanel"], "equippedLabel");
    a.init_child_obj(&["inventory", "equippedPanel"], "icons");
    for dir in ["Up", "Down", "Left", "Right"] {
        let name = format!("dpad{dir}");
        a.init_child_obj(&["inventory", "equippedPanel", "icons"], &name);
        a.attach_recorder(&["inventory", "equippedPanel", "icons", &name], "gotoAndStop", "frame");
        a.init_child_obj(&["inventory", "equippedPanel", "icons", &name], "equipNumber");
    }
    for i in 1..=8 {
        let cell = format!("cell{i}");
        a.init_child_obj(&["inventory", "equippedPanel"], &cell);
        a.set_num(&["inventory", "equippedPanel", &cell], "_totalframes", 1);
        a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetSoldOut", "soldOut");
        a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetEmptyCell", "empty");
        a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetCellState", "state");
        a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetTrashFavoriteMark", "mark");
        a.attach_recorder(&["inventory", "equippedPanel", &cell], "SetSelected", "selected");
        a.init_child_obj(&["inventory", "equippedPanel", &cell], "emptyLabel");
    }

    a.init_child_obj(&["inventory", "ammo"], "highlight");
    a.attach_recorder(&["inventory", "ammo", "highlight"], "gotoAndStop", "frame");
    for stem in [
        "ammo_repeater",
        "ammo_smg",
        "ammo_ar",
        "ammo_shotgun",
        "ammo_sniper",
        "ammo_rocket",
        "ammo_grenade",
    ] {
        a.init_child_obj(&["inventory", "ammo"], stem);
        a.init_child_obj(&["inventory", "ammo"], &format!("{stem}_max"));
    }

    a.init_child_obj(&["inventory", "currencyPanel"], "credits");
    a.attach_recorder(&["inventory", "currencyPanel", "credits"], "SetLanguageExt", "lang");
    a.attach_recorder(&["inventory", "currencyPanel", "credits"], "SetValue", "val");
    a.init_child_obj(&["inventory", "currencyPanel"], "eridiumCounter");
    a.init_child_obj(&["inventory", "currencyPanel", "eridiumCounter"], "digits");
    a.init_child_obj(
        &["inventory", "currencyPanel", "eridiumCounter", "digits"],
        "eridiumText",
    );

    for card in ["mainCard", "compareCard"] {
        a.attach_recorder(&["inventory", card], "SetVisible_", "vis");
        a.attach_recorder(&["inventory", card], "SetBackgroundStyle", "bgStyle");
        a.attach_recorder(&["inventory", card], "SetTitle", "titleMaker");
        a.attach_recorder(&["inventory", card], "SetRequiredTitleLines", "titleLines");
        a.attach_recorder(&["inventory", card], "TurnOffAllTopStats", "cleared");
        a.attach_recorder_n(
            &["inventory", card],
            "SetTopStat",
            &[
                ("idx", "recIdx"),
                ("lbl", "recLabel"),
                ("val", "recDisplay"),
                ("arr", "recArrow"),
                ("aux", "recAux"),
                ("ico", "recIcon"),
            ],
        );
        a.attach_recorder(&["inventory", card], "SetFunStats", "funStats");
        a.attach_recorder(&["inventory", card], "SetLevelRequirement", "lvlReq");
        a.attach_recorder(&["inventory", card], "SetValue", "val");
        a.attach_recorder(&["inventory", card], "SetEridiumValue", "eridVal");
        a.attach_recorder(&["inventory", card], "SetHeight", "sized");
        a.attach_recorder(&["inventory", card], "SetDirectHeight", "directH");
        a.init_child_obj(&["inventory", card], "titleLine");
        a.set_num(&["inventory", card, "titleLine"], "bottomScroll", 1);
        a.init_child_obj(&["inventory", card], "funstats");
        a.init_child_obj(&["inventory", card], "manufacturer");
        a.init_child_obj(&["inventory", card], "typeIcon");
        a.init_child_obj(&["inventory", card], "elementalIcon");
        a.init_child_obj(&["inventory", card], "valueClip");
        a.init_child_obj(&["inventory", card], "eridiumCounter");
        for s in 1..=7 {
            let sname = format!("stat{s}");
            a.init_child_obj(&["inventory", card], &sname);
            a.init_child_obj(&["inventory", card, &sname], "labelField");
            a.init_child_obj(&["inventory", card, &sname], "mainField");
            a.init_child_obj(&["inventory", card, &sname], "auxField");
            a.init_child_obj(&["inventory", card, &sname], "arrow");
        }
    }
    a.op(OP_END);
    wrap_swf(&a.0)
}

fn synth_weapon(name: &str, dmg: f64, fire_interval: f64, reload_s: f64, clip: i32) -> LoadoutSlot {
    let mut ws = WeaponStats::new(dmg, fire_interval, Some(1.0), Some(4000.0));
    ws.reload_time = Some(reload_s);
    ws.clip_size = Some(clip);
    ws.initial_clip = Some(clip);
    ws.spread_degrees = 1.2;
    LoadoutSlot::new(
        name,
        "Jakobs",
        WeaponFamily::Pistol,
        "Rare",
        8,
        ws,
        GestaltParts::default(),
    )
}

fn build_sample_inventory_view(backpack_used: usize, backpack_capacity: usize) -> InventoryOverlayView {
    let mut loadout = Some(PlayLoadout::new(vec![
        synth_weapon("Synth Repeater", 42.0, 0.2, 1.8, 12),
        synth_weapon("Synth Pistol B", 38.0, 0.22, 1.9, 10),
        synth_weapon("Synth Pistol C", 36.0, 0.24, 2.0, 8),
        synth_weapon("Synth Pistol D", 34.0, 0.25, 2.1, 6),
    ]));
    let mut inv = InventoryState::new();
    let _ = inv.add_weapon(synth_weapon("Synth Backpack Iron", 54.0, 0.18, 1.5, 16), &mut loadout);
    let _ = inv.open(Some(0));
    inv.focus = InventoryPanelFocus::Backpack;
    let mut view = inv
        .build_overlay_view(
            loadout.as_ref(),
            2_450,
            18,
            8,
            &[180, 200, 150, 40, 36, 8],
            &[200, 360, 280, 80, 72, 12],
        )
        .expect("open inventory must build overlay view");
    view.backpack_used = backpack_used;
    view.backpack_capacity = backpack_capacity;
    view
}

fn make_stat_row(
    template: &InventoryStatRowView,
    key: &str,
    label: &str,
    display: &str,
    value: f32,
    pellets: Option<u32>,
    decimals: u8,
    higher_is_better: Option<bool>,
) -> InventoryStatRowView {
    let mut s = template.clone();
    s.key = key.to_string();
    s.label = label.to_string();
    s.display = display.to_string();
    s.value = value;
    s.pellets = pellets;
    s.decimals = decimals;
    s.higher_is_better = higher_is_better;
    s.icon = String::new();
    s.compare = CompareArrow::None;
    s
}

fn as_str(val: AsValue) -> String {
    match val {
        AsValue::String(s) => s,
        other => panic!("expected String, got {other:?}"),
    }
}

// ------------------------------------------------------------------------------------------------ 1. Full-Backpack & Ammo-Full HUD Denied Toast Lifecycle

#[test]
fn full_backpack_and_ammo_full_denied_toast_coalesces_refreshes_fades_and_expires_cleanly() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.Wave8DeniedToast",
            build_synthetic_hud_swf(),
        ))
        .expect("load synthetic HUD SWF");
    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    let mut state = Bl2HudState::default();

    // 1. Boot & steady idle: denied toast clip must NOT be allocated and steady tick emits 0 AVM calls.
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert_eq!(driver.active_denied_toast(&mut player).unwrap(), None);
    assert_eq!(
        player
            .get_variable(handle, "__ow_denied_toast._visible")
            .unwrap(),
        AsValue::Undefined
    );
    let idle_calls = driver.avm_calls_total();
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert_eq!(driver.avm_calls_total(), idle_calls);

    // 2. Trigger Full-Backpack denied toast (12/12): appears with crisp red banner & Hold [E] hint.
    driver
        .show_backpack_full_toast(&mut player, 12, 12)
        .expect("show backpack full toast");
    assert!(driver.has_active_transient_animation());
    let (hdr, detail, rem0, rep0) = driver
        .active_denied_toast(&mut player)
        .unwrap()
        .expect("denied toast must be active");
    assert_eq!(hdr, "BACKPACK FULL");
    assert!(
        detail.contains("Backpack 12/12 — FULL") && detail.contains("Hold [E]"),
        "unexpected backpack-full detail: {detail}"
    );
    assert!(rem0 > 2.0 && rem0 <= 3.0);
    assert_eq!(rep0, 1);
    assert_eq!(
        player
            .get_variable(handle, "__ow_denied_toast.createdCount")
            .unwrap(),
        AsValue::Number(1.0)
    );
    assert_eq!(
        player
            .get_variable(handle, "__ow_denied_toast._alpha")
            .unwrap(),
        AsValue::Number(100.0)
    );

    // 3. Decay by 1.2 s, then repeat pickup attempt: coalesces in-place without stacking or flicker.
    assert!(driver.tick(&mut player, &state, 1.2).unwrap());
    let (_, _, rem_mid, _) = driver
        .active_denied_toast(&mut player)
        .unwrap()
        .expect("still active after 1.2 s");
    assert!(rem_mid < rem0 - 1.0, "expected decay: rem_mid={rem_mid}, rem0={rem0}");

    driver
        .show_backpack_full_toast(&mut player, 12, 12)
        .expect("refresh backpack full toast");
    let (_, _, rem_refreshed, rep_refreshed) = driver
        .active_denied_toast(&mut player)
        .unwrap()
        .expect("still active after refresh");
    assert!(
        rem_refreshed >= rem0 - 0.05,
        "refresh must reset lifetime: {rem_refreshed} vs {rem0}"
    );
    assert_eq!(rep_refreshed, 2, "repeat attempt must increment repeatCount");
    assert_eq!(
        player
            .get_variable(handle, "__ow_denied_toast.createdCount")
            .unwrap(),
        AsValue::Number(1.0),
        "coalescing must reuse the single clip without stacking"
    );
    assert_eq!(
        player
            .get_variable(handle, "__ow_denied_toast._visible")
            .unwrap(),
        AsValue::Bool(true)
    );
    assert_eq!(
        player
            .get_variable(handle, "__ow_denied_toast._alpha")
            .unwrap(),
        AsValue::Number(100.0)
    );

    // 4. Switch in-place to Ammo-Full denied toast ("Pistol"), coalesce repeat, enter fade window, expire.
    driver
        .show_ammo_full_toast(&mut player, "Pistol")
        .expect("show ammo full toast");
    let (ammo_hdr, ammo_detail, ammo_rem0, ammo_rep0) = driver
        .active_denied_toast(&mut player)
        .unwrap()
        .expect("ammo full toast active");
    assert_eq!(ammo_hdr, "PISTOL AMMO FULL");
    assert!(ammo_detail.contains("Pistol"));
    assert_eq!(ammo_rep0, 1);
    assert_eq!(
        player
            .get_variable(handle, "__ow_denied_toast.kind")
            .unwrap(),
        AsValue::String("ammo_full".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "__ow_denied_toast.createdCount")
            .unwrap(),
        AsValue::Number(1.0),
        "switching denied toast type must reuse the single persistent clip"
    );

    // Repeat attempt refreshes without stacking.
    assert!(driver.tick(&mut player, &state, 0.8).unwrap());
    driver
        .show_ammo_full_toast(&mut player, "Pistol")
        .expect("refresh ammo full toast");
    let (_, _, ammo_rem_refreshed, ammo_rep_refreshed) = driver
        .active_denied_toast(&mut player)
        .unwrap()
        .expect("ammo toast active after refresh");
    assert!(ammo_rem_refreshed >= ammo_rem0 - 0.05);
    assert_eq!(ammo_rep_refreshed, 2);

    // NaN / negative / zero dt must be safely ignored.
    assert!(driver.tick(&mut player, &state, f32::NAN).unwrap());
    assert!(driver.tick(&mut player, &state, -5.0).unwrap());
    assert!(driver.tick(&mut player, &state, f32::INFINITY).unwrap());
    assert!(driver.active_denied_toast(&mut player).unwrap().is_some());

    // Advance into trailing fade-out window (remaining ~0.15 s < 0.35 s): alpha fades smoothly < 100.
    assert!(driver.tick(&mut player, &state, ammo_rem_refreshed - 0.15).unwrap());
    assert!(driver.active_denied_toast(&mut player).unwrap().is_some());
    let fade_alpha = match player
        .get_variable(handle, "__ow_denied_toast._alpha")
        .unwrap()
    {
        AsValue::Number(n) => n,
        other => panic!("expected alpha Number, got {other:?}"),
    };
    assert!(
        fade_alpha > 0.0 && fade_alpha < 95.0,
        "expected smooth trailing fade-out alpha, got {fade_alpha}"
    );

    // Advance past expiration: cleanly hidden, active_denied_toast == None, subsequent steady tick 0 AVM calls.
    assert!(driver.tick(&mut player, &state, 0.5).unwrap());
    assert_eq!(driver.active_denied_toast(&mut player).unwrap(), None);
    assert_eq!(
        player
            .get_variable(handle, "__ow_denied_toast._visible")
            .unwrap(),
        AsValue::Bool(false)
    );
    let calls_after_expire = driver.avm_calls_total();
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert_eq!(driver.avm_calls_total(), calls_after_expire);

    // 5. Live `Bl2HudState::status_toast` auto-forwarding + diff-skip + boss intro suppression.
    state.status_toast = Some("SYNTH MISSION ACCEPTED".to_string());
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert_eq!(
        driver.active_denied_toast(&mut player).unwrap(),
        None,
        "normal mission status toasts must NOT trigger pickup-denied banner"
    );

    state.status_toast = Some("BACKPACK FULL".to_string());
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    let (live_hdr, _, _, _) = driver
        .active_denied_toast(&mut player)
        .unwrap()
        .expect("BACKPACK FULL status_toast must activate denied banner");
    assert_eq!(live_hdr, "BACKPACK FULL");

    // Boss intro card suppresses the denied banner cleanly.
    state.boss_intro_card = Some(BossIntroCardView {
        boss_id: "synth_boss".to_string(),
        title: "SYNTH BOSS".to_string(),
        tagline: String::new(),
        theme: BossIntroCardTheme::ArcticBeast,
        progress: 0.3,
        freeze_alpha: 1.0,
    });
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
    assert_eq!(driver.active_denied_toast(&mut player).unwrap(), None);

    // Blank ammo label falls back cleanly to "ALL AMMO FULL" and NaN duration falls back cleanly.
    state.boss_intro_card = None;
    state.status_toast = None;
    driver
        .show_ammo_full_toast(&mut player, "   ")
        .expect("blank ammo label fallback");
    let (all_hdr, _, _, _) = driver
        .active_denied_toast(&mut player)
        .unwrap()
        .expect("ALL AMMO FULL active");
    assert_eq!(all_hdr, "ALL AMMO FULL");
    driver
        .show_pickup_denied_toast(&mut player, "backpack_full", "BACKPACK FULL", "Full", f32::NAN)
        .expect("NaN duration must clamp safely");
    let (_, _, clamped_rem, _) = driver
        .active_denied_toast(&mut player)
        .unwrap()
        .expect("finite fallback duration");
    assert!(clamped_rem.is_finite() && clamped_rem >= 0.5);
    driver.clear_denied_toast(&mut player).unwrap();
    assert_eq!(driver.active_denied_toast(&mut player).unwrap(), None);
}

// ------------------------------------------------------------------------------------------------ 2. Ground-Loot Compare Card Stat-Delta Arrows & NaN/Inf Scrubbing

#[test]
fn ground_loot_and_inventory_compare_arrows_respect_polarity_and_scrub_nan_inf() {
    // 1. Higher-is-better stats (`Damage`, `Capacity`, `Accuracy`, `FireRate`, `BlastRadius`,
    //    Class Mod bonuses) -> ▲ green on upgrade, ▼ red on downgrade, = on equal.
    for stat in [
        "Damage",
        "Capacity",
        "Accuracy",
        "FireRate",
        "Fire Rate",
        "Blast Radius",
        "Magazine Size",
        "Recharge Rate",
        "SMG Damage",
        "Cooldown Rate",
        "Max Health",
    ] {
        let up = HudLootCompareArrow::compare_stat_values(stat, 120.0, Some(100.0));
        assert_eq!(up, HudLootCompareArrow::Better, "{stat} higher must be Better");
        assert_eq!(up.delta_glyph(), "▲");
        assert_eq!(up.color_hex(), "#68FF82");

        let down = HudLootCompareArrow::compare_stat_values(stat, 80.0, Some(100.0));
        assert_eq!(down, HudLootCompareArrow::Worse, "{stat} lower must be Worse");
        assert_eq!(down.delta_glyph(), "▼");
        assert_eq!(down.color_hex(), "#FF6E6E");

        let eq = HudLootCompareArrow::compare_stat_values(stat, 100.0, Some(100.0));
        assert_eq!(eq, HudLootCompareArrow::Equal, "{stat} equal must be Equal");
        assert_eq!(eq.delta_glyph(), "=");
        assert_eq!(eq.color_hex(), "#B8C8D8");
    }

    // 2. Lower-is-better stats (`ReloadTime`, `RechargeDelay`, `FuseTime` across all naming styles)
    //    -> strictly lower is ▲ green upgrade, higher is ▼ red downgrade, equal is =.
    for stat in [
        "ReloadTime",
        "reload_time",
        "Reload Speed",
        "RechargeDelay",
        "recharge_delay",
        "Recharge Delay",
        "FuseTime",
        "fuse_time",
        "Fuse Time",
    ] {
        let faster = HudLootCompareArrow::compare_stat_values(stat, 1.4, Some(2.4));
        assert_eq!(faster, HudLootCompareArrow::Better, "{stat} lower must be Better");
        assert_eq!(faster.delta_glyph(), "▲");

        let slower = HudLootCompareArrow::compare_stat_values(stat, 3.2, Some(2.4));
        assert_eq!(slower, HudLootCompareArrow::Worse, "{stat} higher must be Worse");
        assert_eq!(slower.delta_glyph(), "▼");

        let same = HudLootCompareArrow::compare_stat_values(stat, 2.4, Some(2.4));
        assert_eq!(same, HudLootCompareArrow::Equal, "{stat} equal must be Equal");
        assert_eq!(same.delta_glyph(), "=");

        // Verify inventory `CompareStatKind` strictly enforces lower-is-better even if fallback is None.
        assert_eq!(
            CompareStatKind::from_stat_key(stat, None).higher_is_better(),
            Some(false),
            "inventory CompareStatKind must enforce lower-is-better for {stat}"
        );
    }

    // 3. NaN / Inf numeric inputs never produce "NaN" or "inf" and compare as neutral/None.
    let nan_hud_row = HudGroundLootStatRow::from_compared_stat("Damage", f64::NAN, Some(50.0), None, 0, "");
    let inf_hud_row = HudGroundLootStatRow::from_compared_stat("ReloadTime", f64::INFINITY, Some(2.0), None, 1, "s");
    let neg_inf_row = GroundLootStatRow::from_compared_stat("RechargeDelay", f64::NEG_INFINITY, Some(3.0), None, 1, "s");
    let fast_fuse_row = GroundLootStatRow::from_compared_stat("FuseTime", 1.1, Some(2.0), None, 1, "s");
    assert_eq!(nan_hud_row.value, "--");
    assert_eq!(nan_hud_row.compare, HudLootCompareArrow::None);
    assert_eq!(inf_hud_row.value, "--");
    assert_eq!(inf_hud_row.compare, HudLootCompareArrow::None);
    assert_eq!(neg_inf_row.value_text, "--");
    assert_eq!(neg_inf_row.compare_delta, 0);
    assert_eq!(fast_fuse_row.value_text, "1.1s");
    assert_eq!(fast_fuse_row.compare_delta, 1);
    assert_eq!(fast_fuse_row.arrow_glyph(), "▲");

    // Verify token-aware scrubber catches every pathological float string while keeping normal words.
    for bad in ["NaN", "-nan", "inf", "-inf", "+inf", "Infinity", "-Infinity", "NaNx6", "12xinf", "NaN%"] {
        assert_eq!(scrub_card_stat_value_text(bad, None, None, 1), "--", "must scrub {bad}");
    }
    assert_eq!(scrub_card_stat_value_text("NaN", Some(48.0), Some(6), 0), "48x6");
    assert_eq!(scrub_card_stat_value_text("21x7", None, Some(7), 0), "21x7");
    assert_eq!(scrub_card_stat_value_text("Info", None, None, 0), "Info");

    // 4. Inventory `format_stat_compare_delta` + `build_side_by_side_compare_deltas` across
    //    Weapon + Shield + Grenade + Class Mod + NaN/Inf + CamelCase/snake_case key cross-matching.
    let view = build_sample_inventory_view(4, 12);
    let template_card = view.selected_card.clone().expect("sample card");
    let tpl_owned = template_card.stats.first().cloned().expect("sample stat");
    let tpl = &tpl_owned;

    let mut cand_card = template_card.clone();
    cand_card.stats = vec![
        make_stat_row(tpl, "Damage", "Damage", "64", 64.0, None, 0, None),
        make_stat_row(tpl, "Accuracy", "Accuracy", "88.5", 88.5, None, 1, None),
        make_stat_row(tpl, "FireRate", "Fire Rate", "5.0", 5.0, None, 1, None),
        // Deliberately pass `higher_is_better: Some(true)` on ReloadTime to prove lower-is-better wins!
        make_stat_row(tpl, "ReloadTime", "Reload Speed", "1.5", 1.5, None, 1, Some(true)),
        make_stat_row(tpl, "Capacity", "Capacity", "520", 520.0, None, 0, None),
        make_stat_row(tpl, "RechargeDelay", "Recharge Delay", "4.1", 4.1, None, 1, None),
        make_stat_row(tpl, "FuseTime", "Fuse Time", "1.0", 1.0, None, 1, None),
        make_stat_row(tpl, "smg_damage", "SMG Damage", "+22%", 22.0, None, 0, None),
        make_stat_row(tpl, "broken_nan", "Broken", "NaN", f32::NAN, None, 1, Some(true)),
    ];

    let mut eq_card = template_card;
    eq_card.stats = vec![
        make_stat_row(tpl, "damage", "Damage", "48", 48.0, None, 0, None),
        make_stat_row(tpl, "accuracy", "Accuracy", "92.0", 92.0, None, 1, None),
        make_stat_row(tpl, "fire_rate", "Fire Rate", "5.0", 5.0, None, 1, None),
        make_stat_row(tpl, "reload_time", "Reload Speed", "2.3", 2.3, None, 1, Some(false)),
        make_stat_row(tpl, "shield_capacity", "Capacity", "400", 400.0, None, 0, None),
        make_stat_row(tpl, "recharge_delay", "Recharge Delay", "2.6", 2.6, None, 1, None),
        make_stat_row(tpl, "fuse_time", "Fuse Time", "1.8", 1.8, None, 1, None),
        make_stat_row(tpl, "smg_damage", "SMG Damage", "+15%", 15.0, None, 0, None),
        make_stat_row(tpl, "broken_nan", "Broken", "inf", f32::INFINITY, None, 1, Some(true)),
    ];

    let deltas = build_side_by_side_compare_deltas(&cand_card, &eq_card);
    assert_eq!(deltas.len(), 9);
    // Damage: 64 > 48 -> ▲ green
    assert_eq!(deltas[0].arrow, CompareArrow::Better);
    assert_eq!(deltas[0].arrow_glyph(), "▲");
    assert_eq!(deltas[0].color_hex, COMPARE_BETTER_HEX);
    assert!(deltas[0].flash_html.contains('▲') && deltas[0].flash_html.contains("#58e058"));
    // Accuracy: 88.5 < 92.0 -> ▼ red
    assert_eq!(deltas[1].arrow, CompareArrow::Worse);
    assert_eq!(deltas[1].arrow_glyph(), "▼");
    assert_eq!(deltas[1].color_hex, COMPARE_WORSE_HEX);
    assert!(deltas[1].flash_html.contains('▼') && deltas[1].flash_html.contains("#e84848"));
    // FireRate: 5.0 == 5.0 -> = neutral
    assert_eq!(deltas[2].arrow, CompareArrow::Equal);
    assert_eq!(deltas[2].arrow_glyph(), "=");
    assert_eq!(deltas[2].color_hex, COMPARE_EQUAL_HEX);
    assert!(deltas[2].flash_html.contains('='));
    // ReloadTime: 1.5 < 2.3 -> ▲ green (lower-is-better!)
    assert_eq!(deltas[3].kind, CompareStatKind::ReloadSpeed);
    assert_eq!(deltas[3].arrow, CompareArrow::Better);
    assert_eq!(deltas[3].arrow_glyph(), "▲");
    assert_eq!(deltas[3].format_arrow_delta_text(), "▲ -0.8");
    // Capacity: 520 > 400 -> ▲ green (matches shield_capacity via label fallback!)
    assert_eq!(deltas[4].arrow, CompareArrow::Better);
    assert_eq!(deltas[4].arrow_glyph(), "▲");
    // RechargeDelay: 4.1 > 2.6 -> ▼ red (slower delay is Worse!)
    assert_eq!(deltas[5].kind, CompareStatKind::ShieldRechargeDelay);
    assert_eq!(deltas[5].arrow, CompareArrow::Worse);
    assert_eq!(deltas[5].arrow_glyph(), "▼");
    // FuseTime: 1.0 < 1.8 -> ▲ green (shorter fuse is Better!)
    assert_eq!(deltas[6].kind, CompareStatKind::FuseTime);
    assert_eq!(deltas[6].arrow, CompareArrow::Better);
    assert_eq!(deltas[6].arrow_glyph(), "▲");
    // ClassMod SMG Damage: +22% > +15% -> ▲ green
    assert_eq!(deltas[7].kind, CompareStatKind::ClassModBonus);
    assert_eq!(deltas[7].arrow, CompareArrow::Better);
    assert_eq!(deltas[7].arrow_glyph(), "▲");
    // NaN vs Inf: scrubbed cleanly -> CompareArrow::None, empty flash_html, never prints NaN/inf
    assert_eq!(deltas[8].arrow, CompareArrow::None);
    assert_eq!(deltas[8].arrow_glyph(), "");
    assert!(deltas[8].flash_html.is_empty());
    assert_eq!(compare_arrow_glyph(CompareArrow::Better), "▲");
    assert_eq!(compare_arrow_glyph(CompareArrow::Worse), "▼");
    assert_eq!(compare_arrow_glyph(CompareArrow::Equal), "=");

    // Also verify live Flash/Ruffle card sync scrubs `"NaN"` / `"inf"` on BOTH HUD cards AND Inventory card!
    let mut hud_player = RuffleMoviePlayer::new_headless();
    let hud_handle = hud_player
        .load(&MovieDescriptor::new("SynthPkg.Wave8ScrubHud", build_synthetic_hud_swf()))
        .unwrap();
    let mut hud_driver = Bl2HudDriver::new(hud_handle);
    hud_driver.set_apply_3d_turn(false);
    let st = Bl2HudState::default();
    assert!(hud_driver.tick(&mut hud_player, &st, 1.0 / 30.0).unwrap());

    let poisoned_outer = HudGroundLootCardView {
        title: "Synth Scrubbed Repeater".to_string(),
        rarity_name: "Rare".to_string(),
        rarity_color_rgb: [0.2, 0.5, 1.0],
        manufacturer: "Maliwan".to_string(),
        item_kind_label: "Pistol".to_string(),
        level_req: 8,
        value_credits: 300,
        stat_rows: vec![
            HudGroundLootStatRow::new("Damage", "NaN", HudLootCompareArrow::Better),
            HudGroundLootStatRow::new("ReloadTime", "-inf", HudLootCompareArrow::Worse),
            HudGroundLootStatRow::new("FuseTime", "Infinity", HudLootCompareArrow::Equal),
        ],
        element_label: None,
        action_prompt: None,
    };
    hud_driver.sync_ground_loot_card(Some(&poisoned_outer));
    let poisoned_weapon_card = GroundLootCardSnapshot {
        title: "Synth Scrubbed Shield".to_string(),
        manufacturer: "Pangolin".to_string(),
        item_type: "Shield".to_string(),
        rarity_tier: 2,
        required_level: 8,
        cash_value: 250,
        stat_rows: vec![
            GroundLootStatRow::new("Capacity", "NaN", 1),
            GroundLootStatRow::new("RechargeDelay", "inf", -1),
            GroundLootStatRow::new("FuseTime", "1.2", 0),
        ],
        ..Default::default()
    };
    hud_driver.set_ground_loot_card(Some(&poisoned_weapon_card));
    assert!(hud_driver.tick(&mut hud_player, &st, 1.0 / 30.0).unwrap());

    for stat_idx in 1..=3 {
        let rec_main = as_str(
            hud_player
                .get_variable(
                    hud_handle,
                    &format!("p1.outerequip.equipcard.stat{stat_idx}.recMain"),
                )
                .unwrap(),
        );
        let lower = rec_main.to_ascii_lowercase();
        assert!(!lower.contains("nan") && !lower.contains("inf"), "outerequip leaked non-finite text: {rec_main}");
        assert!(rec_main.contains("--"), "expected scrubbed '--' in {rec_main}");
    }
    for (idx, expected_glyph) in [(0, "▲"), (1, "▼"), (2, "=")] {
        let val_html = as_str(
            hud_player
                .get_variable(hud_handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.stat{idx}_val.htmlText"))
                .unwrap(),
        );
        let lower = val_html.to_ascii_lowercase();
        assert!(!lower.contains("nan") && !lower.contains("inf"), "weapon card leaked non-finite text: {val_html}");
        assert_eq!(
            hud_player
                .get_variable(hud_handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.stat{idx}_arrow"))
                .unwrap(),
            AsValue::String(expected_glyph.to_string())
        );
    }

    // Inventory card scrubbing via `Bl2InventoryDriver::populate_item_card`.
    let mut inv_player = RuffleMoviePlayer::new_headless();
    let inv_handle = inv_player
        .load(&MovieDescriptor::new(
            "UI_StatusMenu/Wave8ScrubInv.swf",
            build_synthetic_status_menu_swf(),
        ))
        .unwrap();
    let mut inv_driver = Bl2InventoryDriver::new(inv_handle);
    let mut poisoned_inv_view = build_sample_inventory_view(5, 12);
    if let Some(ref mut card) = poisoned_inv_view.selected_card {
        if let Some(first) = card.stats.first_mut() {
            first.display = "NaN".to_string();
            first.value = f32::NAN;
        }
    }
    assert!(inv_driver.tick(&mut inv_player, &poisoned_inv_view, 1.0 / 30.0).unwrap());
    let main_field = as_str(
        inv_player
            .get_variable(inv_handle, "inventory.mainCard.stat1.mainField.htmlText")
            .unwrap(),
    );
    let lower_main = main_field.to_ascii_lowercase();
    assert!(!lower_main.contains("nan") && !lower_main.contains("inf"), "inventory card leaked NaN/inf: {main_field}");
    assert!(main_field.contains("--"), "expected '--' fallback in inventory stat: {main_field}");

    // Ensure `format_stat_compare_delta` handles missing stat cleanly without panicking.
    let orphan = make_stat_row(tpl, "unique_bonus", "Unique", "10", 10.0, None, 0, Some(true));
    let orphan_delta = format_stat_compare_delta(&orphan, &[]);
    assert_eq!(orphan_delta.arrow, CompareArrow::None);
    assert!(orphan_delta.format_arrow_delta_text().is_empty());

    // 5. Full `InventoryState` Shield + Grenade + ClassMod overlay compare verification.
    let mut gear_inv = InventoryState::new();
    gear_inv.equipped_gear[GearSlotKind::Shield.index()] = Some(GearItem::new(
        1,
        GearSlotKind::Shield,
        "Baseline Shield".to_string(),
        "Pangolin".to_string(),
        "Common".to_string(),
        8,
        120,
        vec![
            GearStatRow::new("Capacity", "Capacity", 320.0, "320", 0, None),
            GearStatRow::new("RechargeDelay", "Recharge Delay", 3.6, "3.6", 1, None),
        ],
        None,
    ));
    gear_inv.equipped_gear[GearSlotKind::GrenadeMod.index()] = Some(GearItem::new(
        2,
        GearSlotKind::GrenadeMod,
        "Baseline Grenade".to_string(),
        "Vladof".to_string(),
        "Common".to_string(),
        8,
        100,
        vec![
            GearStatRow::new("Damage", "Grenade Damage", 220.0, "220", 0, None),
            GearStatRow::new("FuseTime", "Fuse Time", 2.4, "2.4", 1, None),
        ],
        None,
    ));
    gear_inv.equipped_gear[GearSlotKind::ClassMod.index()] = Some(GearItem::new(
        3,
        GearSlotKind::ClassMod,
        "Baseline Mod".to_string(),
        "Maliwan".to_string(),
        "Uncommon".to_string(),
        8,
        140,
        vec![GearStatRow::new("smg_damage", "SMG Damage", 12.0, "+12%", 0, None)],
        None,
    ));
    let _ = gear_inv.add_gear_to_backpack(GearItem::new(
        10,
        GearSlotKind::Shield,
        "Upgraded Shield".to_string(),
        "Tediore".to_string(),
        "Rare".to_string(),
        8,
        280,
        vec![
            GearStatRow::new("Capacity", "Capacity", 460.0, "460", 0, None),
            GearStatRow::new("RechargeDelay", "Recharge Delay", 1.9, "1.9", 1, None),
        ],
        None,
    ));
    let _ = gear_inv.open(Some(0));
    gear_inv.focus = InventoryPanelFocus::Backpack;
    let ammo = [100; 6];
    let caps = [200; 6];
    let gear_view = gear_inv
        .build_overlay_view(None, 500, 5, 8, &ammo, &caps)
        .expect("gear view");
    let sel_shield = gear_view.selected_card.as_ref().expect("selected shield");
    let eq_shield = gear_view.equipped_gear[GearSlotKind::Shield.index()]
        .as_ref()
        .expect("equipped shield");
    let shield_deltas = build_side_by_side_compare_deltas(sel_shield, eq_shield);
    assert_eq!(shield_deltas.len(), 2);
    assert_eq!(shield_deltas[0].arrow, CompareArrow::Better);
    assert_eq!(shield_deltas[0].arrow_glyph(), "▲");
    assert_eq!(shield_deltas[1].arrow, CompareArrow::Better);
    assert_eq!(shield_deltas[1].arrow_glyph(), "▲");
}

// ------------------------------------------------------------------------------------------------ 3. Backpack Capacity Header ("Backpack 12/12 — FULL") & Hold-[E] Equip / Take All

#[test]
fn backpack_capacity_full_header_and_hold_equip_take_all_prompts_render_cleanly() {
    // 1. Standalone formatting helpers & SDU scaling.
    assert_eq!(format_backpack_capacity_header(12, 12), "Backpack 12/12 — FULL");
    assert_eq!(format_backpack_capacity_header(11, 12), "Backpack 11/12");
    assert_eq!(format_backpack_plate_text(12, 12), "12/12 — FULL");
    assert_eq!(format_backpack_plate_text(11, 12), "11 / 12");
    assert_eq!(
        GroundLootCardSnapshot::format_backpack_slot_header(12, 12),
        "Backpack 12/12 — FULL"
    );

    let full_12 = CurrencyAndSduReadout::from_counts(1_500, 10, 12, 12);
    assert!(full_12.backpack_full);
    assert_eq!(full_12.backpack_header(), "Backpack 12/12 — FULL");
    let full_12_html = full_12.format_flash_html();
    assert!(full_12_html.contains("BACKPACK 12/12 — FULL"), "got {full_12_html}");
    assert!(full_12_html.contains("#e84848"), "full backpack must tint red: {full_12_html}");

    let max_sdu = sdu_backpack_capacity_for_tier(9);
    let full_39 = CurrencyAndSduReadout::from_counts(5_000, 99, max_sdu, max_sdu);
    assert!(full_39.backpack_full);
    assert_eq!(full_39.backpack_header(), "Backpack 39/39 — FULL");

    // 2. Ground-loot card Hold-[E] Equip / Take All prompts & full backpack counter on `_root.__ow_weapon_card`.
    assert_eq!(
        GroundLootCardSnapshot::format_hold_action_prompt(true, false, 0.0).as_deref(),
        Some("Hold [E] Equip")
    );
    assert_eq!(
        GroundLootCardSnapshot::format_hold_action_prompt(false, true, 0.75).as_deref(),
        Some("Hold [E] Take All (75%)")
    );
    assert_eq!(
        GroundLootCardSnapshot::format_hold_action_prompt(true, true, f32::NAN).as_deref(),
        Some("Hold [E] Equip / Take All")
    );

    let outer_full = HudGroundLootCardView::default().with_backpack_capacity_prompt(12, 12, true);
    assert_eq!(
        outer_full.action_prompt.as_deref(),
        Some("Backpack 12/12 — FULL  |  Hold [E] Equip")
    );

    let mut hud_player = RuffleMoviePlayer::new_headless();
    let hud_handle = hud_player
        .load(&MovieDescriptor::new(
            "SynthPkg.Wave8FullCard",
            build_synthetic_hud_swf(),
        ))
        .unwrap();
    let mut hud_driver = Bl2HudDriver::new(hud_handle);
    hud_driver.set_apply_3d_turn(false);
    let st = Bl2HudState::default();
    assert!(hud_driver.tick(&mut hud_player, &st, 1.0 / 30.0).unwrap());

    let mut card = GroundLootCardSnapshot {
        title: "Synth Striker Shotgun".to_string(),
        manufacturer: "Jakobs".to_string(),
        item_type: "Shotgun".to_string(),
        rarity_tier: 4,
        required_level: 10,
        cash_value: 820,
        stat_rows: vec![
            GroundLootStatRow::from_compared_stat("Damage", 42.0, Some(300.0), Some(9), 0, ""),
            GroundLootStatRow::from_compared_stat("ReloadTime", 1.7, Some(2.4), None, 1, "s"),
        ],
        ..Default::default()
    };
    card.apply_backpack_capacity_prompts(12, 12, true, false, 0.5);
    assert_eq!(card.primary_prompt, "Backpack 12/12 — FULL");
    assert_eq!(card.hold_prompt.as_deref(), Some("Hold [E] Equip (50%)"));

    hud_driver.set_ground_loot_card(Some(&card));
    assert!(hud_driver.tick(&mut hud_player, &st, 1.0 / 30.0).unwrap());

    assert_eq!(
        hud_player
            .get_variable(hud_handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.backpackFull"))
            .unwrap(),
        AsValue::Bool(true)
    );
    let prompt_html = as_str(
        hud_player
            .get_variable(hud_handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.prompt_tf.htmlText"))
            .unwrap(),
    );
    assert!(
        prompt_html.contains("Backpack 12/12 — FULL") && prompt_html.contains("#FF5A5A"),
        "full backpack warning must render red on weapon card: {prompt_html}"
    );
    assert!(
        prompt_html.contains("Hold [E] Equip (50%)") && prompt_html.contains("#FFD24C"),
        "hold equip hint must render gold on weapon card: {prompt_html}"
    );
    assert_eq!(
        hud_player
            .get_variable(hud_handle, &format!("{HUD_WEAPON_CARD_ROOT_CLIP}.hold_fill._xscale"))
            .unwrap(),
        AsValue::Number(50.0)
    );

    // 3. Inventory driver pushes `"Backpack 12/12 — FULL"` title & red `"12/12 — FULL"` plate when full,
    //    and restores normal `"BACKPACK"` / `"11 / 12"` when a slot opens up.
    let mut inv_player = RuffleMoviePlayer::new_headless();
    let inv_handle = inv_player
        .load(&MovieDescriptor::new(
            "UI_StatusMenu/Wave8FullInv.swf",
            build_synthetic_status_menu_swf(),
        ))
        .unwrap();
    let mut inv_driver = Bl2InventoryDriver::new(inv_handle);
    let full_view = build_sample_inventory_view(12, 12);
    assert!(inv_driver.tick(&mut inv_player, &full_view, 1.0 / 30.0).unwrap());

    assert_eq!(
        inv_player
            .get_variable(inv_handle, "inventory.storageTitle")
            .unwrap(),
        AsValue::String("Backpack 12/12 — FULL".to_string())
    );
    assert_eq!(
        inv_player
            .get_variable(inv_handle, "inventory.storageData")
            .unwrap(),
        AsValue::String("12/12 — FULL".to_string())
    );
    let cap_html = as_str(
        inv_player
            .get_variable(inv_handle, "inventory.storageCount.capacity.htmlText")
            .unwrap(),
    );
    assert!(
        cap_html.contains("12/12 — FULL") && cap_html.contains("#e84848"),
        "full backpack plate must render red '12/12 — FULL': {cap_html}"
    );

    // Drop one item -> 11/12 restores standard header cleanly.
    let open_view = build_sample_inventory_view(11, 12);
    assert!(inv_driver.tick(&mut inv_player, &open_view, 1.0 / 30.0).unwrap());
    assert_eq!(
        inv_player
            .get_variable(inv_handle, "inventory.storageTitle")
            .unwrap(),
        AsValue::String("BACKPACK".to_string())
    );
    assert_eq!(
        inv_player
            .get_variable(inv_handle, "inventory.storageData")
            .unwrap(),
        AsValue::String("11 / 12".to_string())
    );
}

// ------------------------------------------------------------------------------------------------ 4. 4-Resolution Viewport Bounds + 0x0 / 1x1 Safety

#[test]
fn denied_toast_loot_card_and_inventory_header_bounds_hold_across_four_resolutions_and_degenerate_viewports() {
    let standard_resolutions = [
        (1280.0_f64, 720.0_f64, 1.0_f64),
        (1920.0, 1080.0, 1.5),
        (2560.0, 1440.0, 2.0),
        (3840.0, 2160.0, 3.0),
    ];

    let toast_stage = Bl2HudDriver::denied_toast_stage_bounds();
    let card_stage = Bl2HudDriver::weapon_card_stage_bounds();
    assert!(toast_stage[3] < card_stage[1], "denied toast must sit cleanly above weapon card");

    for (w, h, scale) in standard_resolutions {
        let toast_r = Bl2HudDriver::denied_toast_viewport_bounds(w, h);
        let card_r = Bl2HudDriver::weapon_card_viewport_bounds(w, h);
        let inv_r = compute_inventory_header_viewport_bounds(w, h);

        for (name, rect) in [
            ("denied_toast", toast_r),
            ("weapon_card", card_r),
            ("inventory_header", inv_r),
        ] {
            assert!(
                rect.iter().all(|v| v.is_finite()),
                "{name} non-finite at {w}x{h}: {rect:?}"
            );
            assert!(
                rect[0] >= 0.0 && rect[1] >= 0.0 && rect[2] <= w + 1e-6 && rect[3] <= h + 1e-6,
                "{name} out of viewport bounds at {w}x{h}: {rect:?}"
            );
            assert!(
                rect[0] < rect[2] && rect[1] < rect[3],
                "{name} collapsed at {w}x{h}: {rect:?}"
            );
        }

        // Exact proportional scaling from 1280x720 stage.
        assert!((toast_r[0] - toast_stage[0] * scale).abs() < 1e-6);
        assert!((toast_r[2] - toast_stage[2] * scale).abs() < 1e-6);
        assert!((card_r[1] - card_stage[1] * scale).abs() < 1e-6);
        // Zero vertical overlap between denied toast and ground-loot compare card at every resolution.
        assert!(
            toast_r[3] < card_r[1],
            "denied toast ({toast_r:?}) overlaps weapon card ({card_r:?}) at {w}x{h}"
        );
    }

    // Degenerate `0x0`, `1x1`, negative, `NaN`, and `Inf` viewports must NEVER panic or emit NaN/Inf.
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.Wave8DegenerateViewport",
            build_synthetic_hud_swf(),
        ))
        .unwrap();
    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    let st = Bl2HudState::default();
    assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
    driver.show_backpack_full_toast(&mut player, 12, 12).unwrap();

    for (w, h) in [
        (0.0, 0.0),
        (1.0, 1.0),
        (0.0, 720.0),
        (1280.0, 0.0),
        (-640.0, -360.0),
        (f64::NAN, f64::NAN),
        (f64::INFINITY, 1080.0),
        (1920.0, f64::NEG_INFINITY),
    ] {
        let toast_r = driver.apply_denied_toast_viewport(&mut player, w, h).unwrap();
        let card_r = Bl2HudDriver::weapon_card_viewport_bounds(w, h);
        let inv_r = compute_inventory_header_viewport_bounds(w, h);
        let max_w = if w.is_finite() && w > 0.0 { w } else { HUD_STAGE_WIDTH };
        let max_h = if h.is_finite() && h > 0.0 { h } else { HUD_STAGE_HEIGHT };
        let inv_max_w = if w.is_finite() && w > 0.0 { w } else { STATUS_MENU_STAGE_WIDTH };
        let inv_max_h = if h.is_finite() && h > 0.0 { h } else { STATUS_MENU_STAGE_HEIGHT };

        for rect in [toast_r, card_r] {
            assert!(rect.iter().all(|v| v.is_finite()), "non-finite rect {rect:?} for {w}x{h}");
            assert!(rect[0] >= 0.0 && rect[1] >= 0.0);
            assert!(rect[0] <= rect[2] && rect[1] <= rect[3]);
            assert!(rect[2] <= max_w + 1e-6 && rect[3] <= max_h + 1e-6);
        }
        assert!(inv_r.iter().all(|v| v.is_finite()));
        assert!(inv_r[0] >= 0.0 && inv_r[1] >= 0.0);
        assert!(inv_r[0] <= inv_r[2] && inv_r[1] <= inv_r[3]);
        assert!(inv_r[2] <= inv_max_w + 1e-6 && inv_r[3] <= inv_max_h + 1e-6);
    }

    // Direct `HudViewportLayout::project_stage_rect_clamped` guard against NaN stage inputs.
    let layout_1x1 = compute_hud_viewport_layout(1.0, 1.0);
    let clamped = layout_1x1.project_stage_rect_clamped([f64::NAN, -50.0, 9999.0, f64::INFINITY]);
    assert!(clamped.iter().all(|v| v.is_finite()));
    assert!(clamped[0] >= 0.0 && clamped[1] >= 0.0 && clamped[2] <= 1.0 && clamped[3] <= 1.0);
    assert!(clamped[0] <= clamped[2] && clamped[1] <= clamped[3]);
}
