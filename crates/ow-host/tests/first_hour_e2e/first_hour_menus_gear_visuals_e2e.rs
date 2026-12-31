//! First-hour New Game flow, Character Select, Pause/Options menu, and 3D gear visuals /
//! inventory thumbnail E2E verification suite.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! - Default tests use purely synthetic fixtures (`AGENTS.md` Rule 9) and label all unverified
//!   host UI/gear tunings `UNVERIFIED` (`AGENTS.md` Rule 7).
//! - The real-install verification test is marked `#[ignore = "requires local BL2 install"]` and
//!   resolves the player's installed Borderlands 2 `Startup.upk` across unified Windows + Linux
//!   environment variables and Steam library paths.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ow_assets::gestalt_mesh::AssembledGestaltMesh;
use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::skeletal_lods::NativeSkeletalMesh;
use ow_core::{DetMap, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::Install;
use ow_host::anim::gpu::SkinnedMaterialSpec;
use ow_host::bink_video::BinkSkipLocalizedText;
use ow_host::char_select_movie::{
    CHAR_SELECT_STAGE_HEIGHT, CHAR_SELECT_STAGE_WIDTH, CHAR_SELECT_TURNTABLE_RECT,
    CHARACTER_SELECT_FADE_TO_WHITE_SEC, CharSelectHitTarget, CharacterSelectState,
    CharacterSelectUiState, CustomizationSlot, CustomizeMenuEntry, DEFAULT_CHAR_SELECT_ORDER,
    MAX_CHARACTER_NAME_CHARS, apply_confirmed_character_to_save, char_select_customize_rect,
    char_select_option_row_rect, char_select_portrait_rect, hit_test_char_select,
    is_fresh_new_game_opening_transition, normalize_char_select_pointer, show_all_stage_rect,
};
use ow_host::find_install;
use ow_host::frame::Mat4;
use ow_host::gear_visuals::{
    DeployedSkillKind, DeployedSkillVisualOptions, GearVisualSpec, assemble_gear_visual_with_cache,
    build_deployed_skill_render_parts_with_options, deployed_skill_bounds,
    native_skeletal_to_assembled, roll_starter_gear_loadout, static_mesh_to_assembled,
};
use ow_host::inventory::GearSlotKind;
use ow_host::inventory_thumbs::{
    PartTemplateCache, ThumbLruCache, ThumbnailBatchRequest, ThumbnailPriority,
    ThumbnailRenderBudget, WeaponThumbPose, compute_gear_thumb_framing,
    compute_weapon_thumb_framing_with_lighting, contain_fit_rect, render_batch_budgeted,
    render_gear_icon_rgba, render_weapon_fallback_rgba,
};
use ow_host::loadout::{
    WeaponFamily, WeaponRegistryScope, list_weapon_balances, rarity_color_for_band,
    roll_weapon_balance,
};
use ow_host::material::MaterialLibrary;
use ow_host::pause_movie::{
    FpsCapPreset, FrontEndMenuAction, FrontEndMenuEntry, FrontEndMenuState, FrontEndPage,
    HOST_OPTION_FOV_MAX_DEG, HOST_OPTION_FOV_MIN_DEG, HOST_OPTION_SENSITIVITY_MAX,
    HOST_OPTION_SENSITIVITY_MIN, HostUserOptions, OptionsCategory, OptionsMenuAction, OptionsRow,
    PauseConfirmChoice, PauseMenuEntry, PauseMenuKey, PauseMovieAction, PauseMoviePage,
    PauseMovieState, PauseOptionsSettings, PauseQuitTarget, PauseSaveStatus, VaultHunterClass,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::startup_intro::{
    BinkHeaderMetadata, DiscoveredIntroMovie, DiscoveredStartupMovies, FullScreenMovieConfig,
    IntroStage, SkipInputKind, SkipInputOutcome, StartupIntroConfig, StartupIntroState,
};
use ow_host::viewmodel::{WeaponVisualSlot, assemble_weapon_slot_visual};
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;
use ow_save::{CampaignChapter, PlayerSaveGame};

// ------------------------------------------------------------------------------------------------
// Synthetic helpers
// ------------------------------------------------------------------------------------------------

fn synth_discovered_mega_intro() -> DiscoveredStartupMovies {
    let mut cfg = FullScreenMovieConfig::default();
    cfg.bink_skip_delay = 0.5;
    cfg.bink_skip_timeout = 5.0;
    let movie = DiscoveredIntroMovie {
        stage: IntroStage::MegaIntro,
        path: PathBuf::from("MegaIntro.bik"),
        is_4k_variant: false,
        header: Some(BinkHeaderMetadata {
            codec_fourcc: *b"BIKi",
            is_bink2: false,
            width: 1280,
            height: 720,
            frame_count: 300,
            fps_num: 30,
            fps_den: 1,
            duration_sec: 10.0,
        }),
        subtitle_script_path: None,
    };
    DiscoveredStartupMovies {
        movies_dir: Some(PathBuf::from("Movies")),
        publisher_logo: None,
        developer_logo: None,
        nvidia_logo: None,
        attract_movie: None,
        mega_intro: Some(movie),
        loading_movie: None,
        full_screen_movie_config: cfg,
        skip_text: BinkSkipLocalizedText::default(),
    }
}

fn synth_box_assembled_mesh(size: [f32; 3], material_name: &str) -> AssembledGestaltMesh {
    let hx = size[0] * 0.5;
    let hy = size[1] * 0.5;
    let hz = size[2] * 0.5;
    let corners = [
        [-hx, -hy, -hz],
        [hx, -hy, -hz],
        [hx, hy, -hz],
        [-hx, hy, -hz],
        [-hx, -hy, hz],
        [hx, -hy, hz],
        [hx, hy, hz],
        [-hx, hy, hz],
    ];
    let uvs = [
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
    ];
    let vertices: Vec<SkinVertex> = corners
        .iter()
        .enumerate()
        .map(|(i, &pos)| {
            SkinVertex::new(pos, uvs[i], i, vec![Influence::new(0, 1.0)])
        })
        .collect();
    let indices: Vec<u32> = vec![
        0, 1, 2, 0, 2, 3, // bottom
        4, 6, 5, 4, 7, 6, // top
        0, 4, 5, 0, 5, 1, // -Y
        2, 6, 7, 2, 7, 3, // +Y
        0, 3, 7, 0, 7, 4, // -X
        1, 5, 6, 1, 6, 2, // +X
    ];
    let normals = vec![[0.0, 0.0, 1.0]; vertices.len()];
    let mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vertices,
        indices,
        vec![SkinSection::new(0, 0, 12)],
        vec![material_name.to_string()],
    );
    let native = NativeSkeletalMesh::new(
        mesh,
        normals,
        vec![material_name.to_string()],
        Vec::new(),
        [0.0, 0.0, 0.0],
        [hx, hy, hz],
    );
    match native_skeletal_to_assembled(&native) {
        Ok(assembled) => assembled,
        Err(err) => panic!("synthetic box assembly failed: {err}"),
    }
}

fn mat4_all_finite(m: &Mat4) -> bool {
    m.cols.iter().all(|c| c.iter().all(|v| v.is_finite()))
}

fn stage_to_viewport_px(stage_xy: (f32, f32), viewport: (u32, u32)) -> (f64, f64) {
    let (rx, ry, rw, rh) =
        show_all_stage_rect(viewport, (CHAR_SELECT_STAGE_WIDTH, CHAR_SELECT_STAGE_HEIGHT));
    let px = f64::from(rx + (stage_xy.0 / CHAR_SELECT_STAGE_WIDTH) * rw);
    let py = f64::from(ry + (stage_xy.1 / CHAR_SELECT_STAGE_HEIGHT) * rh);
    (px, py)
}

fn rect_center(r: [f32; 4]) -> (f32, f32) {
    ((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5)
}

fn rects_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

fn discover_real_bl2_install() -> Install {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for key in [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_ROOT",
        "BL2_GAME_DIR",
        "OW_GAME_DIR",
    ] {
        if let Some(val) = std::env::var_os(key)
            && !val.is_empty()
        {
            let p = PathBuf::from(val);
            candidates.push(p.clone());
            if let Some(root) = p.parent().and_then(|q| q.parent()) {
                candidates.push(root.to_path_buf());
            }
        }
    }
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));
    for candidate in &candidates {
        if let Ok(install) = find_install(candidate) {
            return install;
        }
    }
    panic!("BL2 install not found; set OW_BL2_ROOT or OW_COOKED_DIR (checked: {candidates:?})");
}

