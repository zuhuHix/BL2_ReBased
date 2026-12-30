//! E2E verification for first-hour loading screens, boss/NPC title-card textures, and
//! Pause / Save & Quit state transitions across `Glacial_P` -> `SouthernShelf_P` -> `Ice_P` ->
//! `Sanctuary_P`.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).

use std::path::PathBuf;

use ow_host::loading_screen::{
    LOADING_ART_ASPECT_16_9, LoadingFadeState, LoadingPhase, LoadingProgress, MapLoadingCard,
    VerticalSliceLoadingMap, candidate_loading_backdrop_packages, compute_backdrop_uv_rect,
    friendly_map_title, load_map_loading_backdrop,
};
use ow_host::pause_movie::{
    OptionsCategory, PauseConfirmChoice, PauseMenuEntry, PauseMovieAction, PauseMoviePage,
    PauseMovieState, PauseNavInput, PauseQuitTarget, PauseSaveStatus,
};
use ow_host::titlecard_textures::{
    candidate_titlecard_packages, compute_choreography, decode_tctext_pixel, load_boss_titlecard,
    normalize_boss_slug, TcTextOverlayParams,
};

const FIRST_HOUR_MAPS: [(&str, &str, &str); 4] = [
    ("Glacial_P", "WINDSHEAR WASTE", "LT_Glacial_P_SF.upk"),
    (
        "SouthernShelf_P",
        "SOUTHERN SHELF",
        "LT_SouthernShelf_P_SF.upk",
    ),
    ("Ice_P", "THREE HORNS - DIVIDE", "LT_Ice_P_SF.upk"),
    ("Sanctuary_P", "SANCTUARY", "LT_Sanctuary_P_SF.upk"),
];

fn find_local_bl2_install() -> Option<PathBuf> {
    if let Ok(env_root) = std::env::var("BL2_ROOT") {
        let p = PathBuf::from(env_root);
        if p.is_dir() {
            return Some(p);
        }
    }
    let candidates = [
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
        r"E:\SteamLibrary\steamapps\common\Borderlands 2",
    ];
    candidates
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.join("WillowGame").join("CookedPCConsole").is_dir())
}

#[test]
fn first_hour_loading_cards_titles_and_reset_transitions() {
    let progress = LoadingProgress::for_map("Glacial_P");
    for (idx, (map_name, expected_title, _expected_lt)) in FIRST_HOUR_MAPS.iter().enumerate() {
        if idx > 0 {
            progress.reset_for_map(map_name);
        }
        assert!(!progress.is_ready(), "{map_name} should start not-ready");
        assert!(!progress.is_cancelled(), "{map_name} should start uncancelled");
        assert_eq!(progress.permille(), 0, "{map_name} should start at 0 permille");

        let snap0 = progress.snapshot();
        assert_eq!(snap0.map_title, *expected_title);
        assert_eq!(friendly_map_title(map_name), *expected_title);
        assert!(VerticalSliceLoadingMap::from_map_name(map_name).is_some());

        let card = MapLoadingCard::for_map(map_name);
        assert_eq!(card.package_stem, *map_name);
        assert_eq!(card.title, *expected_title);

        let f1 = progress.set_phase(LoadingPhase::LoadingPackage);
        assert!(f1 > 0.0 && f1 < 1.0);
        let f2 = progress.advance_stage_monotonic(0.05, "should not regress");
        assert!(f2 >= f1, "monotonic progress must not regress on {map_name}");

        progress.request_cancel();
        assert!(progress.is_cancelled());
        progress.mark_ready();
        assert!(progress.is_ready());
        assert_eq!(progress.permille(), 1000);
    }

    // Verify 16:9 backdrop UV transform stays finite and ordered across aspect ratios
    // (16:9 maps 1:1; wider/taller viewports use out-of-[0,1] bounds masked cleanly by `inside_art`).
    for viewport in [(1280, 720), (1920, 1080), (2560, 1080), (1024, 768)] {
        let uv = compute_backdrop_uv_rect(viewport, LOADING_ART_ASPECT_16_9);
        for c in uv {
            assert!(c.is_finite(), "non-finite uv {uv:?} for {viewport:?}");
        }
        assert!(uv[2] > uv[0] && uv[3] > uv[1], "inverted uv {uv:?} for {viewport:?}");
    }
    let uv_16_9 = compute_backdrop_uv_rect((1280, 720), LOADING_ART_ASPECT_16_9);
    assert!((uv_16_9[0] - 0.0).abs() < 1e-4 && (uv_16_9[2] - 1.0).abs() < 1e-4);

    // Verify smooth fade-out transitions cleanly to invisible.
    let mut fade = LoadingFadeState::new(0.0, 0.25);
    assert_eq!(fade.alpha(), 1.0);
    fade.begin();
    let _ = fade.advance(0.125);
    assert!(fade.alpha() > 0.0 && fade.alpha() < 1.0);
    let _ = fade.advance(0.25);
    assert_eq!(fade.alpha(), 0.0);
}

