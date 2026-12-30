//! Wave 15 #2 E2E tests: smooth door interpolation/feedback, cyclic day/night wrap continuity,
//! and indoor shelter blizzard attenuation + dust/ember motes.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::path::{Path, PathBuf};

use ow_assets::movement::collide::Shape;
use ow_assets::scene::{ExportKey, Scene, SceneAssets};
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::ambient_vfx::{
    AmbientBlend, AmbientQuadShape, AmbientVfxState, INDOOR_DUST_EMBER_COUNT,
    MAX_AMBIENT_STEP_DT_S, SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD,
};
use ow_host::daynight::{
    ColorCurve, ColorKeyframe, DayNightCycle, DayNightPhase, FloatCurve, FloatKeyframe,
    initial_cycle_fraction_for_map, sun_elevation_warmth,
};
use ow_host::doors::{
    COLLISION_OPEN_THRESHOLD, Door, DoorEdgeAudioEvent, DoorLockState, DoorMotion,
    DoorToggleOutcome, DoorsState, LockedBounce, smoothstep, smootherstep,
};
use ow_object::heap::ObjectSpace;

fn synth_key(id: i32) -> ExportKey {
    ExportKey {
        level: 0,
        export: id,
    }
}

fn synth_player_shape() -> Shape {
    Shape::Cylinder {
        radius: 34.0,
        half_height: 88.0,
    }
}

#[test]
fn smooth_door_curves_and_collision_open_threshold() {
    assert_eq!(smoothstep(0.0), 0.0);
    assert_eq!(smoothstep(1.0), 1.0);
    assert_eq!(smoothstep(-0.5), 0.0);
    assert_eq!(smoothstep(1.5), 1.0);
    assert_eq!(smoothstep(f32::NAN), 0.0);
    assert_eq!(smoothstep(f32::INFINITY), 0.0);

    assert_eq!(smootherstep(0.0), 0.0);
    assert_eq!(smootherstep(1.0), 1.0);
    assert_eq!(smootherstep(f32::NAN), 0.0);
    assert!((smoothstep(0.5) - 0.5).abs() < 1e-6);
    assert!((smootherstep(0.5) - 0.5).abs() < 1e-6);

    // Near endpoints, ease-in-out progresses slower than linear.
    assert!(smoothstep(0.1) < 0.1);
    assert!(smootherstep(0.1) < smoothstep(0.1));
    assert!(smoothstep(0.9) > 0.9);
    assert!(smootherstep(0.9) > smoothstep(0.9));

    let mut door = Door::synthetic_sliding(
        synth_key(1),
        "TheWorld.PersistentLevel.Door_Test",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 200.0],
        1.0,
        DoorLockState::Unlocked,
        None,
        Some(1),
    );
    assert!(!door.is_collision_open());
    door.progress = COLLISION_OPEN_THRESHOLD - 0.01;
    assert!(!door.is_collision_open());
    door.progress = COLLISION_OPEN_THRESHOLD;
    assert!(door.is_collision_open());
    door.progress = 1.0;
    assert!(door.is_collision_open());

    // Elevators stay collision-solid across the entire travel range.
    let mut elev = Door::synthetic_elevator(
        synth_key(2),
        "TheWorld.PersistentLevel.WillowElevator_1",
        [200.0, 0.0, 0.0],
        [80.0, 80.0],
        16.0,
        292.0,
        2.0,
        Some("flynt_elev".to_string()),
        Some(2),
    );
    elev.progress = 0.75;
    let state = DoorsState::from_doors(vec![door, elev]);
    assert!(state.is_door_collision_open(0));
    assert!(!state.is_door_collision_open(1));
}

