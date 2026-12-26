//! Wave 37 pure-CPU synthetic E2E tests:
//! Live indoor/outdoor First-Hour acoustic zone classification and smooth reverb / blizzard
//! low-pass occlusion transitions wired into [`PlayDrawer`] (`apply_acoustic_zone_transition`)
//! across all 4 First-Hour maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`),
//! map-transition / `with_map_name` resets, and extreme / non-finite `dt` & `weather_exposure`
//! resilience.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Status: **UNVERIFIED** host acoustic calibration.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::units::Rotator;
use ow_host::audio::cues::PlayAudioBridge;
use ow_host::audio::{FirstHourAcousticZone, IndoorAcousticParams};
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::{MovementParams, Mover};
use ow_host::play::{PlayDrawReport, PlayDrawer, PlayStats, PlayWorld};
use ow_host::render::Drawer;
use ow_host::sim::{Simulation, Snapshot, ViewPose};

fn synthetic_view_pose(eye: [f32; 3], rotation: Rotator) -> ViewPose {
    let mover = Mover::spawn(MovementParams::maya(), eye.map(f64::from), rotation);
    let mut sim = PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    );
    let snap = sim.step(&[], Duration::ZERO).expect("initial playworld step");
    let mut view = snap.view.expect("playworld view pose");
    view.eye = eye;
    view.rotation = rotation;
    view.fly = false;
    view
}

fn synthetic_snapshot(
    step: u64,
    sim_time: Duration,
    view: ViewPose,
    weather_exposure: f32,
) -> Snapshot {
    let mut snap = Snapshot::default();
    snap.step = step;
    snap.sim_time = sim_time;
    snap.view = Some(view);
    snap.weather_exposure = weather_exposure;
    snap
}

fn assert_params_finite_and_bounded(p: IndoorAcousticParams, ctx: &str) {
    assert!(p.wet.is_finite() && (0.0..=1.0).contains(&p.wet), "{ctx}: bad wet {}", p.wet);
    assert!(
        p.feedback.is_finite() && (0.0..=0.95).contains(&p.feedback),
        "{ctx}: bad feedback {}",
        p.feedback
    );
    assert!(
        p.damping.is_finite() && (0.0..=1.0).contains(&p.damping),
        "{ctx}: bad damping {}",
        p.damping
    );
    assert!(
        p.lpf_cutoff_hz.is_finite() && (400.0..=20_000.0).contains(&p.lpf_cutoff_hz),
        "{ctx}: bad lpf_cutoff_hz {}",
        p.lpf_cutoff_hz
    );
    assert!(
        p.outdoor_ambient_muffle_hz.is_finite()
            && (400.0..=20_000.0).contains(&p.outdoor_ambient_muffle_hz),
        "{ctx}: bad outdoor_ambient_muffle_hz {}",
        p.outdoor_ambient_muffle_hz
    );
}

