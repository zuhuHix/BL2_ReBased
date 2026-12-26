//! Wave 32 synthetic E2E tests:
//! 1. Live night-sky aurora borealis wiring (`daynight.rs` -> `PlayDrawer` -> `AuroraSkyParams`,
//!    with strict `0.0` daytime emission and NaN sanitization).
//! 2. Live `CameraFeelState` (landing impact, sprint FOV kick, damage flinch, recoil/explosion)
//!    and `BossCardCameraBlend` / `BossCameraPose` smooth evaluation in `PlayDrawer` with finite
//!    clamped bounds under extreme `dt`/`NaN` inputs and clean reset on map load/travel.
//! 3. `fast_travel_station/scan.rs` infallible blank/procedural RGBA texture construction via
//!    `TextureAsset::blank_rgba` / `TextureAsset::from_rgba` (zero `.expect()`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Status: **UNVERIFIED** host calibration.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_assets::texture::{PixelFormat, TextureAsset};
use ow_core::units::Rotator;
use ow_host::camera::{
    BossCameraPose, BossCardCameraBlend, CAMERA_FOV_MAX_DEG, CAMERA_FOV_MIN_DEG, CameraFeelInput,
    CameraFeelState, CameraImpulseSample, DAMAGE_FLINCH_MAX_DEG, LANDING_DIP_MAX_UU, PITCH_LIMIT,
    SPRINT_FOV_KICK_DEG,
};
use ow_host::movement::collide::CollisionWorld;
use ow_host::daynight::{
    CelestialSkyState, DayNightCycle, FloatCurve, FloatKeyframe, PandoraSkyPreset,
    evaluate_pandora_lighting,
};
use ow_host::fast_travel_station::{
    build_console_pad_texture, build_data_beam_texture, build_projector_lens_texture,
    rasterize_holo_banner_texture,
};
use ow_host::lighting::SceneLights;
use ow_host::movement::{MovementParams, Mover};
use ow_host::overlay::{BossIntroCardTheme, BossIntroCardView, DirectionalDamageArc};
use ow_host::play::{PlayDrawReport, PlayDrawer, PlayStats, PlayWorld};
use ow_host::render::{AuroraSkyParams, Drawer, Lighting};
use ow_host::sim::{Simulation, Snapshot, ViewPose};
use ow_host::story_actors::StoryActorDrawInstance;

fn synthetic_day_night_cycle(duration: f32) -> DayNightCycle {
    DayNightCycle {
        duration,
        sun_color: None,
        sun_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 3.5,
                },
                FloatKeyframe {
                    time: duration * 0.5,
                    value: 0.0,
                },
                FloatKeyframe {
                    time: duration,
                    value: 3.5,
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
        sky_time_of_day: None,
    }
}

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

fn synthetic_snapshot(step: u64, sim_time: Duration, view: ViewPose) -> Snapshot {
    let mut snap = Snapshot::default();
    snap.step = step;
    snap.sim_time = sim_time;
    snap.view = Some(view);
    snap
}

#[test]
fn wave32_daytime_aurora_is_strictly_zero_and_nighttime_aurora_propagates() {
    let cycle = synthetic_day_night_cycle(200.0);

    // 1. Daytime anchor (t = 0.0 s -> normalized 0.0 -> 12.0h noon): strict 0.0 aurora emission.
    let day_report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut day_drawer = PlayDrawer::new_headless(day_report)
        .with_map_name("Glacial_P")
        .with_day_night(SceneLights::default(), cycle.clone(), 0.0);
    assert!(day_drawer.advance_day_night_live(0.016));
    let day_aurora = day_drawer.active_aurora_sky_params();
    assert_eq!(
        day_aurora.intensity, 0.0,
        "daytime aurora intensity must be strictly 0.0 for bit-identical daytime sky"
    );

    // 2. Nighttime anchor (t = 100.0 s -> normalized 0.5 -> 0.0h midnight): smooth active aurora.
    let night_report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut night_drawer = PlayDrawer::new_headless(night_report)
        .with_map_name("Glacial_P")
        .with_day_night(SceneLights::default(), cycle, 100.0);
    assert!(night_drawer.advance_day_night_live(0.016));
    let night_aurora = night_drawer.active_aurora_sky_params();
    assert!(
        night_aurora.intensity > 0.5 && night_aurora.intensity <= 2.0,
        "midnight Glacial_P aurora intensity should be active, got {}",
        night_aurora.intensity
    );
    assert!(night_aurora.primary_rgb.iter().all(|c| c.is_finite()));
    assert!(night_aurora.secondary_rgb.iter().all(|c| c.is_finite()));
    assert!(
        night_aurora.primary_rgb[1] > 0.5,
        "Glacial_P primary aurora should carry emerald-cyan green channel"
    );
    assert!(
        (0.0..1.0).contains(&night_aurora.ribbon_phase),
        "ribbon phase must wrap cleanly into [0, 1), got {}",
        night_aurora.ribbon_phase
    );
}

