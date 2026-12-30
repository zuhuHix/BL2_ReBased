//! Wave 37 First-Hour 4-Map Dynamic Doors, Elevators & Companion/NPC Nav Hardening E2E Suite
//! (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini Helium).
//! - Pure-CPU synthetic CI tests run by default (zero `wgpu`, zero raw trig, zero local BL2 install
//!   required; invented values per `AGENTS.md` Rule 9).
//! - One `#[ignore = "requires local BL2 install"]` 4-map real-install audit verifies cooked doors
//!   and navmeshes load cleanly with finite bounds and prints compact per-map counts (`AGENTS.md`
//!   Rule 1; zero game payloads stored in the repository).
//! - All host anti-pinch, clearance, oscillation-recovery, step/drop, and audio-phase tunings remain
//!   **UNVERIFIED** against running `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::path::{Path, PathBuf};

use ow_assets::movement::Shape;
use ow_assets::navmesh::{NONE, NavMesh, PLACED_ACTOR_PREFIX, TRAILING_BYTES, read_navmesh};
use ow_assets::scene::ExportKey;
use ow_core::units::Rotator;
use ow_host::doors::{
    COLLISION_OPEN_THRESHOLD, Door, DoorAudioCue, DoorAudioPhase, DoorAudioPhaseTracker,
    DoorEdgeAudioEvent, DoorInteractivityClass, DoorLockState, DoorPassageHoldGuard,
    DoorPassageKind, DoorPassageOccupant, DoorPhase, DoorToggleOutcome, DoorsState,
    FLYNT_ELEVATOR_DURATION_SEC, FLYNT_ELEVATOR_TRAVEL_UU, LockedBounce, MAX_DOOR_STEP_DT_SEC,
    MAX_PENDING_EDGE_AUDIO_EVENTS, classify_door_passage_kind, transform_aabb,
};
use ow_host::frame::Affine;
use ow_host::nav::{
    AStarConfig, AiMoveNodeGraph, CompanionStuckStage, CompanionUnstuckAction,
    CompanionUnstuckConfig, CompanionUnstuckWatchdog, MAX_NAV_DROP_DOWN_UU,
    MAX_NAV_DROP_DOWN_WHEEL_UU, MAX_NAV_STEP_UP_UU, NavAgentKind, NavError, NavMap,
    NavStuckDetector, NavTraversalLimits, PathSteeringConfig, PatrolCursor, StuckRecoveryAction,
    StuckRecoveryConfig, WallClearanceHint, find_path_astar, smooth_nav_path_waypoints,
    steer_along_path, step_terrain_z_guarded,
};
use ow_package::package::Package;
use ow_package::testkit::PackageBuilder;

const BL2_INSTALL_ENV_VARS: &[&str] = &[
    "OW_COOKED_DIR",
    "BL2_COOKED",
    "OW_BL2_ROOT",
    "OPENWILLOW_BL2",
    "BL2_ROOT",
    "OW_GAME_DIR",
    "BL2_GAME_DIR",
];

const COOKED_SUBPATHS: &[&str] = &[
    "WillowGame/CookedPCConsole",
    "steamassets/willowgame/cookedpcconsole",
];

fn synth_key(export: i32) -> ExportKey {
    ExportKey { level: 0, export }
}

fn player_cylinder() -> Shape {
    Shape::Cylinder {
        radius: 34.0,
        half_height: 82.0,
    }
}

fn discover_cooked_dir() -> Option<PathBuf> {
    for var in BL2_INSTALL_ENV_VARS {
        if let Some(val) = std::env::var_os(var) {
            if val.is_empty() {
                continue;
            }
            let p = PathBuf::from(val);
            if p.join("Glacial_P.upk").is_file() || p.join("glacial_p.upk").is_file() {
                return Some(p);
            }
            for sub in COOKED_SUBPATHS {
                let joined = p.join(sub);
                if joined.join("Glacial_P.upk").is_file()
                    || joined.join("glacial_p.upk").is_file()
                {
                    return Some(joined);
                }
            }
        }
    }
    let fallbacks = [
        "C:/Program Files (x86)/Steam/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole",
        "D:/SteamLibrary/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole",
        "E:/SteamLibrary/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole",
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole",
    ];
    for fb in fallbacks {
        let p = Path::new(fb);
        if p.join("Glacial_P.upk").is_file() || p.join("glacial_p.upk").is_file() {
            return Some(p.to_path_buf());
        }
    }
    None
}

