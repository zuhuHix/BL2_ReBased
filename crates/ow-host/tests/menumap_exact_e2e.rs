//! MENUMAP-EXACT-1: End-to-end synthetic tests and real-install 3-PNG GPU proof for authentic
//! Borderlands 2 `Menumap` Main Menu (`TitleMenusClik` visual/functional parity, real
//! `UI_Options.Options` SWF, live 360° orbital camera, 200 s Day/Night cycle, weapon-equipped
//! `PlayerStandIn_2`, background Claptrap, sunlit hillside bushes, seamless sky, waterfall spray).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_core::units::Rotator;
use ow_host::char_select_movie::is_fresh_new_game_opening_transition;
use ow_host::inventory::InventoryState;
use ow_host::load_character_movie::LoadCharacterEntry;
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::pause_movie::{
    Bl2FrontEndMovieDriver, DEFAULT_HEADER_SPLIT_Y_RATIO, DEFAULT_HEADER_Y_ROTATION_DEG,
    DEFAULT_PAUSE_Y_ROTATION_DEG, FRONT_END_CONNECTION_QUALITY_GREAT, FRONT_END_MOTD_VISIBLE_FRAME,
    FrontEndMenuAction, FrontEndMenuEntry, FrontEndMenuState, FrontEndPage, MenuCameraPose,
    MenuStageLayout, MenuStandInSlot, OptionsCategory, OptionsMenuAction, PauseMenuState,
    PauseNetworkMode, VaultHunterClass, format_front_end_lobby_header,
};
use ow_host::play::ui_layer::WindowedUiLayer;
use ow_host::play::{
    ActionBridge, PlayDrawer, PlayStats, PlayWorld, push_front_end_options_action,
    push_loaded_character_selection, read_front_end_options_menu, set_load_character_active,
    title_menu_split_scissor_rects_3band,
};
use ow_host::sim::{HostCommand, PlayActions, Simulation, Snapshot};
use ow_host::ui::RuffleMoviePlayer;
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};

const FRAME_60: Duration = Duration::from_millis(17);

fn synthetic_floor_world() -> CollisionWorld {
    let lo = [-4096.0, -4096.0, -64.0];
    let hi = [4096.0, 4096.0, 0.0];
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        pts.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    CollisionWorld::new(vec![Brush::from_hull(&pts, &[], 0).expect("floor brush")])
}

fn synthetic_mover() -> Mover {
    Mover::spawn(MovementParams::maya(), [0.0, 0.0, 96.0], Rotator::new(0, 0, 0))
}

fn synthetic_menu_stage() -> MenuStageLayout {
    MenuStageLayout {
        camera: MenuCameraPose {
            name: "CameraActor_2".to_string(),
            location: [27_057.3, 3_622.0, 24_317.0],
            rotation: Rotator::new(2048, 20480, 0),
            fov_deg: 90.0,
        },
        primary_stand_in: MenuStandInSlot {
            name: "PlayerStandIn_2".to_string(),
            location: [27_200.7, 3_738.2, 24_272.8],
            rotation: Rotator::new(0, -12288, 0),
            is_primary: true,
        },
        stand_ins: vec![MenuStandInSlot {
            name: "PlayerStandIn_2".to_string(),
            location: [27_200.7, 3_738.2, 24_272.8],
            rotation: Rotator::new(0, -12288, 0),
            is_primary: true,
        }],
    }
}

// ================================================================================================
// 1. Header (4.0°) vs List (15.0°) 3-Band Tilt Split Math (Synthetic)
// ================================================================================================