// ------------------------------------------------------------------------------------------------
// 1. Startup Intro -> Front-End New Game -> Character Select (All 6 VHs + Maya default + re-entry)
// ------------------------------------------------------------------------------------------------

#[test]
fn new_game_to_char_select_all_six_vault_hunters_maya_default_and_reentry_reset() {
    // A. UTF-8 stem safety + NaN/Inf skip-config safety + smooth fade-out transition on StartupIntroState.
    assert_eq!(IntroStage::from_movie_stem("ééa"), None);
    assert_eq!(IntroStage::from_movie_stem("MegaIntro.bik"), Some(IntroStage::MegaIntro));

    let mut discovered = synth_discovered_mega_intro();
    discovered.full_screen_movie_config.bink_skip_delay = f32::NAN;
    discovered.full_screen_movie_config.bink_skip_timeout = f32::INFINITY;
    discovered.full_screen_movie_config.bink_skip_text_x = f32::NEG_INFINITY;
    discovered.full_screen_movie_config.bink_skip_text_y = f32::NAN;

    let mut intro = StartupIntroState::new(StartupIntroConfig::mega_intro(), discovered);
    assert_eq!(intro.active_stage(), IntroStage::MegaIntro);
    assert!((intro.active_fade() - 1.0).abs() < 1e-6);
    assert!(!intro.is_fading_out());

    // Early input inside default sanitized BinkSkipDelay (0.5 s) is ignored; after 0.6 s, MegaIntro
    // requires a 2-step ConfirmSkipMovies confirmation before skipping.
    assert_eq!(
        intro.handle_skip_input(SkipInputKind::OtherKeyOrClick, true),
        SkipInputOutcome::IgnoredDelay
    );
    intro.tick(0.6);
    assert!(matches!(
        intro.handle_skip_input(SkipInputKind::OtherKeyOrClick, true),
        SkipInputOutcome::ShowPrompt(_)
    ));
    assert_eq!(intro.active_stage(), IntroStage::MegaIntro);

    // Smooth fade-out (`UNVERIFIED` host transition curve): stays finite in [0.0, 1.0] and completes.
    intro.begin_fade_out(0.5);
    assert!(intro.is_fading_out());
    intro.tick(0.25);
    let mid_fade = intro.active_fade();
    assert!(mid_fade.is_finite() && mid_fade > 0.1 && mid_fade < 0.9, "mid fade = {mid_fade:?}");
    intro.tick(0.30);
    assert_eq!(intro.active_stage(), IntroStage::Complete);
    assert!(!intro.is_fading_out());
    assert_eq!(intro.active_fade(), 0.0);

    // Fresh re-entry reset clears fade-out and restarts cleanly at MegaIntro.
    intro.reset_for_config(StartupIntroConfig::mega_intro());
    assert_eq!(intro.active_stage(), IntroStage::MegaIntro);
    assert!(!intro.is_fading_out());
    assert!((intro.active_fade() - 1.0).abs() < 1e-6);

    // Non-finite fade duration finishes cleanly without NaN.
    intro.begin_fade_out(f32::NAN);
    assert_eq!(intro.active_stage(), IntroStage::Complete);
    assert_eq!(intro.active_fade(), 0.0);

    // B. Front-End Main Menu -> New Game -> Glacial_P handoff gating + re-entry reset.
    let mut fe = FrontEndMenuState::new(false);
    assert_eq!(fe.page, FrontEndPage::Main);
    assert_eq!(fe.selected_index, FrontEndMenuEntry::NewGame.index());
    assert_eq!(fe.selected_class, VaultHunterClass::Siren);

    let start_action = fe.activate_selected();
    assert_eq!(
        start_action,
        Some(FrontEndMenuAction::StartNewGame {
            class: VaultHunterClass::Siren
        })
    );

    let mut fresh_save = PlayerSaveGame::new(1);
    fresh_save.campaign.chapter = CampaignChapter::WindshearWaste;
    fresh_save.campaign.current_map = "Glacial_P".to_string();
    assert!(is_fresh_new_game_opening_transition(
        true,
        "Glacial_P",
        Some(&fresh_save),
        None,
        Some(&fe)
    ));
    assert!(
        !is_fresh_new_game_opening_transition(true, "Sanctuary_P", Some(&fresh_save), None, Some(&fe)),
        "only Glacial_P triggers fresh New Game opening character select"
    );

    // Mutate FrontEndMenuState into a sub-page and reset cleanly on return to Main Menu.
    fe.page = FrontEndPage::Options;
    fe.selected_class = VaultHunterClass::Psycho;
    fe.status_hint = Some("Stale hint".to_string());
    fe.reset_for_main_menu(true);
    assert!(fe.open);
    assert_eq!(fe.page, FrontEndPage::Main);
    assert_eq!(fe.selected_index, FrontEndMenuEntry::Continue.index());
    assert_eq!(fe.selected_class, VaultHunterClass::Siren);
    assert!(fe.status_hint.is_none());
    assert!(
        !is_fresh_new_game_opening_transition(true, "Glacial_P", Some(&fresh_save), None, Some(&fe)),
        "Continue on a saved Level-1 Glacial_P session must never trigger New Game character select"
    );

    // C. CharacterSelectState: Maya default, all 6 Vault Hunters selectable, customization,
    //    FadeToWhite NaN guard, save application, cancel lock, and clean re-entry reset.
    let mut cs = CharacterSelectState::synthetic_all_six();
    assert_eq!(cs.characters.len(), 6);
    assert_eq!(cs.selected_class(), VaultHunterClass::Siren, "Maya must be default on entry");
    assert_eq!(cs.ui_state, CharacterSelectUiState::ChooseCharacter);

    // Select every one of the 6 Vault Hunters directly and verify move_grid wraps across all 6.
    for class in DEFAULT_CHAR_SELECT_ORDER {
        let _ = cs.select_class(class);
        assert_eq!(cs.selected_class(), class);
    }
    assert!(cs.select_class(VaultHunterClass::Siren));
    let mut visited = Vec::new();
    for _ in 0..6 {
        visited.push(cs.selected_class());
        assert!(cs.move_grid(1));
    }
    assert_eq!(visited.len(), 6);
    for class in DEFAULT_CHAR_SELECT_ORDER {
        assert!(visited.contains(&class), "missing {class:?} in grid sweep");
    }

    // Customize Maya: Head, Skin, 15-char name cap, Confirm -> FadeToWhite.
    assert!(cs.select_class(VaultHunterClass::Siren) || cs.selected_class() == VaultHunterClass::Siren);
    assert!(cs.enter_customize());
    assert_eq!(cs.customize_focus, CustomizeMenuEntry::Confirm);
    assert!(cs.open_customization_list(CustomizationSlot::Head));
    assert!(cs.cycle_head(1));
    assert!(cs.commit_customization_list());
    assert_eq!(cs.head_index, 1);

    assert!(cs.open_customization_list(CustomizationSlot::Skin));
    assert!(cs.cycle_skin(1));
    assert!(cs.commit_customization_list());
    assert_eq!(cs.skin_index, 1);

    cs.set_player_name("ABCDEFGHIJKLMNOPQRST");
    assert_eq!(cs.player_name.chars().count(), MAX_CHARACTER_NAME_CHARS);
    assert!(!cs.push_name_char('Z'), "must enforce 15-char cap");
    assert!(cs.backspace_name());
    assert!(cs.push_name_char('!'));
    assert_eq!(cs.player_name, "ABCDEFGHIJKLMN!");

    assert!(cs.confirm_character());
    assert_eq!(cs.ui_state, CharacterSelectUiState::Confirmed);
    let confirmed = match cs.confirmed_selection().cloned() {
        Some(c) => c,
        None => panic!("confirmed selection must exist after confirm_character"),
    };
    assert_eq!(confirmed.class, VaultHunterClass::Siren);
    assert_eq!(confirmed.head_index, 1);
    assert_eq!(confirmed.skin_index, 1);
    assert_eq!(confirmed.player_name, "ABCDEFGHIJKLMN!");

    let mut save = PlayerSaveGame::new(2);
    apply_confirmed_character_to_save(&mut save, &confirmed);
    assert_eq!(save.character.character_class, VaultHunterClass::Siren.character_class_path());
    assert_eq!(save.character.character_name, "ABCDEFGHIJKLMN!");

    // Guard NaN/Inf FadeToWhite duration (sanitizes cleanly to default 0.75 s) and verify finite completion.
    cs.fade_to_white_duration_sec = f32::NAN;
    assert!(cs.fade_to_white_alpha().is_finite());
    let alpha_early = cs.advance_fade_to_white(0.05);
    assert!(alpha_early.is_finite() && alpha_early >= 0.0 && alpha_early < 1.0);
    assert!(!cs.is_complete());
    for _ in 0..4 {
        let a = cs.advance_fade_to_white(0.25);
        assert!(a.is_finite() && (0.0..=1.0).contains(&a));
    }
    assert!(cs.is_complete());
    assert!((cs.fade_to_white_alpha() - 1.0).abs() < 1e-6);

    // Re-entry reset from Confirmed clears every stale field back to Maya default.
    cs.reset_for_new_game();
    assert_eq!(cs.ui_state, CharacterSelectUiState::ChooseCharacter);
    assert_eq!(cs.selected_class(), VaultHunterClass::Siren);
    assert_eq!(cs.head_index, 0);
    assert_eq!(cs.skin_index, 0);
    assert!(!cs.name_edited_by_user);
    assert_eq!(cs.turntable_yaw_offset_deg, 0.0);
    assert_eq!(cs.fade_to_white_duration_sec, CHARACTER_SELECT_FADE_TO_WHITE_SEC);
    assert!(!cs.cancelled);
    assert!(cs.confirmed_selection().is_none());

    // Cancelling locks out ALL subsequent mutators until reset_for_new_game() is invoked.
    assert!(cs.back());
    assert!(cs.cancelled);
    assert!(!cs.move_grid(1));
    assert!(!cs.enter_customize());
    assert!(!cs.move_customize_focus(1));
    assert!(!cs.cycle_head(1));
    assert!(!cs.cycle_skin(1));
    assert!(!cs.open_customization_list(CustomizationSlot::Head));
    assert!(!cs.commit_customization_list());
    assert!(!cs.push_name_char('X'));
    assert!(!cs.backspace_name());
    cs.set_player_name("ShouldNotApply");
    assert_ne!(cs.player_name, "ShouldNotApply");
    cs.rotate_turntable_deg(45.0);
    assert_eq!(cs.turntable_yaw_offset_deg, 0.0);

    // Fresh New Game after cancel resets cleanly.
    cs.reset_for_new_game();
    assert!(!cs.cancelled);
    assert_eq!(cs.selected_class(), VaultHunterClass::Siren);
    assert!(cs.move_grid(1));
}

