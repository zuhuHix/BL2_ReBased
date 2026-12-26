//! Wave 31 (`w31-zuhu-loc-4map`) E2E tests & real-install 5-map cooked UI asset audit.
//!
//! Covers:
//! - `titlecard_textures`: boss & character titlecard descriptor normalization, package candidate
//!   ordering, and real-install cooked `Prop_TitleCard_02` audit (Knuckle Dragger, Boom Bewm,
//!   Captain Flynt, Midgemong, Savage Lee, Boll, plus Claptrap & Sanctuary cast cards).
//! - `loading_screen`: 5-map (`Menumap`, `Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`)
//!   loading-screen backdrop lookup, movie `.txt` -> `Subtitles.int` tip resolution, and
//!   `LoadingTipCarousel` deterministic behavior (zero verbatim tip prose stored or logged).
//! - `load_character_movie`: `WillowMenu.int` string loading, synthetic save discovery/sorting,
//!   map display names for all 5 maps, and real-install `LoadCharacter` SWF bundle audit.
//! - `char_select_movie`: 6-class ordering, string alias resolution, hit testing, and real-install
//!   `UI_CharacterSelectRedux` cooked bundle + Vault Hunter preview asset audit.
//! - `pause_movie`: shell map constants and default pause menu entry invariants.
//!
//! Pure synthetic tests always run in CI (zero BL2 install dependency, zero `wgpu`).
//! Real-install audit tests are marked `#[ignore = "requires local BL2 install"]`.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ow_host::char_select_movie::{
    CHAR_SELECT_STAGE_HEIGHT, CHAR_SELECT_STAGE_WIDTH, CharSelectHitTarget,
    CharacterSelectState, DEFAULT_CHAR_SELECT_ORDER, char_select_portrait_rect,
    hit_test_char_select, normalize_char_select_pointer, prepare_char_select_swf_bundle,
    resolve_string_alias_markup, show_all_stage_rect,
};
use ow_host::load_character_movie::{
    CharacterPickerSortMode, LoadCharacterEntry, LoadCharacterState, LoadCharacterStrings,
    discover_load_character_entries, human_readable_map_name,
    prepare_load_character_swf_bundle,
};
use ow_host::loading_screen::{
    LoadingTipCarousel, candidate_loading_backdrop_packages, find_map_loading_txt,
    load_bl2_loading_metadata, load_map_loading_backdrop, region_display_banner,
};
use ow_host::pause_movie::{
    DEFAULT_LIVE_PLAY_MAP_NAME, FRONT_END_MENU_MAP_NAME, PauseMenuState, VaultHunterClass,
};
use ow_host::titlecard_textures::{
    FIRST_HOUR_BOSS_DESCRIPTORS, FIRST_HOUR_CHARACTER_DESCRIPTORS, candidate_titlecard_packages,
    discover_titlecards_in_package, load_boss_titlecard, lookup_boss_descriptor,
    lookup_character_descriptor, lookup_first_hour_titlecard_descriptor, normalize_boss_slug,
    resolve_titlecard_fallback_banner,
};
use ow_package::package::Package;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("ow_w31_loc_{prefix}_{pid}_{id}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const FIVE_MAPS: [&str; 5] = [
    "Menumap",
    "Glacial_P",
    "SouthernShelf_P",
    "Ice_P",
    "Sanctuary_P",
];

// ============================================================================
// Pure Synthetic Tests (always run in CI — zero BL2 install, zero wgpu)
// ============================================================================

