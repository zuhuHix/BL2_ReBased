//! Flagship 5-Map First-Hour Parity Install Gate (`Menumap` -> `Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini Helium Medium). Lane `w19b-5map-gate` (`lane/swarm-w19b-5map-install-gate`).
//!
//! - The synthetic tests run by default and verify the unified cross-platform Windows + Linux Steam
//!   install path resolver logic and the 5-map first-hour progression contract in isolation
//!   (`AGENTS.md` Rule 9).
//! - The real-install flagship gate is marked `#[ignore = "requires local BL2 install"]` and loads and
//!   cross-checks all five first-hour maps in one pass against the player's local BL2 install (`AGENTS.md`
//!   Rule 1; zero game payloads stored in the repository).
//! - All host runtime assertions remain `UNVERIFIED` against `Borderlands2.exe` until confirmed in the
//!   running game (`AGENTS.md` Rule 7).

use std::path::{Path, PathBuf};

use ow_assets::scene::{Scene, SceneAssets};
use ow_assets::sound_volumes::{extract_soundscape_from_package, extract_soundscape_from_scene};
use ow_assets::wwise::WwiseAudioStore;
use ow_core::{PackageName, ParityMode};
use ow_defs::identity::IdentityPolicy;
use ow_defs::DefStore;
use ow_host::audio::cues::{PlayAudioCue, cue_candidates, cue_switches};
use ow_host::draw::DrawPlan;
use ow_host::early_campaign::{
    discover_cooked_chapter1_anchors, discover_cooked_chapter2_anchors,
    discover_cooked_chapter3_anchors, discover_cooked_sanctuary_anchors_from_scene,
};
use ow_host::fast_travel_station::{
    FastTravelStationsState, LevelTravelPortalSet, TravelStationKind,
};
use ow_host::lighting::SceneLights;
use ow_host::lightmap::SceneLighting;
use ow_host::loadout::normalize_card_element;
use ow_host::loot::{LootWorldState, build_scoped_interactive_map_census};
use ow_host::material::MaterialLibrary;
use ow_host::movement::sanctuary;
use ow_host::vehicles::extract_catcharide_stations_from_cooked_dir;
use ow_host::vendors::VendorsState;
use ow_host::weapon_firing_data::extract_weapon_firing_catalog_from_package;
use ow_host::world::build_installed;
use ow_host::world::kismet_runtime::{kismet_runtime_of, take_frame_outputs as take_kismet_frame_outputs};
use ow_mission::vendors::MapView;
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;

/// Unified env vars checked in priority order for local Borderlands 2 install / cooked discovery.
const BL2_INSTALL_ENV_VARS: &[&str] = &[
    "OW_COOKED_DIR",
    "BL2_COOKED",
    "OW_BL2_ROOT",
    "OPENWILLOW_BL2",
    "BL2_ROOT",
    "OW_GAME_DIR",
    "BL2_GAME_DIR",
];

/// Relative cooked package subpaths checked under a candidate install root (Windows & Aspyr Linux).
const COOKED_SUBPATHS: &[&str] = &[
    "WillowGame/CookedPCConsole",
    "steamassets/willowgame/cookedpcconsole",
];

/// Resolves a cooked directory from a candidate root or direct cooked path using a caller-supplied
/// existence/file predicate so the resolver can be unit-tested cleanly without touching disk.
fn resolve_cooked_dir_with<F>(candidate: &Path, is_file: F) -> Option<PathBuf>
where
    F: Fn(&Path) -> bool,
{
    if is_file(&candidate.join("Glacial_P.upk")) || is_file(&candidate.join("glacial_p.upk")) {
        return Some(candidate.to_path_buf());
    }
    for sub in COOKED_SUBPATHS {
        let joined = candidate.join(sub);
        if is_file(&joined.join("Glacial_P.upk")) || is_file(&joined.join("glacial_p.upk")) {
            return Some(joined);
        }
    }
    None
}

/// Builds the cross-platform Windows + Linux Steam fallback root list for Borderlands 2.
fn steam_fallback_roots(home: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"C:\Program Files\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"E:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"F:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"C:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2"),
    ];
    if let Some(h) = home {
        roots.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        roots.push(h.join(".steam/debian-installation/steamapps/common/Borderlands 2"));
        roots.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    roots
}