// ------------------------------------------------------------------------------------------------
// 2. Character Select Hitboxes & Scaling Across 720p / 1080p / 1440p / 4K (+ Ultrawide & 4:3)
// ------------------------------------------------------------------------------------------------

#[test]
fn char_select_hitboxes_and_aspect_scaling_across_four_resolutions() {
    let resolutions = [
        (1280u32, 720u32),  // 720p
        (1920u32, 1080u32), // 1080p
        (2560u32, 1440u32), // 1440p
        (3840u32, 2160u32), // 4K
        (2560u32, 1080u32), // 21:9 ultrawide (pillarboxed)
        (1024u32, 768u32),  // 4:3 (letterboxed)
    ];

    // Stage rect sanitization on non-finite / zero stage sizes (`UNVERIFIED`).
    let (rx, ry, rw, rh) = show_all_stage_rect((1920, 1080), (f32::NAN, -5.0));
    assert!(rx.is_finite() && ry.is_finite() && rw > 0.0 && rh > 0.0);

    // Verify all 6 portrait cards, all 4 customize rows, and all 10 option rows are pairwise
    // disjoint and clear the right-hand 3D turntable showcase.
    let portraits: Vec<[f32; 4]> = (0..6)
        .map(|i| match char_select_portrait_rect(i, 6) {
            Some(r) => r,
            None => panic!("portrait rect {i} missing"),
        })
        .collect();
    for i in 0..portraits.len() {
        assert!(!rects_overlap(portraits[i], CHAR_SELECT_TURNTABLE_RECT));
        for j in (i + 1)..portraits.len() {
            assert!(!rects_overlap(portraits[i], portraits[j]), "portraits {i} and {j} overlap");
        }
    }
    let cust_rects: Vec<[f32; 4]> = CustomizeMenuEntry::ALL
        .iter()
        .map(|&e| char_select_customize_rect(e))
        .collect();
    for i in 0..cust_rects.len() {
        assert!(!rects_overlap(cust_rects[i], CHAR_SELECT_TURNTABLE_RECT));
        for j in (i + 1)..cust_rects.len() {
            assert!(!rects_overlap(cust_rects[i], cust_rects[j]));
        }
    }
    let opt_rects: Vec<[f32; 4]> = (0..10)
        .map(|i| match char_select_option_row_rect(i) {
            Some(r) => r,
            None => panic!("option row rect {i} missing"),
        })
        .collect();
    for i in 0..opt_rects.len() {
        assert!(!rects_overlap(opt_rects[i], CHAR_SELECT_TURNTABLE_RECT));
        for j in (i + 1)..opt_rects.len() {
            assert!(!rects_overlap(opt_rects[i], opt_rects[j]));
        }
    }

    // End-to-end mouse hover + click walkthrough at every target resolution.
    for vp in resolutions {
        let mut cs = CharacterSelectState::synthetic_all_six();

        // Zero viewport & non-finite pointer coords are rejected cleanly.
        assert_eq!(normalize_char_select_pointer((100.0, 100.0), (0, 0)), None);
        assert_eq!(normalize_char_select_pointer((f64::NAN, 100.0), vp), None);
        assert_eq!(normalize_char_select_pointer((100.0, f64::INFINITY), vp), None);

        // On pillarboxed/letterboxed viewports, clicks inside the black bars must miss.
        if vp == (2560, 1080) {
            assert_eq!(normalize_char_select_pointer((8.0, 540.0), vp), None);
        }
        if vp == (1024, 768) {
            assert_eq!(normalize_char_select_pointer((512.0, 8.0), vp), None);
        }

        // Hover and select all 6 portraits at this resolution.
        for (idx, rect) in portraits.iter().enumerate() {
            let px = stage_to_viewport_px(rect_center(*rect), vp);
            let (hit, _, _) = cs.hover_at_viewport(px, vp);
            assert_eq!(hit, Some(CharSelectHitTarget::PortraitCard(idx)), "vp={vp:?} idx={idx}");
            assert_eq!(cs.selected_class_index, idx);
        }

        // Hover the 3D turntable region cleanly.
        let tt_px = stage_to_viewport_px(rect_center(CHAR_SELECT_TURNTABLE_RECT), vp);
        let (tt_hit, _, _) = cs.hover_at_viewport(tt_px, vp);
        assert_eq!(tt_hit, Some(CharSelectHitTarget::TurntableViewport));

        // Click Maya's portrait (index 1) to select, click again to enter Customize.
        let maya_idx = match cs
            .characters
            .iter()
            .position(|c| c.class == VaultHunterClass::Siren)
        {
            Some(i) => i,
            None => panic!("Siren missing"),
        };
        let maya_px = stage_to_viewport_px(rect_center(portraits[maya_idx]), vp);
        let _ = cs.click_at_viewport(maya_px, vp);
        assert_eq!(cs.selected_class(), VaultHunterClass::Siren);
        let (hit2, entered, _) = cs.click_at_viewport(maya_px, vp);
        assert_eq!(hit2, Some(CharSelectHitTarget::PortraitCard(maya_idx)));
        assert!(entered);
        assert_eq!(cs.ui_state, CharacterSelectUiState::CustomizeCharacter);

        // Click Head customize entry -> opens Head picker -> click option row 1 -> commits head 1.
        let head_px = stage_to_viewport_px(
            rect_center(char_select_customize_rect(CustomizeMenuEntry::Head)),
            vp,
        );
        let (h_hit, h_ok, _) = cs.click_at_viewport(head_px, vp);
        assert_eq!(h_hit, Some(CharSelectHitTarget::CustomizeEntry(CustomizeMenuEntry::Head)));
        assert!(h_ok);
        assert_eq!(
            cs.ui_state,
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head)
        );

        let row1_px = stage_to_viewport_px(rect_center(opt_rects[1]), vp);
        let (r_hit, r_ok, r_standin) = cs.click_at_viewport(row1_px, vp);
        assert_eq!(r_hit, Some(CharSelectHitTarget::CustomizationOptionRow(1)));
        assert!(r_ok && r_standin);
        assert_eq!(cs.ui_state, CharacterSelectUiState::CustomizeCharacter);
        assert_eq!(cs.head_index, 1);

        // Click Confirm -> enters Confirmed state.
        let confirm_px = stage_to_viewport_px(
            rect_center(char_select_customize_rect(CustomizeMenuEntry::Confirm)),
            vp,
        );
        let (c_hit, c_ok, _) = cs.click_at_viewport(confirm_px, vp);
        assert_eq!(c_hit, Some(CharSelectHitTarget::CustomizeEntry(CustomizeMenuEntry::Confirm)));
        assert!(c_ok);
        assert_eq!(cs.ui_state, CharacterSelectUiState::Confirmed);

        // Once Confirmed, hit-testing must cleanly return None.
        assert_eq!(hit_test_char_select(200.0, 200.0, &cs), None);
    }
}

