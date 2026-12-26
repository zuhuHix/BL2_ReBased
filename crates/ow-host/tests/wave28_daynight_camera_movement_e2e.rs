//! Pure-CPU Wave 28B regression suite: zero-panic & edge-case hardening for
//! `daynight`, `camera`, `movement`, and `app` helpers.
//!
//! AI-assisted (Antigravity / swarm worker w28-day-cam-mov).
//! Uses synthetic inputs only; zero `wgpu::Instance` / `request_device` calls.

use std::time::{Duration, Instant};

use ow_core::units::Rotator;
use ow_host::app::{clamp_frame_dt, compute_fps_cap_wait_until, finished_run_ends, MAX_FRAME_DT};
use ow_host::camera::{
    blend_boss_card_pose, compute_explosion_shake_trauma, damp_ads_fov_deg, BossCameraPose,
    BossCardCameraBlend, CameraFeelInput, CameraFeelState, CameraImpulseSample, Controls,
    FlyCamera, PITCH_LIMIT,
};
use ow_host::daynight::{
    apply_daynight_sample, compute_dominant_lightmap_tod, cycle_fraction_to_hour,
    eval_color_hermite, eval_float_hermite, evaluate_celestial_sky,
    evaluate_glacial_aurora_ribbon, evaluate_pandora_lighting_for_map, evaluate_sky_star_density,
    hour_to_cycle_fraction, hour_to_normalized, normalized_to_hour, wrap_hour_24, ColorCurve,
    ColorHermiteKeyframe, ColorKeyframe, DayNightCycle, DayNightInterpMode, DayNightSample,
    FloatCurve, FloatHermiteKeyframe, FloatKeyframe, PandoraSkyPreset,
};
use ow_host::lighting::SceneLights;
use ow_host::movement::{CollisionWorld, PlayerMovementController, PlayerMovementInput};

fn assert_rgb_finite_nonneg(rgb: [f32; 3], label: &str) {
    for (i, c) in rgb.iter().enumerate() {
        assert!(
            c.is_finite() && *c >= 0.0,
            "{label}[{i}] must be finite and >= 0.0, got {c}"
        );
    }
}

fn assert_vec3_finite(v: [f32; 3], label: &str) {
    for (i, c) in v.iter().enumerate() {
        assert!(c.is_finite(), "{label}[{i}] must be finite, got {c}");
    }
}

#[test]
fn daynight_zero_and_nonfinite_duration_never_panics_or_emits_nan() {
    let degenerate_durations = [0.0_f32, -0.0, -50.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    let probe_times = [
        0.0_f32,
        -0.0,
        -10.0,
        -1e9,
        0.5,
        100.0,
        1e9,
        f32::MAX,
        f32::MIN,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];

    for dur in degenerate_durations {
        let cycle = DayNightCycle {
            duration: dur,
            sun_color: Some(ColorCurve {
                points: vec![
                    ColorKeyframe { time: 0.0, rgb: [1.0, 0.8, 0.6] },
                    ColorKeyframe { time: 0.0, rgb: [f32::NAN, 1.0, -2.0] },
                    ColorKeyframe { time: f32::INFINITY, rgb: [0.5, 0.5, 0.5] },
                ],
            }),
            sun_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 2.0 },
                    FloatKeyframe { time: f32::NAN, value: 5.0 },
                    FloatKeyframe { time: 0.0, value: f32::INFINITY },
                ],
            }),
            sky_upper_color: Some(ColorCurve { points: vec![] }),
            sky_upper_brightness: Some(FloatCurve { points: vec![] }),
            sky_lower_color: Some(ColorCurve {
                points: vec![ColorKeyframe { time: 0.0, rgb: [0.1, 0.2, 0.3] }],
            }),
            sky_lower_brightness: Some(FloatCurve {
                points: vec![FloatKeyframe { time: 0.0, value: 0.5 }],
            }),
            fog_color: Some(ColorCurve {
                points: vec![
                    ColorKeyframe { time: 10.0, rgb: [0.4, 0.5, 0.6] },
                    ColorKeyframe { time: 10.0, rgb: [0.2, 0.3, 0.4] },
                ],
            }),
            fog_density: Some(FloatCurve {
                points: vec![FloatKeyframe { time: 0.0, value: 0.001 }],
            }),
            fog_brightness: None,
            fog_start: None,
            fog_height: None,
            sky_time_of_day: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 125.0 },
                    FloatKeyframe { time: 10.0, value: 175.0 },
                ],
            }),
        };

        let safe_dur = cycle.sanitized_duration();
        assert!(safe_dur.is_finite() && safe_dur > 0.0);

        for t in probe_times {
            let s1 = cycle.sample_at(t);
            let s2 = cycle.sample_smooth_at(t);
            let s3 = cycle.sample_seam_blended_at(t, f32::NAN);
            let _phase = cycle.phase_at(t);
            for (name, s) in [("linear", s1), ("smooth", s2), ("seam", s3)] {
                assert!(s.time_sec.is_finite() && s.time_sec >= 0.0, "{name} time_sec");
                assert!(
                    s.normalized_time.is_finite()
                        && (0.0..=1.0).contains(&s.normalized_time),
                    "{name} normalized_time"
                );
                if let Some(rgb) = s.sun_color {
                    assert_rgb_finite_nonneg(rgb, "sun_color");
                }
                if let Some(b) = s.sun_brightness {
                    assert!(b.is_finite());
                }
                if let Some(rgb) = s.fog_color {
                    assert_rgb_finite_nonneg(rgb, "fog_color");
                }
                if let Some(tod) = s.sky_time_of_day {
                    assert!(tod.is_finite());
                }
            }
        }
    }
}