#[test]
fn first_hour_boss_and_npc_titlecard_registry_and_fallbacks() {
    let cases = [
        ("Knuckle Dragger", "knuckle_dragger"),
        ("KnuckleDragger", "knuckle_dragger"),
        ("Sir Hammerlock", "sir_hammerlock"),
        ("Hammerlock", "sir_hammerlock"),
        ("Boom & Bewm", "boom_bewm"),
        ("BoomBoom", "boom_bewm"),
        ("Captain Flynt", "captain_flynt"),
        ("CaptainFlint", "captain_flynt"),
        ("Claptrap", "claptrap"),
        ("CL4P-TP", "claptrap"),
        ("Maya", "maya"),
        ("Siren", "maya"),
    ];
    for (raw, expected_slug) in cases {
        assert_eq!(
            normalize_boss_slug(raw),
            expected_slug,
            "slug mismatch for {raw}"
        );
    }

    // Missing/optional directory must return empty / None cleanly with zero panics.
    let missing_dir = PathBuf::from(r"Z:\definitely_missing_bl2_dir_w2b");
    assert!(candidate_titlecard_packages(&missing_dir, Some("Glacial_P"), Some("knuckle_dragger")).is_empty());
    assert!(candidate_loading_backdrop_packages(&missing_dir, "Glacial_P").is_empty());
    assert!(load_boss_titlecard(&missing_dir, Some("Glacial_P"), "Knuckle Dragger").is_none());
    assert!(load_boss_titlecard(&missing_dir, Some("Glacial_P"), "Claptrap").is_none());
    assert!(load_boss_titlecard(&missing_dir, Some("Glacial_P"), "Maya").is_none());

    // Choreography & overlay decoder sanity across normalized timeline.
    let c_mid = compute_choreography(0.5);
    assert!(c_mid.title_visible);
    assert!(c_mid.flavor_visible);
    assert!(c_mid.backdrop_alpha > 0.9);
    let c_end = compute_choreography(1.0);
    assert!(!c_end.title_visible);
    assert!(!c_end.flavor_visible);
    assert_eq!(c_end.backdrop_alpha, 0.0);

    let bg = decode_tctext_pixel([0, 0, 0], &TcTextOverlayParams::default());
    assert_eq!(bg[3], 0.0);
    let fg = decode_tctext_pixel([255, 255, 255], &TcTextOverlayParams::default());
    assert!(fg[3] > 0.99);
}