// ------------------------------------------------------------------------------------------------
// 3. Pause / Options Menu Modal Resets, Slider Validation, Keyboard + Mouse Navigation
// ------------------------------------------------------------------------------------------------

#[test]
fn pause_menu_modal_resets_slider_validation_and_keyboard_mouse_nav() {
    let mut pm = PauseMovieState::bl2_default();
    pm.open_pause();
    assert!(pm.pause.open);
    assert_eq!(pm.page, PauseMoviePage::Root);

    // Navigate via keyboard into Options -> switch to Video -> adjust FOV, VSync, FPS Cap ->
    // switch to Audio -> adjust volumes -> switch to KeyboardMouse -> adjust sensitivity.
    assert!(pm.pause.select_entry(PauseMenuEntry::Options));
    assert_eq!(pm.handle_key_input(PauseMenuKey::Enter), Some(PauseMovieAction::OpenedOptions));
    assert_eq!(pm.page, PauseMoviePage::Options);
    assert_eq!(pm.options_category(), OptionsCategory::Gameplay);

    // Cycle category via keyboard PageDown -> Video.
    assert_eq!(
        pm.handle_key_input(PauseMenuKey::PageDown),
        Some(PauseMovieAction::SwitchedOptionsCategory(OptionsCategory::Video))
    );
    assert_eq!(pm.options_category(), OptionsCategory::Video);

    let video_rows = pm.options_menu.rows();
    let fov_idx = video_rows
        .iter()
        .position(|&r| r == OptionsRow::Fov)
        .expect("Video category must expose Fov");
    let borderless_idx = video_rows
        .iter()
        .position(|&r| r == OptionsRow::BorderlessFullscreen)
        .expect("Video category must expose BorderlessFullscreen");
    let vsync_idx = video_rows
        .iter()
        .position(|&r| r == OptionsRow::Vsync)
        .expect("Video category must expose Vsync");
    let fps_cap_idx = video_rows
        .iter()
        .position(|&r| r == OptionsRow::FpsCap)
        .expect("Video category must expose FpsCap");

    // Mouse click on FOV row: right side steps +2 deg, left third steps -2 deg.
    let base_fov = pm.options().fov_deg;
    let fov_up = pm.options_menu.click_row(fov_idx, 0.80);
    assert!(matches!(fov_up, Some(OptionsMenuAction::OptionsChanged(_))));
    assert!((pm.options().fov_deg - (base_fov + 2.0)).abs() < 1e-4);
    let fov_down = pm.options_menu.click_row(fov_idx, 0.15);
    assert!(matches!(fov_down, Some(OptionsMenuAction::OptionsChanged(_))));
    assert!((pm.options().fov_deg - base_fov).abs() < 1e-4);

    // Borderless Fullscreen toggle.
    let prev_borderless = pm.options().borderless_fullscreen;
    let _ = pm.options_menu.click_row(borderless_idx, 0.50);
    assert_ne!(pm.options().borderless_fullscreen, prev_borderless);
    let _ = pm.options_menu.click_row(borderless_idx, 0.50);
    assert_eq!(pm.options().borderless_fullscreen, prev_borderless);

    // VSync toggle.
    let prev_vsync = pm.options().vsync;
    let _ = pm.options_menu.click_row(vsync_idx, 0.50);
    assert_ne!(pm.options().vsync, prev_vsync);

    // FPS Cap preset cycler: right side cycles forward, left third cycles backward.
    let cap0 = pm.options().fps_cap;
    let _ = pm.options_menu.click_row(fps_cap_idx, 0.85);
    let cap_fwd = pm.options().fps_cap;
    assert_ne!(cap_fwd, cap0, "FPS cap must advance on right-side click");
    let _ = pm.options_menu.click_row(fps_cap_idx, 0.10);
    assert_eq!(
        pm.options().fps_cap,
        cap0,
        "FPS cap must step backward on left-third click"
    );

    // Audio category: step Master/SFX/Music/Voice sliders with keyboard & mouse.
    pm.set_options_category(OptionsCategory::Audio);
    assert!(pm.select_options_row(OptionsRow::MasterVolume));
    assert!(matches!(
        pm.handle_key_input(PauseMenuKey::Left),
        Some(PauseMovieAction::OptionsChanged(_))
    ));
    let master_after = pm.options().master_volume;
    assert!(master_after < 1.0 && master_after >= 0.0);

    // Inject hostile NaN / ±Inf / out-of-range values into HostUserOptions & PauseOptionsSettings
    // and verify validate_options() + sanitized() + parse_ini_str() clamp every field cleanly.
    pm.options_menu.options.fov_deg = f32::NAN;
    pm.options_menu.options.mouse_sensitivity = f32::INFINITY;
    pm.options_menu.options.master_volume = f32::NEG_INFINITY;
    pm.options_menu.options.sfx_volume = 999.0;
    pm.options_menu.options.music_volume = -42.0;
    pm.options_menu.options.voice_volume = f32::NAN;
    pm.options_menu.options.fps_cap = FpsCapPreset::Fps144;

    let clean = pm.validate_options();
    assert!(
        clean.fov_deg.is_finite()
            && clean.fov_deg >= HOST_OPTION_FOV_MIN_DEG
            && clean.fov_deg <= HOST_OPTION_FOV_MAX_DEG
    );
    assert!(
        clean.mouse_sensitivity.is_finite()
            && clean.mouse_sensitivity >= HOST_OPTION_SENSITIVITY_MIN
            && clean.mouse_sensitivity <= HOST_OPTION_SENSITIVITY_MAX
    );
    for vol in [
        clean.master_volume,
        clean.sfx_volume,
        clean.music_volume,
        clean.voice_volume,
    ] {
        assert!(vol.is_finite() && (0.0..=1.0).contains(&vol), "volume out of range: {vol:?}");
    }
    assert!(FpsCapPreset::ALL.contains(&clean.fps_cap));

    let bad_legacy = PauseOptionsSettings {
        fov_deg: f32::NAN,
        look_sensitivity: -9.0,
        master_volume: f32::INFINITY,
        sfx_volume: f32::NEG_INFINITY,
        music_volume: 4.5,
        voice_volume: -0.25,
    }
    .sanitized();
    assert!(bad_legacy.fov_deg.is_finite() && bad_legacy.fov_deg >= 70.0 && bad_legacy.fov_deg <= 110.0);
    assert!(
        bad_legacy.look_sensitivity.is_finite()
            && bad_legacy.look_sensitivity >= 0.1
            && bad_legacy.look_sensitivity <= 10.0
    );
    for v in [
        bad_legacy.master_volume,
        bad_legacy.sfx_volume,
        bad_legacy.music_volume,
        bad_legacy.voice_volume,
    ] {
        assert!(v.is_finite() && (0.0..=1.0).contains(&v));
    }

    let parsed = HostUserOptions::parse_ini_str(
        "fov_deg=NaN\nmouse_sensitivity=inf\nmaster_volume=-5\nsfx_volume=3.5\nvsync=false\nfps_cap=777\n",
    );
    assert!(parsed.fov_deg.is_finite() && parsed.fov_deg >= HOST_OPTION_FOV_MIN_DEG);
    assert!(parsed.mouse_sensitivity.is_finite() && parsed.mouse_sensitivity <= HOST_OPTION_SENSITIVITY_MAX);
    assert!((0.0..=1.0).contains(&parsed.master_volume));
    assert!((0.0..=1.0).contains(&parsed.sfx_volume));
    assert!(!parsed.vsync);
    assert!(FpsCapPreset::ALL.contains(&parsed.fps_cap));
    assert_eq!(parsed.fps_cap, FpsCapPreset::Fps360);

    // Preserve a user customization, then verify close_pause() & reset_for_map_transition()
    // cleanly reset modal sub-panels while keeping user preferences intact!
    pm.options_menu.options.fov_deg = 100.0;
    pm.options_menu.set_category(OptionsCategory::KeyboardMouse);
    pm.options_menu.selected = 3;
    pm.pause.status_note = Some("Stale pause note".to_string());
    pm.open_quit_confirm(PauseSaveStatus::SavedAtCheckpoint);
    assert_eq!(pm.page, PauseMoviePage::QuitConfirm);
    assert!(pm.quit_confirm.open);
    assert_eq!(pm.quit_confirm.choice, PauseConfirmChoice::Cancel);

    pm.close_pause();
    assert!(!pm.pause.open);
    assert_eq!(pm.page, PauseMoviePage::Root);
    assert_eq!(pm.options_menu.category, OptionsCategory::Gameplay);
    assert_eq!(pm.options_menu.selected, 0);
    assert!(!pm.quit_confirm.open);
    assert!(pm.pause.status_note.is_none());
    assert!((pm.options().fov_deg - 100.0).abs() < 1e-4, "close_pause must preserve user options");

    // Re-open -> enter QuitConfirm (Save & Quit) -> confirm cleanly.
    pm.open_pause();
    pm.quit_target = PauseQuitTarget::SaveAndQuitToTitle;
    assert!(pm.pause.select_entry(PauseMenuEntry::QuitToDesktop));
    assert_eq!(pm.handle_key_input(PauseMenuKey::Enter), Some(PauseMovieAction::OpenedQuitConfirm));
    assert_eq!(pm.page, PauseMoviePage::QuitConfirm);
    assert_eq!(pm.handle_key_input(PauseMenuKey::Down), None); // Cancel -> Confirm
    assert_eq!(
        pm.handle_key_input(PauseMenuKey::Enter),
        Some(PauseMovieAction::ConfirmQuit(PauseQuitTarget::SaveAndQuitToTitle))
    );
    assert!(!pm.pause.open);
    assert_eq!(pm.page, PauseMoviePage::Root);

    // Map transition reset clears open modal state and updates map label while preserving options.
    pm.open_options();
    pm.set_options_category(OptionsCategory::Audio);
    pm.reset_for_map_transition("Sanctuary_P");
    assert!(!pm.pause.open);
    assert_eq!(pm.pause.map_label, "Sanctuary_P");
    assert_eq!(pm.page, PauseMoviePage::Root);
    assert_eq!(pm.options_menu.category, OptionsCategory::Gameplay);
    assert_eq!(pm.options_menu.selected, 0);
    assert!(!pm.quit_confirm.open);
    assert!((pm.options().fov_deg - 100.0).abs() < 1e-4);
}