#[test]
fn synth_titlecard_descriptors_cover_required_bosses_and_sanctuary_cast() {
    let required_bosses = [
        ("Knuckle Dragger", "knuckle_dragger", "Tex_TCNames_Knuckledragger"),
        ("Boom Bewm", "boom_bewm", "Tex_TCNames_BoomBoom"),
        ("Captain Flynt", "captain_flynt", "Tex_TCNames_CaptainFlint"),
        ("Midgemong", "midge_mong", "Tex_TCNames_Midgemong"),
        ("Savage Lee", "savage_lee", "Tex_TCNames_SavageLee"),
        ("Boll", "boll", "Tex_TCNames_Boll"),
    ];
    for (query, expected_slug, expected_tex) in required_bosses {
        assert_eq!(normalize_boss_slug(query), expected_slug);
        let desc = lookup_boss_descriptor(query)
            .unwrap_or_else(|| panic!("missing boss descriptor for {query}"));
        assert_eq!(desc.slug, expected_slug);
        assert_eq!(desc.cooked_names_texture, expected_tex);
        assert!(lookup_first_hour_titlecard_descriptor(query).is_some());
        let banner = resolve_titlecard_fallback_banner(query);
        assert!(banner.is_boss);
        assert_eq!(banner.slug, expected_slug);
    }

    let required_chars = [
        ("Claptrap", "claptrap"),
        ("Sir Hammerlock", "sir_hammerlock"),
        ("Moxxi", "moxxi"),
        ("Marcus", "marcus"),
        ("Dr. Zed", "zed"),
        ("Scooter", "scooter"),
    ];
    for (query, expected_slug) in required_chars {
        assert_eq!(normalize_boss_slug(query), expected_slug);
        let desc = lookup_character_descriptor(query)
            .unwrap_or_else(|| panic!("missing character descriptor for {query}"));
        assert_eq!(desc.slug, expected_slug);
        assert!(lookup_first_hour_titlecard_descriptor(query).is_some());
        let banner = resolve_titlecard_fallback_banner(query);
        assert!(!banner.is_boss);
        assert_eq!(banner.slug, expected_slug);
    }

    assert!(FIRST_HOUR_BOSS_DESCRIPTORS.len() >= 8);
    assert!(FIRST_HOUR_CHARACTER_DESCRIPTORS.len() >= 6);
}

#[test]
fn synth_titlecard_candidate_packages_prioritize_active_and_preferred_dynamic_upks() {
    let tmp = TempDirGuard::new("tc_pkgs");
    let cooked = tmp.path().join("WillowGame").join("CookedPCConsole");
    fs::create_dir_all(&cooked).expect("create cooked dir");
    for name in [
        "Core.upk",
        "Startup.upk",
        "Glacial_Dynamic.upk",
        "SouthernShelf_Dynamic.upk",
        "Ice_Dynamic.upk",
        "Sanctuary_Dynamic.upk",
    ] {
        fs::write(cooked.join(name), b"stub").expect("write stub upk");
    }

    let cands_kd = candidate_titlecard_packages(&cooked, Some("Glacial_P"), Some("knuckle_dragger"));
    assert_eq!(
        cands_kd.first().and_then(|p| p.file_name()).and_then(|n| n.to_str()),
        Some("Glacial_Dynamic.upk")
    );

    let cands_flynt =
        candidate_titlecard_packages(&cooked, Some("Glacial_P"), Some("captain_flynt"));
    let names_flynt: Vec<String> = cands_flynt
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    assert_eq!(names_flynt[0], "Glacial_Dynamic.upk");
    assert_eq!(names_flynt[1], "SouthernShelf_Dynamic.upk");
    assert_eq!(names_flynt.last().map(String::as_str), Some("Startup.upk"));

    // Sanctuary cast should prefer Sanctuary_Dynamic.upk
    let cands_moxxi = candidate_titlecard_packages(&cooked, None, Some("moxxi"));
    assert_eq!(
        cands_moxxi.first().and_then(|p| p.file_name()).and_then(|n| n.to_str()),
        Some("Sanctuary_Dynamic.upk")
    );
}