fn build_single_cell_navmesh(vertices: Vec<[f32; 3]>, tri: [u16; 3], radius: f32) -> Option<NavMesh> {
    let mut tail = Vec::new();
    let push_i32 = |buf: &mut Vec<u8>, v: i32| buf.extend_from_slice(&v.to_le_bytes());
    let push_f32 = |buf: &mut Vec<u8>, v: f32| buf.extend_from_slice(&v.to_le_bytes());
    let push_u16 = |buf: &mut Vec<u8>, v: u16| buf.extend_from_slice(&v.to_le_bytes());

    push_i32(&mut tail, vertices.len() as i32);
    for v in &vertices {
        for &c in v {
            push_f32(&mut tail, c);
        }
    }
    push_i32(&mut tail, 1); // 1 poly
    for &x in &tri {
        push_u16(&mut tail, x);
    }
    for _ in 0..3 {
        push_u16(&mut tail, NONE);
    }
    push_u16(&mut tail, NONE); // poly_data_idx
    push_i32(&mut tail, 0); // poly_data count
    push_i32(&mut tail, 1); // path_sizes count
    push_f32(&mut tail, radius);
    push_f32(&mut tail, 220.0);
    tail.extend_from_slice(&[0; 8]);
    push_i32(&mut tail, 0); // start_index

    push_i32(&mut tail, 1); // x_cells
    push_i32(&mut tail, 1); // y_cells
    for c in [-500.0f32, -500.0, 0.0] {
        push_f32(&mut tail, c);
    }
    for c in [2000.0f32, 2000.0, 0.0] {
        push_f32(&mut tail, c);
    }
    push_i32(&mut tail, 1); // cell_indices count
    push_i32(&mut tail, 0); // cell slot 0
    push_i32(&mut tail, 1); // cells count
    push_i32(&mut tail, 1); // cell[0] poly count
    push_u16(&mut tail, 0); // poly 0
    push_i32(&mut tail, 0); // obstacles count
    tail.extend_from_slice(&[0u8; TRAILING_BYTES]);

    let mut pb = PackageBuilder::new_empty();
    pb.names(["None"]);
    let mut payload = vec![0u8; PLACED_ACTOR_PREFIX];
    payload.extend(pb.none());
    payload.extend(tail);
    let cls = pb.add_import("Core", "Class", 0, "GBXNavMesh");
    pb.add_export(cls, "GBXNavMesh_0", payload);
    let pkg = Package::from_decoded(Default::default(), "w37_nav".into(), pb.build()).ok()?;
    read_navmesh(&pkg, 1).ok()
}