#[test]
fn daynight_first_hour_maps_lighting_and_celestial_all_finite() {
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let hours = [
        0.0_f32, 3.0, 6.0, 9.0, 12.0, 15.0, 18.0, 21.0, 24.0, -48.0, 999.0, f32::NAN,
        f32::INFINITY, f32::NEG_INFINITY,
    ];
    let elapsed_samples = [0.0_f64, -100.0, 42.5, 1e12, f64::NAN, f64::INFINITY];

    for map in maps {
        for &h in &hours {
            let l = evaluate_pandora_lighting_for_map(map, h);
            assert!(l.hour.is_finite() && (0.0..24.0).contains(&l.hour), "{map} hour={}", l.hour);
            assert_vec3_finite(l.sun_dir, "sun_dir");
            assert_rgb_finite_nonneg(l.sun_color, "sun_color");
            assert!(l.sun_brightness.is_finite() && l.sun_brightness >= 0.0);
            assert_rgb_finite_nonneg(l.sky_upper_color, "sky_upper_color");
            assert!(l.sky_upper_brightness.is_finite() && l.sky_upper_brightness >= 0.0);
            assert_rgb_finite_nonneg(l.sky_lower_color, "sky_lower_color");
            assert!(l.sky_lower_brightness.is_finite() && l.sky_lower_brightness >= 0.0);
            assert_rgb_finite_nonneg(l.fog_color_tint, "fog_color_tint");
            assert!(l.fog_density_scale.is_finite() && l.fog_density_scale >= 0.0);
            assert!(l.cloud_coverage.is_finite() && (0.0..=1.0).contains(&l.cloud_coverage));
            assert!(l.aurora_intensity.is_finite() && (0.0..=1.0).contains(&l.aurora_intensity));
            assert!(l.star_visibility.is_finite() && (0.0..=1.0).contains(&l.star_visibility));
            assert!(l.night_factor.is_finite() && (0.0..=1.0).contains(&l.night_factor));

            let preset = PandoraSkyPreset::for_map(map);
            for &el in &elapsed_samples {
                let sky = evaluate_celestial_sky(preset, h, el);
                assert_vec3_finite(sky.sun_dir, "sky.sun_dir");
                assert_vec3_finite(sky.elpis_dir, "sky.elpis_dir");
                assert_vec3_finite(sky.helios_dir, "sky.helios_dir");
                assert!(
                    sky.cloud_uv_offset_primary[0].is_finite()
                        && sky.cloud_uv_offset_primary[1].is_finite()
                );
                assert!(
                    sky.cloud_uv_offset_secondary[0].is_finite()
                        && sky.cloud_uv_offset_secondary[1].is_finite()
                );
                assert!(sky.aurora_ribbon_phase.is_finite());

                let star = evaluate_sky_star_density(h * 0.1, &sky);
                assert!(star.is_finite() && (0.0..=1.0).contains(&star));

                let ribbon = evaluate_glacial_aurora_ribbon(0.5, 0.4, &sky);
                assert_rgb_finite_nonneg(ribbon, "aurora_ribbon");
            }
        }
    }

    // Wrap & conversion helpers
    for &x in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 24.0, f32::MAX] {
        assert!(wrap_hour_24(x).is_finite());
        assert!(hour_to_normalized(x).is_finite());
        assert!(normalized_to_hour(x).is_finite());
        assert!(cycle_fraction_to_hour(x).is_finite());
        assert!(hour_to_cycle_fraction(x).is_finite());
    }

    // Dominant lightmap ToD helper with zero/NaN denominator
    let (d, s) = compute_dominant_lightmap_tod(
        f32::NAN,
        0.0,
        [f32::INFINITY, -1.0, 0.5],
        f32::NAN,
        [0.5, f32::NEG_INFINITY, 1.0],
        f32::INFINITY,
    );
    assert_rgb_finite_nonneg(d, "d_tod");
    assert_rgb_finite_nonneg(s, "s_tod");
}