#[test]
fn title_menu_3band_tilt_split_is_seamless_monotonic_and_nan_safe() {
    assert!((DEFAULT_HEADER_Y_ROTATION_DEG - 4.0).abs() < 1e-9);
    assert!((DEFAULT_PAUSE_Y_ROTATION_DEG - 15.0).abs() < 1e-9);

    let (hdr, list, right) =
        title_menu_split_scissor_rects_3band((1280, 720), DEFAULT_HEADER_SPLIT_Y_RATIO);
    let [hx, hy, hw, hh] = hdr;
    let [lx, ly, lw, lh] = list;
    let [rx, ry, rw, rh] = right;

    // Zero overlap and zero gap between header (4°) and list (15°) bands on the left 45%.
    assert_eq!(hx, 0);
    assert_eq!(hy, 0);
    assert_eq!(lx, 0);
    assert_eq!(ly, hh, "list band must start immediately after header band");
    assert_eq!(hw, lw, "header and list must share exact left split column width");
    assert_eq!(hh + lh, 720, "header + list heights must tile full viewport height");
    // Right side stays completely flat and covers the exact remainder [hw..1280).
    assert_eq!(rx, hw);
    assert_eq!(ry, 0);
    assert_eq!(hw + rw, 1280);
    assert_eq!(rh, 720);
    // Header split lands cleanly around the menuHeader bottom (~85 px at 720p).
    assert!((70..=110).contains(&hh), "unexpected header split y={hh}");

    // Hostile NaN / Infinity / out-of-range ratios clamp safely without panic or zero-sized bands.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0, 0.0, 1.0, 99.0] {
        let (bh, bl, br) = title_menu_split_scissor_rects_3band((1280, 720), bad);
        assert!(bh[2] > 0 && bh[3] > 0);
        assert!(bl[2] > 0 && bl[3] > 0);
        assert!(br[2] > 0 && br[3] > 0);
        assert_eq!(bh[3] + bl[3], 720);
        assert_eq!(bh[2] + br[2], 1280);
        assert_eq!(bl[1], bh[3]);
    }

    // Additional viewport resolutions: (0, 0) degenerate, ultrawide 2560x1080, and 4:3 800x600.
    let (z_h, z_l, z_r) =
        title_menu_split_scissor_rects_3band((0, 0), DEFAULT_HEADER_SPLIT_Y_RATIO);
    assert_eq!(z_h, [0, 0, 0, 0]);
    assert_eq!(z_l, [0, 0, 0, 0]);
    assert_eq!(z_r, [0, 0, 0, 0]);

    for (w, h) in [(2560u32, 1080u32), (800u32, 600u32)] {
        let (vh, vl, vr) =
            title_menu_split_scissor_rects_3band((w, h), DEFAULT_HEADER_SPLIT_Y_RATIO);
        assert_eq!(vh[0], 0);
        assert_eq!(vh[1], 0);
        assert_eq!(vl[0], 0);
        assert_eq!(vl[1], vh[3]);
        assert_eq!(vh[2], vl[2]);
        assert_eq!(vh[3] + vl[3], h);
        assert_eq!(vr[0], vh[2]);
        assert_eq!(vr[1], 0);
        assert_eq!(vh[2] + vr[2], w);
        assert_eq!(vr[3], h);
        assert!(vh[2] > 0 && vh[3] > 0 && vl[3] > 0 && vr[2] > 0);
    }
}

// ================================================================================================
// 2. Full Authentic 10-Entry Main Menu, Direct NEW GAME, [N] Network Mode & Real Options (Synthetic)
// ================================================================================================