#[test]
fn wave32_aurora_resolver_sanitizes_nan_and_inf_and_preserves_zero_daytime() {
    let mut lit = Lighting::viewer();
    // Default viewer lighting has zero aurora -> strict 0.0.
    assert_eq!(PlayDrawer::resolve_aurora_sky_params(&lit).intensity, 0.0);

    // Non-finite aurora fields sanitize cleanly without panics or NaN.
    let bad = AuroraSkyParams {
        primary_rgb: [f32::NAN, f32::INFINITY, -2.0],
        secondary_rgb: [f32::NEG_INFINITY, 0.5, f32::NAN],
        ribbon_phase: f32::NAN,
        intensity: f32::NAN,
    }
    .sanitized();
    assert_eq!(bad.intensity, 0.0);
    assert_eq!(bad.ribbon_phase, 0.0);
    assert!(bad.primary_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
    assert!(bad.secondary_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));

    // Tiny sub-threshold aurora intensity clamps strictly to 0.0.
    let atmo = evaluate_pandora_lighting(PandoraSkyPreset::ArcticGlacial, 12.0);
    let mut tiny_sky = CelestialSkyState::from_atmosphere(&atmo, 0.0);
    tiny_sky.aurora_intensity = 1e-6;
    tiny_sky.aurora_primary_rgb = [0.2, 0.9, 0.7];
    tiny_sky.aurora_secondary_rgb = [0.4, 0.3, 0.9];
    tiny_sky.aurora_ribbon_phase = 0.25;
    lit = lit.with_celestial_sky(&tiny_sky);
    assert_eq!(PlayDrawer::resolve_aurora_sky_params(&lit).intensity, 0.0);
}

#[test]
fn wave32_live_camera_feel_sprint_landing_damage_and_map_reset() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report).with_map_name("Glacial_P");
    let base_view = synthetic_view_pose([100.0, 200.0, 80.0], Rotator::new(0, 8192, 0));

    // 1. Idle frame stays bit-identical to player aim.
    let snap0 = synthetic_snapshot(1, Duration::from_millis(16), base_view);
    drawer.snapshot(&snap0);
    assert_eq!(drawer.current_view_pose(), Some(base_view));
    assert_eq!(drawer.active_camera_feel_fov_offset_deg(), 0.0);

    // 2. Sprinting smoothly widens FOV kick without blocking manual player yaw/pitch aim.
    let aimed_view = synthetic_view_pose([120.0, 200.0, 80.0], Rotator::new(1200, 12000, 0));
    let mut sprint_snap = synthetic_snapshot(2, Duration::from_millis(116), aimed_view);
    sprint_snap.player_sprinting = true;
    drawer.snapshot(&sprint_snap);
    let sprint_fov_kick = drawer.active_camera_feel_fov_offset_deg();
    assert!(
        sprint_fov_kick > 0.5 && sprint_fov_kick <= SPRINT_FOV_KICK_DEG + 1e-4,
        "sprint FOV kick should be positive and bounded, got {sprint_fov_kick}"
    );
    let after_sprint = drawer.current_view_pose().unwrap_or(base_view);
    assert_eq!(
        after_sprint.rotation.yaw, aimed_view.rotation.yaw,
        "sprint feel must never block manual player yaw aim"
    );

    // 3. Landing impact & directional damage produce bounded finite dip + flinch.
    let dip = drawer.trigger_camera_landing_impact(600.0);
    assert!(dip >= 4.0 && dip <= LANDING_DIP_MAX_UU);
    let mut dmg_snap = synthetic_snapshot(3, Duration::from_millis(148), aimed_view);
    dmg_snap.directional_damage.push(DirectionalDamageArc {
        relative_yaw_rad: 1.2,
        alpha: 1.0,
        is_shield_hit: false,
    });
    drawer.snapshot(&dmg_snap);
    let feel = drawer.active_camera_feel_sample();
    let impulse = drawer.active_camera_impulse_sample();
    assert!(feel.is_finite());
    assert!(impulse.is_finite());
    assert!(feel.landing_z_offset_uu < 0.0 && feel.landing_z_offset_uu >= -LANDING_DIP_MAX_UU);
    assert!(feel.flinch_roll_offset_deg.abs() <= DAMAGE_FLINCH_MAX_DEG + 1e-4);

    // 4. Map transition cleanly resets camera feel & boss blend state.
    let _ = drawer.reset_for_map_transition("Sanctuary_P", None, None, false);
    assert_eq!(drawer.active_camera_feel_fov_offset_deg(), 0.0);
    assert!(!drawer.is_boss_card_camera_blend_active());
    let reset_feel = drawer.active_camera_feel_sample();
    assert_eq!(reset_feel.landing_z_offset_uu, 0.0);
    assert_eq!(reset_feel.sprint_fov_kick_deg, 0.0);
}