/// Pure resolver picking the first valid cooked directory from ordered env values and Steam fallbacks.
fn resolve_cooked_from_candidates_with<F>(
    env_candidates: impl IntoIterator<Item = PathBuf>,
    fallback_candidates: impl IntoIterator<Item = PathBuf>,
    is_file: F,
) -> Option<PathBuf>
where
    F: Fn(&Path) -> bool,
{
    for candidate in env_candidates.into_iter().chain(fallback_candidates) {
        if let Some(dir) = resolve_cooked_dir_with(&candidate, &is_file) {
            return Some(dir);
        }
    }
    None
}

/// Discovers the local Borderlands 2 cooked directory using unified env vars and Windows/Linux Steam paths.
fn discover_bl2_cooked_dir() -> PathBuf {
    let env_candidates: Vec<PathBuf> = BL2_INSTALL_ENV_VARS
        .iter()
        .filter_map(std::env::var_os)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .collect();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let fallbacks = steam_fallback_roots(home.as_deref());
    resolve_cooked_from_candidates_with(env_candidates, fallbacks, |p| p.is_file()).unwrap_or_else(
        || {
            panic!(
                "BL2 CookedPCConsole not found; checked env vars {:?} and standard Windows/Linux Steam paths",
                BL2_INSTALL_ENV_VARS
            )
        },
    )
}

fn load_cooked_package(cooked: &Path, filename: &str) -> std::sync::Arc<Package> {
    let resolved = ow_core::install::resolve(cooked, filename)
        .unwrap_or_else(|e| panic!("resolve {filename} in {}: {e}", cooked.display()))
        .unwrap_or_else(|| panic!("{filename} missing in {}", cooked.display()));
    Package::load(&resolved).unwrap_or_else(|e| panic!("load {filename}: {e}"))
}

/// Declarative contract for each stage in the unified 5-map first-hour progression sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FirstHourMapContract {
    map: &'static str,
    is_gameplay: bool,
    expects_fast_travel: bool,
    expects_catch_a_ride: bool,
    expects_vendors: bool,
    expects_loot: bool,
    expects_story_anchors: bool,
    expected_next_map: Option<&'static str>,
}

const FIRST_HOUR_FIVE_MAP_PROGRESSION: &[FirstHourMapContract] = &[
    FirstHourMapContract {
        map: "Menumap",
        is_gameplay: false,
        expects_fast_travel: false,
        expects_catch_a_ride: false,
        expects_vendors: false,
        expects_loot: false,
        expects_story_anchors: false,
        expected_next_map: Some("Glacial_P"),
    },
    FirstHourMapContract {
        map: "Glacial_P",
        is_gameplay: true,
        expects_fast_travel: true,
        expects_catch_a_ride: false,
        expects_vendors: false,
        expects_loot: true,
        expects_story_anchors: true,
        expected_next_map: Some("SouthernShelf_P"),
    },
    FirstHourMapContract {
        map: "SouthernShelf_P",
        is_gameplay: true,
        expects_fast_travel: true,
        expects_catch_a_ride: false,
        expects_vendors: true,
        expects_loot: true,
        expects_story_anchors: true,
        expected_next_map: Some("Ice_P"),
    },
    FirstHourMapContract {
        map: "Ice_P",
        is_gameplay: true,
        expects_fast_travel: true,
        expects_catch_a_ride: true,
        expects_vendors: true,
        expects_loot: true,
        expects_story_anchors: true,
        expected_next_map: Some("Sanctuary_P"),
    },
    FirstHourMapContract {
        map: "Sanctuary_P",
        is_gameplay: true,
        expects_fast_travel: true,
        expects_catch_a_ride: false,
        expects_vendors: true,
        expects_loot: true,
        expects_story_anchors: true,
        expected_next_map: None,
    },
];

#[derive(Debug, Clone)]
struct MapScoreRow {
    map: &'static str,
    placements: usize,
    terrains: usize,
    batches: usize,
    sound_volumes: usize,
    ambient_sounds: usize,
    exit_portals: usize,
    ft_visible: usize,
    ft_hidden: usize,
    car_bays: usize,
    vendors: usize,
    loot_containers: usize,
    story_anchors: usize,
    dyn_interp30: bool,
    blizz_random_ok: &'static str,
    lm_refused: usize,
    sd1_refused: usize,
    kismet_errors: usize,
    budget_overflows: u64,
    elapsed_ms: u128,
}