#[test]
fn synth_loading_screen_5map_txt_and_lt_resolution_with_synthetic_install() {
    let tmp = TempDirGuard::new("loading_5map");
    let root = tmp.path();
    let cooked = root.join("WillowGame").join("CookedPCConsole");
    let movies = root.join("WillowGame").join("Movies");
    let int_dir = root.join("WillowGame").join("Localization").join("INT");
    fs::create_dir_all(&cooked).expect("create cooked dir");
    fs::create_dir_all(&movies).expect("create movies dir");
    fs::create_dir_all(&int_dir).expect("create int dir");

    for upk in [
        "Core.upk",
        "LT_Generic_SF.upk",
        "LT_Glacial_P_SF.upk",
        "LT_SouthernShelf_P_SF.upk",
        "LT_Ice_P_SF.upk",
        "LT_Sanctuary_P_SF.upk",
    ] {
        fs::write(cooked.join(upk), b"stub").expect("write stub LT upk");
    }

    // Real BL2 lacks SouthernShelf_P.txt and relies on Loading_Generic.txt.
    fs::write(movies.join("Glacial_P.txt"), "1\n0,0,SYNTH_TIP_GLACIAL\n").expect("write glacial txt");
    fs::write(movies.join("Ice_P.txt"), "1\n0,0,SYNTH_TIP_ICE\n").expect("write ice txt");
    fs::write(movies.join("Sanctuary_P.txt"), "1\n0,0,SYNTH_TIP_SANC\n").expect("write sanc txt");
    fs::write(movies.join("Loading_Generic.txt"), "1\n0,0,SYNTH_TIP_GEN\n").expect("write gen txt");
    fs::write(movies.join("Loading.bik"), b"BIKi").expect("write fake bik");

    fs::write(
        int_dir.join("Subtitles.int"),
        "[Subtitles]\n\
         SYNTH_TIP_GLACIAL=\"Synthetic glacial hint alpha.\"\n\
         SYNTH_TIP_ICE=\"Synthetic ice divide hint beta.\"\n\
         SYNTH_TIP_SANC=\"Synthetic sanctuary hub hint gamma.\"\n\
         SYNTH_TIP_GEN=\"Synthetic generic loading hint delta.\"\n",
    )
    .expect("write Subtitles.int");

    let expected_lt = [
        ("Menumap", "LT_Generic_SF.upk", "Loading_Generic.txt", "Synthetic generic"),
        ("Glacial_P", "LT_Glacial_P_SF.upk", "Glacial_P.txt", "Synthetic glacial"),
        ("SouthernShelf_P", "LT_SouthernShelf_P_SF.upk", "Loading_Generic.txt", "Synthetic generic"),
        ("Ice_P", "LT_Ice_P_SF.upk", "Ice_P.txt", "Synthetic ice"),
        ("Sanctuary_P", "LT_Sanctuary_P_SF.upk", "Sanctuary_P.txt", "Synthetic sanctuary"),
    ];
    for (map_name, expected_pkg, expected_txt, expected_prefix) in expected_lt {
        let lt = candidate_loading_backdrop_packages(root, map_name);
        assert_eq!(
            lt.first().and_then(|p| p.file_name()).and_then(|n| n.to_str()),
            Some(expected_pkg),
            "unexpected LT package for {map_name}"
        );
        let txt = find_map_loading_txt(root, map_name).expect("loading txt");
        assert_eq!(
            txt.file_name().and_then(|n| n.to_str()),
            Some(expected_txt),
            "unexpected movie txt for {map_name}"
        );
        let meta = load_bl2_loading_metadata(root, map_name);
        assert!(!meta.tips.is_empty(), "expected non-empty tips for {map_name}");
        assert!(
            meta.tips[0].starts_with(expected_prefix),
            "unexpected tip '{}' for {map_name}",
            meta.tips[0]
        );
        let carousel = LoadingTipCarousel::from_owned_tips(meta.tips.clone());
        assert!(!carousel.is_empty());
        assert_eq!(carousel.tip_for_elapsed(0.0), meta.tips[0]);
    }

    assert_eq!(region_display_banner("Glacial_P").package_stem, "Glacial_P");
    assert_eq!(region_display_banner("SouthernShelf_P").package_stem, "SouthernShelf_P");
    assert_eq!(region_display_banner("Ice_P").package_stem, "Ice_P");
    assert_eq!(region_display_banner("Sanctuary_P").package_stem, "Sanctuary_P");
}

