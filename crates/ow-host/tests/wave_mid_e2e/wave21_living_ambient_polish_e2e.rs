//! Wave 21 #2 — First-Hour Living Atmosphere & Story NPC Idle Liveliness E2E tests.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Covers:
//! - Sanctuary neon/hologram flicker bounds, determinism, & non-lockstep phase separation
//!   (`Moxxi's`, `Zed's`, `Marcus Munitions`, `Scooter's Catch-A-Ride`, `Crazy Earl's Slit`).
//! - Southern Shelf burning-ship embers & Liar's Berg chimney smoke + `shelter_01` attenuation.
//! - Three Horns (`Ice_P`) ground-level crosswind snow-drift sheets & indoor shelter suppression.
//! - Story NPC idle liveliness state machine (`IdleBreathing`, `LookAtNearbyPlayer`,
//!   `AmbientGesture`, `ShopkeeperBeckon`, `Tinkering`), smooth cooldowns, distance hysteresis,
//!   and `SkelControlLookAt`-respecting neck yaw/pitch clamping across all 10 named story NPCs.
//! - Strict NaN/Inf/zero-dt safety and `Send + Sync` thread-safety bounds.

use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_host::ambient_vfx::{
    AmbientVfxState, CoastalEmberSmokeProfile, CoastalEmberSmokeSample, CoastalPlumeKind,
    SanctuarySignFlickerProfile, SanctuarySignFlickerSample, SanctuarySignKind,
    WindDriftSnowProfile, WindDriftSnowSample,
};
use ow_host::story_actors::{
    CLAPTRAP_LOOK_AT_MAX_PITCH_DEG, NPC_IDLE_MAX_HEAD_PITCH_DEG_CAP, NPC_IDLE_MAX_HEAD_YAW_DEG_CAP,
    NpcIdleBehaviorState, NpcIdleGazeAngles, NpcIdleLivelinessProfile, NpcIdleScheduleController,
    StoryActorDrawInstance, compute_clamped_head_gaze,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn wave21_types_are_send_and_sync() {
    assert_send_sync::<SanctuarySignKind>();
    assert_send_sync::<SanctuarySignFlickerProfile>();
    assert_send_sync::<SanctuarySignFlickerSample>();
    assert_send_sync::<CoastalPlumeKind>();
    assert_send_sync::<CoastalEmberSmokeProfile>();
    assert_send_sync::<CoastalEmberSmokeSample>();
    assert_send_sync::<WindDriftSnowProfile>();
    assert_send_sync::<WindDriftSnowSample>();
    assert_send_sync::<NpcIdleBehaviorState>();
    assert_send_sync::<NpcIdleLivelinessProfile>();
    assert_send_sync::<NpcIdleGazeAngles>();
    assert_send_sync::<NpcIdleScheduleController>();
}

#[test]
fn sanctuary_neon_flicker_is_deterministic_bounded_and_non_lockstep() {
    let profiles = SanctuarySignFlickerProfile::all_sanctuary_signs();
    assert_eq!(profiles.len(), 5);

    let expected_kinds = [
        SanctuarySignKind::Moxxis,
        SanctuarySignKind::Zeds,
        SanctuarySignKind::MarcusMunitions,
        SanctuarySignKind::ScootersCatchARide,
        SanctuarySignKind::CrazyEarlsSlit,
    ];
    for (p, &kind) in profiles.iter().zip(&expected_kinds) {
        assert_eq!(p.kind, kind);

        let mut saw_flicker = false;
        let mut saw_steady = false;
        let mut min_scale = f32::INFINITY;
        let mut max_scale = f32::NEG_INFINITY;

        for step in 0..400 {
            let t = step as f32 * 0.05;
            let s1 = p.evaluate(t);
            let s2 = p.evaluate(t);
            assert_eq!(s1, s2, "sign {kind:?} evaluation must be deterministic at t={t}");

            assert!(s1.intensity_scale.is_finite());
            assert!(
                s1.intensity_scale >= p.min_intensity_floor - 1e-5
                    && s1.intensity_scale <= 1.0 + p.hum_amplitude + 1e-5,
                "sign {kind:?} intensity_scale {} out of bounds [{}, {}]",
                s1.intensity_scale,
                p.min_intensity_floor,
                1.0 + p.hum_amplitude
            );
            assert!(s1.emissive_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
            assert!(s1.hum_phase_01.is_finite() && (0.0..=1.0).contains(&s1.hum_phase_01));

            min_scale = min_scale.min(s1.intensity_scale);
            max_scale = max_scale.max(s1.intensity_scale);
            if s1.is_flickering {
                saw_flicker = true;
            } else {
                saw_steady = true;
            }
        }
        assert!(saw_flicker, "sign {kind:?} must exhibit occasional warm tube flicker");
        assert!(saw_steady, "sign {kind:?} must remain steady most of the cycle");
        assert!(
            max_scale - min_scale > 0.12,
            "sign {kind:?} should visibly modulate intensity: min={min_scale} max={max_scale}"
        );
    }

    // Verify AmbientVfxState helper agrees with direct profile evaluation and signs don't lockstep.
    let mut state = AmbientVfxState::empty();
    state.step(0.25);
    let all = state.evaluate_all_sanctuary_signs();
    assert_eq!(
        all[0],
        state.evaluate_sanctuary_sign_flicker(SanctuarySignKind::Moxxis)
    );
    assert_ne!(
        all[0].hum_phase_01, all[1].hum_phase_01,
        "Moxxi's and Zed's signs must not hum in exact lockstep"
    );
}

#[test]
fn coastal_ship_embers_and_chimney_smoke_respect_shelter_attenuation() {
    let ship = CoastalEmberSmokeProfile::flynts_burning_ship();
    let chimney = CoastalEmberSmokeProfile::liars_berg_chimney();

    assert_eq!(ship.kind, CoastalPlumeKind::FlyntsShipEmbers);
    assert_eq!(chimney.kind, CoastalPlumeKind::LiarsBergChimneySmoke);

    let out_ship = ship.evaluate(2.5, 0.0);
    let mid_ship = ship.evaluate(2.5, 0.5);
    let in_ship = ship.evaluate(2.5, 1.0);

    assert!((out_ship.effective_exposure_01 - 1.0).abs() < 1e-5);
    assert!((mid_ship.effective_exposure_01 - 0.5).abs() < 1e-5);
    assert_eq!(in_ship.effective_exposure_01, 0.0);

    assert!(out_ship.active_count > mid_ship.active_count);
    assert_eq!(in_ship.active_count, 0);
    assert!(out_ship.alpha > mid_ship.alpha && mid_ship.alpha > in_ship.alpha);
    assert_eq!(in_ship.alpha, 0.0);
    assert!(out_ship.rise_speed_uu_per_sec > 0.0);
    assert!(
        out_ship.tint_rgb[0] > out_ship.tint_rgb[1] && out_ship.tint_rgb[1] > out_ship.tint_rgb[2],
        "burning ship embers must stay warm orange-amber: {:?}",
        out_ship.tint_rgb
    );

    let out_chimney = chimney.evaluate(3.2, 0.0);
    let in_chimney = chimney.evaluate(3.2, 1.0);
    assert!(out_chimney.active_count > 0 && in_chimney.active_count == 0);
    assert_eq!(out_chimney.ember_spark_pulse_01, 0.0);
    assert!(
        out_chimney.tint_rgb.iter().all(|&c| c >= 0.14),
        "chimney smoke must honor non-black RGB floor: {:?}",
        out_chimney.tint_rgb
    );

    // AmbientVfxState doorway shelter smoothing attenuates coastal plumes cleanly.
    let mut vfx = AmbientVfxState::empty();
    vfx.step(0.20);
    let before = vfx.evaluate_coastal_plume(&ship);
    vfx.update_shelter(0.20, 1.0);
    let mid = vfx.evaluate_coastal_plume(&ship);
    vfx.set_shelter(1.0);
    let after = vfx.evaluate_coastal_plume(&ship);
    assert!(before.alpha > mid.alpha && mid.alpha > after.alpha);
    assert_eq!(after.alpha, 0.0);
}

#[test]
fn ice_p_wind_drift_snow_sheets_modulate_crosswind_and_suppress_indoors() {
    let ice_profile = WindDriftSnowProfile::for_map("Ice_P").expect("Ice_P must return profile");
    assert!(WindDriftSnowProfile::for_map("Glacial_P.upk").is_some());
    assert!(WindDriftSnowProfile::for_map("SouthernShelf_P").is_some());
    assert!(WindDriftSnowProfile::for_map("Sanctuary_P").is_none());

    let mut min_speed = f32::INFINITY;
    let mut max_speed = f32::NEG_INFINITY;
    let mut min_angle = f32::INFINITY;
    let mut max_angle = f32::NEG_INFINITY;

    for step in 0..240 {
        let t = step as f32 * 0.1;
        let s = ice_profile.evaluate(t, 0.0);
        assert!(s.drift_speed_uu_per_sec.is_finite() && s.drift_speed_uu_per_sec > 0.0);
        assert!(s.drift_angle_rad.is_finite());
        assert!(s.drift_velocity_xy_uu_per_sec.iter().all(|v| v.is_finite()));
        assert!(s.sheet_opacity > 0.0 && s.sheet_opacity <= 0.32 + 1e-5);
        assert!((0.0..=1.0).contains(&s.gust_factor_01));
        min_speed = min_speed.min(s.drift_speed_uu_per_sec);
        max_speed = max_speed.max(s.drift_speed_uu_per_sec);
        min_angle = min_angle.min(s.drift_angle_rad);
        max_angle = max_angle.max(s.drift_angle_rad);
    }
    assert!(
        max_speed - min_speed > 50.0,
        "wind-drift snow speed must modulate with gusts: min={min_speed} max={max_speed}"
    );
    assert!(
        max_angle - min_angle > 0.20,
        "wind-drift snow angle must sway smoothly: min={min_angle} max={max_angle}"
    );

    // Indoor shelter smoothly suppresses opacity and velocity to 0.0.
    let mut vfx = AmbientVfxState::arctic_blizzard(0.9);
    vfx.step(0.25);
    let outdoors = vfx.evaluate_wind_drift_snow(&ice_profile);
    vfx.set_shelter(0.5);
    let half_sheltered = vfx.evaluate_wind_drift_snow(&ice_profile);
    vfx.set_shelter(1.0);
    let indoors = vfx.evaluate_wind_drift_snow(&ice_profile);

    assert!(outdoors.sheet_opacity > half_sheltered.sheet_opacity);
    assert!(half_sheltered.sheet_opacity > indoors.sheet_opacity);
    assert_eq!(indoors.sheet_opacity, 0.0);
    assert_eq!(indoors.drift_speed_uu_per_sec, 0.0);
    assert_eq!(indoors.drift_velocity_xy_uu_per_sec, [0.0, 0.0]);
}

#[test]
fn story_npc_idle_liveliness_covers_all_ten_npcs_and_clamps_neck_angles() {
    let ten_npcs = [
        StoryActorArchetype::Claptrap,
        StoryActorArchetype::SirHammerlock,
        StoryActorArchetype::Marcus,
        StoryActorArchetype::DrZed,
        StoryActorArchetype::Moxxi,
        StoryActorArchetype::Scooter,
        StoryActorArchetype::Roland,
        StoryActorArchetype::Lilith,
        StoryActorArchetype::Tannis,
        StoryActorArchetype::CrazyEarl,
    ];

    for archetype in ten_npcs {
        let profile = NpcIdleLivelinessProfile::for_archetype(archetype);
        assert!(profile.max_head_yaw_deg <= NPC_IDLE_MAX_HEAD_YAW_DEG_CAP);
        assert!(profile.max_head_pitch_deg <= NPC_IDLE_MAX_HEAD_PITCH_DEG_CAP);
        if archetype == StoryActorArchetype::Claptrap {
            assert!(profile.max_head_pitch_deg <= CLAPTRAP_LOOK_AT_MAX_PITCH_DEG);
        }
        if archetype == StoryActorArchetype::CrazyEarl {
            assert_eq!(profile.max_head_yaw_deg, 0.0);
            assert_eq!(profile.max_head_pitch_deg, 0.0);
        }

        // Direct head-gaze clamping: target directly behind actor must NEVER twist neck backwards.
        let behind = compute_clamped_head_gaze([0.0, 0.0, 0.0], 0.0, [-200.0, 0.0, 40.0], &profile);
        assert!(behind.target_behind_actor);
        assert_eq!(behind.yaw_deg, 0.0);
        assert_eq!(behind.pitch_deg, 0.0);
        assert_eq!(behind.weight_01, 0.0);

        // Extreme side/upward target is clamped strictly within profile yaw/pitch bounds.
        let extreme = compute_clamped_head_gaze([0.0, 0.0, 0.0], 0.0, [20.0, 220.0, 400.0], &profile);
        assert!(!extreme.target_behind_actor);
        assert!(extreme.yaw_deg.abs() <= profile.max_head_yaw_deg + 1e-5);
        assert!(extreme.pitch_deg.abs() <= profile.max_head_pitch_deg + 1e-5);

        // Determinism check: two identical controllers stepped identically produce identical state.
        let mut a = NpcIdleScheduleController::new(archetype);
        let mut b = NpcIdleScheduleController::new(archetype);
        for i in 0..80 {
            let player = if (20..50).contains(&i) {
                Some([220.0, 90.0, 20.0])
            } else {
                None
            };
            let sa = a.step(0.15, [0.0, 0.0, 0.0], 0.0, player);
            let sb = b.step(0.15, [0.0, 0.0, 0.0], 0.0, player);
            assert_eq!(sa, sb);
            assert_eq!(a.gaze(), b.gaze());
            assert!(a.gaze().yaw_deg.abs() <= profile.max_head_yaw_deg + 1e-5);
            assert!(a.gaze().pitch_deg.abs() <= profile.max_head_pitch_deg + 1e-5);
            assert!((0.0..=1.0).contains(&a.breathing_phase_01()));
        }
    }

    // Shopkeeper (Marcus) transitions cleanly into ShopkeeperBeckon when player approaches,
    // respects cooldown, then settles into LookAtNearbyPlayer.
    let mut marcus = NpcIdleScheduleController::new(StoryActorArchetype::Marcus);
    let mut saw_beckon = false;
    let mut saw_look_at = false;
    for _ in 0..120 {
        let st = marcus.step(0.15, [0.0, 0.0, 0.0], 0.0, Some([240.0, 45.0, 10.0]));
        if st == NpcIdleBehaviorState::ShopkeeperBeckon {
            saw_beckon = true;
        }
        if st == NpcIdleBehaviorState::LookAtNearbyPlayer {
            saw_look_at = true;
        }
    }
    assert!(saw_beckon, "Marcus must beckon an approaching player");
    assert!(saw_look_at, "Marcus must look at a nearby player between beckons");

    // Tinkering NPC (Scooter) starts in Tinkering when player is far away, transitions to
    // LookAtNearbyPlayer/ShopkeeperBeckon when player approaches, and returns when player leaves.
    let mut scooter = NpcIdleScheduleController::new(StoryActorArchetype::Scooter);
    assert_eq!(scooter.state(), NpcIdleBehaviorState::Tinkering);
    let mut inst = StoryActorDrawInstance::new("scooter", StoryActorArchetype::Scooter, [0.0; 3], 0.0);
    scooter.apply_to_draw_instance(&mut inst);
    assert_eq!(inst.anim_role, StoryAnimRole::Work);
    let approached = scooter.step(0.15, [0.0; 3], 0.0, Some([220.0, 20.0, 0.0]));
    assert!(
        matches!(
            approached,
            NpcIdleBehaviorState::LookAtNearbyPlayer | NpcIdleBehaviorState::ShopkeeperBeckon
        ),
        "Scooter must look/beckon when player approaches, got {approached:?}"
    );
    let departed = scooter.step(0.15, [0.0; 3], 0.0, Some([1400.0, 0.0, 0.0]));
    assert_eq!(
        departed,
        NpcIdleBehaviorState::Tinkering,
        "Scooter must return to Tinkering once player leaves"
    );

    // Non-shopkeeper (Roland) cycles between IdleBreathing and AmbientGesture when alone.
    let mut roland = NpcIdleScheduleController::new(StoryActorArchetype::Roland);
    let mut saw_gesture = false;
    let mut saw_breathing = false;
    for _ in 0..140 {
        let st = roland.step(0.15, [0.0, 0.0, 0.0], 0.0, None);
        if st == NpcIdleBehaviorState::AmbientGesture {
            saw_gesture = true;
        }
        if st == NpcIdleBehaviorState::IdleBreathing {
            saw_breathing = true;
        }
    }
    assert!(saw_breathing && saw_gesture, "Roland must cycle IdleBreathing and AmbientGesture");
}

#[test]
fn nan_inf_and_zero_dt_inputs_remain_strictly_finite_and_safe() {
    // 1. Sanctuary sign flicker with NaN / Inf / negative elapsed & poisoned profile fields.
    let poisoned_sign = SanctuarySignFlickerProfile {
        kind: SanctuarySignKind::Zeds,
        base_rgb: [f32::NAN, f32::INFINITY, -5.0],
        base_intensity: f32::NAN,
        hum_hz: f32::INFINITY,
        hum_amplitude: f32::NEG_INFINITY,
        flicker_period_sec: 0.0,
        flicker_dip_depth: f32::NAN,
        min_intensity_floor: -1.0,
        phase_offset_sec: f32::NAN,
        hologram_scanline_hz: f32::INFINITY,
    };
    for &t in &[0.0_f32, -10.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let s = poisoned_sign.evaluate(t);
        assert!(s.intensity_scale.is_finite() && s.intensity_scale >= 0.15);
        assert!(s.emissive_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
        assert!(s.hum_phase_01.is_finite() && (0.0..=1.0).contains(&s.hum_phase_01));
    }

    // 2. Coastal ember/smoke & wind-drift snow with NaN/Inf elapsed and shelter_01.
    let ship = CoastalEmberSmokeProfile::flynts_burning_ship();
    let drift = WindDriftSnowProfile::three_horns_divide();
    for &(t, sh) in &[
        (0.0_f32, 0.0_f32),
        (f32::NAN, f32::NAN),
        (f32::INFINITY, -2.0),
        (-5.0, f32::INFINITY),
    ] {
        let cs = ship.evaluate(t, sh);
        assert!(cs.alpha.is_finite() && (0.0..=0.85).contains(&cs.alpha));
        assert!(cs.rise_speed_uu_per_sec.is_finite());
        assert!(cs.drift_xy_uu_per_sec.iter().all(|v| v.is_finite()));
        assert!(cs.tint_rgb.iter().all(|v| v.is_finite()));

        let ws = drift.evaluate(t, sh);
        assert!(ws.sheet_opacity.is_finite() && (0.0..=0.32).contains(&ws.sheet_opacity));
        assert!(ws.drift_speed_uu_per_sec.is_finite() && ws.drift_speed_uu_per_sec >= 0.0);
        assert!(ws.drift_angle_rad.is_finite());
        assert!(ws.drift_velocity_xy_uu_per_sec.iter().all(|v| v.is_finite()));
    }

    // 3. NPC idle schedule controller with zero-dt, negative-dt, NaN/Inf dt, and non-finite coords.
    let mut ctrl = NpcIdleScheduleController::new(StoryActorArchetype::Moxxi);
    let initial = ctrl.state();
    assert_eq!(ctrl.step(0.0, [0.0; 3], 0.0, Some([200.0, 0.0, 0.0])), initial);
    assert_eq!(ctrl.step(-0.5, [0.0; 3], 0.0, Some([200.0, 0.0, 0.0])), initial);
    assert_eq!(ctrl.step(f32::NAN, [0.0; 3], 0.0, Some([200.0, 0.0, 0.0])), initial);
    assert_eq!(ctrl.step(f32::INFINITY, [0.0; 3], 0.0, Some([200.0, 0.0, 0.0])), initial);

    let _ = ctrl.step(0.1, [f32::NAN, 0.0, 0.0], f32::INFINITY, Some([f32::NAN; 3]));
    assert!(ctrl.gaze().yaw_deg.is_finite());
    assert!(ctrl.gaze().pitch_deg.is_finite());
    assert!(ctrl.gaze().weight_01.is_finite());
    assert!(ctrl.breathing_phase_01().is_finite());
}