// ------------------------------------------------------------------------------------------------
// 4. Synthetic 3D Gear Visuals & Inventory Thumbnails Across All 6 Weapon Archetypes + 4 Gear Slots
// ------------------------------------------------------------------------------------------------

#[test]
fn synthetic_gear_visuals_and_thumbnails_all_six_weapons_and_gear_slots() {
    // A. All 6 WeaponFamily archetypes: synthetic 3D framing + fallback RGBA rasterizer.
    let family_dims: [(WeaponFamily, [f32; 3]); 6] = [
        (WeaponFamily::Pistol, [36.0, 10.0, 22.0]),
        (WeaponFamily::Smg, [54.0, 12.0, 26.0]),
        (WeaponFamily::AssaultRifle, [78.0, 12.0, 24.0]),
        (WeaponFamily::Shotgun, [82.0, 13.0, 22.0]),
        (WeaponFamily::SniperRifle, [112.0, 11.0, 25.0]),
        (WeaponFamily::Launcher, [96.0, 24.0, 28.0]),
    ];

    for (family, dims) in family_dims {
        let pose = WeaponThumbPose::for_family(family);
        assert!(
            pose.cam_yaw_deg.is_finite()
                && pose.cam_pitch_deg.is_finite()
                && pose.nose_up_deg.is_finite()
                && pose.fill_x.is_finite()
                && pose.fill_y.is_finite()
        );

        let assembled = synth_box_assembled_mesh(dims, "SynthWeaponMat");
        let slot = match WeaponVisualSlot::from_assembled(
            format!("Synth {family:?}"),
            family,
            assembled,
            vec![SkinnedMaterialSpec::default()],
        ) {
            Ok(s) => s,
            Err(err) => panic!("WeaponVisualSlot::from_assembled failed for {family:?}: {err}"),
        };
        let (framing, _lighting) =
            match compute_weapon_thumb_framing_with_lighting(&slot, 256, 128) {
                Ok(v) => v,
                Err(err) => panic!("weapon thumb framing failed for {family:?}: {err}"),
            };
        assert!(mat4_all_finite(&framing.view_proj), "{family:?} view_proj non-finite");
        assert!(framing.eye.iter().all(|c| c.is_finite()), "{family:?} eye non-finite");
        assert!(framing.aabb_min.iter().all(|c| c.is_finite()));
        assert!(framing.aabb_max.iter().all(|c| c.is_finite()));
        assert!(
            framing.ndc_min[0] >= -1.02
                && framing.ndc_max[0] <= 1.02
                && framing.ndc_min[1] >= -1.02
                && framing.ndc_max[1] <= 1.02,
            "{family:?} NDC out of viewport: min={:?} max={:?}",
            framing.ndc_min,
            framing.ndc_max
        );

        let fb = render_weapon_fallback_rgba(family, [f32::NAN, 0.8, f32::INFINITY]);
        assert!(!fb.is_empty() && fb.len() % 4 == 0);
    }

    // B. Degenerate / NaN-vertex meshes must be rejected cleanly (no NaN camera or framing).
    let nan_vert = SkinVertex::new([f32::NAN, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]);
    let ok_vert = SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]);
    let ok_vert2 = SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]);
    let nan_skel = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vec![nan_vert, ok_vert, ok_vert2],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["SynthBadMat".to_string()],
    );
    let nan_native = NativeSkeletalMesh::new(
        nan_skel,
        vec![[0.0, 0.0, 1.0]; 3],
        vec!["SynthBadMat".to_string()],
        Vec::new(),
        [0.0; 3],
        [1.0; 3],
    );
    assert!(
        native_skeletal_to_assembled(&nan_native).is_err(),
        "native_skeletal_to_assembled must reject NaN vertex coordinates"
    );

    let mut bad_static = MeshAsset::default();
    let mut bad_lod = MeshLod::default();
    let mut mv0 = MeshVertex::default();
    mv0.position = [f32::INFINITY, 0.0, 0.0];
    let mut mv1 = MeshVertex::default();
    mv1.position = [1.0, 0.0, 0.0];
    let mut mv2 = MeshVertex::default();
    mv2.position = [0.0, 1.0, 0.0];
    bad_lod.vertices = vec![mv0, mv1, mv2];
    bad_lod.indices = vec![0, 1, 2];
    let mut sec = MeshSection::default();
    sec.first_index = 0;
    sec.face_count = 1;
    bad_lod.sections = vec![sec];
    bad_static.lods = vec![bad_lod];
    assert!(
        static_mesh_to_assembled(&bad_static).is_err(),
        "static_mesh_to_assembled must reject non-finite vertex coordinates"
    );

    // C. All 4 GearSlotKind archetypes: default specs, 3D gear framing, icon RGBA, contain_fit_rect.
    for kind in GearSlotKind::ALL {
        let spec = GearVisualSpec::default_for_gear(kind, "Maliwan", "Rare");
        assert!(spec.has_3d_asset(), "default gear spec for {kind:?} must have 3D asset");

        let assembled = synth_box_assembled_mesh([28.0, 16.0, 26.0], "SynthGearMat");
        let slot = match WeaponVisualSlot::from_assembled(
            format!("Synth {kind:?}"),
            WeaponFamily::Pistol,
            assembled,
            vec![SkinnedMaterialSpec::default()],
        ) {
            Ok(s) => s,
            Err(err) => panic!("gear WeaponVisualSlot failed for {kind:?}: {err}"),
        };
        let (framing, _lighting) = match compute_gear_thumb_framing(kind, &slot, 128, 128) {
            Ok(v) => v,
            Err(err) => panic!("gear thumb framing failed for {kind:?}: {err}"),
        };
        assert!(mat4_all_finite(&framing.view_proj));
        assert!(framing.eye.iter().all(|c| c.is_finite()));
        assert!(
            framing.ndc_min[0] >= -1.02
                && framing.ndc_max[0] <= 1.02
                && framing.ndc_min[1] >= -1.02
                && framing.ndc_max[1] <= 1.02,
            "{kind:?} gear NDC out of bounds: {:?}..{:?}",
            framing.ndc_min,
            framing.ndc_max
        );

        let icon = render_gear_icon_rgba(kind, [0.2, f32::NAN, 1.5]);
        assert!(!icon.is_empty() && icon.len() % 4 == 0);
    }

    // D. contain_fit_rect: normal, inverted, zero-size, and NaN cell rects all remain finite.
    let fit_ok = contain_fit_rect([10.0, 20.0, 210.0, 120.0], (256, 128));
    assert!(fit_ok.iter().all(|c| c.is_finite()) && fit_ok[2] > fit_ok[0] && fit_ok[3] > fit_ok[1]);
    let fit_nan = contain_fit_rect([f32::NAN, 0.0, 100.0, 50.0], (256, 128));
    assert!(fit_nan.iter().all(|c| c.is_finite()));
    let fit_inv = contain_fit_rect([200.0, 100.0, 50.0, 20.0], (0, 0));
    assert!(fit_inv.iter().all(|c| c.is_finite()));

    // E. ThumbLruCache, PartTemplateCache, and ThumbnailRenderBudget deterministic eviction/batching.
    let ptc = PartTemplateCache::new(8);
    assert!(ptc.is_empty() && ptc.capacity() == 8);

    let mut lru: ThumbLruCache<u32, u32> = ThumbLruCache::new(3);
    let requests = [
        ThumbnailBatchRequest::new(10u32, ThumbnailPriority::Selected, 0),
        ThumbnailBatchRequest::new(11u32, ThumbnailPriority::VisibleEquipped, 1),
        ThumbnailBatchRequest::new(12u32, ThumbnailPriority::Visible, 2),
        ThumbnailBatchRequest::new(13u32, ThumbnailPriority::Prefetch, 3),
    ];
    let mut budget = ThumbnailRenderBudget::new(2).with_cpu_fallback_cap(2);
    let report1 = render_batch_budgeted(&mut lru, &mut budget, &requests, |k| Ok::<u32, ()>(*k * 10));
    assert_eq!(report1.rendered_this_frame, 2);
    assert_eq!(report1.deferred_remaining, 2);
    budget.reset_frame();
    let report2 = render_batch_budgeted(&mut lru, &mut budget, &requests, |k| Ok::<u32, ()>(*k * 10));
    assert_eq!(report2.rendered_this_frame, 2);
    assert_eq!(report2.deferred_remaining, 0);
    assert_eq!(lru.len(), 3, "LRU capacity 3 must evict oldest deterministically");
    assert_eq!(lru.evictions(), 1);

    // F. Deployed action-skill visuals: all 5 archetypes + NaN input sanitization.
    let all_skills = [
        DeployedSkillKind::SabreTurret,
        DeployedSkillKind::HolographicDecoy,
        DeployedSkillKind::Deathtrap,
        DeployedSkillKind::OffHandGunzerk,
        DeployedSkillKind::BuzzAxe,
    ];
    let opts = DeployedSkillVisualOptions {
        sabre_shield_dome: true,
        sabre_rocket_pods: true,
    };
    for kind in all_skills {
        // Non-finite world_pos cleanly yields an empty part list instead of NaN transforms.
        let skipped = build_deployed_skill_render_parts_with_options(
            kind,
            [f32::NAN, 100.0, f32::INFINITY],
            0.0,
            0.0,
            0.5,
            0.0,
            opts,
        );
        assert!(skipped.is_empty(), "{kind:?} must return empty parts on non-finite world_pos");

        // Finite world_pos with NaN/Inf yaw, pitch, age, and flash sanitizes to finite parts.
        let parts = build_deployed_skill_render_parts_with_options(
            kind,
            [0.0, 100.0, 20.0],
            f32::NAN,
            f32::INFINITY,
            f32::NAN,
            f32::NAN,
            opts,
        );
        assert!(!parts.is_empty(), "{kind:?} must produce finite parts with sanitized angles/age");
        assert!(parts.iter().all(|p| p.is_finite()));
        let Some((bmin, bmax)) = deployed_skill_bounds(&parts) else {
            panic!("{kind:?} deployed_skill_bounds returned None");
        };
        assert!(bmin.iter().all(|c| c.is_finite()));
        assert!(bmax.iter().all(|c| c.is_finite()));
    }
}