#[test]
fn authentic_main_menu_entries_direct_new_game_network_cycle_and_real_options() {
    let mut fe = FrontEndMenuState::new(false);
    assert_eq!(
        fe.entries(),
        vec![
            "CONTINUE",
            "NEW GAME",
            "MATCHMAKING",
            "NETWORK OPTIONS",
            "SOCIAL",
            "SELECT CHARACTER",
            "OPTIONS",
            "EXTRAS",
            "MODS",
            "QUIT",
        ]
    );
    assert_eq!(FrontEndMenuEntry::ALL.len(), 10);
    assert!(fe.is_entry_disabled(0), "CONTINUE must be disabled without a save");
    assert_eq!(fe.selected_index, 1, "default focus without save must be NEW GAME");

    // Clicking / confirming NEW GAME directly emits StartNewGame (ZERO fake char-select page!).
    let act = fe.activate_selected();
    assert_eq!(
        act,
        Some(FrontEndMenuAction::StartNewGame {
            class: VaultHunterClass::Siren,
        })
    );
    assert_eq!(
        fe.page,
        FrontEndPage::Main,
        "NEW GAME must NOT detour to a fake TitleMenusClik character-select sub-page"
    );

    // [N] Network Mode cycles cleanly through Offline -> LAN -> Friends Only -> Public -> Offline.
    assert_eq!(fe.network_mode, PauseNetworkMode::Offline);
    assert_eq!(fe.cycle_network_mode(), PauseNetworkMode::Lan);
    assert_eq!(fe.cycle_network_mode(), PauseNetworkMode::FriendsOnly);
    assert_eq!(fe.cycle_network_mode(), PauseNetworkMode::Public);
    assert_eq!(fe.cycle_network_mode(), PauseNetworkMode::Offline);

    // Opening OPTIONS shows real multi-category options (NEVER the deleted 2-row FAST WARP stub!).
    fe.selected_index = FrontEndMenuEntry::Options.index();
    assert_eq!(fe.activate_selected(), Some(FrontEndMenuAction::OpenOptions));
    assert_eq!(fe.page, FrontEndPage::Options);
    let opts_entries = fe.entries();
    assert!(
        opts_entries.len() >= 6 && opts_entries[0].contains("TAB:"),
        "OPTIONS must expose real multi-category tabs/rows (not the 2-row stub), got {:?}",
        opts_entries
    );

    // PlayWorld integration: CycleNetworkMode via bridge updates Snapshot + OpenOptions publishes
    // real OptionsMenuState on the bridge; StartNewGame triggers immediate Glacial_P transition.
    let bridge = ActionBridge::default();
    let mut world = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_loaded_mods_count(2)
    .with_menu_stage(Some(synthetic_menu_stage()))
    .with_front_end_open(true, false, 1, None)
    .with_action_bridge(bridge.clone());

    bridge.push_front_end_action(FrontEndMenuAction::CycleNetworkMode);
    let s1 = world.step(&[], FRAME_60).expect("step after [N]");
    assert_eq!(
        s1.front_end_menu.as_ref().unwrap().network_mode,
        PauseNetworkMode::Lan
    );
    assert_eq!(s1.front_end_menu.as_ref().unwrap().loaded_mods_count, 2);

    bridge.push_front_end_action(FrontEndMenuAction::OpenOptions);
    let s2 = world.step(&[], FRAME_60).expect("step after OpenOptions");
    assert_eq!(
        s2.front_end_menu.as_ref().unwrap().page,
        FrontEndPage::Options
    );

    // Regression: OptionsMenuAction::SwitchedCategory via bridge MUST stick (no snap-back!),
    // and OptionsMenuAction::Back MUST restore Main selected_index == Options (6) without leaking
    // same-tick nav input into Main!
    push_front_end_options_action(
        &bridge,
        OptionsMenuAction::SwitchedCategory(OptionsCategory::Video),
    );
    let _ = world.step(&[], FRAME_60).expect("step after SwitchedCategory(Video)");
    let opts_after_switch =
        read_front_end_options_menu(&bridge).expect("published Front-End OptionsMenuState");
    assert_eq!(
        opts_after_switch.category,
        OptionsCategory::Video,
        "SwitchedCategory(Video) via bridge must stick instead of snapping back to Gameplay"
    );
    // Hover row 3 on Video (5 rows total), then send Back + simultaneous Down input:
    bridge.set_front_end_hover(3);
    let _ = world.step(&[], FRAME_60).expect("step after hover inside Options");
    assert_eq!(
        read_front_end_options_menu(&bridge).unwrap().selected,
        3,
        "fe_hover inside FrontEndPage::Options must update pause_options_menu.selected"
    );
    push_front_end_options_action(&bridge, OptionsMenuAction::Back);
    let mut down_same_tick = PlayActions::default();
    down_same_tick.ui_nav = 1;
    let s_back = world
        .step(&[HostCommand::PlayActions(down_same_tick)], FRAME_60)
        .expect("step after Options Back");
    let fe_back = s_back.front_end_menu.as_ref().unwrap();
    assert_eq!(fe_back.page, FrontEndPage::Main);
    assert_eq!(
        fe_back.selected_index,
        FrontEndMenuEntry::Options.index(),
        "exiting Options via Back must restore selected_index=6 and ignore same-tick Main nav"
    );

    // Regression: StartNewGame while has_saved_session && selected_index == 0 MUST rewrite
    // outgoing_front_end.selected_index to NewGame (1) so Track 1's
    // `is_fresh_new_game_opening_transition` ALWAYS recognizes New Game (never misclassifies as Continue!).
    let ng_bridge = ActionBridge::default();
    let mut existing_save = ow_save::PlayerSaveGame::new(1);
    existing_save.character.level = 1;
    existing_save.campaign.current_map = "Glacial_P".to_string();
    let mut ng_world = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_menu_stage(Some(synthetic_menu_stage()))
    .with_front_end_open(true, true, 1, None)
    .with_pending_continue_save(Some(existing_save.clone()))
    .with_action_bridge(ng_bridge.clone());
    let s_init = ng_world.step(&[], FRAME_60).expect("init with save");
    assert_eq!(
        s_init.front_end_menu.as_ref().unwrap().selected_index,
        0,
        "with existing save, Main opens focused on CONTINUE (0)"
    );
    ng_bridge.push_front_end_action(FrontEndMenuAction::StartNewGame {
        class: VaultHunterClass::Siren,
    });
    let s3 = ng_world.step(&[], FRAME_60).expect("step after StartNewGame");
    assert!(s3.finished, "NEW GAME must trigger immediate transition to Glacial_P");
    let req = ng_bridge
        .take_map_transition()
        .expect("NEW GAME must emit MapTransitionRequest");
    assert_eq!(req.target_map_name, "Glacial_P");
    let carryover = ng_bridge
        .take_session_save()
        .expect("NEW GAME must emit pristine carryover save");
    let outgoing_fe = ng_world.front_end_menu();
    assert_eq!(
        outgoing_fe.selected_index,
        FrontEndMenuEntry::NewGame.index(),
        "PlayWorld::front_end_menu().selected_index must be rewritten to NewGame (1) on StartNewGame"
    );
    assert!(
        is_fresh_new_game_opening_transition(
            true,
            &req.target_map_name,
            Some(&carryover),
            Some(&existing_save),
            Some(outgoing_fe),
        ),
        "StartNewGame from Menumap with existing save must pass is_fresh_new_game_opening_transition"
    );

    // Regression: selecting an existing saved character via LoadCharacterMovieStage + same-tick
    // `ui_confirm = true` MUST stay on `FrontEndPage::Main` (never fire `ContinueSession` on the
    // same tick!), and active `LoadCharacterMovieStage` blocks `ui_nav` leaks behind the SWF.
    let lc_bridge = ActionBridge::default();
    let mut lc_world = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_menu_stage(Some(synthetic_menu_stage()))
    .with_front_end_open(true, false, 1, None)
    .with_action_bridge(lc_bridge.clone());
    lc_bridge.push_front_end_action(FrontEndMenuAction::OpenSelectCharacter);
    let s_sc = lc_world.step(&[], FRAME_60).expect("open SelectCharacter");
    assert_eq!(
        s_sc.front_end_menu.as_ref().unwrap().page,
        FrontEndPage::SelectCharacter
    );
    set_load_character_active(&lc_bridge, true);
    let mut leaked_nav = PlayActions::default();
    leaked_nav.ui_nav = 2;
    let s_blocked = lc_world
        .step(&[HostCommand::PlayActions(leaked_nav)], FRAME_60)
        .expect("step while LoadCharacterMovieStage active");
    assert_eq!(
        s_blocked.front_end_menu.as_ref().unwrap().selected_index,
        0,
        "PlayWorld must not leak ui_nav behind active LoadCharacterMovieStage"
    );

    let mut picked_save = ow_save::PlayerSaveGame::new(2);
    picked_save.character.character_class = "GD_Assassin.Character.CharClass_Assassin".to_string();
    picked_save.character.character_name = "SynthZer0".to_string();
    picked_save.character.level = 12;
    picked_save.world.last_map_name = "Sanctuary_P".to_string();
    let entry = LoadCharacterEntry::from_owsv(
        PathBuf::from("slot_2.owsv"),
        Some(2),
        picked_save,
        false,
    );
    set_load_character_active(&lc_bridge, false);
    push_loaded_character_selection(&lc_bridge, entry);
    let mut same_tick_confirm = PlayActions::default();
    same_tick_confirm.ui_confirm = true;
    let s_loaded = lc_world
        .step(&[HostCommand::PlayActions(same_tick_confirm)], FRAME_60)
        .expect("step after LoadCharacter selection + same-tick Enter");
    assert!(
        !s_loaded.finished,
        "selecting a saved character with same-tick ui_confirm must NOT immediately launch ContinueSession"
    );
    let fe_loaded = s_loaded
        .front_end_menu
        .as_ref()
        .expect("Front-End Main Menu must remain open after loading character");
    assert_eq!(fe_loaded.page, FrontEndPage::Main);
    assert_eq!(fe_loaded.selected_index, FrontEndMenuEntry::Continue.index());
    assert!(fe_loaded.has_saved_session);
    assert_eq!(fe_loaded.selected_class, VaultHunterClass::Assassin);
    assert_eq!(fe_loaded.saved_character_summary, "LV 12 SynthZer0");
}