#[test]
fn synth_load_character_strings_discovery_and_map_names() {
    let tmp = TempDirGuard::new("load_char");
    let root = tmp.path();
    let int_dir = root.join("WillowGame").join("Localization").join("INT");
    fs::create_dir_all(&int_dir).expect("create int dir");
    fs::write(
        int_dir.join("WillowMenu.int"),
        "[LoadCharacter]\n\
         NewNameFormat=\"New %class%\"\n\
         LevelFormat=\"Lvl %level%\"\n\
         Tooltip_Select=\"$<StringAliasMap:GFx_Accept> Pick\"\n\
         Tooltip_Close=\"$<StringAliasMap:GFx_Cancel> Back\"\n",
    )
    .expect("write WillowMenu.int");

    let strings = LoadCharacterStrings::from_install(root);
    assert_eq!(strings.format_create_new("Siren"), "New Siren");
    assert_eq!(strings.format_level(5), "Lvl 5");
    assert_eq!(strings.tooltip_select, "[Enter] Pick");
    assert_eq!(strings.tooltip_close, "[Esc] Back");

    let entries = discover_load_character_entries(
        Some(&root.join("missing_owsv")),
        Some(&root.join("missing_sav")),
        &DEFAULT_CHAR_SELECT_ORDER,
        &strings,
    );
    assert_eq!(entries.len(), 6);
    assert!(entries.iter().all(LoadCharacterEntry::is_create_new));

    let mut state = LoadCharacterState::new(entries, strings, 4);
    assert!(state.move_selection(1));
    assert_eq!(state.selected_index, 1);
    state.sort_entries(CharacterPickerSortMode::Name);
    assert_eq!(state.entries.len(), 6);

    assert_eq!(human_readable_map_name("Glacial_P"), "Windshear Waste");
    assert_eq!(human_readable_map_name("SouthernShelf_P"), "Southern Shelf");
    assert_eq!(human_readable_map_name("Ice_P"), "Three Horns - Divide");
    assert_eq!(human_readable_map_name("Sanctuary_P"), "Sanctuary");
    assert!(!human_readable_map_name("Menumap").is_empty());
}

#[test]
fn synth_char_select_and_pause_shell_invariants() {
    assert_eq!(DEFAULT_CHAR_SELECT_ORDER.len(), 6);
    assert_eq!(
        resolve_string_alias_markup("$<StringAliasMap:GFx_Accept> / $<StringAliasMap:GFx_Cancel>"),
        "[Enter] / [Esc]"
    );

    let (rx, ry, rw, rh) =
        show_all_stage_rect((1920, 1080), (CHAR_SELECT_STAGE_WIDTH, CHAR_SELECT_STAGE_HEIGHT));
    assert!((rx - 0.0).abs() < 1e-3 && (ry - 0.0).abs() < 1e-3);
    assert!((rw - 1920.0).abs() < 1e-3 && (rh - 1080.0).abs() < 1e-3);

    let state = CharacterSelectState::synthetic_all_six();
    assert_eq!(state.characters.len(), 6);
    for idx in 0..6 {
        let rect = char_select_portrait_rect(idx, 6).expect("portrait rect");
        let cx = (rect[0] + rect[2]) * 0.5;
        let cy = (rect[1] + rect[3]) * 0.5;
        assert_eq!(
            hit_test_char_select(cx, cy, &state),
            Some(CharSelectHitTarget::PortraitCard(idx))
        );
    }
    let norm = normalize_char_select_pointer((960.0, 540.0), (1920, 1080)).expect("center");
    assert!((norm.0 - 640.0).abs() < 0.5 && (norm.1 - 360.0).abs() < 0.5);

    assert_eq!(FRONT_END_MENU_MAP_NAME, "Menumap");
    assert_eq!(DEFAULT_LIVE_PLAY_MAP_NAME, "Sanctuary_P");
    let pause = PauseMenuState::bl2_default();
    assert_eq!(pause.entries.len(), 5);
    assert_eq!(VaultHunterClass::Siren.display_name(), "Maya");
}