#[test]
fn locked_door_rattle_bounce_animates_and_clears_on_unlock() {
    let locked_slide = Door::synthetic_sliding(
        synth_key(10),
        "TheWorld.PersistentLevel.ClaptrapExitGate",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 180.0],
        0.85,
        DoorLockState::LockedByStory {
            reason: "Claptrap is busy".to_string(),
        },
        Some("claptrap_exit".to_string()),
        Some(10),
    );
    let mut locked_hinge = Door::synthetic_sliding(
        synth_key(11),
        "TheWorld.PersistentLevel.SanctuaryGate",
        [400.0, 0.0, 0.0],
        [100.0, 0.0, 0.0],
        0.85,
        DoorLockState::LockedByStory {
            reason: "Gate sealed".to_string(),
        },
        Some("sanctuary_gate".to_string()),
        Some(11),
    );
    locked_hinge.motion = DoorMotion::Hinged {
        pivot_local: [0.0, 0.0, 0.0],
        axis_local: [0.0, 0.0, 1.0],
        open_angle_rad: std::f32::consts::FRAC_PI_2,
    };

    let mut state = DoorsState::from_doors(vec![locked_slide, locked_hinge]);
    assert!(!state.has_active_locked_bounce());

    // Trying a locked door returns Locked, emits LockedRattle audio, and starts rattle impulse.
    assert_eq!(state.try_toggle_index(0), Some(DoorToggleOutcome::Locked));
    assert!(state.has_active_locked_bounce());
    let events = state.drain_edge_audio_events();
    assert_eq!(events, vec![(synth_key(10), DoorEdgeAudioEvent::LockedRattle)]);

    // Tag-based rattle trigger works on the hinged gate too.
    assert_eq!(state.trigger_locked_bounce_by_tag("sanctuary_gate"), 1);
    let rest_mat_0 = state.doors()[0].current_world_matrix();
    let rest_mat_1 = state.doors()[1].current_world_matrix();

    // Advance into the rattle peak and verify transform updates are emitted for both doors.
    let shape = synth_player_shape();
    let updates = state.step(0.03, [500.0, 500.0, 0.0], &shape);
    assert_eq!(updates.len(), 2);
    assert!(state.locked_bounce_factor(0).abs() > 0.05);
    assert!(state.locked_bounce_factor(1).abs() > 0.05);
    let rattled_0 = state.door_matrix_with_feedback(0).expect("matrix 0");
    let rattled_1 = state.door_matrix_with_feedback(1).expect("matrix 1");
    assert_ne!(rattled_0, rest_mat_0, "sliding locked door must rattle");
    assert_ne!(rattled_1, rest_mat_1, "hinged locked door must rattle");

    // Verify NaN/zero dt safety on LockedBounce itself.
    let mut b = LockedBounce::trigger();
    assert!(!b.step(f32::NAN));
    assert!(!b.step(0.0));
    assert!(b.step(0.05));
    assert!(b.sample_factor().is_finite());

    // Finish damping down to rest.
    for _ in 0..8 {
        state.step(0.1, [500.0, 500.0, 0.0], &shape);
    }
    assert!(!state.has_active_locked_bounce());
    assert_eq!(state.locked_bounce_factor(0), 0.0);
    assert_eq!(state.locked_bounce_factor(1), 0.0);

    // Unlocking clears any active rattle cleanly.
    assert_eq!(state.trigger_locked_bounce_by_tag("claptrap_exit"), 1);
    assert!(state.has_active_locked_bounce());
    assert_eq!(state.unlock_by_tag("claptrap_exit"), 1);
    state.step(0.01, [500.0, 500.0, 0.0], &shape);
    assert!(!state.has_active_locked_bounce());
}