#[test]
fn wave37_all_four_first_hour_maps_outdoor_indoor_smooth_transitions() {
    let cases = [
        ("Glacial_P", FirstHourAcousticZone::IndoorCaveMetal),
        ("SouthernShelf_P", FirstHourAcousticZone::IndoorShackShip),
        ("Ice_P", FirstHourAcousticZone::IndoorCaveMetal),
        (
            "Sanctuary_P",
            FirstHourAcousticZone::IndoorSanctuaryInterior,
        ),
    ];
    let view = synthetic_view_pose([0.0, 0.0, 90.0], Rotator::default());

    for (map_name, expected_indoor_zone) in cases {
        let report = Rc::new(RefCell::new(PlayDrawReport::default()));
        let mut drawer = PlayDrawer::new_headless(report)
            .with_map_name(map_name)
            .with_audio(PlayAudioBridge::new_headless(None, 48_000, map_name));

        // 1. Starts outdoors in OutdoorBlizzard (dry bypass).
        let outdoor_snap = synthetic_snapshot(1, Duration::from_millis(50), view, 1.0);
        drawer.snapshot(&outdoor_snap);
        assert_eq!(
            drawer.last_live_acoustic_zone(),
            FirstHourAcousticZone::OutdoorBlizzard,
            "{map_name}: open sky must classify as OutdoorBlizzard"
        );
        let dry = drawer.last_live_acoustic_params();
        assert_eq!(dry.wet, 0.0, "{map_name}: outdoor wet mix must be 0.0");
        assert_eq!(
            dry.outdoor_ambient_muffle_hz, 20_000.0,
            "{map_name}: outdoor ambient muffle must stay full-bandwidth"
        );

        // 2. Stepping indoors engages smooth transition (no single-frame snap).
        let target_params = expected_indoor_zone.acoustic_params();
        let step1 = synthetic_snapshot(2, Duration::from_millis(100), view, 0.0);
        drawer.snapshot(&step1);
        assert_eq!(
            drawer.last_live_acoustic_zone(),
            expected_indoor_zone,
            "{map_name}: indoor enclosure must classify as {expected_indoor_zone:?}"
        );
        let mid_in = drawer.last_live_acoustic_params();
        assert_params_finite_and_bounded(mid_in, map_name);
        assert!(
            mid_in.wet > 0.0 && mid_in.wet < target_params.wet,
            "{map_name}: first 50ms indoor step should ramp smoothly (0 < {} < {})",
            mid_in.wet,
            target_params.wet
        );
        assert!(
            mid_in.outdoor_ambient_muffle_hz < 20_000.0
                && mid_in.outdoor_ambient_muffle_hz > target_params.outdoor_ambient_muffle_hz,
            "{map_name}: blizzard LPF occlusion should sweep smoothly inward (got {})",
            mid_in.outdoor_ambient_muffle_hz
        );
        // Live AudioEngine receives the exact same smoothed params.
        let engine_mid = drawer
            .audio()
            .expect("attached audio bridge")
            .engine()
            .indoor_acoustic_params();
        assert_eq!(engine_mid, mid_in);

        // 3. Sustained indoor frames converge smoothly toward the target preset.
        let mut t_ms = 100u64;
        for step in 3..=45 {
            t_ms += 50;
            let s = synthetic_snapshot(step, Duration::from_millis(t_ms), view, 0.0);
            drawer.snapshot(&s);
        }
        let settled_in = drawer.last_live_acoustic_params();
        assert_params_finite_and_bounded(settled_in, map_name);
        assert!(
            (settled_in.wet - target_params.wet).abs() < 0.02,
            "{map_name}: indoor wet should converge to {}, got {}",
            target_params.wet,
            settled_in.wet
        );
        assert!(
            (settled_in.outdoor_ambient_muffle_hz - target_params.outdoor_ambient_muffle_hz).abs()
                < 80.0,
            "{map_name}: indoor blizzard muffle should converge to {}, got {}",
            target_params.outdoor_ambient_muffle_hz,
            settled_in.outdoor_ambient_muffle_hz
        );

        // 4. Stepping back outdoors smoothly opens reverb & blizzard LPF back to OutdoorBlizzard.
        t_ms += 50;
        let out_mid_snap = synthetic_snapshot(46, Duration::from_millis(t_ms), view, 1.0);
        drawer.snapshot(&out_mid_snap);
        assert_eq!(
            drawer.last_live_acoustic_zone(),
            FirstHourAcousticZone::OutdoorBlizzard
        );
        let mid_out = drawer.last_live_acoustic_params();
        assert!(
            mid_out.wet < settled_in.wet && mid_out.wet > 0.0,
            "{map_name}: exiting indoors should smoothly decay wet mix (got {})",
            mid_out.wet
        );
        assert!(
            mid_out.outdoor_ambient_muffle_hz > settled_in.outdoor_ambient_muffle_hz,
            "{map_name}: exiting indoors should open blizzard LPF cutoff"
        );

        for step in 47..=95 {
            t_ms += 50;
            let s = synthetic_snapshot(step, Duration::from_millis(t_ms), view, 1.0);
            drawer.snapshot(&s);
        }
        let settled_out = drawer.last_live_acoustic_params();
        assert!(
            settled_out.wet < 0.01,
            "{map_name}: sustained outdoor wet should return near 0.0, got {}",
            settled_out.wet
        );
        assert!(
            settled_out.outdoor_ambient_muffle_hz > 19_000.0,
            "{map_name}: sustained outdoor LPF should reopen near 20 kHz, got {}",
            settled_out.outdoor_ambient_muffle_hz
        );
    }
}