#[test]
fn first_hour_chokepoint_doors_and_elevators_transition_cleanly() {
    let claptrap_front = Door::synthetic_sliding(
        synth_key(101),
        "Glacial_Dynamic.TheWorld:PersistentLevel.InterpActor_ClaptrapGate",
        [100.0, 0.0, 0.0],
        [0.0, 0.0, 140.0],
        0.6,
        DoorLockState::LockedByStory {
            reason: "Flip Breaker".into(),
        },
        Some("glacial_claptrap_gate".into()),
        Some(101),
    );
    let claptrap_back = Door::synthetic_sliding(
        synth_key(102),
        "Glacial_Dynamic.TheWorld:PersistentLevel.InterpActor_ClaptrapBackExit",
        [300.0, 0.0, 0.0],
        [0.0, 0.0, 140.0],
        0.6,
        DoorLockState::LockedByStory {
            reason: "Escort Claptrap".into(),
        },
        Some("glacial_back_exit".into()),
        Some(102),
    );
    let kd_gate = Door::synthetic_sliding(
        synth_key(103),
        "Glacial_Dynamic.TheWorld:PersistentLevel.InterpActor_KnuckleDraggerGate",
        [600.0, 0.0, 0.0],
        [0.0, 0.0, 180.0],
        0.8,
        DoorLockState::LockedByStory {
            reason: "Defeat Knuckle Dragger".into(),
        },
        Some("glacial_kd_gate".into()),
        Some(103),
    );
    let liars_berg = Door::synthetic_sliding(
        synth_key(201),
        "SouthernShelf_Dynamic.TheWorld:PersistentLevel.InterpActor_LiarsBergGate",
        [1200.0, 0.0, 0.0],
        [0.0, 0.0, 160.0],
        0.8,
        DoorLockState::PoweredBarrier {
            fuse_box_id: "liars_fuse".into(),
            active: true,
        },
        Some("liars_berg_gate".into()),
        Some(201),
    );
    let boom_gate = Door::synthetic_sliding(
        synth_key(202),
        "SouthernShelf_Dynamic.TheWorld:PersistentLevel.InterpActor_BoomBewmGate",
        [1800.0, 0.0, 0.0],
        [0.0, 0.0, 180.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Breach Gate".into(),
        },
        Some("boom_bewm_gate".into()),
        Some(202),
    );
    let flynt_lift = Door::synthetic_elevator(
        synth_key(203),
        "SouthernShelf_Dynamic.TheWorld:PersistentLevel.WillowElevator_1",
        [2400.0, 0.0, 100.0],
        [120.0, 120.0],
        12.0,
        FLYNT_ELEVATOR_TRAVEL_UU,
        FLYNT_ELEVATOR_DURATION_SEC,
        Some("flynt_elevator".into()),
        Some(203),
    );
    let ice_car_gate = Door::synthetic_sliding(
        synth_key(301),
        "Ice_Dynamic.TheWorld:PersistentLevel.InterpActor_CatchARideGate",
        [3000.0, 0.0, 0.0],
        [0.0, 0.0, 160.0],
        0.8,
        DoorLockState::Unlocked,
        Some("ice_car_gate".into()),
        Some(301),
    );
    let ice_sanctuary_gate = Door::synthetic_sliding(
        synth_key(302),
        "Ice_Dynamic.TheWorld:PersistentLevel.InterpActor_SanctuaryGate",
        [3600.0, 0.0, 0.0],
        [0.0, 0.0, 220.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Ring Buzzer".into(),
        },
        Some("ice_sanctuary_gate".into()),
        Some(302),
    );
    let sanctuary_hub_door = Door::synthetic_sliding(
        synth_key(401),
        "Sanctuary_Dynamic.TheWorld:PersistentLevel.InterpActor_HubDoor",
        [4200.0, 0.0, 0.0],
        [120.0, 0.0, 0.0],
        0.7,
        DoorLockState::Unlocked,
        Some("sanctuary_hub_door".into()),
        Some(401),
    );

    let mut doors = DoorsState::from_doors(vec![
        claptrap_front,
        claptrap_back,
        kd_gate,
        liars_berg,
        boom_gate,
        flynt_lift,
        ice_car_gate,
        ice_sanctuary_gate,
        sanctuary_hub_door,
    ]);

    assert_eq!(doors.door_interactivity_class(5), Some(DoorInteractivityClass::Elevator));
    assert_eq!(classify_door_passage_kind(&doors.doors()[0]), DoorPassageKind::ClaptrapShackDoor);
    assert_eq!(classify_door_passage_kind(&doors.doors()[3]), DoorPassageKind::LiarsBergGate);
    assert_eq!(classify_door_passage_kind(&doors.doors()[7]), DoorPassageKind::SanctuaryMainGate);

    // Locked gates reject opening until unlocked/fuse-box disabled.
    assert!(doors.set_open_by_tag("glacial_claptrap_gate", true).is_empty());
    assert!(doors.set_open_by_tag("liars_berg_gate", true).is_empty());
    assert_eq!(doors.disable_barrier_by_fuse_box("liars_fuse"), 1);
    for tag in [
        "glacial_claptrap_gate",
        "glacial_back_exit",
        "glacial_kd_gate",
        "boom_bewm_gate",
        "ice_sanctuary_gate",
    ] {
        assert_eq!(doors.unlock_by_tag(tag), 1, "unlock {tag}");
    }

    // Triggering open twice is idempotent and emits exactly one open edge per door.
    let mut open_cues = 0usize;
    for tag in [
        "glacial_claptrap_gate",
        "glacial_back_exit",
        "glacial_kd_gate",
        "liars_berg_gate",
        "boom_bewm_gate",
        "flynt_elevator",
        "ice_car_gate",
        "ice_sanctuary_gate",
        "sanctuary_hub_door",
    ] {
        open_cues += doors.set_open_by_tag(tag, true).len();
        assert!(doors.set_open_by_tag(tag, true).is_empty(), "spam open {tag}");
    }
    assert_eq!(open_cues, 9);
    let edges = doors.drain_edge_audio_events();
    assert_eq!(edges.len(), 9);
    assert_eq!(
        edges
            .iter()
            .filter(|(_, e)| *e == DoorEdgeAudioEvent::ElevatorStart)
            .count(),
        1
    );

    let shape = player_cylinder();
    let far = [99_999.0, 99_999.0, 0.0];
    let mut arrived = 0usize;
    for _ in 0..20 {
        let _ = doors.step_with_rider_carry(MAX_DOOR_STEP_DT_SEC, far, &shape);
        arrived += doors
            .drain_edge_audio_events()
            .into_iter()
            .filter(|(_, e)| *e == DoorEdgeAudioEvent::ElevatorArrive)
            .count();
    }
    assert_eq!(arrived, 1);

    for (idx, d) in doors.doors().iter().enumerate() {
        assert_eq!(d.phase, DoorPhase::Open, "door {idx} open");
        assert!((d.progress - 1.0).abs() <= 1e-5, "door {idx} progress");
        let is_elev = doors.door_interactivity_class(idx) == Some(DoorInteractivityClass::Elevator);
        if is_elev {
            assert!(d.collision_enabled, "elevator deck must stay solid");
        } else {
            assert!(!d.collision_enabled, "open door {idx} clears collision");
        }
    }

    // Repeated close triggers emit exactly one close event per door.
    let mut close_cues = 0usize;
    for tag in [
        "glacial_claptrap_gate",
        "glacial_back_exit",
        "glacial_kd_gate",
        "liars_berg_gate",
        "boom_bewm_gate",
        "flynt_elevator",
        "ice_car_gate",
        "ice_sanctuary_gate",
        "sanctuary_hub_door",
    ] {
        close_cues += doors.set_open_by_tag(tag, false).len();
        assert!(doors.set_open_by_tag(tag, false).is_empty(), "spam close {tag}");
    }
    assert_eq!(close_cues, 9);
    let _ = doors.drain_edge_audio_events();

    for _ in 0..20 {
        let _ = doors.step_with_rider_carry(MAX_DOOR_STEP_DT_SEC, far, &shape);
    }
    for (idx, d) in doors.doors().iter().enumerate() {
        assert_eq!(d.phase, DoorPhase::Closed, "door {idx} closed");
        assert!(d.progress.abs() <= 1e-5, "door {idx} progress reset");
        assert!(d.collision_enabled, "door {idx} restores collision");
    }
}

