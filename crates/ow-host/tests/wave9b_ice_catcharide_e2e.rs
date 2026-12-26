//! Wave 9B #1 E2E tests for real cooked `Ice_P` / `Ice_Dynamic` Catch-A-Ride terminal and
//! digistruct spawn platform extraction, multi-station lookup, dual-pad clearance, and safe
//! player exit placement.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Synthetic tests use invented values only (`AGENTS.md` rule 9). The real-install test is
//! marked `#[ignore = "requires local BL2 install"]`. Host clearance and exit-offset tunings
//! are `UNVERIFIED` in the running game (`AGENTS.md` rules 4 & 7).

use std::f64::consts::PI;
use std::path::Path;

use ow_assets::movement::{Brush, CollisionWorld};
use ow_host::vehicles::{
    CatchARideSpawnPlatform, CatchARideStation, DEFAULT_STATION_INTERACT_RADIUS_UU, PadObstacle,
    SpawnPadValidationError, VehicleChassisKind, VehicleExitSide, VehicleTurretKind,
    VehicleWorldManager, extract_catcharide_stations_from_cooked_dir,
    extract_catcharide_stations_from_install, extract_catcharide_stations_from_package,
    ue3_yaw_units_to_rad,
};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::testkit::PackageBuilder;

fn synthetic_box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let pts = [
        [lo[0], lo[1], lo[2]],
        [hi[0], lo[1], lo[2]],
        [hi[0], hi[1], lo[2]],
        [lo[0], hi[1], lo[2]],
        [lo[0], lo[1], hi[2]],
        [hi[0], lo[1], hi[2]],
        [hi[0], hi[1], hi[2]],
        [lo[0], hi[1], hi[2]],
    ];
    Brush::from_hull(&pts, &[], source).expect("synthetic box brush")
}