#[test]
fn daynight_seam_wrap_continuity_phase_and_warmth() {
    // Construct a cycle whose raw endpoints deliberately mismatch at 0.0 vs 200.0.
    let cycle = DayNightCycle {
        duration: 200.0,
        sun_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe {
                    time: 0.0,
                    rgb: [1.0, 0.9, 0.8],
                },
                ColorKeyframe {
                    time: 100.0,
                    rgb: [0.1, 0.15, 0.3],
                },
                ColorKeyframe {
                    time: 200.0,
                    rgb: [0.6, 0.5, 0.4],
                },
            ],
        }),
        sun_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 2.0,
                },
                FloatKeyframe {
                    time: 100.0,
                    value: 0.2,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 1.0,
                },
            ],
        }),
        sky_upper_color: None,
        sky_upper_brightness: None,
        sky_lower_color: None,
        sky_lower_brightness: None,
        fog_color: None,
        fog_density: None,
        fog_brightness: None,
        fog_start: None,
        fog_height: None,
        sky_time_of_day: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 75.0,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 175.0,
                },
            ],
        }),
    };

    // Across the duration -> 0 seam, seam-blended evaluation must be continuous.
    let before = cycle.sample_seam_blended_at(199.99, 0.05);
    let after = cycle.sample_seam_blended_at(0.01, 0.05);
    let wrapped_neg = cycle.sample_seam_blended_at(-0.01, 0.05);
    let wrapped_over = cycle.sample_seam_blended_at(200.01, 0.05);

    let sun_b = before.sun_brightness.expect("sun before");
    let sun_a = after.sun_brightness.expect("sun after");
    assert!(
        (sun_b - sun_a).abs() < 0.05,
        "seam jump too large: before={sun_b}, after={sun_a}"
    );
    assert!((wrapped_neg.sun_brightness.expect("neg") - sun_b).abs() < 1e-3);
    assert!((wrapped_over.sun_brightness.expect("over") - sun_a).abs() < 1e-3);

    // Non-finite and zero-duration guards.
    let nan_sample = cycle.sample_seam_blended_at(f32::NAN, f32::NAN);
    assert!(nan_sample.sun_brightness.expect("nan finite").is_finite());
    assert!(nan_sample.time_sec.is_finite());
    let zero_dur = DayNightCycle {
        duration: 0.0,
        ..cycle.clone()
    };
    assert!(zero_dur.sanitized_duration() > 0.0);
    assert!(zero_dur.sample_seam_blended_at(10.0, 0.05).sun_brightness.is_some());

    // Phase classification & sun-elevation warmth across the 4-phase day/night cycle.
    assert_eq!(DayNightPhase::from_normalized_time(0.0), DayNightPhase::Day);
    assert_eq!(DayNightPhase::from_normalized_time(0.25), DayNightPhase::Dusk);
    assert_eq!(DayNightPhase::from_normalized_time(0.50), DayNightPhase::Night);
    assert_eq!(DayNightPhase::from_normalized_time(0.75), DayNightPhase::Dawn);
    assert_eq!(DayNightPhase::from_normalized_time(f32::NAN), DayNightPhase::Day);

    assert_eq!(cycle.phase_at(0.0), DayNightPhase::Day);
    assert_eq!(cycle.phase_at(50.0), DayNightPhase::Dusk);
    assert_eq!(cycle.phase_at(100.0), DayNightPhase::Night);
    assert_eq!(cycle.phase_at(150.0), DayNightPhase::Dawn);

    let w_noon = sun_elevation_warmth(0.0);
    let w_dusk = sun_elevation_warmth(0.25);
    let w_night = sun_elevation_warmth(0.50);
    let w_dawn = sun_elevation_warmth(0.75);
    assert!(w_dusk > w_noon && w_dusk > w_night);
    assert!(w_dawn > w_noon && w_dawn > w_night);
    assert_eq!(sun_elevation_warmth(f32::NAN), 0.0);

    // Ensure the 4 First-Hour maps have finite initial cycle fractions.
    for map in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
        let f = initial_cycle_fraction_for_map(map);
        assert!(f.is_finite() && (0.0..=1.0).contains(&f), "bad fraction for {map}: {f}");
    }
}