#[test]
fn doors_anti_pinch_reverses_closing_panel_for_player_and_companion() {
    let key = synth_key(501);
    let door = Door::synthetic_sliding(
        key,
        "Glacial_Dynamic.TheWorld:PersistentLevel.InterpActor_ClaptrapDoor",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 160.0],
        0.8,
        DoorLockState::Unlocked,
        Some("claptrap_door".into()),
        Some(501),
    );
    let mut guards = vec![DoorPassageHoldGuard::for_door(&door)];
    let mut doors = DoorsState::from_doors(vec![door]);
    let shape = player_cylinder();

    // Open door completely first.
    assert_eq!(doors.set_open_index(0, true), Some(DoorAudioCue::Open));
    for _ in 0..10 {
        let _ = doors.step(0.15, [500.0, 500.0, 0.0], &shape);
    }
    assert_eq!(doors.doors()[0].phase, DoorPhase::Open);
    let _ = doors.drain_edge_audio_events();

    // Start closing while Claptrap stands inside the doorway footprint.
    assert_eq!(doors.set_open_index(0, false), Some(DoorAudioCue::Close));
    let claptrap_inside = [DoorPassageOccupant::claptrap(7, [0.0, 0.0, 50.0])];
    let _ = doors.step_with_passage_guards(
        0.05,
        [500.0, 500.0, 0.0],
        &shape,
        &claptrap_inside,
        &mut guards,
    );
    assert!(
        matches!(doors.doors()[0].phase, DoorPhase::Opening(_) | DoorPhase::Open),
        "closing door must reverse when companion occupies doorway"
    );
    assert!(!doors.doors()[0].collision_enabled);
    let events = doors.drain_edge_audio_events();
    assert!(events.contains(&(key, DoorEdgeAudioEvent::DoorOpen)));

    // Keep player inside while trying to close repeatedly: still held open & collision cleared.
    let player_inside = [DoorPassageOccupant::player(1, [0.0, 0.0, 82.0], 34.0, 82.0)];
    assert_eq!(doors.set_open_index(0, false), Some(DoorAudioCue::Close));
    let _ = doors.step_with_passage_guards(
        0.1,
        [0.0, 0.0, 82.0],
        &shape,
        &player_inside,
        &mut guards,
    );
    assert!(doors.doors()[0].phase.is_open_or_opening());
    assert!(!doors.doors()[0].collision_enabled);

    // Clear doorway and let the UNVERIFIED release delay expire; closing then succeeds cleanly.
    let empty: [DoorPassageOccupant; 0] = [];
    for _ in 0..8 {
        let _ = doors.step_with_passage_guards(
            0.2,
            [500.0, 500.0, 0.0],
            &shape,
            &empty,
            &mut guards,
        );
    }
    assert!(guards[0].can_close());
    assert_eq!(doors.set_open_index(0, false), Some(DoorAudioCue::Close));
    for _ in 0..10 {
        let _ = doors.step_with_passage_guards(
            0.15,
            [500.0, 500.0, 0.0],
            &shape,
            &empty,
            &mut guards,
        );
    }
    assert_eq!(doors.doors()[0].phase, DoorPhase::Closed);
    assert!(doors.doors()[0].collision_enabled);
}