// ------------------------------------------------------------------------------------------------
// 5. Real-Install Steam `Startup.upk` Verification (All 6 Weapon Archetypes + Gear + Fallbacks)
// ------------------------------------------------------------------------------------------------

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_startup_upk_weapons_and_gear_visuals_parity() {
    let install = discover_real_bl2_install();
    let startup_path = install.cooked.join("Startup.upk");
    assert!(
        startup_path.is_file(),
        "Startup.upk missing under {}",
        install.cooked.display()
    );
    let startup_pkg = match Package::load(&startup_path) {
        Ok(p) => p,
        Err(err) => panic!("failed to load {}: {err}", startup_path.display()),
    };

    let mut defs = match DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    ) {
        Ok(d) => d,
        Err(err) => panic!("DefStore::open failed: {err}"),
    };
    let mut space = ObjectSpace::new();
    let scene = Scene::empty(
        "W5StartupGearVisualsE2E",
        SceneAssets::new(install.cooked.clone()),
    );
    let mut library = MaterialLibrary::default();
    let mut base_cache: DetMap<String, NativeSkeletalMesh> = DetMap::new();

    // 1. Roll & assemble real cooked weapons from `Startup.upk` across ALL 6 weapon archetypes
    //    (Pistol, SMG, Assault Rifle, Shotgun, Sniper Rifle, Launcher) and verify 3D thumb framing.
    let catalog = match list_weapon_balances(&install.cooked, WeaponRegistryScope::BaseStartupOnly) {
        Ok(c) => c,
        Err(err) => panic!("list_weapon_balances(BaseStartupOnly) failed: {err}"),
    };
    assert!(
        !catalog.is_empty(),
        "BaseStartupOnly weapon catalog in Startup.upk must not be empty"
    );

    let mut by_family: BTreeMap<WeaponFamily, Vec<String>> = BTreeMap::new();
    for entry in &catalog {
        by_family
            .entry(entry.family)
            .or_default()
            .push(entry.balance_path.clone());
    }

    let mut verified_weapons = 0usize;
    for (fam_idx, family) in WeaponFamily::ALL.iter().copied().enumerate() {
        let Some(candidates) = by_family.get(&family) else {
            panic!("Startup.upk missing weapon balances for family {family:?}");
        };
        let mut assembled_ok = false;
        let mut last_err = String::new();
        for (attempt, bal) in candidates.iter().take(12).enumerate() {
            let seed = 0x5A1C_1000u64
                .wrapping_add((fam_idx as u64) * 101)
                .wrapping_add(attempt as u64);
            let slot = match roll_weapon_balance(
                &install.cooked,
                WeaponRegistryScope::BaseStartupOnly,
                bal,
                4,
                seed,
            ) {
                Ok(s) => s,
                Err(e) => {
                    last_err = e;
                    continue;
                }
            };
            match assemble_weapon_slot_visual(
                fam_idx,
                &slot,
                &mut defs,
                &mut space,
                &scene,
                &mut library,
                &mut base_cache,
            ) {
                Ok((visual, _report)) => {
                    assert!(
                        visual.assembled.triangle_count > 0 && visual.assembled.vertex_count > 0,
                        "{family:?} ({bal}) assembled empty mesh"
                    );
                    assert!(
                        visual
                            .assembled
                            .mesh
                            .vertices
                            .iter()
                            .all(|v| v.position.iter().all(|c| c.is_finite())),
                        "{family:?} ({bal}) produced non-finite vertex position"
                    );
                    let (framing, _lighting) =
                        match compute_weapon_thumb_framing_with_lighting(&visual, 256, 128) {
                            Ok(f) => f,
                            Err(e) => panic!("{family:?} ({bal}) thumb framing failed: {e}"),
                        };
                    assert!(mat4_all_finite(&framing.view_proj));
                    assert!(framing.eye.iter().all(|c| c.is_finite()));
                    assert!(
                        framing.ndc_min[0] >= -1.05
                            && framing.ndc_max[0] <= 1.05
                            && framing.ndc_min[1] >= -1.05
                            && framing.ndc_max[1] <= 1.05,
                        "{family:?} ({bal}) NDC bounds out of range: {:?}..{:?}",
                        framing.ndc_min,
                        framing.ndc_max
                    );
                    println!(
                        "W5 REAL WEAPON OK: {family:?} | {} | tris={} verts={} | ndc=[{:?}..{:?}]",
                        slot.display_name,
                        visual.assembled.triangle_count,
                        visual.assembled.vertex_count,
                        framing.ndc_min,
                        framing.ndc_max
                    );
                    assembled_ok = true;
                    verified_weapons += 1;
                    break;
                }
                Err(e) => {
                    last_err = e;
                }
            }
        }
        assert!(
            assembled_ok,
            "failed to assemble any Startup.upk weapon for {family:?} (last err: {last_err})"
        );
    }
    assert_eq!(verified_weapons, 6, "all 6 weapon archetypes must assemble from Startup.upk");

    // 2. Roll & assemble real starter non-weapon gear (Shield, GrenadeMod, ClassMod, Relic)
    //    and verify 3D gear thumbnail framing.
    let (rolled_gear, _notes) = roll_starter_gear_loadout(&install.cooked, 0x5A1C_7001, 4);
    for item in rolled_gear.equipped.iter().chain(rolled_gear.backpack.iter()) {
        assert!(item.visual.has_3d_asset(), "rolled gear {:?} missing 3D visual spec", item.slot);
        let visual = match assemble_gear_visual_with_cache(
            &install.cooked,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &item.visual,
            item.rarity_color,
            Some(128),
            Some(&startup_pkg),
            &mut base_cache,
        ) {
            Ok(v) => v,
            Err(err) => panic!("failed assembling rolled {:?} ({}): {err}", item.slot, item.title),
        };
        assert!(visual.assembled.triangle_count > 0 && visual.assembled.vertex_count > 0);
        assert!(
            visual
                .assembled
                .mesh
                .vertices
                .iter()
                .all(|v| v.position.iter().all(|c| c.is_finite()))
        );
        let (framing, _lighting) =
            match compute_gear_thumb_framing(item.slot, &visual, 128, 128) {
                Ok(f) => f,
                Err(err) => panic!("gear thumb framing failed for {:?}: {err}", item.slot),
            };
        assert!(mat4_all_finite(&framing.view_proj));
        assert!(framing.eye.iter().all(|c| c.is_finite()));
        println!(
            "W5 REAL GEAR OK: {:?} | {} | tris={} verts={}",
            item.slot, item.title, visual.assembled.triangle_count, visual.assembled.vertex_count
        );
    }

    // 3. Verify missing-part fallback on real Startup.upk Gestalt Shield & Grenade specs:
    //    (a) partial missing/empty/"None" fragments preserve valid parts;
    //    (b) all-bogus fragments fall back cleanly to a non-empty body part in `def.parts`.
    let mut partial_shield = GearVisualSpec::starter_anshin_shield();
    partial_shield.gestalt_fragments.push("NonExistent_Bogus_Part".to_string());
    partial_shield.gestalt_fragments.push("None".to_string());
    partial_shield.gestalt_fragments.push("   ".to_string());
    let partial_vis = match assemble_gear_visual_with_cache(
        &install.cooked,
        &mut defs,
        &mut space,
        &scene,
        &mut library,
        &partial_shield,
        rarity_color_for_band("Uncommon"),
        Some(128),
        Some(&startup_pkg),
        &mut base_cache,
    ) {
        Ok(v) => v,
        Err(err) => panic!("partial missing-part shield fallback failed: {err}"),
    };
    assert!(partial_vis.assembled.triangle_count > 0);
    assert!(compute_gear_thumb_framing(GearSlotKind::Shield, &partial_vis, 128, 128).is_ok());

    let mut all_bogus_grenade = GearVisualSpec::starter_maliwan_grenade();
    all_bogus_grenade.gestalt_fragments = vec![
        "Totally_Missing_Fragment_A".to_string(),
        "Totally_Missing_Fragment_B".to_string(),
    ];
    let bogus_vis = match assemble_gear_visual_with_cache(
        &install.cooked,
        &mut defs,
        &mut space,
        &scene,
        &mut library,
        &all_bogus_grenade,
        rarity_color_for_band("Rare"),
        Some(128),
        Some(&startup_pkg),
        &mut base_cache,
    ) {
        Ok(v) => v,
        Err(err) => panic!("all-bogus grenade fallback failed: {err}"),
    };
    assert!(bogus_vis.assembled.triangle_count > 0);
    assert!(compute_gear_thumb_framing(GearSlotKind::GrenadeMod, &bogus_vis, 128, 128).is_ok());

    // 4. Verify all 10 cooked pickup StaticMesh assets from Startup.upk assemble with finite bounds.
    let pickups = [
        ("Pistol Ammo", GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, false)),
        ("SMG Ammo", GearVisualSpec::ammo_pickup(WeaponFamily::Smg, false)),
        ("AR Ammo", GearVisualSpec::ammo_pickup(WeaponFamily::AssaultRifle, false)),
        ("Shotgun Ammo", GearVisualSpec::ammo_pickup(WeaponFamily::Shotgun, false)),
        ("Sniper Ammo", GearVisualSpec::ammo_pickup(WeaponFamily::SniperRifle, false)),
        ("Launcher Ammo", GearVisualSpec::ammo_pickup(WeaponFamily::Launcher, false)),
        ("Grenade Pickup", GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, true)),
        ("Health Vial", GearVisualSpec::health_vial()),
        ("Eridium Bar", GearVisualSpec::eridium_bar()),
        ("Eridium Container", GearVisualSpec::eridium_container()),
    ];
    for (label, spec) in pickups {
        let vis = match assemble_gear_visual_with_cache(
            &install.cooked,
            &mut defs,
            &mut space,
            &scene,
            &mut library,
            &spec,
            rarity_color_for_band("Common"),
            Some(128),
            Some(&startup_pkg),
            &mut base_cache,
        ) {
            Ok(v) => v,
            Err(err) => panic!("pickup {label} failed to assemble from Startup.upk: {err}"),
        };
        assert!(vis.assembled.triangle_count > 0 && vis.assembled.vertex_count > 0);
        assert!(
            vis.assembled
                .mesh
                .vertices
                .iter()
                .all(|v| v.position.iter().all(|c| c.is_finite())),
            "pickup {label} had non-finite vertex"
        );
    }
    println!("W5 REAL PICKUPS OK: all 10 cooked Startup.upk pickup StaticMeshes assembled cleanly");
}
