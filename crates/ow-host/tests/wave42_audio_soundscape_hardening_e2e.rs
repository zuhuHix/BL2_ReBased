//! Wave 42 (`w42-audio-wwise-hd`): Deep hardening & 4-map soundscape verification tests for
//! `crates/ow-assets/src/sound_volumes.rs`, `crates/ow-host/src/audio.rs`, and
//! `crates/ow-host/src/audio/cues.rs`.
//!
//! Pure-CPU synthetic CI tests run unconditionally (zero `wgpu`, zero BL2 install required).
//! The real-install 4-map `WwiseSoundVolume` & acoustic reverb audit is strictly
//! `#[ignore = "requires local BL2 install"]`.
//!
//! AI-assisted (Antigravity / Gemini Helium).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ow_assets::movement::collide::{Brush, Plane};
use ow_assets::sound_volumes::{
    DEFAULT_DIFFERENT_ROOM_OCCLUSION, DEFAULT_INDOOR_OUTDOOR_OCCLUSION, MAX_HULL_PLANES,
    MapSoundscapeExtraction, ReplicatedAmbientSoundPlacement, SoundVolumeOcclusion,
    WwiseSoundVolumeZone, compute_sound_volume_occlusion, extract_soundscape_from_package,
};
use ow_core::install::cooked_or_join;
use ow_host::audio::cues::{
    EchoMenuAudioEdgeTracker, FFYL_HEARTBEAT_MAX_CADENCE_SEC, FFYL_HEARTBEAT_MIN_CADENCE_SEC,
    FfylPrewarmState, LOW_HEALTH_HEARTBEAT_CADENCE_SEC, PlayAudioBridge, PlayAudioCue,
    ZoneMusicController, ZoneMusicTrack, ffyl_heartbeat_interval_sec,
};
use ow_host::audio::{
    AIR_ABSORPTION_MAX_LPF_HZ, AIR_ABSORPTION_MIN_LPF_HZ, AudioBus, AudioEngine, AudioMixer,
    AudioReverbPreset, DialogueDuckEnvelope, DualSlotMusicState, FirstHourAcousticZone,
    IndoorAcousticParams, IndoorReverbProcessor, OCCLUSION_LPF_MAX_HZ, OCCLUSION_LPF_MIN_HZ,
    OCCLUSION_MIN_GAIN_SCALE, PcmClip, SoundVolumeManager, SpatialAmbientLoopManager,
    SpatialAudioListener, SpatialMixGains, VehicleEngineAudioParams, VehicleEngineChassis,
    VoicePriority, apply_acoustic_zone_transition, compute_distance_air_absorption_lpf_hz,
    compute_spatial_3d, compute_spatial_gain_pan, equal_power_crossfade_gains,
    equal_power_pan_gains, occlusion_gain_scale, occlusion_lpf_cutoff_hz,
};
use ow_host::down::DownPhase;
use ow_host::sim::{HudSnapshot, Snapshot};
use ow_package::package::Package;

const FOUR_MAPS: &[(&str, &[&str])] = &[
    (
        "Glacial_P",
        &[
            "Glacial_Audio.upk",
            "Glacial_P.upk",
            "Glacial_Dynamic.upk",
            "Glacial_Tundra.upk",
        ],
    ),
    (
        "SouthernShelf_P",
        &[
            "SouthernShelf_Audio.upk",
            "SouthernShelf_P.upk",
            "SouthernShelf_Dynamic.upk",
            "SouthernShelf_Combat.upk",
            "SouthernShelf_Freighter.upk",
            "SouthernShelf_LiarsBerg.upk",
            "SouthernShelf_Tundra.upk",
        ],
    ),
    ("Ice_P", &["Ice_Audio.upk", "Ice_P.upk", "Ice_Dynamic.upk"]),
    (
        "Sanctuary_P",
        &[
            "Sanctuary_Audio.upk",
            "Sanctuary_P.upk",
            "Sanctuary_Dynamic.upk",
            "Sanctuary_Combat.upk",
            "Sanctuary_Side.upk",
            "Sanctuary_Outer.upk",
            "Sanctuary_Land.upk",
        ],
    ),
];