#[test]
fn doors_nan_inf_inputs_stuck_progress_and_audio_phase_tracker_are_safe() {
    let key = synth_key(601);
    let mut poisoned = Door::synthetic_sliding(
        key,
        "Test_Dynamic.TheWorld:PersistentLevel.InterpActor_Poison",
        [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        [f32::NAN, 0.0, f32::INFINITY],
        f32::INFINITY,
        DoorLockState::Unlocked,
        Some("poison".into()),
        Some(601),
    );
    // Corrupt internal progress and mid-animation phase directly to verify self-healing.
    poisoned.phase = DoorPhase::Opening(f32::NAN);
    poisoned.progress = f32::NAN;

    assert!(poisoned.affine_at(f32::NAN).is_finite());
    assert!(poisoned.affine_at_with_bounce(f32::INFINITY, f32::NAN).is_finite());
    let (amin, amax) = transform_aabb([f32::NAN; 3], [f32::INFINITY; 3], &Affine::IDENTITY);
    assert!(amin.iter().chain(&amax).all(|c| c.is_finite()));

    let mut doors = DoorsState::from_doors(vec![poisoned]);
    let nan_shape = Shape::Cylinder {
        radius: f64::INFINITY,
        half_height: f64::NAN,
    };
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -2.0] {
        let res = doors.step_with_rider_carry(bad_dt, [f64::NAN, 0.0, 0.0], &nan_shape);
        assert!(res.updates.is_empty());
        assert!(res.rider_carry_delta.iter().all(|c| c.is_finite()));
    }

    let far = [900.0, 900.0, 0.0];
    let world = ow_assets::movement::CollisionWorld::new(Vec::new());
    assert!(
        doors
            .update_aim(&world, [0.0, 0.0, 80.0], Rotator::new(0, 0, 0))
            .is_none()
            || doors.aimed_door().is_some()
    );

    // Stepping with finite dt heals Opening(NaN) and reaches Open cleanly without sticking.
    for _ in 0..10 {
        let res = doors.step_with_rider_carry(0.25, far, &nan_shape);
        assert!(res.rider_carry_delta.iter().all(|c| c.is_finite()));
        for u in &res.updates {
            assert!(u.world_matrix.iter().flatten().all(|c| c.is_finite()));
        }
    }
    assert_eq!(doors.doors()[0].phase, DoorPhase::Open);
    assert!(doors.doors()[0].progress.is_finite());
    assert!((doors.doors()[0].progress - 1.0).abs() <= 1e-5);
    assert!(doors.doors()[0].world_min.iter().chain(&doors.doors()[0].world_max).all(|c| c.is_finite()));

    // Locked-bounce and audio-phase trackers ignore NaN and emit each phase at most once per sweep.
    let mut bounce = LockedBounce::trigger();
    assert!(!bounce.step(f32::NAN));
    assert!(!bounce.step(f32::NEG_INFINITY));
    assert!(bounce.sample_factor().is_finite());

    let mut tracker = DoorAudioPhaseTracker::new();
    assert!(tracker.update(f32::NAN, 0.5).is_empty());
    assert!(tracker.update(0.2, 0.2).is_empty());
    let mut emitted = Vec::new();
    emitted.extend(tracker.update(0.0, 0.05));
    emitted.extend(tracker.update(0.05, 0.45));
    emitted.extend(tracker.update(0.45, 0.96));
    emitted.extend(tracker.update(0.96, 1.0));
    assert_eq!(
        emitted,
        vec![
            DoorAudioPhase::UnlockClick,
            DoorAudioPhase::HydraulicSlide,
            DoorAudioPhase::LatchThud
        ]
    );

    // Queue cap under repeated locked spam stays bounded.
    let locked = Door::synthetic_sliding(
        synth_key(602),
        "Test_Dynamic.TheWorld:PersistentLevel.InterpActor_Lock",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 120.0],
        0.5,
        DoorLockState::LockedByStory {
            reason: "Locked".into(),
        },
        None,
        Some(602),
    );
    let mut locked_doors = DoorsState::from_doors(vec![locked]);
    for _ in 0..(MAX_PENDING_EDGE_AUDIO_EVENTS + 16) {
        assert_eq!(locked_doors.try_toggle_index(0), Some(DoorToggleOutcome::Locked));
    }
    assert_eq!(
        locked_doors.peek_edge_audio_events().len(),
        MAX_PENDING_EDGE_AUDIO_EVENTS
    );
    assert!(COLLISION_OPEN_THRESHOLD > 0.0 && COLLISION_OPEN_THRESHOLD < 1.0);
}