fn validate_map_score_row(contract: &FirstHourMapContract, row: &MapScoreRow) -> Result<(), String> {
    if row.map != contract.map {
        return Err(format!(
            "contract/row map mismatch: expected {}, got {}",
            contract.map, row.map
        ));
    }
    if row.placements == 0 {
        return Err(format!("{}: expected non-zero scene placements", row.map));
    }
    if row.batches == 0 {
        return Err(format!("{}: expected non-zero DrawPlan batches", row.map));
    }
    if row.lm_refused != 0 {
        return Err(format!("{}: lightmap refusals = {}", row.map, row.lm_refused));
    }
    if row.sd1_refused != 0 {
        return Err(format!(
            "{}: ShadowMap1D refusals = {}",
            row.map, row.sd1_refused
        ));
    }
    if contract.expects_fast_travel && row.ft_visible == 0 {
        return Err(format!(
            "{}: expected at least 1 visible FastTravel station",
            row.map
        ));
    }
    if contract.expects_catch_a_ride && row.car_bays == 0 {
        return Err(format!(
            "{}: expected at least 1 Catch-A-Ride bay",
            row.map
        ));
    }
    if contract.expects_vendors && row.vendors == 0 {
        return Err(format!(
            "{}: expected at least 1 vending machine",
            row.map
        ));
    }
    if contract.expects_loot && row.loot_containers == 0 {
        return Err(format!(
            "{}: expected at least 1 loot container",
            row.map
        ));
    }
    if contract.expects_story_anchors && row.story_anchors == 0 {
        return Err(format!(
            "{}: expected at least 1 cooked story NPC/objective anchor",
            row.map
        ));
    }
    if contract.is_gameplay && (row.sound_volumes == 0 && row.ambient_sounds == 0) {
        return Err(format!(
            "{}: expected at least 1 WwiseSoundVolume or ambient sound placement",
            row.map
        ));
    }
    if row.kismet_errors != 0 {
        return Err(format!(
            "{}: expected 0 Kismet errors, got {}",
            row.map, row.kismet_errors
        ));
    }
    if row.budget_overflows != 0 {
        return Err(format!(
            "{}: expected 0 Kismet budget overflows, got {}",
            row.map, row.budget_overflows
        ));
    }
    Ok(())
}

fn count_story_anchors(map: &str, scene: &Scene) -> usize {
    match map {
        "Glacial_P" => {
            let a = discover_cooked_chapter1_anchors(scene);
            usize::from(a.claptrap_hub.is_some())
                + usize::from(a.pistol_cabinet.is_some())
                + usize::from(a.power_switch.is_some())
                + usize::from(a.knuckle_dragger.is_some())
                + usize::from(a.bullymong_den_count)
        }
        "SouthernShelf_P" => discover_cooked_chapter2_anchors(scene).anchor_count(),
        "Ice_P" => {
            let a = discover_cooked_chapter3_anchors(scene);
            usize::from(a.catch_a_ride_terminal.is_some())
                + usize::from(a.reiss_camp.is_some())
                + usize::from(a.sanctuary_gate.is_some())
        }
        "Sanctuary_P" => {
            let a = discover_cooked_sanctuary_anchors_from_scene(scene);
            [
                a.marcus,
                a.hammerlock,
                a.claptrap,
                a.roland,
                a.lilith,
                a.tannis,
                a.zed,
                a.scooter,
                a.moxxi,
                a.crazy_earl,
                a.firing_range_anchor,
            ]
            .into_iter()
            .filter(Option::is_some)
            .count()
        }
        _ => 0,
    }
}