#[test]
fn wave32_boss_card_camera_blend_smooth_and_releases_back_to_player_aim() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report).with_map_name("Glacial_P");
    let player_view = synthetic_view_pose([0.0, 0.0, 90.0], Rotator::new(0, 0, 0));

    let boss_actor = StoryActorDrawInstance {
        id: "knuckledragger_boss".to_string(),
        archetype: StoryActorArchetype::BossKnuckleDragger,
        feet_pos_uu: [420.0, 60.0, 0.0],
        yaw_rad: std::f32::consts::PI,
        scale_mul: 1.0,
        anim_role: StoryAnimRole::TitleCard,
        anim_time_sec: 0.2,
        visible: true,
        emissive_tint: [0.0; 3],
        matinee_driven: false,
    };
    let card = BossIntroCardView {
        boss_id: "knuckledragger".to_string(),
        title: "KNUCKLE DRAGGER".to_string(),
        tagline: "Ape-like monster".to_string(),
        theme: BossIntroCardTheme::ArcticBeast,
        progress: 0.15,
        freeze_alpha: 0.0,
    };

    // Frame 1: Boss card starts -> smooth blend activates.
    let mut s1 = synthetic_snapshot(1, Duration::from_millis(100), player_view);
    s1.boss_intro_card = Some(card.clone());
    s1.story_actors.push(boss_actor.clone());
    drawer.snapshot(&s1);
    assert!(drawer.is_boss_card_camera_blend_active());
    let v1 = drawer.current_view_pose().unwrap_or(player_view);
    let fov1 = drawer.current_title_card_fov_deg().unwrap_or(0.0);
    assert!(v1.eye.iter().all(|c| c.is_finite()));
    assert!((40.0..=125.0).contains(&fov1));

    // Frame 2: Mid-blend advances smoothly toward boss framing.
    let mut s2 = synthetic_snapshot(2, Duration::from_millis(300), player_view);
    s2.boss_intro_card = Some(card);
    s2.story_actors.push(boss_actor);
    drawer.snapshot(&s2);
    let v2 = drawer.current_view_pose().unwrap_or(player_view);
    assert!(v2.eye.iter().all(|c| c.is_finite()));
    assert_ne!(
        v2.eye, player_view.eye,
        "boss blend should move camera smoothly toward boss"
    );

    // Card clears while player manually aims elsewhere -> blend releases cleanly to new aim.
    let new_player_aim = synthetic_view_pose([10.0, -25.0, 90.0], Rotator::new(600, 16384, 0));
    let mut t_ms = 500u64;
    for step in 3..=25 {
        t_ms += 200;
        let s = synthetic_snapshot(step, Duration::from_millis(t_ms), new_player_aim);
        drawer.snapshot(&s);
    }
    assert!(
        !drawer.is_boss_card_camera_blend_active(),
        "boss card camera blend must release cleanly after blend-out"
    );
    let final_view = drawer.current_view_pose().unwrap_or(player_view);
    assert_eq!(final_view.rotation.yaw, new_player_aim.rotation.yaw);
    assert_eq!(final_view.rotation.pitch, new_player_aim.rotation.pitch);
}