// ================================================================================================
// 3. Menumap 360° Orbital Camera Idle (>20s) + Manual Orbit Bounds & Finite Math (Synthetic)
// ================================================================================================

#[test]
fn menumap_orbital_camera_idle_and_manual_orbit_bounds_and_finite_math() {
    let mut world = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_menu_stage(Some(synthetic_menu_stage()))
    .with_front_end_open(true, false, 1, None);

    let (eye0, rot0, fov0) = world
        .menumap_camera_pose()
        .expect("Menumap camera pose must exist");
    assert!(eye0.iter().all(|c| c.is_finite()));
    assert!((fov0 - 90.0).abs() < 1e-3);

    // Before 20 s idle delay, camera stays near frame-0 anchor (only gentle handheld breathing).
    world.advance_menumap_camera(10.0);
    let (eye10, _, _) = world.menumap_camera_pose().unwrap();
    let dx10 = f64::from(eye10[0] - eye0[0]);
    let dy10 = f64::from(eye10[1] - eye0[1]);
    let d10 = ow_core::num::sqrt_f64(dx10 * dx10 + dy10 * dy10);
    assert!(
        d10 < 5.0,
        "camera must hold anchor before 20 s idle delay, moved {d10} uu"
    );

    // After >20 s idle (e.g. +25 s more -> 35 s total, 15 s of orbit at 6 deg/s = ~90°), camera
    // orbits smoothly around InterpActor_0 keeping finite coordinates and preserved radius!
    world.advance_menumap_camera(25.0);
    let (eye35, rot35, fov35) = world.menumap_camera_pose().unwrap();
    assert!(eye35.iter().all(|c| c.is_finite()));
    assert!(fov35.is_finite());
    let dx35 = f64::from(eye35[0] - eye0[0]);
    let dy35 = f64::from(eye35[1] - eye0[1]);
    let d35 = ow_core::num::sqrt_f64(dx35 * dx35 + dy35 * dy35);
    assert!(
        d35 > 120.0,
        "idle 360° orbit after 35 s must move eye substantially around pivot, got {d35} uu"
    );
    assert_ne!(rot35.yaw, rot0.yaw, "orbit must rotate camera yaw");

    // Manual orbit clamps pitch strictly inside ±7° and handles NaN/Inf safely.
    world.apply_menumap_orbit(45.0, 999.0);
    let (eye_hi, rot_hi, _) = world.menumap_camera_pose().unwrap();
    assert!(eye_hi.iter().all(|c| c.is_finite()));
    let pitch_delta_deg = (rot_hi.pitch.wrapping_sub(rot0.pitch) as f64).abs() * (360.0 / 65536.0);
    assert!(
        pitch_delta_deg <= 7.5,
        "manual orbit pitch must stay clamped to ±7°, got {pitch_delta_deg}°"
    );
    world.apply_menumap_orbit(f32::NAN, f32::NEG_INFINITY);
    let (eye_nan, _, _) = world.menumap_camera_pose().unwrap();
    assert!(eye_nan.iter().all(|c| c.is_finite()));

    // Regression: switching from TitleMain -> Options must reset/suppress manual orbit so Options
    // never inherits a tilted Main Menu orbit.
    let orbit_bridge = ActionBridge::default();
    let mut opt_world = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_menu_stage(Some(synthetic_menu_stage()))
    .with_front_end_open(true, false, 1, None)
    .with_action_bridge(orbit_bridge.clone());
    opt_world.apply_menumap_orbit(75.0, 5.0);
    let (eye_orbited, _, _) = opt_world.menumap_camera_pose().unwrap();
    orbit_bridge.push_front_end_action(FrontEndMenuAction::OpenOptions);
    for _ in 0..45 {
        let _ = opt_world.step(&[], FRAME_60).expect("step into Options");
    }
    let (eye_in_opts, _, _) = opt_world.menumap_camera_pose().unwrap();
    let mut clean_opt_world = PlayWorld::new(
        synthetic_floor_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_menu_stage(Some(synthetic_menu_stage()))
    .with_front_end_open(true, false, 1, None)
    .with_action_bridge(ActionBridge::default());
    // Compare settled Options camera with vs without prior manual orbit (must match closely!).
    let _ = clean_opt_world.step(&[], FRAME_60);
    let dx_opt = f64::from(eye_in_opts[0] - eye_orbited[0]);
    let dy_opt = f64::from(eye_in_opts[1] - eye_orbited[1]);
    let dist_from_orbited = ow_core::num::sqrt_f64(dx_opt * dx_opt + dy_opt * dy_opt);
    assert!(
        dist_from_orbited > 40.0,
        "transitioning TitleMain -> Options must reset prior 75° manual orbit (moved {dist_from_orbited} uu)"
    );
    // Returning Options -> TitleMain must stay cleanly reset (zero leftover 75° manual orbit).
    orbit_bridge.push_front_end_action(FrontEndMenuAction::BackToMain);
    for _ in 0..45 {
        let _ = opt_world.step(&[], FRAME_60).expect("step back to TitleMain");
    }
    let (eye_back_main, _, _) = opt_world.menumap_camera_pose().unwrap();
    let dx_ret = f64::from(eye_back_main[0] - eye0[0]);
    let dy_ret = f64::from(eye_back_main[1] - eye0[1]);
    let dist_from_origin = ow_core::num::sqrt_f64(dx_ret * dx_ret + dy_ret * dy_ret);
    assert!(
        dist_from_origin < 5.0,
        "returning TitleMain -> Options -> TitleMain must keep manual orbit reset (drift={dist_from_origin} uu)"
    );
}

// ================================================================================================
// 4. Party Card Connection Quality Bars, Active Mission Header & MOTD Visibility (Synthetic)
// ================================================================================================

#[test]
fn party_card_signal_bars_active_mission_header_and_motd_visibility() {
    assert_eq!(FRONT_END_CONNECTION_QUALITY_GREAT, "three");
    assert_eq!(FRONT_END_MOTD_VISIBLE_FRAME, 15.0);

    let mut fe = FrontEndMenuState::new(true);
    fe.active_mission_name = "My First Gun".to_string();
    assert_eq!(format_front_end_lobby_header(&fe), "My First Gun");

    // Empty mission name falls back cleanly to "Windshear Waste" (with save) / "Borderlands 2" (without save).
    fe.active_mission_name = "   ".to_string();
    assert_eq!(format_front_end_lobby_header(&fe), "Windshear Waste");
    let mut fe_no_save = FrontEndMenuState::new(false);
    fe_no_save.active_mission_name = "   ".to_string();
    assert_eq!(format_front_end_lobby_header(&fe_no_save), "Borderlands 2");

    // Real headless Ruffle verification on synthetic TitleMenusClik clips if installed SWF exists;
    // also verify PauseMenuState hides MOTD while FrontEndPage::Main shows MOTD cleanly.
    let mut pause = PauseMenuState::bl2_default();
    pause.open = true;
    assert_eq!(pause.entries.len(), 5);

    // Clean-room synthetic SWF exposing `menu.inner.messageOfTheDay` so Ruffle tests real MOTD
    // `_visible` toggling (`true` on `FrontEndPage::Main`, `false` on `PauseMenuState`).
    let synth_swf = build_minimal_motd_probe_swf();
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
            synth_swf,
        ))
        .expect("load synthetic MOTD SWF");
    let mut driver = Bl2FrontEndMovieDriver::new(handle);
    let mut fe_main = FrontEndMenuState::new(true);
    fe_main.page = FrontEndPage::Main;
    driver
        .sync_front_end(&mut player, &fe_main)
        .expect("sync FrontEnd Main");
    assert_eq!(
        player
            .get_variable(handle, "menu.inner.messageOfTheDay._visible")
            .unwrap(),
        AsValue::Bool(true),
        "FrontEndPage::Main must show messageOfTheDay"
    );
    driver
        .sync_state(&mut player, &pause)
        .expect("sync PauseMenuState");
    assert_eq!(
        player
            .get_variable(handle, "menu.inner.messageOfTheDay._visible")
            .unwrap(),
        AsValue::Bool(false),
        "PauseMenuState must hide messageOfTheDay"
    );

    // Pure background Claptrap & waterfall VFX helpers produce finite, non-empty state.
    let ct0 = PlayDrawer::menumap_background_claptrap_instance(0.0);
    let ct1 = PlayDrawer::menumap_background_claptrap_instance(12.5);
    assert!(ct0.visible && ct1.visible);
    assert!(ct0.feet_pos_uu.iter().all(|c| c.is_finite()));
    assert!(ct1.feet_pos_uu.iter().all(|c| c.is_finite()));
    assert_ne!(ct0.feet_pos_uu, ct1.feet_pos_uu, "background Claptrap should animate over time");

    let mut wf = PlayDrawer::menumap_waterfall_ambient_vfx();
    wf.step(1.5);
    let (alpha_q, _add_q) = wf.collect_quads([27_057.3, 3_622.0, 24_317.0]);
    assert!(
        !alpha_q.is_empty(),
        "Menumap waterfall spray emitters must produce visible mist quads near camera"
    );
}

