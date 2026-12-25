//! Flagship 4-Map First-Hour Parity Install Gate (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini Helium Medium). Lane `w6-4map-gate` (`lane/swarm-w6-4map-gate`).
//!
//! - The synthetic test runs by default and verifies the unified cross-platform Windows + Linux Steam
//!   install path resolver logic in isolation (`AGENTS.md` Rule 9).
//! - The real-install flagship gate is marked `#[ignore = "requires local BL2 install"]` and loads and
//!   cross-checks all four first-hour maps in one pass against the player's local BL2 install (`AGENTS.md`
//!   Rule 1; zero game payloads stored in the repository).
//! - All host runtime assertions remain `UNVERIFIED` against `Borderlands2.exe` until confirmed in the
//!   running game (`AGENTS.md` Rule 7).

use std::path::{Path, PathBuf};

use ow_assets::scene::{Scene, SceneAssets};
use ow_assets::sound_volumes::extract_soundscape_from_package;
use ow_assets::wwise::WwiseAudioStore;
use ow_core::{PackageName, ParityMode};
use ow_defs::identity::IdentityPolicy;
use ow_defs::DefStore;
use ow_host::audio::cues::{PlayAudioCue, cue_candidates, cue_switches};
use ow_host::draw::DrawPlan;
use ow_host::fast_travel_station::{FastTravelStationsState, TravelStationKind};
use ow_host::lighting::SceneLights;
use ow_host::lightmap::SceneLighting;
use ow_host::loadout::normalize_card_element;
use ow_host::material::MaterialLibrary;
use ow_host::movement::sanctuary;
use ow_host::weapon_firing_data::extract_weapon_firing_catalog_from_package;
use ow_host::world::build_installed;
use ow_host::world::kismet_runtime::{kismet_runtime_of, take_frame_outputs as take_kismet_frame_outputs};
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

#[derive(Debug)]
struct MapScoreRow {
    map: &'static str,
    placements: usize,
    batches: usize,
    ft_visible: usize,
    ft_hidden: usize,
    dyn_interp30: bool,
    blizz_random_ok: &'static str,
    lm_refused: usize,
    sd1_refused: usize,
    kismet_errors: usize,
    budget_overflows: u64,
    elapsed_ms: u128,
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

/// Flagship 4-map real-install gate (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
/// All host parity checks remain `UNVERIFIED` against `Borderlands2.exe`.
///
/// Run with:
/// `cargo test -p ow-host --test first_hour_4map_install_gate_e2e -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore = "requires local BL2 install"]
fn flagship_first_hour_four_map_install_gate() {
    let cooked = discover_bl2_cooked_dir();
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let mut rows: Vec<MapScoreRow> = Vec::with_capacity(maps.len());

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

    // Per-map unified pass across all four first-hour maps.
    for map in maps {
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
        let sun = lights
            .sun
            .as_ref()
            .unwrap_or_else(|| panic!("{map}: missing dominant sun"));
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
        assert!(
            lights.day_night.is_some(),
            "{map}: expected decoded DayNightCycle"
        );

        let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
        let (resolved_map, _) = sanctuary::resolve_map(&cooked, map)
            .unwrap_or_else(|e| panic!("{map}: resolve_map failed: {e}"));
        let excluded_levels = sanctuary::landed_excluded_levels(&resolved_map);
        let plan = DrawPlan::build_lit_excluding(
            &scene,
            Some(&library),
            Some(&baked),
            &excluded_levels,
        );
        assert!(
            !plan.batches.is_empty(),
            "{map}: expected non-zero DrawPlan batches"
        );

        // 2. Fast travel visibility checks (`FastTravelStation_2` hidden on Glacial_P).
        let ft_state = FastTravelStationsState::load_from_scene_with_cache_dir(
            &scene,
            &mut defs,
            &mut space,
            None,
        )
        .unwrap_or_else(|e| panic!("{map}: FastTravelStationsState load failed: {e}"));
        let ft_visible = ft_state
            .stations()
            .iter()
            .filter(|s| s.kind == TravelStationKind::FastTravel && !ft_state.is_station_hidden(s))
            .count();
        let ft_hidden = ft_state
            .stations()
            .iter()
            .filter(|s| s.kind == TravelStationKind::FastTravel && ft_state.is_station_hidden(s))
            .count();
        assert!(
            ft_visible > 0,
            "{map}: expected at least 1 visible FastTravel station"
        );

        let mut dyn_interp30 = false;
        let mut blizz_random_ok = "n/a";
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

            // Check Glacial_Dynamic InterpActor_30 retained in dynamic placements.
            let interp30_matches =
                scene.find_placements_for_actor("TheWorld.PersistentLevel.InterpActor_30");
            dyn_interp30 = interp30_matches
                .iter()
                .any(|(k, _)| plan.dynamic_placements.contains_key(k));
            assert!(
                dyn_interp30,
                "Glacial_P DrawPlan must retain InterpActor_30 in dynamic_placements"
            );

            // Check WwiseSoundVolume + Ak_Play_Map_Glacial_Wind_Blizzard_Start is_random_playlist.
            let glacial_audio = load_cooked_package(&cooked, "Glacial_Audio.upk");
            let soundscape = extract_soundscape_from_package(&glacial_audio, "Glacial_Audio");
            assert!(
                soundscape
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

        // 3. Cooked Kismet + Matinee stepping (0 errors, 0 budget overflows).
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

        rows.push(MapScoreRow {
            map,
            placements: summary.placements,
            batches: plan.batches.len(),
            ft_visible,
            ft_hidden,
            dyn_interp30,
            blizz_random_ok,
            lm_refused: baked.census.refused,
            sd1_refused: baked.census.shadow_1d_refused,
            kismet_errors: diag.error_counts.len(),
            budget_overflows: diag.budget_exceeded_ticks,
            elapsed_ms: started.elapsed().as_millis(),
        });
    }

    println!();
    println!(
        "=== FLAGSHIP 4-MAP FIRST-HOUR INSTALL GATE SCOREBOARD (UNVERIFIED vs Borderlands2.exe) ==="
    );
    println!("cooked_dir: {}", cooked.display());
    println!(
        "weapons: {}/33 Startup.upk catalog entries | DAMAGE_TYPE_Incindiary -> fire",
        weapon_catalog.len()
    );
    println!("audio:   {primary_hits}/{total_cues} primary Wwise PlayAudioCue hits");
    println!(
        "{:<16} {:>10} {:>8} {:>6} {:>6} {:>9} {:>10} {:>6} {:>7} {:>8} {:>8} {:>9}",
        "map",
        "placements",
        "batches",
        "ft_vis",
        "ft_hid",
        "interp30",
        "blizz_rand",
        "lm_ref",
        "sd1_ref",
        "kis_err",
        "bgt_ovf",
        "time_ms"
    );
    println!("{}", "-".repeat(118));
    for r in &rows {
        println!(
            "{:<16} {:>10} {:>8} {:>6} {:>6} {:>9} {:>10} {:>6} {:>7} {:>8} {:>8} {:>9}",
            r.map,
            r.placements,
            r.batches,
            r.ft_visible,
            r.ft_hidden,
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