#[test]
fn wave32_camera_feel_and_boss_blend_stay_finite_under_extreme_dt_and_nan() {
    let mut feel = CameraFeelState::new(f32::NAN);
    assert!(feel.base_fov_deg().is_finite());
    let _ = feel.trigger_landing_dip(f32::NAN);
    let _ = feel.trigger_landing_dip(f32::INFINITY);
    feel.trigger_damage_flinch(f32::NAN, f32::INFINITY, f32::NAN);
    let _ = feel.add_explosion_shake(f32::NAN, -10.0, f32::INFINITY);

    let bad_input = CameraFeelInput {
        base_fov_deg: f32::NAN,
        is_sprinting: true,
        is_ads: false,
        ads_zoom_fov_deg: f32::NEG_INFINITY,
    };
    for dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 0.0, 1e9] {
        let sample = feel.tick(&bad_input, dt);
        assert!(sample.is_finite(), "sample must stay finite for dt={dt}");
        assert!(
            (10.0..=CAMERA_FOV_MAX_DEG).contains(&sample.effective_fov_deg),
            "effective FOV out of bounds: {}",
            sample.effective_fov_deg
        );
    }

    let nan_pose = BossCameraPose {
        position: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        pitch: f32::INFINITY,
        yaw: f32::NAN,
        roll: f32::NEG_INFINITY,
        fov_deg: f32::NAN,
    };
    let good_pose =
        BossCameraPose::from_eye_rotator_fov([50.0, 0.0, 80.0], Rotator::default(), 75.0);
    let mut blend = BossCardCameraBlend::start(nan_pose, good_pose, f32::NAN, -1.0, f32::INFINITY);
    for dt in [f32::NAN, -1.0, f32::INFINITY, 0.25, 1e6] {
        let p = blend.advance(dt, nan_pose);
        assert!(p.is_finite(), "blended pose must stay finite for dt={dt}");
        assert!(p.pitch.abs() <= PITCH_LIMIT);
        assert!((CAMERA_FOV_MIN_DEG..=CAMERA_FOV_MAX_DEG).contains(&p.fov_deg));
    }

    let nan_impulse = CameraImpulseSample {
        fov_offset_deg: f32::NAN,
        pitch_offset_deg: f32::INFINITY,
        yaw_offset_deg: f32::NEG_INFINITY,
        roll_offset_deg: f32::NAN,
        eye_height_offset_uu: f32::INFINITY,
    };
    let (eye, rot) =
        nan_impulse.apply_to_eye_and_rotator([f32::NAN, 10.0, 20.0], Rotator::new(99999, 0, 0));
    assert!(eye.iter().all(|c| c.is_finite()));
    assert!(rot.pitch.abs() <= PITCH_LIMIT as i32);
}

#[test]
fn wave32_fast_travel_scan_infallible_blank_and_procedural_textures() {
    // Direct TextureAsset::blank_rgba infallible paths (valid + zero/invalid fallback).
    let blank_ok = TextureAsset::blank_rgba(4, 4);
    assert_eq!(blank_ok.format, PixelFormat::A8R8G8B8);
    assert_eq!(blank_ok.mips.len(), 1);
    assert_eq!(blank_ok.mips[0].width, 4);
    assert_eq!(blank_ok.mips[0].height, 4);
    assert_eq!(blank_ok.mips[0].rgba.len(), 64);

    let blank_zero = TextureAsset::blank_rgba(0, 0);
    assert_eq!(blank_zero.mips.len(), 1);
    assert_eq!(blank_zero.mips[0].width, 1);
    assert_eq!(blank_zero.mips[0].height, 1);
    assert_eq!(blank_zero.mips[0].rgba, vec![0, 0, 0, 0]);

    // Fast Travel scan procedural textures (backed by infallible TextureAsset::from_rgba / blank_rgba).
    let lens = build_projector_lens_texture("procedural.ft.lens");
    assert_eq!(lens.path, "procedural.ft.lens");
    assert_eq!(lens.mips[0].width, 64);
    assert_eq!(lens.mips[0].height, 64);
    assert_eq!(lens.mips[0].rgba.len(), 64 * 64 * 4);

    let beam = build_data_beam_texture("procedural.ft.beam");
    assert_eq!(beam.mips[0].rgba.len(), 64 * 64 * 4);

    let pad = build_console_pad_texture("procedural.ft.pad");
    assert_eq!(pad.mips[0].width, 128);
    assert_eq!(pad.mips[0].rgba.len(), 128 * 128 * 4);

    let banner = rasterize_holo_banner_texture("procedural.ft.banner", "SANCTUARY");
    assert_eq!(banner.path, "procedural.ft.banner");
    assert_eq!(banner.mips[0].width, 512);
    assert_eq!(banner.mips[0].height, 128);
    assert_eq!(banner.mips[0].rgba.len(), 512 * 128 * 4);

    let empty_banner = rasterize_holo_banner_texture("procedural.ft.empty", "");
    assert_eq!(empty_banner.mips[0].rgba.len(), 512 * 128 * 4);
}