#[test]
fn wave37_map_transition_and_with_map_name_cleanly_reset_acoustic_state() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_audio(PlayAudioBridge::new_headless(None, 48_000, "Glacial_P"));
    let view = synthetic_view_pose([10.0, 20.0, 80.0], Rotator::default());

    // Drive drawer deep into Claptrap's Place indoor cave reverb.
    let mut t_ms = 0u64;
    for step in 1..=25 {
        t_ms += 50;
        let s = synthetic_snapshot(step, Duration::from_millis(t_ms), view, 0.0);
        drawer.snapshot(&s);
    }
    assert_eq!(
        drawer.last_live_acoustic_zone(),
        FirstHourAcousticZone::IndoorCaveMetal
    );
    assert!(drawer.last_live_acoustic_params().wet > 0.25);

    // 1. `reset_for_map_transition` resets both drawer state and AudioEngine cleanly to dry OutdoorBlizzard.
    let _ = drawer.reset_for_map_transition("SouthernShelf_P", None, None, false);
    assert_eq!(
        drawer.last_live_acoustic_zone(),
        FirstHourAcousticZone::OutdoorBlizzard
    );
    assert_eq!(
        drawer.last_live_acoustic_params(),
        FirstHourAcousticZone::OutdoorBlizzard.acoustic_params()
    );
    assert_eq!(
        drawer
            .audio()
            .expect("audio bridge")
            .engine()
            .indoor_acoustic_params(),
        FirstHourAcousticZone::OutdoorBlizzard.acoustic_params()
    );

    // Next indoor frame on SouthernShelf_P classifies as IndoorShackShip (not stale IndoorCaveMetal).
    t_ms += 50;
    let shelf_in = synthetic_snapshot(26, Duration::from_millis(t_ms), view, 0.0);
    drawer.snapshot(&shelf_in);
    assert_eq!(
        drawer.last_live_acoustic_zone(),
        FirstHourAcousticZone::IndoorShackShip
    );

    // 2. `with_map_name` switching to a new map also resets acoustic state cleanly.
    let drawer_sanctuary = drawer.with_map_name("Sanctuary_P");
    assert_eq!(
        drawer_sanctuary.last_live_acoustic_zone(),
        FirstHourAcousticZone::OutdoorBlizzard
    );
    assert_eq!(
        drawer_sanctuary.last_live_acoustic_params(),
        FirstHourAcousticZone::OutdoorBlizzard.acoustic_params()
    );
}

#[test]
fn wave37_extreme_nan_dt_and_weather_exposure_resilience_and_volume_hints() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report).with_map_name("Sanctuary_P");
    let view = synthetic_view_pose([0.0, 0.0, 90.0], Rotator::default());

    let bad_exposures = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0, 0.0, 1.0, 5.0];
    let bad_dts = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 0.0, 1e9, 0.05];

    let mut step = 1u64;
    for &exp in &bad_exposures {
        for &dt in &bad_dts {
            let snap = synthetic_snapshot(step, Duration::from_millis(step * 16), view, exp);
            let params = drawer.step_live_acoustic_zone(&snap, dt);
            assert_params_finite_and_bounded(params, "extreme dt/exposure");
            step += 1;
        }
    }

    // Direct classifier checks for explicit WwiseSoundVolume reverb/zone hints & Menumap dry bypass.
    assert_eq!(
        PlayDrawer::classify_live_first_hour_acoustic_zone(
            "Menumap",
            0.0,
            Some("Indoor_Cave"),
            Some("Reverb_Cave_Ice"),
            Some(1.0),
            false,
        ),
        FirstHourAcousticZone::OutdoorBlizzard
    );
    assert_eq!(
        PlayDrawer::classify_live_first_hour_acoustic_zone(
            "Glacial_P",
            0.0,
            None,
            None,
            None,
            true,
        ),
        FirstHourAcousticZone::OutdoorBlizzard
    );
    assert_eq!(
        PlayDrawer::classify_live_first_hour_acoustic_zone(
            "Ice_P",
            1.0,
            Some("SoundVolume_Moxxi_Interior"),
            None,
            Some(0.9),
            false,
        ),
        FirstHourAcousticZone::IndoorSanctuaryInterior
    );
    assert_eq!(
        PlayDrawer::classify_live_first_hour_acoustic_zone(
            "Glacial_P",
            1.0,
            Some("SoundVolume_ClaptrapPlace"),
            Some("Reverb_Cave_Ice"),
            Some(1.0),
            false,
        ),
        FirstHourAcousticZone::IndoorCaveMetal
    );
}
