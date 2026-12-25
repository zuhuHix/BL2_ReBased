//! First-hour Fast Travel, Level-Travel Portal Alignment & ECHO Map SWF parity integration tests.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9): zero game-derived coordinates or payloads are
//! embedded in this file. Live BL2 package verification is gated behind `#[ignore]`.

use ow_core::units::Rotator;
use ow_host::fast_travel_movie::{
    FastTravelDestinationStatus, FastTravelSliceSortMode, FastTravelTravelRefusal,
    VERTICAL_SLICE_MAPS, build_vertical_slice_stations, filter_travelable_stations,
    resolve_map_blob_name, sort_station_indices,
};
use ow_host::fast_travel_station::{
    ArrivalSpawnRequest, ArrivalSpawnSource, FastTravelStationsState, PlacedTravelStation,
    StationExitPoint, TravelStationKind, early_game_level_portals_for_map, inverse_arrival_tag,
};
use ow_host::map_movie::{
    DEFAULT_FACING_CONE_FOV_DEG, DEFAULT_FACING_CONE_RADIUS_PX, MAX_MAP_WORLD_COORD, MapPoiKind,
    MapPoiMarker, clamp_movie_point_to_bounds, compute_player_facing_cone, landmark_frame_for_kind,
    movie_point, sanitize_world_xy, world_point_from_movie,
};
use ow_host::ui::ClipBounds;

const FALLBACK_LOC: [f32; 3] = [0.0, 0.0, 100.0];

fn make_level_arrival(
    level: &str,
    path: &str,
    def: &str,
    exit_path: &str,
    exit_loc: [f32; 3],
    yaw_units: i32,
) -> PlacedTravelStation {
    let rot = Rotator {
        pitch: 0,
        yaw: yaw_units,
        roll: 0,
    };
    let exit = StationExitPoint::new(exit_path, exit_loc, rot);
    let mut st = PlacedTravelStation::synthetic(path, TravelStationKind::ResurrectCheckpoint, exit_loc, rot, vec![exit])
        .expect("synthetic level arrival must be finite");
    st.level = level.to_string();
    st.travel_definition = Some(def.to_string());
    st.can_resurrect = false;
    st
}

fn make_fast_travel(
    level: &str,
    path: &str,
    def: &str,
    exit_path: &str,
    exit_loc: [f32; 3],
    yaw_units: i32,
) -> PlacedTravelStation {
    let rot = Rotator {
        pitch: 0,
        yaw: yaw_units,
        roll: 0,
    };
    let exit = StationExitPoint::new(exit_path, exit_loc, rot);
    let mut st = PlacedTravelStation::synthetic(path, TravelStationKind::FastTravel, exit_loc, rot, vec![exit])
        .expect("synthetic fast travel station must be finite");
    st.level = level.to_string();
    st.travel_definition = Some(def.to_string());
    st
}

fn normalize_deg(raw: f32) -> f32 {
    raw.rem_euclid(360.0)
}

fn assert_approx_vec3(actual: [f32; 3], expected: [f32; 3], label: &str) {
    for i in 0..3 {
        let diff = (actual[i] - expected[i]).abs();
        assert!(
            diff <= 0.05,
            "{label} axis {i}: expected {expected:?}, got {actual:?} (diff {diff})"
        );
    }
}

fn assert_approx_yaw(actual_deg: f32, expected_yaw_units: i32, label: &str) {
    let expected_deg = normalize_deg((expected_yaw_units as f32) * (360.0 / 65536.0));
    let actual = normalize_deg(actual_deg);
    let raw_diff = (actual - expected_deg).abs();
    let wrapped_diff = raw_diff.min(360.0 - raw_diff);
    assert!(
        wrapped_diff <= 0.1,
        "{label}: expected yaw {expected_deg} deg (from {expected_yaw_units}), got {actual} deg (diff {wrapped_diff})"
    );
}