fn vec3_le_bytes(v: [f32; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    for c in v {
        out.extend_from_slice(&c.to_le_bytes());
    }
    out
}

fn rotator_le_bytes(pitch: i32, yaw: i32, roll: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    out.extend_from_slice(&pitch.to_le_bytes());
    out.extend_from_slice(&yaw.to_le_bytes());
    out.extend_from_slice(&roll.to_le_bytes());
    out
}

fn find_local_cooked() -> std::path::PathBuf {
    if let Ok(raw) = std::env::var("BL2_COOKED") {
        let p = std::path::PathBuf::from(raw);
        if p.is_dir() {
            return p;
        }
    }
    for c in [
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"E:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
    ] {
        let p = Path::new(c);
        if p.is_dir() {
            return p.to_path_buf();
        }
    }
    panic!("BL2 CookedPCConsole directory not found");
}

#[test]
fn synthetic_multi_station_registration_and_nearest_lookup() {
    let mut mgr = VehicleWorldManager::for_map_with_cooked_dir("SyntheticMap_P", true, None);
    assert_eq!(mgr.stations.len(), 1, "None cooked_dir should seed stand-in");

    let s1 = CatchARideStation::new(
        [4000.0, 2000.0, 100.0],
        [4300.0, 2200.0, 110.0],
        0.5,
        "SyntheticMap_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    )
    .with_station_id("SynPkg.Terminal_1");

    let s2 = CatchARideStation::new(
        [-8000.0, 5000.0, 200.0],
        [-7700.0, 5300.0, 210.0],
        -1.2,
        "SyntheticMap_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    )
    .with_station_id("SynPkg.Terminal_2");

    assert!(mgr.add_station(s1));
    assert!(mgr.add_station(s2));
    assert_eq!(mgr.stations.len(), 3);

    // Beyond interact radius, nearest_station still resolves the closest terminal.
    let (idx_far, dist_far) = mgr
        .nearest_station([3000.0, 2000.0, 100.0])
        .expect("nearest station");
    assert_eq!(idx_far, 1);
    assert!((dist_far - 1000.0).abs() < 1e-3);
    assert_eq!(mgr.nearest_station_in_range([3000.0, 2000.0, 100.0]), None);

    // Within interact radius of s2.
    assert_eq!(mgr.nearest_station_in_range([-7950.0, 5000.0, 200.0]), Some(2));

    // Vehicle-free hubs never accept stations.
    let mut hub = VehicleWorldManager::for_map_with_cooked_dir("Sanctuary_P", false, None);
    assert!(hub.stations.is_empty());
    assert!(!hub.add_station(CatchARideStation::new(
        [0.0, 0.0, 0.0],
        [500.0, 0.0, 0.0],
        0.0,
        "Sanctuary_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    )));
    assert!(hub.stations.is_empty());
}

#[test]
fn synthetic_non_finite_rejection_and_standin_fallback() {
    let mut bad_pos = CatchARideStation::new(
        [0.0, 0.0, 0.0],
        [300.0, 0.0, 0.0],
        0.0,
        "Syn_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    );
    bad_pos.position[0] = f64::NAN;

    let mut bad_pad = CatchARideStation::new(
        [0.0, 0.0, 0.0],
        [300.0, 0.0, 0.0],
        0.0,
        "Syn_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    );
    bad_pad.spawn_pad[1] = f64::INFINITY;

    let mut bad_yaw = CatchARideStation::new(
        [0.0, 0.0, 0.0],
        [300.0, 0.0, 0.0],
        0.0,
        "Syn_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    );
    bad_yaw.spawn_yaw_rad = f64::NEG_INFINITY;

    let mut bad_rad = CatchARideStation::new(
        [0.0, 0.0, 0.0],
        [300.0, 0.0, 0.0],
        0.0,
        "Syn_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    );
    bad_rad.interact_radius_uu = -5.0;

    // All non-finite stations rejected -> falls back to clean-room stand-in.
    let mut mgr = VehicleWorldManager::for_map_with_stations(
        "Syn_P",
        true,
        vec![bad_pos.clone(), bad_pad.clone(), bad_yaw.clone(), bad_rad.clone()],
    );
    assert_eq!(mgr.stations.len(), 1);
    assert!(mgr.stations[0].has_finite_pose());
    assert!(mgr.stations[0].station_id.is_empty());

    assert!(!mgr.add_station(bad_pos));
    assert!(!mgr.add_station(bad_pad));
    assert!(!mgr.add_station(bad_yaw));
    assert!(!mgr.add_station(bad_rad));
    assert_eq!(mgr.nearest_station([f64::NAN, 0.0, 0.0]), None);
    assert_eq!(mgr.nearest_station_in_range([0.0, f64::INFINITY, 0.0]), None);

    // Non-finite spawn platform entries are stripped by `with_spawn_platforms`.
    let good_plat = CatchARideSpawnPlatform::new("Syn.Plat_Ok", [600.0, 100.0, 20.0], 0.25);
    let bad_plat = CatchARideSpawnPlatform::new("Syn.Plat_Bad", [f64::NAN, 0.0, 0.0], 0.0);
    let st = CatchARideStation::new(
        [100.0, 100.0, 0.0],
        [400.0, 100.0, 0.0],
        0.0,
        "Syn_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    )
    .with_spawn_platforms(vec![bad_plat, good_plat.clone()]);
    assert_eq!(st.platform_count(), 1);
    assert_eq!(st.spawn_pad, good_plat.position);
    assert_eq!(st.spawn_yaw_rad, good_plat.yaw_rad);

    // Missing cooked directory falls back gracefully.
    let missing_dir = Path::new(r"C:\nonexistent_bl2_cooked_dir_wave9b");
    assert!(extract_catcharide_stations_from_cooked_dir(missing_dir, "Ice_P").is_empty());
    let fallback_mgr = VehicleWorldManager::for_map_with_cooked_dir("Ice_P", true, Some(missing_dir));
    assert_eq!(fallback_mgr.stations.len(), 1);
    assert!(fallback_mgr.stations[0].has_finite_pose());
}

#[test]
fn synthetic_dual_pad_clear_spawn_avoids_overlap() {
    let p1 = CatchARideSpawnPlatform::new("Syn.Platform_1", [1000.0, 0.0, 0.0], 0.0);
    let p2 = CatchARideSpawnPlatform::new("Syn.Platform_2", [1000.0, 620.0, 0.0], 0.0);
    let station = CatchARideStation::new(
        [600.0, 310.0, 0.0],
        p1.position,
        p1.yaw_rad,
        "Syn_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    )
    .with_station_id("Syn.Terminal_0")
    .with_spawn_platforms(vec![p1.clone(), p2.clone()]);

    let mut mgr = VehicleWorldManager::for_map_with_stations("Syn_P", true, vec![station]);

    // First deploy claims Platform_1.
    let (v0, plat0) = mgr
        .deploy_vehicle_at_clear_platform(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            5,
            &[],
        )
        .expect("first deploy on Platform_1");
    assert_eq!(v0, 0);
    assert_eq!(plat0.object_path, "Syn.Platform_1");

    // Second deploy automatically shifts to clear Platform_2 instead of overlapping Platform_1.
    let (v1, plat1) = mgr
        .deploy_vehicle_at_clear_platform(
            0,
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::SawbladeLauncher,
            1,
            5,
            &[],
        )
        .expect("second deploy on Platform_2");
    assert_eq!(v1, 1);
    assert_eq!(plat1.object_path, "Syn.Platform_2");

    // With both pads occupied, a third deploy is rejected cleanly as blocked.
    let err = mgr
        .deploy_vehicle_at_clear_platform(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::RocketLauncher,
            0,
            5,
            &[],
        )
        .expect_err("both pads occupied must reject overlapping spawn");
    assert!(matches!(err, SpawnPadValidationError::PadBlockedByVehicle { .. }));

    // An obstacle on Platform_1 alone still lets a fresh deploy pick Platform_2.
    let mut mgr2 = VehicleWorldManager::for_map_with_stations(
        "Syn_P",
        true,
        vec![CatchARideStation::new(
            [600.0, 310.0, 0.0],
            p1.position,
            p1.yaw_rad,
            "Syn_P",
            DEFAULT_STATION_INTERACT_RADIUS_UU,
        )
        .with_spawn_platforms(vec![p1.clone(), p2.clone()])],
    );
    let obs = [PadObstacle::new(p1.position, 48.0)];
    let (_, chosen) = mgr2
        .deploy_vehicle_at_clear_platform(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            5,
            &obs,
        )
        .expect("obstacle on p1 should route to p2");
    assert_eq!(chosen.object_path, "Syn.Platform_2");
}

#[test]
fn synthetic_safe_exit_near_platform_avoids_walls_and_floor() {
    let p1 = CatchARideSpawnPlatform::new("Syn.Platform_1", [0.0, 0.0, 0.0], 0.0);
    let p2 = CatchARideSpawnPlatform::new("Syn.Platform_2", [1000.0, 0.0, 50.0], 0.0);
    let station = CatchARideStation::new(
        [500.0, -300.0, 0.0],
        p1.position,
        p1.yaw_rad,
        "Syn_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    )
    .with_spawn_platforms(vec![p1, p2]);
    let mgr = VehicleWorldManager::for_map_with_stations("Syn_P", true, vec![station]);

    // Block driver-side left (-Y) of Platform_2 with a solid wall; right (+Y) stays clear.
    let left_wall = synthetic_box_brush([700.0, -350.0, -20.0], [1300.0, -90.0, 420.0], 11);
    let world = CollisionWorld::new(vec![left_wall]);

    let exit = mgr
        .safe_exit_near_station_platform(0, 1, Some(&world))
        .expect("safe exit near Platform_2");
    assert_eq!(exit.side, VehicleExitSide::Right);
    assert!(exit.position[1] > 90.0, "must clear chassis +Y: {:?}", exit.position);
    assert!(exit.position[2] >= 50.0, "must not sink below platform floor: {:?}", exit.position);
    assert!(!exit.used_roof_fallback);

    // Enclose Platform_2 on all 4 horizontal sides -> falls back cleanly to RoofFallback.
    let w_l = synthetic_box_brush([700.0, -400.0, -20.0], [1300.0, -90.0, 420.0], 21);
    let w_r = synthetic_box_brush([700.0, 90.0, -20.0], [1300.0, 400.0, 420.0], 22);
    let w_f = synthetic_box_brush([1140.0, -400.0, -20.0], [1500.0, 400.0, 420.0], 23);
    let w_b = synthetic_box_brush([500.0, -400.0, -20.0], [860.0, 400.0, 420.0], 24);
    let enclosed = CollisionWorld::new(vec![w_l, w_r, w_f, w_b]);
    let roof = mgr
        .safe_exit_near_station_platform(0, 1, Some(&enclosed))
        .expect("roof fallback exit");
    assert!(roof.used_roof_fallback);
    assert_eq!(roof.side, VehicleExitSide::RoofFallback);
    assert!(roof.position[2] > 50.0 + f64::from(VehicleChassisKind::LightRunner.half_extents_uu()[2]) * 2.0);
}

#[test]
fn synthetic_package_extraction_links_spawn_platforms_and_skips_bad_entries() {
    let mut b = PackageBuilder::new_empty();
    let willow_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_plat = b.add_import("Core", "Class", willow_pkg, "VehicleSpawnStationPlatform");
    let cls_term = b.add_import("Core", "Class", willow_pkg, "VehicleSpawnStationTerminal");

    let mk_actor = |b: &mut PackageBuilder,
                    loc: [f32; 3],
                    yaw: i32,
                    hidden: bool,
                    extra_platforms: &[i32]|
     -> Vec<u8> {
        let mut pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pay.extend(b.struct_tag("Location", "Vector", &vec3_le_bytes(loc)));
        pay.extend(b.struct_tag("Rotation", "Rotator", &rotator_le_bytes(0, yaw, 0)));
        if hidden {
            pay.extend(b.bool_tag("bHidden", true));
        }
        for &pref in extra_platforms {
            pay.extend(b.object_tag("SpawnPlatforms", pref));
        }
        pay.extend(b.none());
        pay
    };

    // Valid platforms (export indices 1 and 2).
    let p1_pay = mk_actor(&mut b, [1200.0, 500.0, 100.0], 16384, false, &[]);
    let p1_idx = b.add_export(cls_plat, "VehicleSpawnStationPlatform_1", p1_pay);
    let p2_pay = mk_actor(&mut b, [1200.0, 1100.0, 105.0], 16384, false, &[]);
    let p2_idx = b.add_export(cls_plat, "VehicleSpawnStationPlatform_2", p2_pay);

    // Valid terminal referencing both platforms.
    let t0_pay = mk_actor(&mut b, [900.0, 800.0, 80.0], 28576, false, &[p1_idx, p2_idx]);
    let _ = b.add_export(cls_term, "VehicleSpawnStationTerminal_0", t0_pay);

    // Hidden terminal -> must be skipped.
    let t_hidden = mk_actor(&mut b, [900.0, 800.0, 80.0], 0, true, &[p1_idx]);
    let _ = b.add_export(cls_term, "VehicleSpawnStationTerminal_Hidden", t_hidden);

    // Template Default__ terminal -> must be skipped.
    let t_def = mk_actor(&mut b, [900.0, 800.0, 80.0], 0, false, &[p1_idx]);
    let _ = b.add_export(cls_term, "Default__VehicleSpawnStationTerminal", t_def);

    // Non-finite Location terminal -> must be skipped.
    let t_nan = mk_actor(&mut b, [f32::NAN, 800.0, 80.0], 0, false, &[p1_idx]);
    let _ = b.add_export(cls_term, "VehicleSpawnStationTerminal_NaN", t_nan);

    let pkg_bytes = b.build();
    let pkg = Package::from_bytes(
        std::path::PathBuf::from("SynIce_Dynamic.upk"),
        "SynIce_Dynamic".to_string(),
        &pkg_bytes,
    )
    .expect("parse synthetic pkg");
    let stations = extract_catcharide_stations_from_package(&pkg, "SynIce_P");

    assert_eq!(stations.len(), 1, "only the 1 valid terminal should extract: {stations:?}");
    let st = &stations[0];
    assert!(st.station_id.contains("VehicleSpawnStationTerminal_0"));
    assert_eq!(st.platform_count(), 2);
    assert!((st.position[0] - 900.0).abs() < 1e-3);
    assert!((st.terminal_yaw_rad - ue3_yaw_units_to_rad(28576)).abs() < 1e-6);
    assert!((st.spawn_platforms[0].yaw_rad - (PI / 2.0)).abs() < 1e-5);
    assert!((st.spawn_platforms[1].position[1] - 1100.0).abs() < 1e-3);
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_ice_catcharide_extracts_all_cooked_terminals_and_platforms() {
    let cooked = find_local_cooked();
    let stations_from_dir = extract_catcharide_stations_from_cooked_dir(&cooked, "Ice_P");
    let stations_from_install = extract_catcharide_stations_from_install("Ice_P");
    assert_eq!(stations_from_dir.len(), stations_from_install.len());

    // Ice_Dynamic.upk (1 terminal, 2 platforms) + Ice_P.upk (6 terminals, 12 platforms) = 7 / 14.
    assert_eq!(stations_from_dir.len(), 7, "expected 7 cooked Catch-A-Ride terminals in Ice_Dynamic + Ice_P");
    let total_platforms: usize = stations_from_dir.iter().map(CatchARideStation::platform_count).sum();
    assert_eq!(total_platforms, 14, "expected 14 cooked digistruct platforms total");

    for st in &stations_from_dir {
        assert!(st.has_finite_pose(), "non-finite station: {st:?}");
        assert_eq!(st.platform_count(), 2, "each Ice terminal links 2 platforms: {}", st.station_id);
        for p in &st.spawn_platforms {
            assert!(p.has_finite_pose(), "non-finite platform: {p:?}");
        }
    }

    // Locate the verified Ice_Dynamic Terminal_0 -> Platform_1 & Platform_2.
    let dyn_idx = stations_from_dir
        .iter()
        .position(|s| {
            s.station_id.contains("Ice_Dynamic")
                && s.station_id.contains("VehicleSpawnStationTerminal_0")
        })
        .expect("Ice_Dynamic Terminal_0 must be extracted");
    let dyn_st = &stations_from_dir[dyn_idx];
    assert!((dyn_st.position[0] - (-39941.7)).abs() < 1.0, "term x={}", dyn_st.position[0]);
    assert!((dyn_st.position[1] - 38800.3).abs() < 1.0, "term y={}", dyn_st.position[1]);
    assert!((dyn_st.position[2] - 426.6).abs() < 1.0, "term z={}", dyn_st.position[2]);
    assert!(
        (dyn_st.terminal_yaw_rad - ue3_yaw_units_to_rad(28576)).abs() < 1e-4,
        "term yaw={}",
        dyn_st.terminal_yaw_rad
    );

    let plat2 = dyn_st
        .spawn_platforms
        .iter()
        .find(|p| p.object_path.contains("VehicleSpawnStationPlatform_2"))
        .expect("Platform_2 must be linked to Terminal_0");
    assert!((plat2.position[0] - (-40373.4)).abs() < 1.0, "plat2 x={}", plat2.position[0]);
    assert!((plat2.position[1] - 39514.7).abs() < 1.0, "plat2 y={}", plat2.position[1]);
    assert!((plat2.position[2] - 463.7).abs() < 1.0, "plat2 z={}", plat2.position[2]);

    // Multi-station lookup, dual-pad non-overlapping deploy, and safe exit near Platform_2.
    let mut mgr = VehicleWorldManager::for_map_with_cooked_dir("Ice_P", true, Some(&cooked));
    assert_eq!(mgr.stations.len(), 7);
    let (nearest_idx, nearest_dist) = mgr
        .nearest_station([-39940.0, 38800.0, 426.6])
        .expect("nearest station near Terminal_0");
    assert_eq!(nearest_idx, dyn_idx);
    assert!(nearest_dist < 5.0);

    let (_, d0) = mgr
        .deploy_vehicle_at_clear_platform(
            dyn_idx,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            8,
            &[],
        )
        .expect("first deploy at Terminal_0");
    let (_, d1) = mgr
        .deploy_vehicle_at_clear_platform(
            dyn_idx,
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::SawbladeLauncher,
            1,
            8,
            &[],
        )
        .expect("second deploy at Terminal_0 uses clear secondary platform");
    assert_ne!(d0.object_path, d1.object_path, "dual-pad deploy must not overlap same pad");

    let exit_p2 = mgr
        .safe_exit_near_station_platform(dyn_idx, 1, None)
        .expect("safe exit near Platform_2");
    assert!(exit_p2.position.iter().all(|c| c.is_finite()));
    let dx = exit_p2.position[0] - plat2.position[0];
    let dy = exit_p2.position[1] - plat2.position[1];
    let planar = ow_core::num::sqrt_f64(dx * dx + dy * dy);
    assert!(planar > 80.0 && planar < 300.0, "safe exit offset planar={planar}");
    println!(
        "PASS: Ice_P+Ice_Dynamic extracted {} terminals / {} platforms; Terminal_0={:?} -> Platform_2={:?}, safe_exit={:?}",
        mgr.stations.len(),
        total_platforms,
        dyn_st.position,
        plat2.position,
        exit_p2.position
    );
}