#[test]
fn pause_resume_options_and_save_quit_across_first_hour_maps() {
    let mut state = PauseMovieState::bl2_default();
    assert_eq!(state.pause.entries, PauseMenuEntry::BL2_PAUSE_ENTRIES.to_vec());

    for (map_name, expected_title, _) in FIRST_HOUR_MAPS {
        state.reset_for_map_transition(expected_title);
        assert!(!state.is_open(), "{map_name} should close pause on transition");
        assert_eq!(state.page, PauseMoviePage::Root);
        assert_eq!(state.options_category(), OptionsCategory::Gameplay);
        assert_eq!(state.pause.map_label, expected_title);
        assert_eq!(state.pause.status_note, None);

        // Open -> Resume
        state.open_pause();
        assert!(state.is_open());
        assert_eq!(state.selected_row_index(), 0);
        let resume_act = state.handle_nav_input(PauseNavInput::Confirm);
        assert_eq!(resume_act, Some(PauseMovieAction::Resume));
        assert!(!state.is_open());

        // Open -> Options -> switch to Audio -> move down -> map transition resets sub-tab
        state.open_pause();
        state.open_options();
        assert_eq!(state.page, PauseMoviePage::Options);
        state.set_options_category(OptionsCategory::Audio);
        state.options_menu.selected = 2;
        assert_eq!(state.options_category(), OptionsCategory::Audio);
        state.reset_for_map_transition(expected_title);
        assert!(!state.is_open());
        assert_eq!(state.page, PauseMoviePage::Root);
        assert_eq!(state.options_category(), OptionsCategory::Gameplay);
        assert_eq!(state.options_menu.selected, 0);

        // Open -> QuitConfirm defaults to Cancel; Back cancels; Confirm emits ConfirmQuit
        state.open_pause();
        state.open_quit_confirm(PauseSaveStatus::UnsavedProgress);
        assert_eq!(state.page, PauseMoviePage::QuitConfirm);
        assert_eq!(state.quit_confirm.choice, PauseConfirmChoice::Cancel);
        let cancel_act = state.handle_nav_input(PauseNavInput::Confirm);
        assert_eq!(cancel_act, Some(PauseMovieAction::CancelledQuitConfirm));
        assert_eq!(state.page, PauseMoviePage::Root);

        state.open_quit_confirm(PauseSaveStatus::SavedAtCheckpoint);
        let _ = state.handle_nav_input(PauseNavInput::Down);
        assert_eq!(state.quit_confirm.choice, PauseConfirmChoice::Confirm);
        let quit_act = state.handle_nav_input(PauseNavInput::Confirm);
        assert_eq!(
            quit_act,
            Some(PauseMovieAction::ConfirmQuit(
                PauseQuitTarget::SaveAndQuitToTitle
            ))
        );
        assert!(!state.is_open());
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_first_hour_loading_backdrops_and_boss_titlecards() {
    let Some(root) = find_local_bl2_install() else {
        println!("SKIP: local Borderlands 2 install not found");
        return;
    };
    let cooked = root.join("WillowGame").join("CookedPCConsole");

    // 1. All 4 first-hour loading screen backdrops (`LT_*_SF.upk`) must decode cleanly.
    for (map_name, expected_title, expected_lt) in FIRST_HOUR_MAPS {
        let tex = load_map_loading_backdrop(&cooked, map_name)
            .unwrap_or_else(|| panic!("failed to decode loading backdrop for {map_name}"));
        let src_name = tex
            .source_package
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        println!(
            "LOADING {map_name} ({expected_title}) -> {src_name} {}x{} baked_title={}",
            tex.width, tex.height, tex.has_baked_title
        );
        assert!(tex.width > 0 && tex.height > 0);
        assert_eq!(tex.rgba.len(), (tex.width * tex.height * 4) as usize);
        assert!(
            src_name.eq_ignore_ascii_case(expected_lt),
            "expected {expected_lt}, got {src_name}"
        );
        assert!(tex.has_baked_title);
    }

    // 2. First-hour boss title cards must decode cleanly from cooked `*_Dynamic.upk`.
    let required_bosses = [
        ("Glacial_P", "Knuckle Dragger"),
        ("SouthernShelf_P", "Boom & Bewm"),
        ("SouthernShelf_P", "Captain Flynt"),
        ("SouthernShelf_P", "Sir Hammerlock"),
    ];
    for (map_name, boss_name) in required_bosses {
        let card = load_boss_titlecard(&cooked, Some(map_name), boss_name)
            .unwrap_or_else(|| panic!("failed to decode title card for {boss_name} ({map_name})"));
        println!(
            "TITLECARD {boss_name} ({}) -> {} names={}x{} bg={}",
            card.boss_slug,
            card.source_package,
            card.names_texture.width,
            card.names_texture.height,
            card.background_texture
                .as_ref()
                .map(|b| format!("{}x{}", b.width, b.height))
                .unwrap_or_else(|| "none".to_string()),
        );
        assert!(card.names_texture.width > 0 && card.names_texture.height > 0);
    }

    // Optional character cards must never panic whether present or absent.
    for (map_name, npc_name) in [("Glacial_P", "Claptrap"), ("Glacial_P", "Maya")] {
        let res = load_boss_titlecard(&cooked, Some(map_name), npc_name);
        println!(
            "OPTIONAL_CARD {npc_name} -> {}",
            res.as_ref()
                .map(|c| c.source_package.as_str())
                .unwrap_or("absent (clean None fallback)")
        );
    }
}