// ============================================================================
// Real-Install Cooked 5-Map UI Asset Audit (`--ignored --nocapture --test-threads=1`)
// ============================================================================

fn real_bl2_root() -> Option<PathBuf> {
    if let Ok(env) = std::env::var("BL2_INSTALL_DIR") {
        let p = PathBuf::from(env);
        if p.is_dir() {
            return Some(p);
        }
    }
    let candidates = [
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ];
    candidates
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.join("WillowGame").join("CookedPCConsole").is_dir())
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_boss_and_character_titlecards_audit() {
    let root = real_bl2_root().expect("BL2 install dir not found");
    let cooked = root.join("WillowGame").join("CookedPCConsole");

    // 1. Enumerate every cooked `Prop_TitleCard_02` key across the key dynamic packages.
    for pkg_name in [
        "Glacial_Dynamic.upk",
        "SouthernShelf_Dynamic.upk",
        "Ice_Dynamic.upk",
        "Sanctuary_Dynamic.upk",
        "Cove_Dynamic.upk",
        "Frost_Dynamic.upk",
        "Startup.upk",
    ] {
        let pkg_path = cooked.join(pkg_name);
        if !pkg_path.is_file() {
            println!("TC_PKG {pkg_name}: MISSING");
            continue;
        }
        let pkg = Package::load(&pkg_path).expect("load dynamic package");
        let found = discover_titlecards_in_package(&pkg, &cooked, pkg_name);
        let keys: Vec<&str> = found.keys().map(String::as_str).collect();
        println!("TC_PKG {pkg_name}: count={} keys={keys:?}", keys.len());
    }

    // 2. Verify all required boss + character cards load via `load_boss_titlecard` (strict for
    //    the 6 confirmed cooked `Prop_TitleCard_02` cards; verify graceful fallback banner metadata
    //    for bosses/NPCs that have no cooked `Prop_TitleCard_02` texture in BL2).
    let required: [(&str, Option<&str>, bool); 14] = [
        ("knuckle_dragger", Some("Glacial_P"), true),
        ("boom_bewm", Some("SouthernShelf_P"), true),
        ("captain_flynt", Some("SouthernShelf_P"), true),
        ("bad_maw", Some("Ice_P"), true),
        ("sir_hammerlock", Some("SouthernShelf_P"), true),
        ("marcus", Some("Sanctuary_P"), true),
        ("midge_mong", Some("SouthernShelf_P"), false),
        ("savage_lee", Some("Ice_P"), false),
        ("boll", Some("Ice_P"), false),
        ("doc_mercy", Some("Ice_P"), false),
        ("claptrap", Some("Glacial_P"), false),
        ("moxxi", Some("Sanctuary_P"), false),
        ("zed", Some("Sanctuary_P"), false),
        ("scooter", Some("Sanctuary_P"), false),
    ];

    let mut cooked_ok = 0usize;
    let mut fallback_only = 0usize;
    for (slug, map_hint, expect_cooked) in required {
        let loaded = load_boss_titlecard(&root, map_hint, slug);
        match loaded {
            Some(ref card) => {
                cooked_ok += 1;
                println!(
                    "TC_CARD {slug} (hint={map_hint:?}): OK src={} names={}x{} bg={:?}",
                    card.source_package,
                    card.names_texture.width,
                    card.names_texture.height,
                    card.background_texture.as_ref().map(|b| (b.width, b.height)),
                );
                assert!(card.names_texture.width > 0 && card.names_texture.height > 0);
            }
            None => {
                let fb = resolve_titlecard_fallback_banner(slug);
                assert!(fb.uses_fallback);
                assert!(!fb.display_name.is_empty());
                fallback_only += 1;
                println!(
                    "TC_CARD {slug} (hint={map_hint:?}): NO_COOKED_TC (fallback='{}')",
                    fb.display_name
                );
                assert!(
                    !expect_cooked,
                    "expected cooked Prop_TitleCard_02 for '{slug}'"
                );
            }
        }
    }
    println!("TC_SUMMARY: cooked_ok={cooked_ok} fallback_only={fallback_only}");
    assert_eq!(cooked_ok, 6, "expected 6 cooked Prop_TitleCard_02 cards");
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_5map_loading_backdrops_and_tips_audit() {
    let root = real_bl2_root().expect("BL2 install dir not found");

    for map_name in FIVE_MAPS {
        let meta = load_bl2_loading_metadata(&root, map_name);
        let backdrop = load_map_loading_backdrop(&root, map_name);
        let txt_name = meta
            .tip_source_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "<none>".to_string());
        let lt_name = meta
            .backdrop_package_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "<none>".to_string());
        let movie_name = meta
            .loading_movie_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "<none>".to_string());

        let (bw, bh, export) = match backdrop.as_ref() {
            Some(b) => (b.width, b.height, b.export_path.as_str()),
            None => (0, 0, "<none>"),
        };
        println!(
            "LOAD_MAP {map_name}: lt={lt_name} dims={bw}x{bh} export={export} txt={txt_name} tips={} movie={movie_name}",
            meta.tips.len()
        );

        assert!(backdrop.is_some(), "missing loading backdrop for {map_name}");
        assert!(!meta.tips.is_empty(), "missing localized tips for {map_name}");
        assert!(meta.loading_movie_path.is_some(), "missing loading movie for {map_name}");
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_char_select_and_load_character_bundles_audit() {
    let root = real_bl2_root().expect("BL2 install dir not found");

    // 1. CharacterSelectRedux cooked bundle
    let cs_bundle = prepare_char_select_swf_bundle(&root)
        .expect("prepare_char_select_swf_bundle should succeed on real install");
    println!(
        "CHAR_SELECT: classes={} swf_bytes={} fonts_inlined={} ext_imgs={}",
        cs_bundle.characters.len(),
        cs_bundle.movie_swf.len(),
        cs_bundle.fonts_inlined,
        cs_bundle.external_images_found,
    );
    assert!(cs_bundle.characters.len() >= 4, "expected at least 4 base Vault Hunters");
    for ch in &cs_bundle.characters {
        println!(
            "  CHAR {:?}: name='{}' class_name='{}' heads={} skins={} portrait_url='{}'",
            ch.class,
            ch.character_name,
            ch.class_name,
            ch.heads.len(),
            ch.skins.len(),
            ch.portrait_swf_url
        );
        assert!(!ch.character_name.is_empty());
        assert!(!ch.portrait_swf_url.is_empty());
        assert!(
            ch.heads.len() > 1 && ch.skins.len() > 1,
            "expected multiple cooked heads/skins for {:?}, got heads={} skins={}",
            ch.class,
            ch.heads.len(),
            ch.skins.len()
        );
    }

    // 2. LoadCharacter cooked bundle + WillowMenu.int strings
    let lc_strings = LoadCharacterStrings::from_install(&root);
    let lc_bundle = prepare_load_character_swf_bundle(&root)
        .expect("prepare_load_character_swf_bundle should succeed on real install");
    println!(
        "LOAD_CHAR: swf_bytes={} fonts_inlined={} ext_imgs={} new_fmt='{}' level_fmt='{}'",
        lc_bundle.movie_swf.len(),
        lc_bundle.fonts_inlined,
        lc_bundle.external_images_found,
        lc_strings.new_name_format,
        lc_strings.level_format,
    );
    assert!(!lc_bundle.movie_swf.is_empty());
    assert!(!lc_strings.new_name_format.is_empty());
}