fn synth_volume(
    actor_path: &str,
    center: [f32; 3],
    radius_uu: f32,
    reverb: Option<&str>,
    ambient: Option<&str>,
) -> WwiseSoundVolumeZone {
    WwiseSoundVolumeZone {
        level: "Synth_Audio".into(),
        actor_path: actor_path.into(),
        name: actor_path.rsplit('.').next().unwrap_or(actor_path).into(),
        location: center,
        midpoint_uu: center,
        radius_uu,
        bounds_min: None,
        bounds_max: None,
        convex_hulls: Vec::new(),
        ambient_sound_event: ambient.map(str::to_string),
        ambient_sound_event_path: None,
        reverb_effect: reverb.map(str::to_string),
        effect_sound_bank: None,
        auto_play: true,
        occluded_volumes: Vec::new(),
        suppressed_environments: Vec::new(),
    }
}

fn snap_with_hp(
    health: Option<(f32, f32)>,
    down_phase: DownPhase,
    ffyl_remaining_ratio: Option<f32>,
    second_wind_active: bool,
) -> Snapshot {
    let mut snap = Snapshot::default();
    snap.down_phase = down_phase;
    snap.ffyl_remaining_ratio = ffyl_remaining_ratio;
    snap.second_wind_active = second_wind_active;
    if let Some((cur, max)) = health {
        let mut hud = HudSnapshot::default();
        hud.health = Some(cur);
        hud.max_health = Some(max);
        hud.down_phase = down_phase;
        snap.hud = Some(hud);
    }
    snap
}

