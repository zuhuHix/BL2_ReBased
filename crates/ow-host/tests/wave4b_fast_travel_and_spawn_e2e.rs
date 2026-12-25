//! Wave 4B end-to-end verification tests for live-playtest Bugs #1, #2c, #4b, and #4d:
//! - Bug #1: `bHidden = True` / `FastTravelMachine_Hidden` Fast Travel stations are excluded from
//!   draw batches, collision brushes, hologram markers, aim ray targeting, beacon hints,
//!   `primary_fast_travel`, and proximity discovery, while their `exit_points` remain queryable
//!   for New Game arrival and respawn resolution.
//! - Bug #4d: `Glacial_P` `initial_spawn_exit_point` / `initial_arrival_exit_point` prefers
//!   `GD_FastTravelStations.Zone1.Glacial` (`FastTravelStation_2`) over `GlacialIgloo`
//!   (`FastTravelStation_0`).
//! - Real-install `#[ignore = "requires local BL2 install"]` test verifying cooked `Glacial_P.upk`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium).

use std::path::PathBuf;

use ow_assets::scene::{Scene, SceneAssets};
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::draw::DrawPlan;
use ow_host::fast_travel_station::{
    FastTravelNetworkState, FastTravelStationsState, PlacedTravelStation, StationExitPoint,
    TravelStationKind, build_hologram_mesh,
};
use ow_object::heap::ObjectSpace;

fn empty_draw_plan() -> DrawPlan {
    DrawPlan::build(&Scene::empty("Synthetic", SceneAssets::new(PathBuf::new())))
}

fn make_station(
    level: &str,
    path: &str,
    def: &str,
    loc: [f32; 3],
    exit_path: &str,
    exit_loc: [f32; 3],
    exit_yaw_ru: i32,
) -> PlacedTravelStation {
    let exit_rot = Rotator::new(0, exit_yaw_ru, 0);
    let mut st = PlacedTravelStation::synthetic(
        path,
        TravelStationKind::FastTravel,
        loc,
        Rotator::default(),
        vec![StationExitPoint::new(exit_path, exit_loc, exit_rot)],
    )
    .expect("synthetic station must be finite");
    st.level = level.to_string();
    st.travel_definition = Some(def.to_string());
    st
}

#[test]
fn hidden_fast_travel_station_is_excluded_from_visuals_physics_aim_beacons_and_discovery_but_keeps_exits() {
    let station_loc = [1000.0, 2000.0, 500.0];
    let exit_loc = [950.0, 1950.0, 520.0];
    let hidden_path = "TheWorld.PersistentLevel.FastTravelStation_HiddenAnchor";
    let hidden = make_station(
        "Synthetic",
        hidden_path,
        "GD_FastTravelStations.Synthetic.HiddenEntry",
        station_loc,
        "TheWorld.PersistentLevel.StationTeleporterExitPoint_0",
        exit_loc,
        16384,
    );

    let mut state = FastTravelStationsState::from_stations(vec![hidden])
        .with_mesh_and_textures(build_hologram_mesh(), vec![0], DetMap::new())
        .with_hidden_station(hidden_path);

    assert_eq!(state.stations().len(), 1);
    assert!(state.is_station_hidden(&state.stations()[0]));
    assert!(
        state.primary_fast_travel().is_none(),
        "hidden FastTravelStation must not be returned by primary_fast_travel()"
    );

    // 0 draw batches.
    let mut plan = empty_draw_plan();
    state.append_to_draw_plan(&mut plan);
    assert!(
        plan.batches.is_empty(),
        "hidden station must emit 0 draw batches, got {}",
        plan.batches.len()
    );

    // 0 collision brushes.
    let brushes = state.collision_brushes(1);
    assert!(
        brushes.is_empty(),
        "hidden station must emit 0 collision brushes, got {}",
        brushes.len()
    );

    // 0 hologram markers.
    let markers = state.hologram_markers(1.0);
    assert!(
        markers.is_empty(),
        "hidden station must emit 0 hologram markers, got {}",
        markers.len()
    );

    // None from aimed_station even when standing right in front of it looking straight at it.
    let eye = [station_loc[0] - 120.0, station_loc[1], station_loc[2] + 64.0];
    let forward = [1.0, 0.0, 0.0];
    assert!(
        state.aimed_station(eye, forward).is_none(),
        "hidden station must never be aim-targetable"
    );

    // 0 beacon visual hints.
    let beacons = state.beacon_visual_hints(station_loc, 1.0, false);
    assert!(
        beacons.is_empty(),
        "hidden station must emit 0 beacon visual hints, got {}",
        beacons.len()
    );

    // 0 proximity discovery (both standalone and into network).
    let discovered = state.discover_nearby_stations(station_loc, 1000.0);
    assert!(
        discovered.is_empty(),
        "hidden station must not trigger proximity discovery, got {discovered:?}"
    );
    let mut network = FastTravelNetworkState::new_vertical_slice();
    let discovered_net =
        state.discover_nearby_stations_into_network(station_loc, 1000.0, &mut network);
    assert!(
        discovered_net.is_empty(),
        "hidden station must not unlock network nodes via proximity discovery"
    );

    // Exit points remain queryable for initial arrival / respawn!
    let (resolved_loc, resolved_yaw) = state
        .initial_spawn_exit_point()
        .expect("hidden arrival station exit_points must remain queryable");
    assert_eq!(resolved_loc, exit_loc);
    assert!((resolved_yaw - 90.0).abs() < 0.1);
}