/// Builds a minimal clean-room SWF v8 movie initializing `menu.inner.messageOfTheDay` (`inner`,
/// `motdHeader`, `motdBody`, `_visible = false`) plus `menu.inner.list` and `menu.inner.menuHeader`
/// so headless Ruffle verifies MOTD visibility transitions with zero Gearbox bytes (`AGENTS.md` Rule 9).
fn build_minimal_motd_probe_swf() -> Vec<u8> {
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
    set_child_obj(&mut actions, &[], "menu");
    set_child_obj(&mut actions, &["menu"], "inner");
    set_child_obj(&mut actions, &["menu", "inner"], "menuHeader");
    set_child_obj(&mut actions, &["menu", "inner", "menuHeader"], "menuHeaderText");
    set_child_obj(&mut actions, &["menu", "inner"], "list");
    set_child_obj(&mut actions, &["menu", "inner"], "messageOfTheDay");
    set_child_obj(&mut actions, &["menu", "inner", "messageOfTheDay"], "inner");
    set_child_obj(&mut actions, &["menu", "inner", "messageOfTheDay", "inner"], "motdHeader");
    set_child_obj(&mut actions, &["menu", "inner", "messageOfTheDay", "inner"], "motdBody");
    get_path(&mut actions, &["menu", "inner", "messageOfTheDay"]);
    push_str(&mut actions, "_visible");
    push_bool(&mut actions, false);
    actions.push(0x4F);
    actions.push(0x00); // ActionEnd

    let mut body: Vec<u8> = Vec::new();
    // Minimal 1280x720 SWF RECT (16-bit signed fields, twips) + 24fps + 1 frame.
    body.extend_from_slice(&[0x78, 0x00, 0x05, 0x5F, 0x00, 0x00, 0x0F, 0xA0, 0x00]);
    body.extend_from_slice(&[0x00, 0x18, 0x01, 0x00]);
    // Tag 12 (DoAction)
    let hdr = ((12u16) << 6) | 0x3F;
    body.extend_from_slice(&hdr.to_le_bytes());
    body.extend_from_slice(&(actions.len() as u32).to_le_bytes());
    body.extend_from_slice(&actions);
    // Tag 1 (ShowFrame) + Tag 0 (End)
    body.extend_from_slice(&((1u16) << 6).to_le_bytes());
    body.extend_from_slice(&0u16.to_le_bytes());

    let mut swf = Vec::with_capacity(8 + body.len());
    swf.extend_from_slice(b"FWS");
    swf.push(8);
    swf.extend_from_slice(&((8 + body.len()) as u32).to_le_bytes());
    swf.extend_from_slice(&body);
    swf
}