#[test]
fn all_three_first_hour_level_transitions_round_trip_spawn_and_yaw() {
    // Synthetic coordinates representing all 4 first-hour maps (NOT game-derived values).
    let glacial_barge_exit = [1000.0, 200.0, 50.0];
    let glacial_barge_yaw = 8192; // 45 deg
    let glacial_state = FastTravelStationsState::from_stations(vec![make_fast_travel(
        "Glacial_P",
        "TheWorld.PersistentLevel.FastTravelStation_Glacial",
        "GD_FastTravelStations.Glacial.GlacialIgloo",
        "TheWorld.PersistentLevel.Exit_GlacialIgloo",
        [500.0, 100.0, 60.0],
        -16384,
    )])
    .with_map_name("Glacial_P")
    .with_level_travel_arrivals(vec![make_level_arrival(
        "Glacial_P",
        "TheWorld.PersistentLevel.LevelTravelStation_GlacialToWaterfront",
        "GD_LevelTravelStations.Glacial.GlacialToWaterfront",
        "TheWorld.PersistentLevel.Exit_GlacialToWaterfront",
        glacial_barge_exit,
        glacial_barge_yaw,
    )]);

    let shelf_from_glacial_exit = [2000.0, -400.0, 120.0];
    let shelf_from_glacial_yaw = -8192; // 315 deg
    let shelf_to_ice_exit = [2600.0, -3200.0, 80.0];
    let shelf_to_ice_yaw = -24576; // 225 deg
    let shelf_state = FastTravelStationsState::from_stations(vec![make_fast_travel(
        "SouthernShelf_P",
        "TheWorld.PersistentLevel.FastTravelStation_Shelf",
        "GD_FastTravelStations.SouthernShelf.SouthernShelfTown",
        "TheWorld.PersistentLevel.Exit_ShelfFT",
        [2200.0, -1500.0, 200.0],
        -16384,
    )])
    .with_map_name("SouthernShelf_P")
    .with_level_travel_arrivals(vec![
        make_level_arrival(
            "SouthernShelf_P",
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            "GD_LevelTravelStations.SouthernShelf.WaterfrontToGlacial",
            "TheWorld.PersistentLevel.Exit_WaterfrontToGlacial",
            shelf_from_glacial_exit,
            shelf_from_glacial_yaw,
        ),
        make_level_arrival(
            "SouthernShelf_P",
            "TheWorld.PersistentLevel.LevelTravelStation_1",
            "GD_LevelTravelStations.SouthernShelf.WaterfrontToIce",
            "TheWorld.PersistentLevel.Exit_WaterfrontToIce",
            shelf_to_ice_exit,
            shelf_to_ice_yaw,
        ),
    ]);

    let ice_from_shelf_exit = [-3000.0, 4000.0, -40.0];
    let ice_from_shelf_yaw = -2048; // ~348.75 deg
    let ice_to_sanc_exit = [3400.0, 4500.0, 250.0];
    let ice_to_sanc_yaw = 32768; // 180 deg
    let ice_state = FastTravelStationsState::from_stations(vec![make_fast_travel(
        "Ice_P",
        "TheWorld.PersistentLevel.FastTravelStation_Ice",
        "GD_FastTravelStations.Ice.IceEast",
        "TheWorld.PersistentLevel.Exit_IceFT",
        [1200.0, 3800.0, 320.0],
        2048,
    )])
    .with_map_name("Ice_P")
    .with_level_travel_arrivals(vec![
        make_level_arrival(
            "Ice_P",
            "TheWorld.PersistentLevel.LevelTravelStation_IceToWaterfront",
            "GD_LevelTravelStations.Ice.IceToWaterfront",
            "TheWorld.PersistentLevel.Exit_IceToWaterfront",
            ice_from_shelf_exit,
            ice_from_shelf_yaw,
        ),
        make_level_arrival(
            "Ice_P",
            "TheWorld.PersistentLevel.LevelTravelStation_IceToSanctuary",
            "GD_LevelTravelStations.Ice.IceToSanctuary",
            "TheWorld.PersistentLevel.Exit_IceToSanctuary",
            ice_to_sanc_exit,
            ice_to_sanc_yaw,
        ),
    ]);

    let sanc_from_ice_exit = [-900.0, -1800.0, 180.0];
    let sanc_from_ice_yaw = 10240; // ~56.25 deg
    let sanc_state = FastTravelStationsState::from_stations(vec![make_fast_travel(
        "Sanctuary_P",
        "TheWorld.PersistentLevel.FastTravelStation_Sanc",
        "GD_FastTravelStations.Sanctuary.Sanctuary",
        "TheWorld.PersistentLevel.Exit_SanctuaryFT",
        [800.0, 400.0, 300.0],
        16384,
    )])
    .with_map_name("Sanctuary_P")
    .with_level_travel_arrivals(vec![make_level_arrival(
        "Sanctuary_P",
        "TheWorld.PersistentLevel.LevelTravelStation_SanctuaryToIce",
        "GD_LevelTravelStations.Sanctuary.SanctuaryToIce",
        "TheWorld.PersistentLevel.Exit_SanctuaryToIce",
        sanc_from_ice_exit,
        sanc_from_ice_yaw,
    )]);

    // Verify all 6 directed hops (3 round-trips):
    let hops = [
        (
            "Glacial_P -> SouthernShelf_P",
            &shelf_state,
            "SouthernShelf_P",
            "Glacial_P",
            "SouthernShelfFromGlacial",
            shelf_from_glacial_exit,
            shelf_from_glacial_yaw,
        ),
        (
            "SouthernShelf_P -> Glacial_P",
            &glacial_state,
            "Glacial_P",
            "SouthernShelf_P",
            "GlacialFromSouthernShelf",
            glacial_barge_exit,
            glacial_barge_yaw,
        ),
        (
            "SouthernShelf_P -> Ice_P",
            &ice_state,
            "Ice_P",
            "SouthernShelf_P",
            "IceFromSouthernShelf",
            ice_from_shelf_exit,
            ice_from_shelf_yaw,
        ),
        (
            "Ice_P -> SouthernShelf_P",
            &shelf_state,
            "SouthernShelf_P",
            "Ice_P",
            "SouthernShelfFromIce",
            shelf_to_ice_exit,
            shelf_to_ice_yaw,
        ),
        (
            "Ice_P -> Sanctuary_P",
            &sanc_state,
            "Sanctuary_P",
            "Ice_P",
            "SanctuaryFromIce",
            sanc_from_ice_exit,
            sanc_from_ice_yaw,
        ),
        (
            "Sanctuary_P -> Ice_P",
            &ice_state,
            "Ice_P",
            "Sanctuary_P",
            "IceFromSanctuary",
            ice_to_sanc_exit,
            ice_to_sanc_yaw,
        ),
    ];

    for (label, state, target_map, source_map, tag, expected_loc, expected_yaw) in hops {
        let req = ArrivalSpawnRequest::for_portal(
            source_map,
            target_map,
            Some(tag),
            (FALLBACK_LOC, 0.0),
        );
        let pose = state.resolve_arrival_pose(&req);
        assert_eq!(pose.target_map, target_map, "{label}: wrong target map");
        assert_approx_vec3(pose.location, expected_loc, label);
        assert_approx_yaw(pose.yaw_deg, expected_yaw, label);
        assert!(
            matches!(
                pose.source,
                ArrivalSpawnSource::MatchedLevelTravelStation | ArrivalSpawnSource::MatchedExitTag
            ),
            "{label}: expected level-travel match, got {:?}",
            pose.source
        );
    }

    // Check inverse arrival tags across all 3 pairs.
    assert_eq!(
        inverse_arrival_tag("WaterfrontToGlacial", "SouthernShelf_P").as_deref(),
        Some("GlacialFromSouthernShelf")
    );
    assert_eq!(
        inverse_arrival_tag("IceToWaterfront", "Ice_P").as_deref(),
        Some("SouthernShelfFromIce")
    );
    assert_eq!(
        inverse_arrival_tag("SanctuaryToIce", "Sanctuary_P").as_deref(),
        Some("IceFromSanctuary")
    );

    // Ensure built-in early-game portals exist on all 4 maps.
    for (map_stem, _, _) in VERTICAL_SLICE_MAPS {
        let portals = early_game_level_portals_for_map(map_stem);
        assert!(
            !portals.is_empty(),
            "expected built-in level travel portals on {map_stem}"
        );
    }
}