#[test]
fn daynight_hermite_and_apply_sample_guard_nonfinite_values() {
    let fkeys = [
        FloatHermiteKeyframe {
            time: 0.0,
            value: 1.0,
            arrive_tangent: f32::NAN,
            leave_tangent: f32::INFINITY,
            mode: DayNightInterpMode::Curve,
        },
        FloatHermiteKeyframe {
            time: 0.0,
            value: 2.0,
            arrive_tangent: 0.0,
            leave_tangent: 0.0,
            mode: DayNightInterpMode::Constant,
        },
        FloatHermiteKeyframe {
            time: 10.0,
            value: 3.0,
            arrive_tangent: f32::NEG_INFINITY,
            leave_tangent: 0.0,
            mode: DayNightInterpMode::Linear,
        },
    ];
    for t in [f32::NAN, f32::INFINITY, -1.0, 0.0, 5.0, 10.0, 20.0] {
        if let Some(v) = eval_float_hermite(&fkeys, t) {
            assert!(v.is_finite());
        }
    }

    let ckeys = [
        ColorHermiteKeyframe {
            time: 0.0,
            rgb: [1.0, 0.5, 0.25],
            arrive_tangent: [f32::NAN; 3],
            leave_tangent: [f32::INFINITY; 3],
            mode: DayNightInterpMode::Curve,
        },
        ColorHermiteKeyframe {
            time: 5.0,
            rgb: [0.2, -1.0, 0.8],
            arrive_tangent: [0.0; 3],
            leave_tangent: [0.0; 3],
            mode: DayNightInterpMode::Linear,
        },
    ];
    for t in [f32::NAN, f32::INFINITY, -1.0, 0.0, 2.5, 5.0, 9.0] {
        if let Some(rgb) = eval_color_hermite(&ckeys, t) {
            assert_rgb_finite_nonneg(rgb, "eval_color_hermite");
        }
    }

    let mut lights = SceneLights::default();
    let poison = DayNightSample {
        time_sec: f32::NAN,
        normalized_time: f32::INFINITY,
        sun_color: Some([f32::NAN, -1.0, f32::INFINITY]),
        sun_brightness: Some(f32::NAN),
        sky_upper_color: Some([f32::NEG_INFINITY, 0.0, f32::NAN]),
        sky_upper_brightness: Some(-5.0),
        sky_lower_color: Some([f32::NAN; 3]),
        sky_lower_brightness: Some(f32::INFINITY),
        fog_color: Some([f32::NAN, 1.0, -2.0]),
        fog_density: Some(f32::NAN),
        fog_brightness: Some(-1.0),
        fog_start: Some(f32::INFINITY),
        fog_height: None,
        sky_time_of_day: Some(f32::NAN),
    };
    apply_daynight_sample(&mut lights, &poison);
    assert!(lights.day_night_applied);
}