#[test]
fn nav_step_up_drop_down_degenerate_cells_cycles_and_nan_resilience() {
    let bi = NavTraversalLimits::bipedal();
    let wh = NavTraversalLimits::wheeled();
    assert_eq!(bi.max_step_up_uu, MAX_NAV_STEP_UP_UU);
    assert_eq!(wh.max_step_up_uu, MAX_NAV_STEP_UP_UU);
    assert_eq!(bi.max_drop_down_uu, MAX_NAV_DROP_DOWN_UU);
    assert_eq!(wh.max_drop_down_uu, MAX_NAV_DROP_DOWN_WHEEL_UU);

    // Step up <= 35 uu allowed; sheer riser > 35 uu refused; continuous gentle ramp allowed.
    assert!(bi.allows_vertical_transition([0.0, 0.0, 0.0], [10.0, 0.0, 35.0]));
    assert!(!bi.allows_vertical_transition([0.0, 0.0, 0.0], [2.0, 0.0, 42.0]));
    assert!(wh.allows_vertical_transition([0.0, 0.0, 0.0], [100.0, 0.0, 60.0]));

    // Ledge drop: bipedal allows 150 uu drop, wheeled Claptrap refuses > 64 uu drop.
    assert!(bi.allows_vertical_transition([0.0, 0.0, 150.0], [10.0, 0.0, 0.0]));
    assert!(!wh.allows_vertical_transition([0.0, 0.0, 150.0], [10.0, 0.0, 0.0]));
    assert!(wh.allows_vertical_transition([0.0, 0.0, 60.0], [10.0, 0.0, 0.0]));

    // Guarded terrain Z step rejects non-finite or sheer climbs.
    assert!(step_terrain_z_guarded(0.0, 100.0, 2.0, &bi, 200.0, 0.1).is_none());
    assert!(step_terrain_z_guarded(f64::NAN, 10.0, 20.0, &bi, 200.0, 0.1).is_none());
    assert!(step_terrain_z_guarded(0.0, 30.0, 10.0, &bi, 200.0, 0.1).is_some());

    // Degenerate zero-area triangle in NavMesh must never produce NaN floor or panic.
    let degen = build_single_cell_navmesh(
        vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [200.0, 0.0, 0.0]],
        [0, 1, 2],
        25.0,
    );
    assert!(degen.is_some(), "synthetic degenerate NavMesh must parse");
    let degen_map = NavMap::new(degen.into_iter().map(|m| ("degen".into(), m)).collect());
    assert!(degen_map.locate([50.0, 0.0, 0.0], 20.0).is_none());
    assert!(
        degen_map
            .find_path([50.0, 0.0, 0.0], [150.0, 0.0, 0.0], 20.0)
            .is_err()
    );

    // Out-of-bounds / NaN queries return clean typed errors.
    assert_eq!(
        degen_map.find_path([f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0], 20.0),
        Err(NavError::InvalidInput)
    );
    assert_eq!(
        degen_map.find_path([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], -5.0),
        Err(NavError::InvalidInput)
    );

    // Cyclic graph with dead-end loop and steep ledge terminates cleanly under bounded A*.
    let cyclic = AiMoveNodeGraph::from_edges(
        &[
            [0.0, 0.0, 0.0],
            [80.0, 0.0, 0.0],
            [80.0, 80.0, 0.0],
            [0.0, 80.0, 0.0],
            [160.0, 0.0, 120.0], // sheer +120 uu climb
            [160.0, 0.0, 20.0],  // safe +20 uu step-up
            [240.0, 0.0, 20.0],
        ],
        &[
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (1, 4),
            (4, 6),
            (1, 5),
            (5, 6),
        ],
        true,
    );
    let res_bi = find_path_astar(&cyclic, 0, 6, &AStarConfig::bipedal());
    assert!(res_bi.reached_goal);
    assert!(res_bi.node_indices.contains(&5), "must pick <= 35 uu step-up");
    assert!(!res_bi.node_indices.contains(&4), "must reject sheer +120 uu climb");
    assert!(res_bi.total_cost_uu.is_finite());

    // Zero expansion cap / OOB indices remain bounded and panic-free.
    let tiny = find_path_astar(
        &cyclic,
        0,
        6,
        &AStarConfig {
            max_expansions: 0,
            ..AStarConfig::bipedal()
        },
    );
    assert!(tiny.expanded_nodes <= 1);
    let oob = find_path_astar(&cyclic, 99, 100, &AStarConfig::bipedal());
    assert!(!oob.reached_goal);
    assert!(oob.node_indices.is_empty());

    // Smoothing preserves sharp doorway corner and stair riser, strips collinear points and NaNs.
    let raw_path = vec![
        [0.0, 0.0, 0.0],
        [50.0, 0.0, 0.0],
        [f64::NAN, 0.0, 0.0],
        [100.0, 0.0, 0.0],
        [100.0, 100.0, 0.0],
        [100.0, 100.0, 30.0],
        [150.0, 100.0, 30.0],
    ];
    let smoothed = smooth_nav_path_waypoints(&raw_path, &bi, 4.0);
    assert!(smoothed.iter().flatten().all(|c| c.is_finite()));
    assert_eq!(smoothed.first().copied(), Some([0.0, 0.0, 0.0]));
    assert_eq!(smoothed.last().copied(), Some([150.0, 100.0, 30.0]));
    assert!(smoothed.contains(&[100.0, 0.0, 0.0]), "must keep doorway corner");
    assert!(
        !smoothed.contains(&[50.0, 0.0, 0.0]),
        "collinear intermediate point should be collapsed"
    );

    // Narrow doorway steering with opposing zero-clearance walls glides forward without clipping or NaN.
    let steer_cfg = PathSteeringConfig::for_agent(NavAgentKind::Wheeled);
    let walls = [
        WallClearanceHint::new([1.0, 0.0], 0.0),
        WallClearanceHint::new([-1.0, 0.0], 0.0),
    ];
    let steered = steer_along_path(
        &[[0.0, 0.0, 0.0], [0.0, 200.0, 0.0]],
        PatrolCursor::new(1),
        [0.0, 0.0, 0.0],
        std::f64::consts::FRAC_PI_2,
        Some(0.0),
        &walls,
        [f64::NAN, f64::INFINITY],
        &steer_cfg,
        0.1,
    );
    assert!(steered.position.iter().all(|c| c.is_finite()));
    assert!(steered.velocity_xy.iter().all(|c| c.is_finite()));
    assert!(steered.position[1] > 0.0);
}