#[test]
fn sound_volumes_reject_non_finite_coords_degenerate_hulls_and_tiebreak_deterministically() {
    // 1. Non-finite coordinates always fail containment and occlusion safely.
    let room = synth_volume(
        "TheWorld.PersistentLevel.WwiseSoundVolume_Room",
        [0.0, 0.0, 0.0],
        400.0,
        Some("Reverb_Small_Room"),
        Some("Ak_Play_Synth_Interior_Room"),
    );
    for bad in [
        [f64::NAN, 0.0, 0.0],
        [0.0, f64::INFINITY, 0.0],
        [0.0, 0.0, f64::NEG_INFINITY],
    ] {
        assert!(!room.contains_point(bad));
        assert_eq!(compute_sound_volume_occlusion(&[room.clone()], bad, [0.0, 0.0, 0.0]), 0.0);
        assert_eq!(compute_sound_volume_occlusion(&[room.clone()], [0.0, 0.0, 0.0], bad), 0.0);
    }

    // 2. Inverted AABB must never report containment even within padding slack.
    let mut inverted_aabb = room.clone();
    inverted_aabb.bounds_min = Some([10.5, -10.0, -10.0]);
    inverted_aabb.bounds_max = Some([10.0, 10.0, 10.0]);
    assert!(!inverted_aabb.contains_point([10.25, 0.0, 0.0]));

    // 3. Empty hull plane list must not match vacuously.
    let mut empty_planes = room.clone();
    empty_planes.bounds_min = Some([-100.0, -100.0, -100.0]);
    empty_planes.bounds_max = Some([100.0, 100.0, 100.0]);
    empty_planes.convex_hulls = vec![Brush {
        planes: Vec::new(),
        lo: [-100.0, -100.0, -100.0],
        hi: [100.0, 100.0, 100.0],
        source: 1,
    }];
    assert!(!empty_planes.contains_point([0.0, 0.0, 0.0]));

    // 4. Degenerate zero-length normal, non-finite plane, inverted hull bounds, and oversized hull.
    let bad_hulls = vec![
        Brush {
            planes: vec![Plane { n: [0.0, 0.0, 0.0], d: 10.0 }],
            lo: [-100.0, -100.0, -100.0],
            hi: [100.0, 100.0, 100.0],
            source: 2,
        },
        Brush {
            planes: vec![Plane { n: [f64::NAN, 0.0, 0.0], d: 10.0 }],
            lo: [-100.0, -100.0, -100.0],
            hi: [100.0, 100.0, 100.0],
            source: 3,
        },
        Brush {
            planes: vec![Plane { n: [1.0, 0.0, 0.0], d: f64::INFINITY }],
            lo: [-100.0, -100.0, -100.0],
            hi: [100.0, 100.0, 100.0],
            source: 4,
        },
        Brush {
            planes: vec![Plane { n: [1.0, 0.0, 0.0], d: 100.0 }],
            lo: [5.0, -10.0, -10.0],
            hi: [-5.0, 10.0, 10.0],
            source: 5,
        },
        Brush {
            planes: vec![Plane { n: [1.0, 0.0, 0.0], d: 100.0 }; MAX_HULL_PLANES + 1],
            lo: [-100.0, -100.0, -100.0],
            hi: [100.0, 100.0, 100.0],
            source: 6,
        },
    ];
    let mut bad_hull_zone = room.clone();
    bad_hull_zone.bounds_min = Some([-100.0, -100.0, -100.0]);
    bad_hull_zone.bounds_max = Some([100.0, 100.0, 100.0]);
    bad_hull_zone.convex_hulls = bad_hulls;
    assert!(!bad_hull_zone.contains_point([0.0, 0.0, 0.0]));

    // 5. Empty actor paths never spuriously suppress or occlude each other.
    let mut empty_path_zone = room.clone();
    empty_path_zone.actor_path = String::new();
    empty_path_zone.suppressed_environments = vec![String::new()];
    empty_path_zone.occluded_volumes = vec![SoundVolumeOcclusion {
        sound_volume_path: Some(String::new()),
        max_occlusion: f32::NAN,
        fade_distance: 0.0,
        fade_in: true,
        external_fade: false,
    }];
    assert_eq!(empty_path_zone.occlusion_for_volume(""), None);
    assert!(!empty_path_zone.suppresses_volume(""));

    // 6. Overlapping interior volume occlusion stays symmetric across indoor/outdoor and
    //    distinct non-overlapping rooms.
    let room_left = synth_volume(
        "TheWorld.PersistentLevel.WwiseSoundVolume_Left",
        [-1000.0, 0.0, 0.0],
        200.0,
        Some("Reverb_Small_Room"),
        Some("Ak_Play_Synth_Interior_Left"),
    );
    let room_right = synth_volume(
        "TheWorld.PersistentLevel.WwiseSoundVolume_Right",
        [1000.0, 0.0, 0.0],
        200.0,
        Some("Reverb_Small_Room"),
        Some("Ak_Play_Synth_Interior_Right"),
    );
    let zones = vec![room_left, room_right];
    assert_eq!(
        compute_sound_volume_occlusion(&zones, [-1000.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        DEFAULT_INDOOR_OUTDOOR_OCCLUSION
    );
    assert_eq!(
        compute_sound_volume_occlusion(&zones, [-1000.0, 0.0, 0.0], [1000.0, 0.0, 0.0]),
        DEFAULT_DIFFERENT_ROOM_OCCLUSION
    );

    // 7. Priority tie-breaking ignores invalid negative/zero/NaN radii and is order-independent.
    let z_bad_neg = synth_volume(
        "TheWorld.PersistentLevel.WwiseSoundVolume_0_BadNeg",
        [0.0, 0.0, 0.0],
        -50.0,
        Some("Reverb_BadNeg"),
        None,
    );
    let z_bad_nan = synth_volume(
        "TheWorld.PersistentLevel.WwiseSoundVolume_1_BadNaN",
        [0.0, 0.0, 0.0],
        f32::NAN,
        Some("Reverb_BadNaN"),
        None,
    );
    let z_tie_b = synth_volume(
        "TheWorld.PersistentLevel.WwiseSoundVolume_B",
        [0.0, 0.0, 0.0],
        300.0,
        Some("Reverb_TieB"),
        Some("Ak_Play_Synth_Interior_B"),
    );
    let z_tie_a = synth_volume(
        "TheWorld.PersistentLevel.WwiseSoundVolume_A",
        [0.0, 0.0, 0.0],
        300.0,
        Some("Reverb_TieA"),
        Some("Ak_Play_Synth_Interior_A"),
    );
    let mut engine = AudioEngine::new_headless(None, 48_000);
    let listener = SpatialAudioListener::default();

    let mut mgr1 = SoundVolumeManager::new();
    mgr1.set_soundscape(MapSoundscapeExtraction {
        sound_volumes: vec![z_bad_neg.clone(), z_tie_b.clone(), z_bad_nan.clone(), z_tie_a.clone()],
        replicated_ambient_sounds: Vec::new(),
    });
    mgr1.update(&listener, 1.0, &mut engine, 0.0);

    let mut mgr2 = SoundVolumeManager::new();
    mgr2.set_soundscape(MapSoundscapeExtraction {
        sound_volumes: vec![z_tie_a, z_bad_nan, z_tie_b, z_bad_neg],
        replicated_ambient_sounds: Vec::new(),
    });
    mgr2.update(&listener, 1.0, &mut engine, 0.0);

    assert_eq!(mgr1.active_interior_zone(), Some("TheWorld.PersistentLevel.WwiseSoundVolume_A"));
    assert_eq!(mgr2.active_interior_zone(), Some("TheWorld.PersistentLevel.WwiseSoundVolume_A"));
    assert_eq!(mgr1.active_reverb_effect(), Some("Reverb_TieA"));
    assert_eq!(mgr2.active_reverb_effect(), Some("Reverb_TieA"));
    mgr1.stop_all(&mut engine);
    mgr2.stop_all(&mut engine);
}

#[test]
fn spatial_attenuation_air_absorption_and_vehicle_pitch_nan_inf_guards() {
    let valid_listener = SpatialAudioListener::default();
    let bad_listeners = [
        SpatialAudioListener { eye: [f64::NAN, 0.0, 0.0], ..Default::default() },
        SpatialAudioListener { forward: [f64::INFINITY, 0.0, 0.0], ..Default::default() },
        SpatialAudioListener { right: [0.0, f64::NEG_INFINITY, 0.0], ..Default::default() },
    ];
    for bl in &bad_listeners {
        assert_eq!(compute_spatial_3d(bl, [100.0, 0.0, 0.0], 100.0, 1000.0, 1.0), SpatialMixGains::SILENT);
        assert_eq!(compute_spatial_gain_pan(bl, [100.0, 0.0, 0.0], 1.0, 100.0, 1000.0), (0.0, 0.0));
    }

    // Degenerate zero-length right vector degrades to center pan without NaN.
    let degen_right = SpatialAudioListener { right: [0.0, 0.0, 0.0], ..Default::default() };
    let mix = compute_spatial_3d(&degen_right, [100.0, 100.0, 0.0], 250.0, 1000.0, 1.0);
    assert_eq!(mix.pan, 0.0);
    assert!(mix.left_gain.is_finite() && mix.right_gain.is_finite());

    // Non-finite world pos / bounds / gain -> SILENT.
    assert_eq!(compute_spatial_3d(&valid_listener, [f64::NAN, 0.0, 0.0], 100.0, 1000.0, 1.0), SpatialMixGains::SILENT);
    assert_eq!(compute_spatial_3d(&valid_listener, [100.0, 0.0, 0.0], -1.0, 1000.0, 1.0), SpatialMixGains::SILENT);
    assert_eq!(compute_spatial_3d(&valid_listener, [100.0, 0.0, 0.0], 100.0, f32::NAN, 1.0), SpatialMixGains::SILENT);
    assert_eq!(compute_spatial_3d(&valid_listener, [100.0, 0.0, 0.0], 100.0, 1000.0, f32::INFINITY), SpatialMixGains::SILENT);

    for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 5.0] {
        let (pl, pr) = equal_power_pan_gains(v);
        assert!(pl.is_finite() && pr.is_finite() && (0.0..=1.0).contains(&pl) && (0.0..=1.0).contains(&pr));
        let (al, cl) = equal_power_crossfade_gains(v);
        assert!(al.is_finite() && cl.is_finite() && (0.0..=1.0).contains(&al) && (0.0..=1.0).contains(&cl));
        let lpf = occlusion_lpf_cutoff_hz(v);
        assert!(lpf.is_finite() && (OCCLUSION_LPF_MIN_HZ..=OCCLUSION_LPF_MAX_HZ).contains(&lpf));
        let gs = occlusion_gain_scale(v);
        assert!(gs.is_finite() && (OCCLUSION_MIN_GAIN_SCALE..=1.0).contains(&gs));
        let air = compute_distance_air_absorption_lpf_hz(v);
        assert!(air.is_finite() && (AIR_ABSORPTION_MIN_LPF_HZ..=AIR_ABSORPTION_MAX_LPF_HZ).contains(&air));
    }
    assert_eq!(compute_distance_air_absorption_lpf_hz(f32::NAN), AIR_ABSORPTION_MAX_LPF_HZ);
    assert_eq!(compute_distance_air_absorption_lpf_hz(f32::NEG_INFINITY), AIR_ABSORPTION_MAX_LPF_HZ);
    assert_eq!(compute_distance_air_absorption_lpf_hz(f32::INFINITY), AIR_ABSORPTION_MIN_LPF_HZ);

    for chassis in [VehicleEngineChassis::Outrunner, VehicleEngineChassis::BanditTechnical] {
        let p = VehicleEngineAudioParams::from_vehicle_state(
            chassis,
            f32::NAN,
            f32::INFINITY,
            true,
            f32::NEG_INFINITY,
        );
        assert!(p.rpm_pitch_hz.is_finite() && p.rpm_pitch_hz > 0.0);
        assert!(p.turbo_whine_gain.is_finite() && (0.0..=1.0).contains(&p.turbo_whine_gain));
        assert!(p.skid_screech_gain.is_finite() && (0.0..=1.0).contains(&p.skid_screech_gain));
    }
}

#[test]
fn reverb_dsp_and_acoustic_zone_transition_resist_nan_inf_negative_dt_and_toggle_spam() {
    let zones = [
        FirstHourAcousticZone::OutdoorBlizzard,
        FirstHourAcousticZone::IndoorCaveMetal,
        FirstHourAcousticZone::IndoorShackShip,
        FirstHourAcousticZone::IndoorSanctuaryInterior,
    ];
    let mut reverb = IndoorReverbProcessor::new(48_000);
    let poisons = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e10, -1e10, 1e-40, -1e-40, 0.5];
    for frame in 0..2048 {
        if frame % 13 == 0 {
            let z = zones[(frame / 13) % zones.len()];
            reverb.set_params(z.acoustic_params());
        }
        let s = poisons[frame % poisons.len()];
        let (l, r) = reverb.process_frame(s, -s, s * 0.5, -s * 0.25);
        assert!(l.is_finite() && (-1.0..=1.0).contains(&l));
        assert!(r.is_finite() && (-1.0..=1.0).contains(&r));
    }
    reverb.set_params(IndoorAcousticParams {
        preset: AudioReverbPreset::CaveIce,
        wet: f32::NAN,
        feedback: f32::INFINITY,
        damping: -10.0,
        lpf_cutoff_hz: f32::NEG_INFINITY,
        outdoor_ambient_muffle_hz: f32::NAN,
    });
    let (l, r) = reverb.process_frame(0.25, -0.25, 0.1, -0.1);
    assert!(l.is_finite() && r.is_finite());

    // Acoustic zone transition rejects non-finite / negative dt & tau cleanly.
    let corrupted = IndoorAcousticParams {
        preset: AudioReverbPreset::MetalShip,
        wet: f32::NAN,
        feedback: f32::INFINITY,
        damping: f32::NEG_INFINITY,
        lpf_cutoff_hz: f32::NAN,
        outdoor_ambient_muffle_hz: f32::INFINITY,
    };
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5, 0.0] {
        let out = apply_acoustic_zone_transition(
            corrupted,
            FirstHourAcousticZone::IndoorCaveMetal,
            bad_dt,
            f32::NAN,
        );
        assert!(out.wet.is_finite() && out.feedback.is_finite() && out.damping.is_finite());
        assert!(out.lpf_cutoff_hz.is_finite() && out.outdoor_ambient_muffle_hz.is_finite());
    }

    // Zero-length / malformed mixer buffers & non-finite DialogueDuckEnvelope steps.
    let mut mixer = AudioMixer::new(0);
    let mut empty: [f32; 0] = [];
    mixer.mix_into_channels(&mut empty, 2);
    let mut buf = [1.0_f32; 5];
    mixer.mix_into_channels(&mut buf, 0);
    assert!(buf.iter().all(|&s| s == 0.0));
    let mut odd = [0.0_f32; 5];
    let bad_clip = Arc::new(PcmClip {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.5],
    });
    assert!(mixer.push_oneshot_with_priority(
        bad_clip,
        f32::NAN,
        f32::INFINITY,
        AudioBus::Sfx,
        VoicePriority::PlayerCombat,
    ));
    let zero_clip = Arc::new(PcmClip { sample_rate: 48_000, channels: 2, samples: Vec::new() });
    assert!(!mixer.push_oneshot_with_priority(
        zero_clip.clone(),
        1.0,
        0.0,
        AudioBus::Sfx,
        VoicePriority::PlayerCombat,
    ));
    mixer.set_loop("zero_loop", zero_clip, 1.0, 0.0);
    assert!(!mixer.has_loop("zero_loop"));
    mixer.mix_into_channels(&mut odd, 2);
    assert!(odd.iter().all(|s| s.is_finite()));

    let mut duck = DialogueDuckEnvelope::new();
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        let g = duck.step(true, bad_dt);
        assert!(g.is_finite() && (0.0..=1.0).contains(&g));
    }

    // Extreme resample ratio / zero-rate safety.
    let one_frame = PcmClip { sample_rate: 1, channels: 2, samples: vec![0.2, -0.2] };
    assert!(one_frame.resample(0).samples.is_empty());
    assert!(one_frame.resample(u32::MAX).samples.is_empty());

    // Crossfade state machines resist rapid toggle spam & bad dt/volume/duration.
    let mut dual = DualSlotMusicState::with_crossfade_seconds(f32::NAN);
    dual.set_music_volume(f32::NAN);
    assert_eq!(dual.music_volume(), 0.0);
    dual.set_music_volume(0.8);
    dual.set_crossfade_sec(-1.0);
    for i in 0..64 {
        dual.set_combat_active(i % 2 == 0);
        let (a, c) = dual.tick(if i % 3 == 0 { f32::NAN } else if i % 3 == 1 { -0.1 } else { 0.016 });
        assert!(a.is_finite() && c.is_finite());
    }

    let mut zmc = ZoneMusicController::with_crossfade_seconds(f32::INFINITY);
    for i in 0..32 {
        let track = if i % 2 == 0 { ZoneMusicTrack::Glacial } else { ZoneMusicTrack::Sanctuary };
        let _ = zmc.set_desired_track(track);
        let _ = zmc.update(if i % 3 == 0 { f32::NAN } else if i % 3 == 1 { -0.25 } else { 0.1 });
        assert!(zmc.crossfade_gain().is_finite() && (0.0..=1.0).contains(&zmc.crossfade_gain()));
    }
}