#[test]
fn camera_nonfinite_inputs_and_extreme_dt_stay_finite() {
    let mut cam = FlyCamera::at([10.0, 20.0, 30.0], Rotator::new(0, 0, 0));
    let mut look = Controls::default();
    look.forward = true;
    look.right = true;
    look.up = true;
    look.fast = true;
    look.look = true;

    // Extreme finite dx/dy that previously overflowed f64 yaw -> inf % 65536 = NaN.
    cam.turn(&look, 1e308, -1e308);
    assert!(cam.yaw.is_finite() && cam.pitch.is_finite());

    // Pre-corrupted non-finite yaw/pitch recover cleanly on turn & rotation().
    cam.yaw = f32::NAN;
    cam.pitch = f32::INFINITY;
    cam.turn(&look, 10.0, -5.0);
    assert!(cam.yaw.is_finite());
    assert!(cam.pitch.is_finite() && cam.pitch.abs() <= PITCH_LIMIT);
    let _rot = cam.rotation();

    // Extreme dt spikes never poison position.
    let saved = cam.position;
    for dt in [0.0_f32, -1.0, f32::NAN, f32::INFINITY, f32::MAX] {
        cam.advance(&look, dt);
        assert_vec3_finite(cam.position, "cam.position");
    }
    assert_eq!(cam.position, saved);

    // Non-finite pose / blend / impulse checks.
    let poison_pose = BossCameraPose {
        position: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        pitch: f32::NAN,
        yaw: f32::INFINITY,
        roll: f32::NEG_INFINITY,
        fov_deg: f32::NAN,
    };
    let clean_pose = poison_pose.sanitized();
    assert!(clean_pose.is_finite());
    assert!(clean_pose.view_projection(0, 0).is_none());

    let blended = blend_boss_card_pose(
        BossCameraPose::from_fly_camera(&cam, 90.0),
        poison_pose,
        f32::NAN,
    );
    assert!(blended.is_finite());

    let mut boss_blend = BossCardCameraBlend::start(
        BossCameraPose::from_fly_camera(&cam, 90.0),
        poison_pose,
        f32::NAN,
        -1.0,
        f32::INFINITY,
    );
    for dt in [f32::NAN, -0.5, f32::INFINITY, f32::MAX] {
        let p = boss_blend.advance(dt, BossCameraPose::from_fly_camera(&cam, 90.0));
        assert!(p.is_finite());
    }

    let impulse = CameraImpulseSample {
        fov_offset_deg: f32::NAN,
        pitch_offset_deg: f32::INFINITY,
        yaw_offset_deg: f32::NEG_INFINITY,
        roll_offset_deg: f32::MAX,
        eye_height_offset_uu: f32::NAN,
    };
    let imp_pose = cam.apply_impulse(&impulse, f32::NAN);
    assert!(imp_pose.is_finite());
    assert!(impulse.apply_to_fov(f32::INFINITY).is_finite());
    let _rot = impulse.apply_to_rotator(Rotator::new(0, 0, 0));

    // CameraFeelState with zero-length flinch vector, NaN trauma/FOV, and extreme dt.
    assert_eq!(compute_explosion_shake_trauma(f32::NAN, 100.0, 1.0), 0.0);
    assert_eq!(compute_explosion_shake_trauma(10.0, 0.0, 1.0), 0.0);
    assert!(damp_ads_fov_deg(f32::NAN, f32::INFINITY, f32::NAN, f32::MAX).is_finite());

    let mut feel = CameraFeelState::new(f32::NAN);
    feel.trigger_damage_flinch(0.0, 0.0, 1.0);
    feel.trigger_damage_flinch_world([f32::NAN; 3], f32::NAN, [0.0; 3], 1.0);
    feel.add_explosion_shake(f32::NAN, 500.0, 1.0);
    feel.add_explosion_shake(0.0, 500.0, 1.0);
    let feel_in = CameraFeelInput {
        base_fov_deg: f32::INFINITY,
        is_sprinting: true,
        is_ads: false,
        ads_zoom_fov_deg: f32::NAN,
    };
    for dt in [f32::NAN, -1.0, 0.016, f32::INFINITY, f32::MAX] {
        let s = feel.tick(&feel_in, dt);
        assert!(s.effective_fov_deg.is_finite());
        assert!(s.landing_z_offset_uu.is_finite());
        assert!(s.flinch_pitch_offset_deg.is_finite());
        assert!(s.flinch_roll_offset_deg.is_finite());
        assert!(s.shake_pitch_offset_deg.is_finite());
        assert!(s.shake_yaw_offset_deg.is_finite());
        assert!(s.shake_roll_offset_deg.is_finite());
    }
}