#[test]
fn nav_stuck_detector_and_companion_watchdog_recover_from_oscillation() {
    // NavStuckDetector: ping-ponging +/- 22 uu (>= min_progress 18 uu) inside a small doorway
    // pocket must escalate instead of resetting to Clear forever (UNVERIFIED host tuning).
    let mut detector = NavStuckDetector::new().with_max_repaths(1);
    let cfg = StuckRecoveryConfig::default();
    let mut saw_nudge = false;
    let mut saw_repath = false;
    let mut saw_abort = false;
    for step in 0..80 {
        let x = if step % 2 == 0 { 0.0 } else { 22.0 };
        let action = detector.update([x, 0.0, 0.0], [1.0, 0.0], true, &cfg, 0.25);
        match action {
            StuckRecoveryAction::Clear => {}
            StuckRecoveryAction::Nudge { velocity_xy, .. } => {
                assert!(velocity_xy.iter().all(|c| c.is_finite()));
                saw_nudge = true;
            }
            StuckRecoveryAction::RepathRequested => saw_repath = true,
            StuckRecoveryAction::UnreachableAbort => saw_abort = true,
        }
    }
    assert!(saw_nudge, "oscillating agent must trigger Nudge");
    assert!(saw_repath, "oscillating agent must escalate to RepathRequested");
    assert!(saw_abort, "persistent oscillation must terminate with UnreachableAbort");

    // Normal steady linear walking must never false-positive as oscillating.
    let mut linear = NavStuckDetector::new();
    for step in 0..30 {
        let action = linear.update([step as f64 * 25.0, 0.0, 0.0], [1.0, 0.0], true, &cfg, 0.2);
        assert_eq!(action, StuckRecoveryAction::Clear);
    }

    // Toxic dt / NaN position never corrupts detector state.
    for bad_dt in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0] {
        let a = linear.update([f64::NAN, 0.0, 0.0], [f64::INFINITY, 0.0], true, &cfg, bad_dt);
        assert_eq!(a, StuckRecoveryAction::Clear);
    }

    // CompanionUnstuckWatchdog: oscillation pocket escalates LateralNudge -> WaypointReplan -> SafeSnapAhead.
    let mut wd = CompanionUnstuckWatchdog::new();
    let wcfg = CompanionUnstuckConfig::for_agent(NavAgentKind::Wheeled);
    let ahead = [[120.0, 0.0, 10.0]];
    let mut saw_lat = false;
    let mut saw_wp_replan = false;
    let mut saw_snap = false;
    for step in 0..80 {
        let x = if step % 2 == 0 { 0.0 } else { 20.0 };
        match wd.update_with_validator(
            [x, 0.0, 0.0],
            [1.0, 0.0],
            true,
            &ahead,
            &wcfg,
            0.25,
            |cand| Some(cand),
        ) {
            CompanionUnstuckAction::Clear => {}
            CompanionUnstuckAction::LateralNudge { velocity_xy, .. } => {
                assert!(velocity_xy.iter().all(|c| c.is_finite()));
                saw_lat = true;
            }
            CompanionUnstuckAction::WaypointReplan { .. } => saw_wp_replan = true,
            CompanionUnstuckAction::SafeSnapAhead { target_pos, .. } => {
                assert!(target_pos.iter().all(|c| c.is_finite()));
                saw_snap = true;
                break;
            }
            CompanionUnstuckAction::Exhausted => break,
        }
    }
    assert!(saw_lat, "companion oscillation must trigger LateralNudge");
    assert!(saw_wp_replan, "companion oscillation must trigger WaypointReplan");
    assert!(saw_snap, "companion oscillation must escalate to SafeSnapAhead");
    assert_eq!(wd.stage(), CompanionStuckStage::SafeSnapAhead);
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_w37_4map_doors_and_nav_audit() {
    let Some(cooked) = discover_cooked_dir() else {
        eprintln!("[w37-audit] BL2 CookedPCConsole not found; skipping");
        return;
    };
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let shape = player_cylinder();
    let far_player = [1_000_000.0, 1_000_000.0, 1_000_000.0];
    let mut total_doors = 0usize;
    let mut total_meshes = 0usize;
    let mut total_polys = 0usize;

    for map_stem in maps {
        let Ok(loaded) = ow_assets::movement::sanctuary::load(&cooked, map_stem) else {
            eprintln!("[w37-audit] {map_stem}: failed to load cooked scene");
            continue;
        };
        let mut doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
        let mut guards: Vec<DoorPassageHoldGuard> =
            doors.doors().iter().map(DoorPassageHoldGuard::for_door).collect();
        let mut non_finite_doors = 0usize;
        for d in doors.doors() {
            if !d.world_min.iter().chain(&d.world_max).all(|c| c.is_finite())
                || !d.rest_world_min.iter().chain(&d.rest_world_max).all(|c| c.is_finite())
                || !d.current_world_matrix().iter().flatten().all(|c| c.is_finite())
            {
                non_finite_doors += 1;
            }
        }
        let empty_occ: [DoorPassageOccupant; 0] = [];
        let _ = doors.step_with_passage_guards(
            0.05,
            far_player,
            &shape,
            &empty_occ,
            &mut guards,
        );
        for i in 0..doors.len() {
            let _ = doors.set_open_index(i, true);
        }
        let step_res = doors.step_with_passage_guards(
            0.1,
            far_player,
            &shape,
            &empty_occ,
            &mut guards,
        );
        let non_finite_updates = step_res
            .updates
            .iter()
            .filter(|u| !u.world_matrix.iter().flatten().all(|c| c.is_finite()))
            .count();

        let (nav, nav_problems) = NavMap::from_scene(&loaded.scene, &loaded.defs);
        let mut map_polys = 0usize;
        let mut non_finite_verts = 0usize;
        let mut oob_verts = 0usize;
        let mut oob_nbrs = 0usize;
        for (_, mesh) in nav.meshes() {
            map_polys += mesh.polys.len();
            for v in &mesh.vertices {
                if !v.iter().all(|c| c.is_finite()) {
                    non_finite_verts += 1;
                }
            }
            for p in &mesh.polys {
                for &vi in &p.verts {
                    if usize::from(vi) >= mesh.vertices.len() {
                        oob_verts += 1;
                    }
                }
                for &nb in &p.neighbours {
                    if nb != NONE && usize::from(nb) >= mesh.polys.len() {
                        oob_nbrs += 1;
                    }
                }
            }
        }
        let _ = nav.locate([f64::NAN, 0.0, 0.0], 22.0);
        let _ = nav.find_path([f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0], 22.0);

        total_doors += doors.len();
        total_meshes += nav.meshes().len();
        total_polys += map_polys;
        println!(
            "[w37-audit] {map_stem}: doors={} guards={} nf_doors={} nf_upd={} meshes={} polys={} nav_probs={} nf_verts={} oob_verts={} oob_nbrs={}",
            doors.len(),
            guards.len(),
            non_finite_doors,
            non_finite_updates,
            nav.meshes().len(),
            map_polys,
            nav_problems.len(),
            non_finite_verts,
            oob_verts,
            oob_nbrs,
        );
        assert_eq!(non_finite_doors, 0, "{map_stem}: non-finite door bounds/matrix");
        assert_eq!(non_finite_updates, 0, "{map_stem}: non-finite door step update");
        assert_eq!(non_finite_verts, 0, "{map_stem}: non-finite nav vertex");
        assert_eq!(oob_verts, 0, "{map_stem}: OOB nav vertex index");
        assert_eq!(oob_nbrs, 0, "{map_stem}: OOB nav neighbour index");
    }

    println!(
        "[w37-audit] TOTAL: doors={total_doors} meshes={total_meshes} polys={total_polys}"
    );
    assert!(total_doors > 0, "expected cooked doors across 4 maps");
    assert!(total_meshes > 0, "expected cooked navmeshes across 4 maps");
}