#[test]
fn sound_volume_manager_holds_crossfade_on_bad_dt_and_guards_spatial_ambient() {
    let interior = synth_volume(
        "TheWorld.PersistentLevel.WwiseSoundVolume_Interior",
        [0.0, 0.0, 0.0],
        500.0,
        Some("Reverb_Cave_Ice"),
        Some("Ak_Play_Synth_Interior_Igloo"),
    );
    let mut mgr = SoundVolumeManager::new();
    mgr.set_soundscape(MapSoundscapeExtraction {
        sound_volumes: vec![interior],
        replicated_ambient_sounds: vec![ReplicatedAmbientSoundPlacement {
            level: "Synth_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WillowReplicatedAmbientSound_0".into(),
            name: "WillowReplicatedAmbientSound_0".into(),
            location: [0.0, 0.0, 0.0],
            play_event: Some("Ak_Play_Synth_Blizzard".into()),
            play_event_path: None,
            stop_event: None,
            enabled: true,
            max_attenuation_radius: Some(f32::INFINITY),
            min_duration_sec: None,
            max_duration_sec: None,
        }],
    });
    let mut engine = AudioEngine::new_headless(None, 48_000);
    let inside = SpatialAudioListener::default();
    let outside = SpatialAudioListener { eye: [5_000.0, 0.0, 0.0], ..Default::default() };

    // Exact dt == 0.0 snaps on initial frame (existing contract).
    mgr.update(&outside, 1.0, &mut engine, 0.0);
    assert_eq!(mgr.interior_blend(), 0.0);

    // Negative / NaN / Inf dt must hold interior_blend steady instead of snapping to 1.0.
    for bad_dt in [-0.016_f32, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        mgr.update(&inside, 0.0, &mut engine, bad_dt);
        assert_eq!(mgr.interior_blend(), 0.0);
    }

    // Positive dt ramps smoothly.
    mgr.update(&inside, 0.0, &mut engine, 0.1);
    let mid = mgr.interior_blend();
    assert!(mid > 0.0 && mid < 1.0);

    // Non-finite listener eye preserves blend and reverb without poisoning.
    let prev_reverb = mgr.active_reverb_effect().map(str::to_string);
    let bad_eye = SpatialAudioListener { eye: [f64::NAN, 0.0, 0.0], ..Default::default() };
    let _ = mgr.update(&bad_eye, f32::NAN, &mut engine, 0.1);
    assert_eq!(mgr.interior_blend(), mid);
    assert_eq!(mgr.active_reverb_effect(), prev_reverb.as_deref());

    // SpatialAmbientLoopManager safely ignores non-finite listener eye & bad dt.
    let mut spatial = SpatialAmbientLoopManager::new();
    spatial.push_emitter("Synth_Audio", "Em_0", [0.0, 0.0, 0.0], 1000.0, "Ak_Play_Synth_Fire");
    assert_eq!(spatial.update(&bad_eye, &mut engine, 0.016), 0);
    assert_eq!(spatial.update(&inside, &mut engine, f32::NAN), 0);
    assert_eq!(spatial.update(&inside, &mut engine, -0.5), 0);
    spatial.stop_all(&mut engine);
    mgr.stop_all(&mut engine);
}