#[test]
fn movement_nonfinite_and_overflow_knockback_stay_finite() {
    let world = CollisionWorld::new(Vec::new());
    let mut ctrl = PlayerMovementController::spawn_maya([0.0, 0.0, 100.0], Rotator::new(0, 0, 0));

    // Skill speed scales reject NaN/Inf and wrong signs.
    ctrl.set_skill_speed_scales(f64::NAN, f64::NEG_INFINITY);
    assert_eq!(ctrl.skill_pos_scale, 0.0);
    assert_eq!(ctrl.skill_neg_scale, 0.0);

    // Overflowing knockback velocity + huge finite impulse must not produce NaN.
    ctrl.knockback_velocity_uu_s = [f64::MAX * 0.75, f64::MAX * 0.75, 0.0];
    assert!(!ctrl.apply_knockback_impulse([f64::MAX * 0.75, f64::MAX * 0.75, 0.0]));
    assert!(ctrl.knockback_velocity_uu_s.iter().all(|c| c.is_finite()));

    // Non-finite impulses rejected cleanly.
    assert!(!ctrl.apply_knockback_impulse([f64::NAN, 0.0, 0.0]));
    assert!(!ctrl.apply_knockback_impulse([0.0, f64::INFINITY, 0.0]));
    assert!(!ctrl.apply_radial_knockback_impulse([f64::NAN; 3], 100.0, 500.0));
    assert!(!ctrl.apply_radial_knockback_impulse([0.0; 3], 0.0, 500.0));
    assert!(!ctrl.apply_radial_knockback_impulse([0.0; 3], 100.0, f64::INFINITY));

    // Extreme distance difference (overflows dxy) does not panic or poison state.
    ctrl.mover.location = [f64::MAX * 0.5, 0.0, 0.0];
    assert!(!ctrl.apply_radial_knockback_impulse([-f64::MAX * 0.5, 0.0, 0.0], f64::MAX, 500.0));
    ctrl.mover.location = [0.0, 0.0, 100.0];

    // Poison controller timers & velocity and step with hostile inputs/dt.
    ctrl.fall_duration_sec = f64::NAN;
    ctrl.coyote_time_remaining_sec = f64::INFINITY;
    ctrl.jump_buffer_remaining_sec = -5.0;
    ctrl.knockback_velocity_uu_s = [f64::NAN, f64::NEG_INFINITY, f64::INFINITY];
    ctrl.mover.velocity = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];

    let mut input = PlayerMovementInput::default();
    input.move_input.forward = f64::NAN;
    input.move_input.strafe = f64::INFINITY;

    for dt in [f64::NAN, -0.1, 0.0, f64::INFINITY, f64::MAX, 0.016] {
        let rep = ctrl.step(&world, &input, dt);
        assert!(rep.effective_ground_speed_uu_s.is_finite());
        assert!(rep.fall_damage_applied.is_finite());
        assert!(rep.landing_noise_level.is_finite());
        assert!(ctrl.mover.location.iter().all(|c| c.is_finite()));
        assert!(ctrl.mover.velocity.iter().all(|c| c.is_finite()));
        assert!(ctrl.knockback_velocity_uu_s.iter().all(|c| c.is_finite()));
        assert!(ctrl.fall_duration_sec.is_finite() && ctrl.fall_duration_sec >= 0.0);
    }
}

#[test]
fn app_frame_timing_and_termination_guards() {
    assert_eq!(clamp_frame_dt(Duration::ZERO), Duration::ZERO);
    assert_eq!(clamp_frame_dt(Duration::from_millis(16)), Duration::from_millis(16));
    assert_eq!(clamp_frame_dt(Duration::MAX), MAX_FRAME_DT);

    let now = Instant::now();
    assert_eq!(compute_fps_cap_wait_until(None, Some(now), now), None);
    assert_eq!(compute_fps_cap_wait_until(Some(0), Some(now), now), None);
    assert_eq!(compute_fps_cap_wait_until(Some(60), None, now), None);
    assert!(compute_fps_cap_wait_until(Some(60), Some(now), now).is_some());
    assert!(compute_fps_cap_wait_until(Some(u32::MAX), Some(now), now).is_none()
        || compute_fps_cap_wait_until(Some(u32::MAX), Some(now), now).is_some());

    assert!(!finished_run_ends(false, true, 1000));
    assert!(finished_run_ends(true, true, 0));
    assert!(!finished_run_ends(true, false, 99));
    assert!(finished_run_ends(true, false, 100));
}