#[test]
fn progressive_fast_travel_discovery_and_sort_order_across_first_hour_hubs() {
    // Stage 1: Player starts in Glacial_P; only Windshear Waste / Claptrap's Place is discovered.
    let s1 = build_vertical_slice_stations("Glacial_P", &["Glacial_P"], &[]);
    assert_eq!(s1.len(), 4);
    assert_eq!(filter_travelable_stations(&s1).len(), 1);
    assert_eq!(s1[0].destination_status(), FastTravelDestinationStatus::CurrentLocation);
    assert_eq!(s1[0].can_travel_to(), Err(FastTravelTravelRefusal::CurrentLocation));
    for locked in &s1[1..] {
        assert_eq!(locked.destination_status(), FastTravelDestinationStatus::Locked);
        assert_eq!(locked.can_travel_to(), Err(FastTravelTravelRefusal::Locked));
    }

    // Stage 2: Player reaches Liar's Berg (SouthernShelf_P).
    let s2 = build_vertical_slice_stations(
        "SouthernShelf_P",
        &["Glacial_P", "SouthernShelf_P"],
        &[],
    );
    assert_eq!(filter_travelable_stations(&s2).len(), 2);
    assert_eq!(s2[0].destination_status(), FastTravelDestinationStatus::Discovered);
    assert_eq!(s2[0].can_travel_to(), Ok(()));
    assert_eq!(s2[1].destination_status(), FastTravelDestinationStatus::CurrentLocation);
    assert_eq!(s2[2].destination_status(), FastTravelDestinationStatus::Locked);
    assert_eq!(s2[3].destination_status(), FastTravelDestinationStatus::Locked);

    // Stage 3: Player reaches Three Horns - Divide (Ice_P).
    let s3 = build_vertical_slice_stations(
        "Ice_P",
        &["Glacial_P", "SouthernShelf_P", "Ice_P"],
        &[],
    );
    assert_eq!(filter_travelable_stations(&s3).len(), 3);
    assert_eq!(s3[2].destination_status(), FastTravelDestinationStatus::CurrentLocation);
    assert_eq!(s3[3].destination_status(), FastTravelDestinationStatus::Locked);

    // Stage 4: Player reaches Sanctuary (Sanctuary_P); all 4 hubs unlocked.
    let s4 = build_vertical_slice_stations(
        "Sanctuary_P",
        &["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"],
        &[],
    );
    assert_eq!(filter_travelable_stations(&s4).len(), 4);
    assert_eq!(s4[3].destination_status(), FastTravelDestinationStatus::CurrentLocation);

    // Verify SWF map blob clip names resolve cleanly for all 4 hubs & aliases.
    assert_eq!(resolve_map_blob_name("Glacial_P", "Claptrap's Place"), "GlacialIgloo");
    assert_eq!(resolve_map_blob_name("SouthernShelf_P", "Liar's Berg"), "SouthernShelfTown");
    assert_eq!(resolve_map_blob_name("Ice_P", "ThreeHornsDivide"), "IceEast");
    assert_eq!(resolve_map_blob_name("Sanctuary_P", "Sanctuary"), "Sanctuary");

    // Verify StoryOrder vs SanctuaryFirst sorting.
    let story = sort_station_indices(&s4, FastTravelSliceSortMode::StoryOrder, true, false);
    assert_eq!(story, vec![0, 1, 2, 3]);
    let sanc_first =
        sort_station_indices(&s4, FastTravelSliceSortMode::SanctuaryFirst, true, false);
    assert_eq!(sanc_first[0], 3, "SanctuaryFirst must place Sanctuary first");
    let alpha = sort_station_indices(&s4, FastTravelSliceSortMode::Alphabetical, true, false);
    assert_eq!(alpha.len(), 4);
    let disc = sort_station_indices(&s4, FastTravelSliceSortMode::DiscoveredFirst, true, false);
    assert_eq!(disc.len(), 4);
}