#[test]
fn ffyl_heartbeat_prewarm_cancel_on_revive_and_map_travel_hardening() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.0, 2.5] {
        let iv = ffyl_heartbeat_interval_sec(bad);
        assert!(iv.is_finite());
        assert!(iv >= FFYL_HEARTBEAT_MIN_CADENCE_SEC && iv <= FFYL_HEARTBEAT_MAX_CADENCE_SEC);
    }

    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");
    assert_eq!(bridge.ffyl_heartbeat_prewarm_state(), FfylPrewarmState::Idle);
    bridge.cancel_ffyl_heartbeat_prewarm();
    assert_eq!(bridge.ffyl_heartbeat_prewarm_state(), FfylPrewarmState::Idle);

    // Build heartbeat accumulator while Downed without quite firing.
    bridge.sync_snapshot(&snap_with_hp(Some((0.0, 100.0)), DownPhase::Downed, Some(1.0), false), 0.85);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat));

    // Revive into Alive with no HUD payload -> must cancel accumulator so subsequent low-HP step
    // does not fire a stale leftover FFYL beat prematurely.
    bridge.sync_snapshot(&snap_with_hp(None, DownPhase::Alive, None, true), 0.25);
    assert!(bridge.last_frame_cues().contains(&PlayAudioCue::SecondWind));
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat));

    // Entering low-HP (< 25%) immediately after revive starts a fresh cadence timer (1.15 s).
    bridge.sync_snapshot(&snap_with_hp(Some((20.0, 100.0)), DownPhase::Alive, None, false), 0.50);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat));
    let mut fired_after_fresh_cadence = false;
    let mut elapsed = 0.50_f32;
    while elapsed < LOW_HEALTH_HEARTBEAT_CADENCE_SEC + 0.15 {
        bridge.sync_snapshot(&snap_with_hp(Some((20.0, 100.0)), DownPhase::Alive, None, false), 0.10);
        if bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat) {
            fired_after_fresh_cadence = true;
            break;
        }
        elapsed += 0.10;
    }
    assert!(fired_after_fresh_cadence);

    // Second Wind revive -> Downed -> Alive without SecondWind flag also resets heartbeat cleanly.
    bridge.sync_snapshot(&snap_with_hp(Some((0.0, 100.0)), DownPhase::Downed, Some(1.0), false), 0.85);
    bridge.sync_snapshot(&snap_with_hp(Some((27.0, 100.0)), DownPhase::Alive, None, false), 0.30);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat));

    // Map travel (`set_soundscape`) while Downed clears down edge, heartbeat timer, and prewarm state.
    bridge.sync_snapshot(&snap_with_hp(Some((0.0, 100.0)), DownPhase::Downed, Some(0.5), false), 0.40);
    bridge.set_soundscape(MapSoundscapeExtraction::default());
    assert_eq!(bridge.ffyl_heartbeat_prewarm_state(), FfylPrewarmState::Idle);
    assert_eq!(bridge.last_heartbeat_gain(), 0.0);
    // Next frame as Alive must not emit a spurious SecondWind or stale FfylHeartbeat.
    bridge.sync_snapshot(&snap_with_hp(Some((100.0, 100.0)), DownPhase::Alive, None, false), 0.50);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat));
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::SecondWind));

    // Rapid ECHO menu toggle spam stays strictly edge-triggered.
    let mut tracker = EchoMenuAudioEdgeTracker::new();
    for i in 0..40 {
        let open = i % 2 == 0;
        let expected = if open { Some(PlayAudioCue::EchoOpen) } else { Some(PlayAudioCue::EchoClose) };
        assert_eq!(tracker.update(open), expected);
        assert_eq!(tracker.update(open), None);
    }
    tracker.reset();
    assert!(!tracker.is_open());
}