#[test]
fn glacial_initial_spawn_exit_point_prefers_zone1_glacial_over_glacial_igloo() {
    let igloo_loc = [100.0, 200.0, 300.0];
    let igloo_exit = [120.0, 220.0, 310.0];
    let snowfield_loc = [5000.0, 6000.0, 700.0];
    let snowfield_exit = [4980.0, 5980.0, 710.0];

    // FastTravelStation_0 sorts lexicographically before FastTravelStation_2.
    let igloo = make_station(
        "Glacial_P",
        "TheWorld.PersistentLevel.FastTravelStation_0",
        "GD_FastTravelStations.Zone1.GlacialIgloo",
        igloo_loc,
        "TheWorld.PersistentLevel.StationTeleporterExitPoint_0",
        igloo_exit,
        0,
    );
    let snowfield = make_station(
        "Glacial_P",
        "TheWorld.PersistentLevel.FastTravelStation_2",
        "GD_FastTravelStations.Zone1.Glacial",
        snowfield_loc,
        "TheWorld.PersistentLevel.StationTeleporterExitPoint_12",
        snowfield_exit,
        -32576,
    );

    let state = FastTravelStationsState::from_stations(vec![igloo, snowfield])
        .with_map_name("Glacial_P")
        .with_mesh_and_textures(build_hologram_mesh(), vec![0], DetMap::new())
        .with_hidden_station("TheWorld.PersistentLevel.FastTravelStation_2");

    // Visible primary_fast_travel must be FastTravelStation_0 (GlacialIgloo), NOT hidden _2!
    let primary = state
        .primary_fast_travel()
        .expect("GlacialIgloo visible station must be primary_fast_travel");
    assert_eq!(primary.path, "TheWorld.PersistentLevel.FastTravelStation_0");

    // initial_spawn_exit_point and initial_arrival_exit_point("Glacial_P") must prefer Zone1.Glacial (_2)!
    let (spawn_loc, _spawn_yaw) = state
        .initial_spawn_exit_point()
        .expect("Glacial_P initial_spawn_exit_point must resolve");
    assert_eq!(
        spawn_loc, snowfield_exit,
        "Glacial_P initial_spawn_exit_point must prefer Zone1.Glacial over GlacialIgloo"
    );

    let (arr_loc, _arr_yaw) = state
        .initial_arrival_exit_point("Glacial_P")
        .expect("Glacial_P initial_arrival_exit_point must resolve");
    assert_eq!(arr_loc, snowfield_exit);

    // Visuals/collision/holograms/beacons must include ONLY visible FastTravelStation_0!
    let markers = state.hologram_markers(0.5);
    assert!(!markers.is_empty());
    assert!(
        markers
            .iter()
            .all(|m| m.station_path == "TheWorld.PersistentLevel.FastTravelStation_0"),
        "only visible GlacialIgloo station may emit hologram markers"
    );
    let beacons = state.beacon_visual_hints(snowfield_loc, 0.5, false);
    assert_eq!(beacons.len(), 1);
    assert_eq!(
        beacons[0].station_path,
        "TheWorld.PersistentLevel.FastTravelStation_0"
    );
}