#[test]
fn echo_map_markers_project_finitely_across_all_four_first_hour_maps() {
    let bounds = ClipBounds {
        x_min: -400.0,
        x_max: 400.0,
        y_min: -300.0,
        y_max: 300.0,
    };
    let map_centres = [
        ("Glacial_P", [2000.0, 1000.0]),
        ("SouthernShelf_P", [4000.0, -2000.0]),
        ("Ice_P", [-1000.0, 3500.0]),
        ("Sanctuary_P", [0.0, 0.0]),
    ];

    for (map_name, centre) in map_centres {
        let markers = vec![
            MapPoiMarker::new(
                "player",
                MapPoiKind::Player,
                "Player",
                [centre[0] as f32, centre[1] as f32, 0.0],
            )
            .with_yaw_deg(90.0),
            MapPoiMarker::new(
                "obj",
                MapPoiKind::MissionWaypoint,
                "Active Objective",
                [(centre[0] + 1280.0) as f32, (centre[1] - 640.0) as f32, 50.0],
            ),
            MapPoiMarker::new(
                "gun_v",
                MapPoiKind::GunVendor,
                "Weapons",
                [(centre[0] - 512.0) as f32, (centre[1] + 256.0) as f32, 10.0],
            ),
            MapPoiMarker::new(
                "med_v",
                MapPoiKind::MedVendor,
                "Dr. Zed",
                [(centre[0] - 256.0) as f32, (centre[1] + 256.0) as f32, 10.0],
            ),
            MapPoiMarker::new(
                "ammo_v",
                MapPoiKind::AmmoVendor,
                "Ammo",
                [(centre[0] - 768.0) as f32, (centre[1] + 256.0) as f32, 10.0],
            ),
            MapPoiMarker::new(
                "car",
                MapPoiKind::CatchARide,
                "Catch-A-Ride",
                [(centre[0] + 640.0) as f32, (centre[1] + 1024.0) as f32, 0.0],
            ),
            MapPoiMarker::new(
                "exit",
                MapPoiKind::LevelTransition,
                "Exit Gate",
                [(centre[0] + 2560.0) as f32, (centre[1] - 1280.0) as f32, 20.0],
            ),
        ];

        for m in &markers {
            let [wx, wy] = m.sanitized_world_xy();
            let mv = movie_point(wx, wy, centre);
            assert!(
                mv[0].is_finite() && mv[1].is_finite(),
                "{map_name} marker {} produced non-finite movie pos {mv:?}",
                m.id
            );
            let round_trip = world_point_from_movie(mv, centre);
            assert!((round_trip[0] - wx).abs() < 1e-4 && (round_trip[1] - wy).abs() < 1e-4);

            let (clamped, _) = clamp_movie_point_to_bounds(mv, Some(bounds));
            assert!(
                clamped[0] >= bounds.x_min
                    && clamped[0] <= bounds.x_max
                    && clamped[1] >= bounds.y_min
                    && clamped[1] <= bounds.y_max,
                "{map_name} marker {} clamped out of bounds: {clamped:?}",
                m.id
            );
            assert!(
                landmark_frame_for_kind(m.kind.kind_key()).is_some() || m.kind == MapPoiKind::Player,
                "{map_name} marker {:?} missing SWF landmark frame",
                m.kind
            );
        }

        let cone = compute_player_facing_cone(
            [0.0, 0.0],
            90.0,
            DEFAULT_FACING_CONE_FOV_DEG,
            DEFAULT_FACING_CONE_RADIUS_PX,
        );
        for pt in cone.arc_points {
            assert!(pt[0].is_finite() && pt[1].is_finite());
        }
    }

    // Verify NaN / Inf / extreme coordinates sanitize safely.
    let s_nan = sanitize_world_xy(f64::NAN, f64::INFINITY);
    assert_eq!(s_nan, [0.0, 0.0]);
    let s_big = sanitize_world_xy(1.0e12, -1.0e12);
    assert_eq!(s_big, [MAX_MAP_WORLD_COORD, -MAX_MAP_WORLD_COORD]);
}