// ================================================================================================
// 5. Real-Install 3-PNG GPU Proof (`#[ignore = "requires local BL2 install"]`)
// ================================================================================================

fn find_bl2_install() -> PathBuf {
    if let Ok(p) = std::env::var("BL2_DIR") {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return pb;
        }
    }
    let default_steam = PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2");
    if default_steam.exists() {
        return default_steam;
    }
    panic!("Borderlands 2 install not found (set BL2_DIR or install via Steam)");
}

fn create_headless_gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let adapter = ow_host::executor::block_on(instance.request_adapter(
        &wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        },
    ))
    .ok()?;
    let features = adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC;
    let (device, queue) = ow_host::executor::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("menumap-exact-proof"),
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        },
    ))
    .ok()?;
    Some((device, queue))
}

fn readback_texture_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let unpadded_bpr = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bpr = unpadded_bpr.div_ceil(align) * align;
    let buf_size = u64::from(padded_bpr) * u64::from(height);
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("menumap-exact-readback"),
        size: buf_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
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
    queue.submit(Some(enc.finish()));
    let slice = staging.slice(..);
    let ready = Arc::new(Mutex::new(None));
    let ready_c = Arc::clone(&ready);
    slice.map_async(wgpu::MapMode::Read, move |res| {
        *ready_c.lock().unwrap() = Some(res);
    });
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
    ready
        .lock()
        .unwrap()
        .take()
        .expect("map_async callback fired")
        .expect("map_async succeeded");

    let mapped = slice.get_mapped_range().expect("mapped range");
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        let start = y * padded_bpr as usize;
        rgba.extend_from_slice(&mapped[start..start + unpadded_bpr as usize]);
    }
    drop(mapped);
    staging.unmap();
    rgba
}

fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    let png = ow_assets::png::encode(width, height, rgba).expect("encode PNG");
    std::fs::write(path, png).expect("write PNG file");
}

fn is_supported_gpu_texture_class(class: &str) -> bool {
    let leaf = class.rsplit('.').next().unwrap_or(class);
    matches!(
        leaf,
        "Texture2D" | "LightMapTexture2D" | "ShadowMapTexture2D" | "TextureFlipBook"
    )
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_menumap_exact_three_png_proof() {
    use ow_host::draw::DrawPlan;
    use ow_host::lightmap::{self, SceneLighting};
    use ow_host::lighting::{SceneLights, decode_color_grading_lut};
    use ow_host::material::{MaterialLibrary, decode_texture};
    use ow_host::movement::sanctuary::{self, landed_excluded_levels};
    use ow_host::pause_movie::extract_menu_stage_from_package;
    use ow_host::play::PlayDrawReport;
    use ow_host::render::{Drawer, GpuTextureSource, Lighting, TextureSource};

    let install_root = find_bl2_install();
    let install = ow_host::find_install(&install_root).expect("find_install");
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("local")
        .join("scratch")
        .join("menumap_exact_proof");
    std::fs::create_dir_all(&out_dir).expect("create menumap_exact_proof dir");

    let (device, queue) = create_headless_gpu().expect("wgpu adapter required");
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let size = (1280u32, 720u32);

    let (menu_map, menu_file) =
        sanctuary::resolve_map(&install.cooked, "Menumap").expect("resolve Menumap");
    let mut loaded_menu = sanctuary::load_for_play_at(&install.cooked, &menu_map, menu_file.as_deref())
        .expect("load_for_play_at Menumap");
    let excluded = landed_excluded_levels(&menu_map);
    let mut library =
        MaterialLibrary::read(&mut loaded_menu.defs, &mut loaded_menu.space, &loaded_menu.scene);
    let lights = SceneLights::read(&mut loaded_menu.defs, &mut loaded_menu.space, &loaded_menu.scene);
    let lighting = Lighting::from_scene(&lights);
    let baked = SceneLighting::read(
        &loaded_menu.defs,
        &loaded_menu.scene,
        lights.sun.as_ref().and_then(|s| s.light_guid),
    );
    let mut terrains = loaded_menu.scene.decode_terrains_excluding(&loaded_menu.defs, &excluded);
    library.prepare_terrain_textures(
        &mut loaded_menu.defs,
        &mut loaded_menu.space,
        &loaded_menu.scene,
        &mut terrains.meshes,
    );
    let bsp = loaded_menu.scene.decode_bsp_batches_excluding(
        &loaded_menu.defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &excluded,
    );
    let bsp_materials = library.prepare_bsp_materials(
        &mut loaded_menu.defs,
        &mut loaded_menu.space,
        &loaded_menu.scene,
        &bsp.batches,
    );
    let plan = DrawPlan::build_lit_excluding(
        &loaded_menu.scene,
        Some(&library),
        Some(&baked),
        &excluded,
    );
    let pp_lut = lights
        .post_process
        .as_ref()
        .and_then(|pp| decode_color_grading_lut(&loaded_menu.defs, &loaded_menu.scene, pp).ok().flatten());
    let menu_stage = loaded_menu
        .scene
        .levels
        .first()
        .map(|lvl| loaded_menu.defs.packages().get(lvl.package))
        .and_then(extract_menu_stage_from_package);

    let pause_bundle = ow_assets::swf_movie::prepare_pause_menu_swf_bundle(&install.root)
        .expect("prepare_pause_menu_swf_bundle");
    let ui = WindowedUiLayer::new()
        .with_cooked_dir(install.cooked.clone())
        .with_bl2_pause(pause_bundle);

    let bridge = ActionBridge::default();
    let mut save = ow_save::PlayerSaveGame::new(1);
    save.character.character_name = "Maya".to_string();
    save.character.level = 1;
    save.world.last_map_name = "Glacial_P".to_string();

    let mut sim = PlayWorld::new(
        loaded_menu.collision.world,
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap")
    .with_installed_travel_destinations(Vec::new(), Some(install.cooked.clone()))
    .with_inventory(InventoryState::empty_front_end())
    .with_menu_stage(menu_stage)
    .with_front_end_open(true, true, 1, None)
    .with_pending_continue_save(Some(save))
    .with_loaded_mods_count(1)
    .with_action_bridge(bridge.clone());

    let defs_rc = Rc::new(loaded_menu.defs);
    let scene_rc = Rc::new(loaded_menu.scene);
    let lib_rc = Rc::new(library);
    let baked_rc = Rc::new(baked);

    let gpu_source: GpuTextureSource = {
        let d = Rc::clone(&defs_rc);
        let s = Rc::clone(&scene_rc);
        let l = Rc::clone(&lib_rc);
        let b = Rc::clone(&baked_rc);
        Box::new(move |path: &str| {
            if path.starts_with(lightmap::KEY_PREFIX) {
                let (_, holder) = b
                    .textures
                    .get(path)
                    .ok_or_else(|| format!("missing lightmap {path}"))?;
                return ow_assets::texture::read_lighting_texture_for_gpu(
                    d.packages().get(holder.package),
                    holder.export,
                    ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                    &ow_package::props::NoArrayTypes,
                    &s.assets.tfc_root,
                )
                .map_err(|e| e.to_string());
            }
            let tex = s
                .textures
                .get(path)
                .or_else(|| l.textures.get(path))
                .ok_or_else(|| format!("missing tex {path}"))?;
            if !is_supported_gpu_texture_class(&tex.class) {
                return Err(format!("unsupported gpu tex class {}", tex.class));
            }
            let holder = tex
                .holder
                .as_ref()
                .ok_or_else(|| format!("missing holder for {path}"))?;
            ow_assets::texture::read_texture_for_gpu(
                d.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &s.assets.tfc_root,
            )
            .map_err(|e| e.to_string())
        })
    };
    let rgba_source: TextureSource = Box::new(move |path: &str| {
        if path.starts_with(lightmap::KEY_PREFIX) {
            baked_rc.decode(&defs_rc, &scene_rc, path)
        } else {
            decode_texture(&defs_rc, &scene_rc, &lib_rc, path)
        }
    });

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new(plan, lighting, rgba_source, Some(size), None, None, report)
        .with_post_process(lights.post_process.clone(), pp_lut)
        .with_gpu_textures(gpu_source)
        .with_dynamic_lights(lights.dynamic_lights.clone())
        .with_terrain(terrains.meshes)
        .with_bsp(bsp.batches, bsp_materials)
        .with_fov_deg(90.0)
        .with_map_name(menu_map.clone())
        .with_cooked(Some(install.cooked.clone()))
        .with_action_bridge(bridge.clone())
        .with_ui(ui);
    if let Some(cycle) = lights.day_night.clone() {
        drawer = drawer.with_day_night(lights.clone(), cycle, 0.0);
    }

    drawer.attach(&device, &queue, format).expect("attach Menumap drawer");
    let claptrap_loaded = drawer.preload_menumap_claptrap_sync();
    eprintln!("MENUMAP-EXACT-1: preload_menumap_claptrap_sync={claptrap_loaded}");

    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("menumap-exact-target"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let render_frames = |sim: &mut PlayWorld, drawer: &mut PlayDrawer, count: usize, dt: Duration| {
        for _ in 0..count {
            let snap: Snapshot = sim.step(&[], dt).expect("sim step");
            drawer.snapshot(&snap);
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            drawer
                .encode(&device, &queue, &mut enc, &target_view, size, dt)
                .expect("drawer encode");
            queue.submit(Some(enc.finish()));
        }
    };

    // --------------------------------------------------------------------------------------------
    // PNG 1: 01_menumap_main_menu_exact.png (Live Menumap + TitleMenusClik Main Menu)
    // --------------------------------------------------------------------------------------------
    render_frames(&mut sim, &mut drawer, 14, FRAME_60);
    let rgba_1 = readback_texture_rgba(&device, &queue, &target_tex, size.0, size.1);
    let png_1 = out_dir.join("01_menumap_main_menu_exact.png");
    save_rgba_png(&png_1, size.0, size.1, &rgba_1);
    eprintln!("SAVED PNG 1: {}", png_1.display());

    // --------------------------------------------------------------------------------------------
    // PNG 2: 02_menumap_options_open.png (Clicking OPTIONS -> real UI_Options.Options SWF!)
    // --------------------------------------------------------------------------------------------
    bridge.push_front_end_action(FrontEndMenuAction::OpenOptions);
    render_frames(&mut sim, &mut drawer, 12, FRAME_60);
    let rgba_2 = readback_texture_rgba(&device, &queue, &target_tex, size.0, size.1);
    let png_2 = out_dir.join("02_menumap_options_open.png");
    save_rgba_png(&png_2, size.0, size.1, &rgba_2);
    eprintln!("SAVED PNG 2: {}", png_2.display());

    // --------------------------------------------------------------------------------------------
    // PNG 3: 03_menumap_orbit_vista.png (Mid-orbit showing canyon vista, Helios/Elpis & Claptrap!)
    // --------------------------------------------------------------------------------------------
    bridge.push_front_end_action(FrontEndMenuAction::BackToMain);
    bridge.push_front_end_action(FrontEndMenuAction::SetNetworkMode {
        mode: PauseNetworkMode::FriendsOnly,
    });
    sim.apply_menumap_orbit(-42.0, 2.0);
    render_frames(&mut sim, &mut drawer, 12, Duration::from_millis(120));
    let rgba_3 = readback_texture_rgba(&device, &queue, &target_tex, size.0, size.1);
    let png_3 = out_dir.join("03_menumap_orbit_vista.png");
    save_rgba_png(&png_3, size.0, size.1, &rgba_3);
    eprintln!("SAVED PNG 3: {}", png_3.display());

    assert!(png_1.exists() && png_2.exists() && png_3.exists());
}