fn locate_local_bl2_cooked_dir() -> Option<PathBuf> {
    let root = std::env::var_os("OPENWILLOW_BL2")
        .or_else(|| std::env::var_os("OW_BL2_ROOT"))
        .or_else(|| std::env::var_os("BL2_ROOT"))
        .or_else(|| std::env::var_os("BORDERLANDS2_DIR"))
        .map(PathBuf::from)
        .or_else(|| {
            let mut candidates: Vec<PathBuf> = [
                r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
                r"D:\SteamLibrary\steamapps\common\Borderlands 2",
                r"E:\SteamLibrary\steamapps\common\Borderlands 2",
                "/mnt/c/Program Files (x86)/Steam/steamapps/common/Borderlands 2",
            ]
            .iter()
            .map(PathBuf::from)
            .collect();
            if let Some(home) = std::env::var_os("HOME") {
                candidates.push(
                    PathBuf::from(home)
                        .join(".local/share/Steam/steamapps/common/Borderlands 2"),
                );
            }
            candidates.into_iter().find(|p| p.is_dir())
        })?;
    let cooked = root.join("WillowGame").join("CookedPCConsole");
    if cooked.is_dir() {
        Some(cooked)
    } else if root.join("Glacial_P.upk").is_file() {
        Some(root)
    } else {
        None
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_glacial_p_hides_fast_travel_station_2_and_keeps_igloo_visible() {
    let cooked = locate_local_bl2_cooked_dir()
        .expect("local Borderlands 2 CookedPCConsole directory must be present");

    let loaded =
        ow_assets::movement::sanctuary::load(&cooked, "Glacial_P").expect("load Glacial_P scene");
    let mut defs = loaded.defs;
    let mut space = ObjectSpace::new();
    let state = FastTravelStationsState::load_from_scene_with_cache_dir(
        &loaded.scene,
        &mut defs,
        &mut space,
        None,
    )
    .expect("FastTravelStationsState must load from Glacial_P");

    let ft2 = state
        .stations()
        .iter()
        .find(|s| s.path.ends_with(".FastTravelStation_2"))
        .expect("Glacial_P.upk must contain FastTravelStation_2");
    assert!(
        state.is_station_hidden(ft2),
        "FastTravelStation_2 (bHidden=True / FastTravelMachine_Hidden) must be hidden"
    );
    assert!(
        !ft2.exit_points.is_empty(),
        "FastTravelStation_2 must retain its StationTeleporterExitPoints for arrival spawn"
    );
    let ep0 = &ft2.exit_points[0];
    assert!(
        (ep0.location[0] - 44189.0).abs() < 200.0
            && (ep0.location[1] - 31179.0).abs() < 200.0
            && (ep0.location[2] - 7761.0).abs() < 200.0,
        "FastTravelStation_2 exit 0 expected near opening snowfield, got {:?}",
        ep0.location
    );

    let ft0 = state
        .stations()
        .iter()
        .find(|s| s.path.ends_with(".FastTravelStation_0"))
        .expect("Glacial_P.upk must contain FastTravelStation_0 (GlacialIgloo)");
    assert!(
        !state.is_station_hidden(ft0),
        "FastTravelStation_0 (GlacialIgloo) must remain visible"
    );

    // primary_fast_travel returns visible FastTravelStation_0, while initial_spawn_exit_point
    // prefers opening snowfield FastTravelStation_2!
    let primary = state
        .primary_fast_travel()
        .expect("visible primary FastTravelStation must exist on Glacial_P");
    assert_eq!(primary.path, ft0.path);

    let (init_loc, _) = state
        .initial_spawn_exit_point()
        .expect("Glacial_P initial_spawn_exit_point must resolve");
    assert_eq!(
        init_loc, ep0.location,
        "Glacial_P initial_spawn_exit_point must pick FastTravelStation_2 exit 0, not GlacialIgloo"
    );

    // Hologram markers, beacons, aim, draw plan, and collision brushes must exclude FastTravelStation_2!
    let markers = state.hologram_markers(0.0);
    assert!(
        markers.iter().all(|m| m.station_path != ft2.path),
        "FastTravelStation_2 must not emit hologram markers"
    );
    assert!(
        markers.iter().any(|m| m.station_path == ft0.path),
        "FastTravelStation_0 (GlacialIgloo) must still emit hologram markers"
    );

    let beacons = state.beacon_visual_hints(ft2.location, 0.0, false);
    assert!(
        beacons.iter().all(|b| b.station_path != ft2.path),
        "FastTravelStation_2 must not emit beacon hints"
    );

    let aim_eye = [
        ft2.location[0] - 120.0,
        ft2.location[1],
        ft2.location[2] + 64.0,
    ];
    assert!(
        state.aimed_station(aim_eye, [1.0, 0.0, 0.0]).is_none(),
        "FastTravelStation_2 must not be aim-targetable"
    );

    let mut plan = empty_draw_plan();
    state.append_to_draw_plan(&mut plan);
    for batch in &plan.batches {
        if let Some((bmin, bmax)) = batch.bounds {
            let cx = 0.5 * (bmin[0] + bmax[0]);
            let cy = 0.5 * (bmin[1] + bmax[1]);
            let dx = cx - ft2.location[0];
            let dy = cy - ft2.location[1];
            assert!(
                dx * dx + dy * dy > 1_000_000.0,
                "draw plan must not emit any batch near hidden FastTravelStation_2 (got center [{cx}, {cy}])"
            );
        }
    }

    let brushes = state.collision_brushes(1);
    for brush in &brushes {
        let cx = 0.5 * (brush.lo[0] + brush.hi[0]) as f32;
        let cy = 0.5 * (brush.lo[1] + brush.hi[1]) as f32;
        let dx = cx - ft2.location[0];
        let dy = cy - ft2.location[1];
        assert!(
            dx * dx + dy * dy > 1_000_000.0,
            "collision_brushes must not emit any brush near hidden FastTravelStation_2"
        );
    }
}