/// Synthetic test verifying unified cross-platform install discovery without touching disk.
#[test]
fn synthetic_unified_bl2_path_resolver_covers_windows_and_linux_steam() {
    let fake_win_root = PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2");
    let fake_win_cooked = fake_win_root.join("WillowGame/CookedPCConsole");
    let fake_win_map = fake_win_cooked.join("Glacial_P.upk");

    let fake_linux_root =
        PathBuf::from("/virtual/account/.local/share/Steam/steamapps/common/Borderlands 2");
    let fake_linux_cooked = fake_linux_root.join("steamassets/willowgame/cookedpcconsole");
    let fake_linux_map = fake_linux_cooked.join("glacial_p.upk");

    let fake_debian_root =
        PathBuf::from("/virtual/account/.steam/debian-installation/steamapps/common/Borderlands 2");
    let fake_mnt_root = PathBuf::from("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2");

    // 1. All 7 documented env vars are present in priority list.
    for expected in [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_ROOT",
        "OW_GAME_DIR",
        "BL2_GAME_DIR",
    ] {
        assert!(
            BL2_INSTALL_ENV_VARS.contains(&expected),
            "missing env var {expected} in unified resolver"
        );
    }

    // 2. Steam fallback list covers Linux ~/.local/share/Steam, ~/.steam/debian-installation, and /mnt/games/SteamLibrary.
    let fallbacks = steam_fallback_roots(Some(Path::new("/virtual/account")));
    assert!(fallbacks.contains(&fake_win_root));
    assert!(fallbacks.contains(&fake_linux_root));
    assert!(fallbacks.contains(&fake_debian_root));
    assert!(fallbacks.contains(&fake_mnt_root));

    // 3. Direct Windows cooked directory resolves immediately.
    let hit_direct_win = resolve_cooked_from_candidates_with(
        [fake_win_cooked.clone()],
        fallbacks.clone(),
        |p| p == fake_win_map,
    );
    assert_eq!(hit_direct_win.as_deref(), Some(fake_win_cooked.as_path()));

    // 4. Windows install root resolves nested WillowGame/CookedPCConsole.
    let hit_win_root = resolve_cooked_from_candidates_with(
        [fake_win_root.clone()],
        std::iter::empty(),
        |p| p == fake_win_map,
    );
    assert_eq!(hit_win_root.as_deref(), Some(fake_win_cooked.as_path()));

    // 5. Linux lowercase steamassets/willowgame/cookedpcconsole resolves via Steam fallback.
    let hit_linux_fallback = resolve_cooked_from_candidates_with(
        [PathBuf::from("/nonexistent/override")],
        fallbacks,
        |p| p == fake_linux_map,
    );
    assert_eq!(
        hit_linux_fallback.as_deref(),
        Some(fake_linux_cooked.as_path())
    );

    // 6. When nothing matches, returns None cleanly.
    let miss = resolve_cooked_from_candidates_with(
        [PathBuf::from("/nope")],
        std::iter::empty(),
        |_| false,
    );
    assert!(miss.is_none());

    // 7. Also verify elemental normalization sanity for cooked weapon checks.
    assert_eq!(
        normalize_card_element("DAMAGE_TYPE_Incindiary").as_deref(),
        Some("fire")
    );
}

/// Synthetic test verifying the 5-map first-hour progression contract runs cleanly in CI
/// without a local Borderlands 2 install.
#[test]
fn synthetic_five_map_first_hour_progression_contract_is_connected() {
    assert_eq!(FIRST_HOUR_FIVE_MAP_PROGRESSION.len(), 5);
    let ordered_maps: Vec<&str> = FIRST_HOUR_FIVE_MAP_PROGRESSION.iter().map(|c| c.map).collect();
    assert_eq!(
        ordered_maps,
        vec![
            "Menumap",
            "Glacial_P",
            "SouthernShelf_P",
            "Ice_P",
            "Sanctuary_P",
        ]
    );

    // Every non-terminal map must link directly to the next stage in sequence with no cycles.
    for pair in FIRST_HOUR_FIVE_MAP_PROGRESSION.windows(2) {
        assert_eq!(
            pair[0].expected_next_map,
            Some(pair[1].map),
            "{} must transition to {}",
            pair[0].map,
            pair[1].map
        );
    }
    assert_eq!(
        FIRST_HOUR_FIVE_MAP_PROGRESSION
            .last()
            .and_then(|c| c.expected_next_map),
        None
    );

    // Menumap is front-end only; the 4 gameplay maps require FT, loot, and story anchors.
    let menumap = &FIRST_HOUR_FIVE_MAP_PROGRESSION[0];
    assert!(!menumap.is_gameplay);
    assert!(!menumap.expects_fast_travel);
    assert!(!menumap.expects_catch_a_ride);

    let gameplay: Vec<&FirstHourMapContract> = FIRST_HOUR_FIVE_MAP_PROGRESSION
        .iter()
        .filter(|c| c.is_gameplay)
        .collect();
    assert_eq!(gameplay.len(), 4);
    for c in gameplay {
        assert!(c.expects_fast_travel, "{} must expect Fast Travel", c.map);
        assert!(c.expects_loot, "{} must expect loot containers", c.map);
        assert!(c.expects_story_anchors, "{} must expect story anchors", c.map);
    }
    assert!(
        FIRST_HOUR_FIVE_MAP_PROGRESSION
            .iter()
            .find(|c| c.map == "Ice_P")
            .expect("Ice_P present")
            .expects_catch_a_ride,
        "Ice_P must expect Catch-A-Ride bays"
    );
}