fn cooked_dir_from_env() -> Option<PathBuf> {
    for var in ["OPENWILLOW_BL2", "BL2_DIR", "BL2_PATH", "BORDERLANDS2_DIR", "OW_COOKED_DIR"] {
        if let Ok(val) = std::env::var(var) {
            let p = PathBuf::from(val);
            if p.join("Audio_Banks.pck").is_file() {
                return Some(p);
            }
            if let Ok(cooked) = cooked_or_join(&p)
                && cooked.join("Audio_Banks.pck").is_file()
            {
                return Some(cooked);
            }
        }
    }
    let default_steam = Path::new("C:\\Program Files (x86)\\Steam\\steamapps\\common\\Borderlands 2\\WillowGame\\CookedPCConsole");
    default_steam.join("Audio_Banks.pck").is_file().then(|| default_steam.to_path_buf())
}

#[test]
#[ignore = "requires local BL2 install"]
fn local_bl2_four_map_wwise_sound_volume_and_reverb_audit() {
    let cooked = cooked_dir_from_env().expect("BL2 CookedPCConsole directory not found");
    let mut reverb_dsp = IndoorReverbProcessor::new(48_000);
    let mut total_volumes = 0usize;
    let mut total_replicated = 0usize;
    let mut reverb_effect_counts: BTreeMap<String, usize> = BTreeMap::new();

    for &(map_label, pkg_names) in FOUR_MAPS {
        let mut combined = MapSoundscapeExtraction::default();
        let mut loaded_pkgs = 0usize;
        for pkg_name in pkg_names {
            let path = cooked.join(pkg_name);
            if !path.is_file() {
                continue;
            }
            let bytes = fs::read(&path).expect("read map package");
            let stem = pkg_name.strip_suffix(".upk").unwrap_or(pkg_name);
            let pkg = Package::from_bytes(path.clone(), stem.to_string(), &bytes)
                .expect("parse map package");
            let local = extract_soundscape_from_package(&pkg, stem);
            combined.sound_volumes.extend(local.sound_volumes);
            combined.replicated_ambient_sounds.extend(local.replicated_ambient_sounds);
            loaded_pkgs += 1;
        }
        assert!(loaded_pkgs > 0, "expected at least one cooked package for {map_label}");
        total_volumes += combined.sound_volumes.len();
        total_replicated += combined.replicated_ambient_sounds.len();

        let mut engine = AudioEngine::new_headless(None, 48_000);
        let mut mgr = SoundVolumeManager::new();
        mgr.set_soundscape(combined.clone());

        for zone in &combined.sound_volumes {
            assert!(zone.location.iter().all(|c| c.is_finite()));
            assert!(zone.midpoint_uu.iter().all(|c| c.is_finite()));
            assert!(zone.radius_uu.is_finite() && zone.radius_uu > 0.0);
            if let Some(ref eff) = zone.reverb_effect {
                *reverb_effect_counts.entry(eff.clone()).or_insert(0) += 1;
                reverb_dsp.set_effect_name(Some(eff));
                for frame in 0..64 {
                    let s = if frame == 0 { 0.5_f32 } else { 0.0_f32 };
                    let (l, r) = reverb_dsp.process_frame(s, -s, 0.1, 0.1);
                    assert!(l.is_finite() && (-1.0..=1.0).contains(&l));
                    assert!(r.is_finite() && (-1.0..=1.0).contains(&r));
                }
            }
            let mid = [
                f64::from(zone.midpoint_uu[0]),
                f64::from(zone.midpoint_uu[1]),
                f64::from(zone.midpoint_uu[2]),
            ];
            let listener = SpatialAudioListener { eye: mid, ..Default::default() };
            let _ = mgr.update(&listener, 1.0, &mut engine, 0.0);
            assert!(mgr.interior_blend().is_finite());
            let occ = combined.compute_occlusion(mid, [mid[0] + 10_000.0, mid[1], mid[2]]);
            assert!(occ.is_finite() && (0.0..=1.0).contains(&occ));
        }

        // Non-finite listener guard must never poison manager state on real map data.
        let bad_listener = SpatialAudioListener {
            eye: [f64::NAN, f64::INFINITY, f64::NEG_INFINITY],
            ..Default::default()
        };
        let _ = mgr.update(&bad_listener, f32::NAN, &mut engine, f32::NAN);
        assert!(mgr.interior_blend().is_finite());
        mgr.stop_all(&mut engine);

        eprintln!(
            "wave42_audit map={map_label} pkgs={loaded_pkgs} volumes={} replicated={}",
            combined.sound_volumes.len(),
            combined.replicated_ambient_sounds.len()
        );
    }

    assert!(total_volumes > 0, "expected cooked WwiseSoundVolume zones across the 4 maps");
    eprintln!(
        "wave42_audit totals volumes={total_volumes} replicated={total_replicated} distinct_reverb_effects={}",
        reverb_effect_counts.len()
    );
    for (eff, count) in &reverb_effect_counts {
        let preset = AudioReverbPreset::from_effect_name(Some(eff));
        eprintln!("wave42_audit reverb={eff} count={count} preset={}", preset.label());
    }
}