#[test]
#[ignore = "requires local BL2 install"]
fn live_station_teleporter_destinations_present_for_first_hour_maps() {
    let candidates = [
        std::env::var_os("BL2_COOKED").map(std::path::PathBuf::from),
        Some(std::path::PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        )),
        Some(std::path::PathBuf::from(
            r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        )),
    ];
    let Some(cooked) = candidates.into_iter().flatten().find(|p| p.is_dir()) else {
        eprintln!("skipping: no local BL2 CookedPCConsole install found");
        return;
    };
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    for map_name in maps {
        let mut defs = ow_defs::DefStore::open(
            cooked.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .unwrap_or_else(|e| panic!("failed to open DefStore: {e}"));
        let mut space = ow_object::heap::ObjectSpace::new();
        let assets = ow_assets::scene::SceneAssets::new(&cooked);
        let map_pkg = ow_core::PackageName::parse(map_name)
            .unwrap_or_else(|e| panic!("invalid map name {map_name}: {e}"));
        let scene = ow_assets::scene::Scene::load(&mut defs, &mut space, &assets, &map_pkg)
            .unwrap_or_else(|e| panic!("failed to load {map_name}: {e}"));
        let state = FastTravelStationsState::load_from_scene(&scene, &mut defs, &mut space)
            .unwrap_or_else(|e| panic!("failed to load travel stations for {map_name}: {e}"));
        assert!(
            !state.stations().is_empty() || !state.level_travel_arrivals().is_empty(),
            "expected at least one travel station or arrival on {map_name}"
        );
    }
}