/// Synthetic test verifying the unified 5-map scoreboard validator rejects missing subsystems.
#[test]
fn synthetic_five_map_gate_matrix_reports_and_validates_all_subsystems() {
    let valid_row = |c: &FirstHourMapContract| MapScoreRow {
        map: c.map,
        placements: 100,
        terrains: usize::from(c.is_gameplay),
        batches: 12,
        sound_volumes: 3,
        ambient_sounds: 4,
        exit_portals: usize::from(c.is_gameplay),
        ft_visible: usize::from(c.expects_fast_travel),
        ft_hidden: 0,
        car_bays: usize::from(c.expects_catch_a_ride),
        vendors: usize::from(c.expects_vendors),
        loot_containers: usize::from(c.expects_loot),
        story_anchors: usize::from(c.expects_story_anchors),
        dyn_interp30: c.map == "Glacial_P",
        blizz_random_ok: if c.map == "Glacial_P" { "2/2 true" } else { "n/a" },
        lm_refused: 0,
        sd1_refused: 0,
        kismet_errors: 0,
        budget_overflows: 0,
        elapsed_ms: 10,
    };

    for c in FIRST_HOUR_FIVE_MAP_PROGRESSION {
        let row = valid_row(c);
        assert!(validate_map_score_row(c, &row).is_ok(), "{}", c.map);
    }

    // Missing Catch-A-Ride on Ice_P must fail validation.
    let ice = FIRST_HOUR_FIVE_MAP_PROGRESSION
        .iter()
        .find(|c| c.map == "Ice_P")
        .unwrap();
    let mut bad_ice = valid_row(ice);
    bad_ice.car_bays = 0;
    assert!(validate_map_score_row(ice, &bad_ice).is_err());

    // Missing soundscape on a gameplay map must fail validation.
    let ss = FIRST_HOUR_FIVE_MAP_PROGRESSION
        .iter()
        .find(|c| c.map == "SouthernShelf_P")
        .unwrap();
    let mut bad_ss = valid_row(ss);
    bad_ss.sound_volumes = 0;
    bad_ss.ambient_sounds = 0;
    assert!(validate_map_score_row(ss, &bad_ss).is_err());

    // Missing placements on Menumap must fail validation.
    let menu = &FIRST_HOUR_FIVE_MAP_PROGRESSION[0];
    let mut bad_menu = valid_row(menu);
    bad_menu.placements = 0;
    assert!(validate_map_score_row(menu, &bad_menu).is_err());
}