#[test]
fn indoor_shelter_attenuates_blizzard_melts_lens_splats_and_enables_dust_motes() {
    let mut state = AmbientVfxState::arctic_blizzard(0.95).with_indoor_motes(true);
    assert_eq!(state.shelter_01(), 0.0);
    assert!(state.indoor_motes_enabled());

    // Step outdoors to populate Part_Snow_Screen lens splats.
    for _ in 0..20 {
        state.step(0.15);
    }
    let (out_alpha, out_add) = state.collect_quads([0.0, 0.0, 65.0]);
    assert!(!out_alpha.is_empty(), "blizzard must emit snow outdoors");
    assert!(out_add.is_empty(), "no indoor motes when shelter_01 == 0.0");
    assert!(
        state.active_screen_splat_count() > 0,
        "Part_Snow_Screen splats must spawn outdoors"
    );

    // Smooth shelter transition with NaN/Inf/dt-spike guards.
    state.update_shelter(0.1, f32::NAN);
    assert_eq!(state.shelter_01(), 0.0);
    state.update_shelter(10.0, 1.0); // clamped to MAX_AMBIENT_STEP_DT_S
    assert!(
        state.shelter_01() > 0.0 && state.shelter_01() < 1.0,
        "large dt must be clamped for smooth doorway transition: {}",
        state.shelter_01()
    );
    let expected_min = MAX_AMBIENT_STEP_DT_S / (0.22 + MAX_AMBIENT_STEP_DT_S) - 0.01;
    assert!(state.shelter_01() >= expected_min);

    // Complete entry indoors -> blizzard & lens splats fade away, indoor dust motes appear.
    for _ in 0..30 {
        state.update_shelter(0.1, 1.0);
        state.step(0.15);
    }
    assert_eq!(state.shelter_01(), 1.0);
    assert_eq!(state.effective_outdoor_exposure(), 0.0);
    assert!(state.effective_outdoor_exposure() < SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD);
    assert_eq!(
        state.active_screen_splat_count(),
        0,
        "Part_Snow_Screen lens splats must melt away indoors"
    );

    let (in_alpha, in_add) = state.collect_quads([0.0, 0.0, 65.0]);
    assert!(in_alpha.is_empty(), "exterior blizzard must be suppressed indoors");
    assert!(
        !in_add.is_empty() && in_add.len() <= INDOOR_DUST_EMBER_COUNT,
        "indoor dust motes/embers should appear softly indoors: got {}",
        in_add.len()
    );
    assert!(in_add.iter().all(|q| q.shape == AmbientQuadShape::DustMote));
    assert!(in_add.iter().all(|q| q.blend == AmbientBlend::Additive));
}

fn find_bl2_root() -> PathBuf {
    for var in ["BL2_ROOT", "OW_BL2_ROOT"] {
        if let Some(val) = std::env::var_os(var) {
            return PathBuf::from(val);
        }
    }
    PathBuf::from("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2")
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_five_map_daynight_continuity_audit() {
    let root = find_bl2_root();
    let install = ow_host::find_install(Path::new(&root)).expect("BL2 install");
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P", "Menumap"];

    for map_name in maps {
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(install.cooked.clone());
        let name = PackageName::parse(map_name).expect("PackageName");
        let scene = Scene::load(&mut defs, &mut space, &assets, &name).expect("Scene::load");
        let Some(cycle) = DayNightCycle::extract(&mut defs, &mut space, &scene) else {
            panic!("expected DayNightCycle for {map_name}");
        };
        let dur = cycle.sanitized_duration();
        assert!(dur.is_finite() && dur > 0.0, "{map_name}: invalid duration {dur}");

        let s_before = cycle.sample_seam_blended_at(dur - 0.01, 0.04);
        let s_after = cycle.sample_seam_blended_at(0.01, 0.04);
        let max_sun_jump = match (s_before.sun_brightness, s_after.sun_brightness) {
            (Some(a), Some(b)) => (a - b).abs(),
            _ => 0.0,
        };
        let max_rgb_jump = match (s_before.sun_color, s_after.sun_color) {
            (Some(a), Some(b)) => (a[0] - b[0])
                .abs()
                .max((a[1] - b[1]).abs())
                .max((a[2] - b[2]).abs()),
            _ => 0.0,
        };
        let init_frac = initial_cycle_fraction_for_map(map_name);
        let init_phase = cycle.phase_at(init_frac * dur);
        println!(
            "DAYNIGHT_AUDIT map={map_name} dur={dur}s init_frac={init_frac} init_phase={init_phase:?} sun_seam_jump={max_sun_jump} rgb_seam_jump={max_rgb_jump} has_tod={}",
            cycle.sky_time_of_day.is_some()
        );
        assert!(max_sun_jump < 0.05, "{map_name}: sun_seam_jump={max_sun_jump}");
        assert!(max_rgb_jump < 0.05, "{map_name}: rgb_seam_jump={max_rgb_jump}");
    }
}