/// Flagship 5-map real-install gate (`Menumap` -> `Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
/// All host parity checks remain `UNVERIFIED` against `Borderlands2.exe`.
///
/// Run with:
/// `cargo test -p ow-host --test first_hour_4map_install_gate_e2e -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore = "requires local BL2 install"]
fn flagship_first_hour_four_map_install_gate() {
    let cooked = discover_bl2_cooked_dir();
    let install_root = cooked
        .parent()
        .and_then(Path::parent)
        .unwrap_or(cooked.as_path());
    let mut rows: Vec<MapScoreRow> = Vec::with_capacity(FIRST_HOUR_FIVE_MAP_PROGRESSION.len());

    // Global cooked audio store (108/108 primary Wwise audio cues + Glacial wind metadata).
    let audio_store = WwiseAudioStore::open(&cooked).expect("open WwiseAudioStore");
    let mut total_cues = 0usize;
    let mut primary_hits = 0usize;
    for group in [
        PlayAudioCue::ALL,
        PlayAudioCue::ALL_CH2,
        PlayAudioCue::ALL_WD6,
        PlayAudioCue::ALL_P5_13,
    ] {
        for &cue in group {
            total_cues += 1;
            let cands = cue_candidates(cue);
            let switches = cue_switches(cue);
            if let Some(first) = cands.first() {
                if !audio_store
                    .resolve_event_sources_with_switches(first, switches)
                    .is_empty()
                {
                    primary_hits += 1;
                }
            }
        }
    }
    assert_eq!(
        total_cues, 108,
        "expected 108 first-hour PlayAudioCue entries"
    );
    assert_eq!(
        primary_hits, total_cues,
        "expected {total_cues}/{total_cues} primary Wwise cue hits, got {primary_hits}/{total_cues}"
    );

    // Global cooked Startup.upk weapons (33-entry WeaponFiringCatalog + DAMAGE_TYPE_Incindiary -> fire).
    let startup_pkg = load_cooked_package(&cooked, "Startup.upk");
    let weapon_catalog =
        extract_weapon_firing_catalog_from_package(&startup_pkg, Some(&startup_pkg));
    assert_eq!(
        weapon_catalog.len(),
        33,
        "expected 33 WeaponTypeDefinition entries in Startup.upk"
    );
    assert_eq!(
        normalize_card_element("DAMAGE_TYPE_Incindiary").as_deref(),
        Some("fire"),
        "DAMAGE_TYPE_Incindiary must normalize to fire"
    );

    // Per-map unified pass across all five first-hour maps.
    for contract in FIRST_HOUR_FIVE_MAP_PROGRESSION {
        let map = contract.map;
        let started = std::time::Instant::now();

        // 1. Load scene + materials + lights + lightmaps + draw plan.
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap_or_else(|e| panic!("{map}: DefStore::open failed: {e}"));
        let mut space = ObjectSpace::new();
        let pkg_name = PackageName::parse(map).unwrap_or_else(|e| panic!("{map}: parse failed: {e}"));
        let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(cooked.clone()), &pkg_name)
            .unwrap_or_else(|e| panic!("{map}: Scene::load failed: {e}"));
        let summary = scene.summary();
        let terrains = scene.terrains.len();
        assert!(
            summary.placements > 0,
            "{map}: expected non-zero scene placements"
        );

        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        assert!(
            lights.errors.is_empty(),
            "{map}: SceneLights errors: {:?}",
            lights.errors
        );
        let (baked_lm_ref, baked_sd1_ref, baked_opt) = if let Some(sun) = lights.sun.as_ref() {
            let baked = SceneLighting::read(&defs, &scene, sun.light_guid);
            assert_eq!(
                baked.census.refused, 0,
                "{map}: lightmap refusals: {:?}",
                baked.errors
            );
            assert_eq!(
                baked.census.shadow_1d_refused, 0,
                "{map}: ShadowMap1D refusals: {:?}",
                baked.errors
            );
            (baked.census.refused, baked.census.shadow_1d_refused, Some(baked))
        } else {
            assert!(
                !contract.is_gameplay,
                "{map}: gameplay map missing dominant sun"
            );
            (0, 0, None)
        };
        if contract.is_gameplay {
            assert!(
                lights.day_night.is_some(),
                "{map}: expected decoded DayNightCycle"
            );
        }

        let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
        let (resolved_map, _) = sanctuary::resolve_map(&cooked, map)
            .unwrap_or_else(|e| panic!("{map}: resolve_map failed: {e}"));
        let excluded_levels = sanctuary::landed_excluded_levels(&resolved_map);
        let plan = DrawPlan::build_lit_excluding(
            &scene,
            Some(&library),
            baked_opt.as_ref(),
            &excluded_levels,
        );
        assert!(
            !plan.batches.is_empty(),
            "{map}: expected non-zero DrawPlan batches"
        );

        // 2. Cooked WwiseSoundVolume soundscapes & ambient sounds (all 4 gameplay maps + Menumap).
        let soundscape = extract_soundscape_from_scene(&defs, &scene);
        let sound_volumes = soundscape.sound_volumes.len();
        let ambient_sounds = soundscape.replicated_ambient_sounds.len();

        // 3. Travel ExitPoints, Fast Travel stations, Catch-A-Ride bays, Vendors, Loot, Story NPC anchors.
        let (exit_portals, ft_visible, ft_hidden, car_bays, vendors, loot_containers, story_anchors) =
            if contract.is_gameplay {
                let portals = LevelTravelPortalSet::from_scene_or_builtin(&scene, &defs, map);
                let ft_state = FastTravelStationsState::load_from_scene_with_cache_dir(
                    &scene,
                    &mut defs,
                    &mut space,
                    None,
                )
                .unwrap_or_else(|e| panic!("{map}: FastTravelStationsState load failed: {e}"));
                let ft_vis = ft_state
                    .stations()
                    .iter()
                    .filter(|s| s.kind == TravelStationKind::FastTravel && !ft_state.is_station_hidden(s))
                    .count();
                let ft_hid = ft_state
                    .stations()
                    .iter()
                    .filter(|s| s.kind == TravelStationKind::FastTravel && ft_state.is_station_hidden(s))
                    .count();
                if map == "Glacial_P" {
                    let ft2 = ft_state
                        .stations()
                        .iter()
                        .find(|s| s.path.ends_with(".FastTravelStation_2"))
                        .expect("Glacial_P must contain FastTravelStation_2");
                    assert!(
                        ft_state.is_station_hidden(ft2),
                        "Glacial_P FastTravelStation_2 must be hidden"
                    );
                    let ft0 = ft_state
                        .stations()
                        .iter()
                        .find(|s| s.path.ends_with(".FastTravelStation_0"))
                        .expect("Glacial_P must contain FastTravelStation_0 (GlacialIgloo)");
                    assert!(
                        !ft_state.is_station_hidden(ft0),
                        "Glacial_P FastTravelStation_0 must remain visible"
                    );
                }

                let car_stations = extract_catcharide_stations_from_cooked_dir(&cooked, map);
                let level_names: Vec<&str> = scene.levels.iter().map(|l| l.name.as_str()).collect();
                let scoped_census = build_scoped_interactive_map_census(&cooked, &level_names);
                let (loot_count, vendor_count) = match MapView::open_for_mode(
                    &scoped_census,
                    install_root,
                    &resolved_map,
                    ParityMode::Off,
                ) {
                    Ok(map_view) => {
                        let loot = LootWorldState::from_scene_and_map(&scene, None, &map_view);
                        let vendors = VendorsState::from_map_view(&map_view, 1, Vec::new());
                        (loot.container_count(), vendors.len())
                    }
                    Err(e) => {
                        eprintln!("{map}: MapView::open_for_mode fallback ({e})");
                        let loot = LootWorldState::from_scene(&scene);
                        (loot.container_count(), 0)
                    }
                };
                let anchors = count_story_anchors(map, &scene);
                (
                    portals.portals().len(),
                    ft_vis,
                    ft_hid,
                    car_stations.len(),
                    vendor_count,
                    loot_count,
                    anchors,
                )
            } else {
                (0, 0, 0, 0, 0, 0, 0)
            };

        let mut dyn_interp30 = false;
        let mut blizz_random_ok = "n/a";
        if map == "Glacial_P" {
            let interp30_matches =
                scene.find_placements_for_actor("TheWorld.PersistentLevel.InterpActor_30");
            dyn_interp30 = interp30_matches
                .iter()
                .any(|(k, _)| plan.dynamic_placements.contains_key(k));
            assert!(
                dyn_interp30,
                "Glacial_P DrawPlan must retain InterpActor_30 in dynamic_placements"
            );

            let glacial_audio = load_cooked_package(&cooked, "Glacial_Audio.upk");
            let glacial_sc = extract_soundscape_from_package(&glacial_audio, "Glacial_Audio");
            assert!(
                glacial_sc
                    .sound_volumes
                    .iter()
                    .any(|v| v.name == "WwiseSoundVolume_2"),
                "Glacial_Audio.upk must contain WwiseSoundVolume_2"
            );
            let blizz_metas =
                audio_store.resolve_event_layer_metas("Ak_Play_Map_Glacial_Wind_Blizzard_Start");
            assert_eq!(
                blizz_metas.len(),
                2,
                "expected 2 layers for Ak_Play_Map_Glacial_Wind_Blizzard_Start"
            );
            assert!(
                blizz_metas.iter().all(|m| m.is_random_playlist),
                "all Ak_Play_Map_Glacial_Wind_Blizzard_Start layers must report is_random_playlist=true: {blizz_metas:?}"
            );
            blizz_random_ok = "2/2 true";
        }

        // 4. Cooked Kismet + Matinee stepping (0 errors, 0 budget overflows).
        let (kismet_errors, budget_overflows) = if contract.is_gameplay {
            let (mut world, _summary) =
                build_installed(cooked.clone(), map.to_string(), ParityMode::Off)
                    .unwrap_or_else(|e| panic!("{map}: build_installed failed: {e}"));
            let kismet_rc = kismet_runtime_of(&world.vm)
                .unwrap_or_else(|| panic!("{map}: missing KismetRuntime"));
            for _ in 0..40 {
                world
                    .tick(0.05)
                    .unwrap_or_else(|e| panic!("{map}: world.tick failed: {e}"));
                let _ = take_kismet_frame_outputs(&world.vm);
            }
            let diag = kismet_rc.borrow().diagnostics().clone();
            assert_eq!(
                diag.budget_exceeded_ticks, 0,
                "{map}: Kismet budget overflows detected: {}",
                diag.budget_exceeded_ticks
            );
            assert!(
                diag.error_counts.is_empty(),
                "{map}: Kismet errors: {:?}",
                diag.error_counts
            );
            (diag.error_counts.len(), diag.budget_exceeded_ticks)
        } else {
            (0, 0)
        };

        let row = MapScoreRow {
            map,
            placements: summary.placements,
            terrains,
            batches: plan.batches.len(),
            sound_volumes,
            ambient_sounds,
            exit_portals,
            ft_visible,
            ft_hidden,
            car_bays,
            vendors,
            loot_containers,
            story_anchors,
            dyn_interp30,
            blizz_random_ok,
            lm_refused: baked_lm_ref,
            sd1_refused: baked_sd1_ref,
            kismet_errors,
            budget_overflows,
            elapsed_ms: started.elapsed().as_millis(),
        };
        validate_map_score_row(contract, &row).unwrap_or_else(|e| panic!("{e}"));
        rows.push(row);
    }

    println!();
    println!(
        "=== FLAGSHIP 5-MAP FIRST-HOUR INSTALL GATE SCOREBOARD (UNVERIFIED vs Borderlands2.exe) ==="
    );
    println!("cooked_dir: {}", cooked.display());
    println!(
        "weapons: {}/33 Startup.upk catalog entries | DAMAGE_TYPE_Incindiary -> fire",
        weapon_catalog.len()
    );
    println!("audio:   {primary_hits}/{total_cues} primary Wwise PlayAudioCue hits");
    println!(
        "{:<16} {:>7} {:>4} {:>6} {:>4} {:>4} {:>5} {:>4} {:>4} {:>4} {:>5} {:>5} {:>6} {:>8} {:>9} {:>5} {:>5} {:>6} {:>6} {:>7}",
        "map",
        "places",
        "terr",
        "batch",
        "svol",
        "amb",
        "exits",
        "ftV",
        "ftH",
        "car",
        "vend",
        "loot",
        "story",
        "interp30",
        "blizz",
        "lmR",
        "sd1R",
        "kErr",
        "bOvf",
        "time_ms"
    );
    println!("{}", "-".repeat(138));
    for r in &rows {
        println!(
            "{:<16} {:>7} {:>4} {:>6} {:>4} {:>4} {:>5} {:>4} {:>4} {:>4} {:>5} {:>5} {:>6} {:>8} {:>9} {:>5} {:>5} {:>6} {:>6} {:>7}",
            r.map,
            r.placements,
            r.terrains,
            r.batches,
            r.sound_volumes,
            r.ambient_sounds,
            r.exit_portals,
            r.ft_visible,
            r.ft_hidden,
            r.car_bays,
            r.vendors,
            r.loot_containers,
            r.story_anchors,
            if r.map == "Glacial_P" {
                if r.dyn_interp30 { "yes" } else { "NO" }
            } else {
                "n/a"
            },
            r.blizz_random_ok,
            r.lm_refused,
            r.sd1_refused,
            r.kismet_errors,
            r.budget_overflows,
            r.elapsed_ms,
        );
    }
    println!();
}
