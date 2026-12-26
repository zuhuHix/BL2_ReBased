//! Synthetic unit & integration tests for Wave 10 real-time indoor reverb/muffling DSP
//! (`WwiseSoundVolume::active_reverb_effect` -> `IndoorReverbProcessor` / `AudioMixer`) and live
//! `FfylHeartbeat` + `LowHealthWarning` audio cues in `PlayAudioBridge`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lane `lane/swarm-w10-audio-dsp`.

use std::sync::Arc;

use ow_assets::sound_volumes::{MapSoundscapeExtraction, WwiseSoundVolumeZone};
use ow_core::num::{sin_f64, sqrt_f64};
use ow_host::audio::cues::{
    FFYL_HEARTBEAT_MAX_CADENCE_SEC, FFYL_HEARTBEAT_MIN_CADENCE_SEC,
    LOW_HEALTH_HEARTBEAT_CADENCE_SEC, LOW_HEALTH_HEARTBEAT_GAIN_SCALE, PlayAudioBridge,
    PlayAudioCue, cue_candidates, cue_default_gain, ffyl_heartbeat_interval_sec,
};
use ow_host::audio::{
    AudioEngine, AudioMixer, AudioReverbPreset, IndoorAcousticParams, IndoorReverbProcessor,
    PcmClip, SoundVolumeManager, SpatialAudioListener,
};
use ow_host::down::DownPhase;
use ow_host::pause_movie::PauseMenuState;
use ow_host::sim::{HudSnapshot, Snapshot};

fn make_sine_stereo_clip(sample_rate: u32, frames: usize, freq_hz: f64, amp: f32) -> Arc<PcmClip> {
    let mut samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = (i as f64) / f64::from(sample_rate);
        let s = sin_f64(std::f64::consts::TAU * freq_hz * t) as f32 * amp;
        samples.push(s);
        samples.push(s);
    }
    Arc::new(PcmClip {
        sample_rate,
        channels: 2,
        samples,
    })
}

fn make_synthetic_volume(
    actor_path: &str,
    bounds_min: [f64; 3],
    bounds_max: [f64; 3],
    reverb_effect: Option<&str>,
) -> WwiseSoundVolumeZone {
    let mid = [
        ((bounds_min[0] + bounds_max[0]) * 0.5) as f32,
        ((bounds_min[1] + bounds_max[1]) * 0.5) as f32,
        ((bounds_min[2] + bounds_max[2]) * 0.5) as f32,
    ];
    let dx = bounds_max[0] - bounds_min[0];
    let dy = bounds_max[1] - bounds_min[1];
    let dz = bounds_max[2] - bounds_min[2];
    let radius_uu = (sqrt_f64(dx * dx + dy * dy + dz * dz) * 0.5) as f32;
    WwiseSoundVolumeZone {
        level: "Synthetic_P".to_string(),
        actor_path: actor_path.to_string(),
        name: actor_path.to_string(),
        location: mid,
        midpoint_uu: mid,
        radius_uu,
        bounds_min: Some(bounds_min),
        bounds_max: Some(bounds_max),
        convex_hulls: Vec::new(),
        ambient_sound_event: None,
        ambient_sound_event_path: None,
        reverb_effect: reverb_effect.map(str::to_string),
        effect_sound_bank: None,
        auto_play: true,
        occluded_volumes: Vec::new(),
        suppressed_environments: Vec::new(),
    }
}

fn snapshot_with_health(
    health: f32,
    max_health: f32,
    down_phase: DownPhase,
    ffyl_remaining_ratio: Option<f32>,
) -> Snapshot {
    let mut snap = Snapshot::default();
    snap.down_phase = down_phase;
    snap.ffyl_remaining_ratio = ffyl_remaining_ratio;
    let mut hud = HudSnapshot::default();
    hud.health = Some(health);
    hud.max_health = Some(max_health);
    hud.down_phase = down_phase;
    snap.hud = Some(hud);
    snap
}

#[test]
fn reverb_preset_selection_maps_cooked_wwise_sound_volume_names() {
    // Dry / outdoor defaults
    assert_eq!(AudioReverbPreset::from_effect_name(None), AudioReverbPreset::OutdoorDry);
    assert_eq!(AudioReverbPreset::from_effect_name(Some("")), AudioReverbPreset::OutdoorDry);
    assert_eq!(AudioReverbPreset::from_effect_name(Some("   ")), AudioReverbPreset::OutdoorDry);
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("AkEnv_Outdoor_Blizzard")),
        AudioReverbPreset::OutdoorDry
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("Exterior_Open_Air")),
        AudioReverbPreset::OutdoorDry
    );
    assert_eq!(AudioReverbPreset::OutdoorDry.acoustic_params().wet, 0.0);

    // Glacial / Ice_P caves & igloos
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("AkBank_Interior_Cave")),
        AudioReverbPreset::CaveIce
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("Env_Glacial_Igloo_Claptrap")),
        AudioReverbPreset::CaveIce
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("Env_Ice_Cavern_01")),
        AudioReverbPreset::CaveIce
    );

    // SouthernShelf_P Flynt's ship / metal hull interiors
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("Env_Flynt_Ship_Interior")),
        AudioReverbPreset::MetalShip
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("AkEnv_Metal_Cargo_Hold")),
        AudioReverbPreset::MetalShip
    );

    // Sanctuary / Liar's Berg small rooms & shacks
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("Env_Small_Room_Shack")),
        AudioReverbPreset::SmallRoom
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("AkEnv_Sanctuary_Moxxi_Bar")),
        AudioReverbPreset::SmallRoom
    );

    // Large halls / chambers / HQ
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("Env_Large_Hall_Chamber")),
        AudioReverbPreset::LargeHall
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("AkEnv_Sanctuary_HQ")),
        AudioReverbPreset::LargeHall
    );

    // Every indoor preset has positive wet mix and finite bounded parameters
    for preset in [
        AudioReverbPreset::SmallRoom,
        AudioReverbPreset::CaveIce,
        AudioReverbPreset::MetalShip,
        AudioReverbPreset::LargeHall,
    ] {
        let p = preset.acoustic_params();
        assert!(p.wet > 0.0 && p.wet <= 0.85, "{preset:?} wet={}", p.wet);
        assert!(p.feedback > 0.0 && p.feedback < 0.92, "{preset:?} fb={}", p.feedback);
        assert!(p.lpf_cutoff_hz >= 400.0 && p.lpf_cutoff_hz < 20_000.0);
        assert!(p.outdoor_ambient_muffle_hz >= 400.0 && p.outdoor_ambient_muffle_hz < 5_000.0);
    }
}

#[test]
fn sound_volume_manager_updates_audio_engine_reverb_preset_across_doorway() {
    let mut engine = AudioEngine::new_headless(None, 48_000);
    let mut mgr = SoundVolumeManager::new();
    let soundscape = MapSoundscapeExtraction {
        sound_volumes: vec![make_synthetic_volume(
            "Glacial_Audio.WwiseSoundVolume_1",
            [-500.0, -500.0, -200.0],
            [500.0, 500.0, 400.0],
            Some("AkEnv_Glacial_Interior_Igloo"),
        )],
        replicated_ambient_sounds: Vec::new(),
    };
    mgr.set_soundscape(soundscape);

    // Outdoors -> OutdoorDry
    let outside = SpatialAudioListener {
        eye: [2_000.0, 0.0, 0.0],
        ..SpatialAudioListener::default()
    };
    let _ = mgr.update(&outside, 1.0, &mut engine, 0.016);
    assert_eq!(mgr.active_reverb_effect(), None);
    assert_eq!(engine.active_reverb_preset(), AudioReverbPreset::OutdoorDry);

    // Step inside Claptrap's Place igloo -> CaveIce
    let inside = SpatialAudioListener {
        eye: [0.0, 0.0, 0.0],
        ..SpatialAudioListener::default()
    };
    let _ = mgr.update(&inside, 0.0, &mut engine, 0.016);
    assert_eq!(
        mgr.active_reverb_effect(),
        Some("AkEnv_Glacial_Interior_Igloo")
    );
    assert_eq!(engine.active_reverb_preset(), AudioReverbPreset::CaveIce);

    // Step back outdoors -> OutdoorDry
    let _ = mgr.update(&outside, 1.0, &mut engine, 0.016);
    assert_eq!(mgr.active_reverb_effect(), None);
    assert_eq!(engine.active_reverb_preset(), AudioReverbPreset::OutdoorDry);
}

#[test]
fn dry_bypass_is_bit_exact_when_active_reverb_effect_is_none() {
    let sr = 48_000;
    let frames = 2_048;
    let clip = make_sine_stereo_clip(sr, frames, 440.0, 0.5);

    let mut dry_mixer = AudioMixer::new(sr);
    assert!(dry_mixer.is_reverb_bypassed());
    dry_mixer.set_indoor_reverb_effect(None);
    assert!(dry_mixer.is_reverb_bypassed());
    dry_mixer.push_oneshot(Arc::clone(&clip), 1.0, 0.0);

    let mut out = vec![0.0_f32; frames * 2];
    dry_mixer.mix_into_stereo(&mut out);

    // Compare bit-for-bit against the raw input clip
    for i in 0..frames * 2 {
        assert_eq!(
            out[i], clip.samples[i],
            "dry bypass altered sample at index {i}: got {}, expected {}",
            out[i], clip.samples[i]
        );
    }
}

#[test]
fn doorway_ramp_is_smooth_and_denormal_nan_free_over_10000_samples() {
    let sr = 48_000;
    let mut proc = IndoorReverbProcessor::new(sr);
    assert!(proc.is_bypassed());

    // Start outdoors with a steady 440 Hz tone, then cross a doorway into SmallRoom at frame 1000,
    // then into MetalShip at frame 5000, then back to OutdoorDry at frame 8000, then silence tail.
    let total_frames = 14_000;
    let mut prev_l = 0.0_f32;
    let mut prev_r = 0.0_f32;
    let mut max_step_at_doorway = 0.0_f32;
    let mut wet_seen_indoors = false;

    for i in 0..total_frames {
        if i == 1_000 {
            proc.set_effect_name(Some("Env_Small_Room_Shack"));
        } else if i == 5_000 {
            proc.set_effect_name(Some("Env_Metal_Ship_Hull"));
        } else if i == 8_000 {
            proc.set_effect_name(None);
        }

        // Inject steady tone for first 10,000 samples, then exact silence to test denormal flush
        let (in_l, in_r) = if i < 10_000 {
            let t = (i as f64) / f64::from(sr);
            let s = sin_f64(std::f64::consts::TAU * 440.0 * t) as f32 * 0.35;
            (s, s)
        } else {
            (0.0, 0.0)
        };

        let (out_l, out_r) = proc.process_frame(in_l, in_r, 0.0, 0.0);
        assert!(out_l.is_finite() && out_r.is_finite(), "non-finite at frame {i}");
        assert!(
            out_l == 0.0 || out_l.abs() >= 1e-20,
            "denormal leak L at frame {i}: {out_l}"
        );
        assert!(
            out_r == 0.0 || out_r.abs() >= 1e-20,
            "denormal leak R at frame {i}: {out_r}"
        );

        if i == 4_500 && proc.current_wet() > 0.12 {
            wet_seen_indoors = true;
        }
        if i == 7_500 {
            assert!(
                proc.current_wet() > 0.20,
                "expected MetalShip wet level to climb above 0.20, got {}",
                proc.current_wet()
            );
        }
        if (995..=1_020).contains(&i) || (4_995..=5_020).contains(&i) || (7_995..=8_020).contains(&i)
        {
            let dl = (out_l - prev_l).abs();
            let dr = (out_r - prev_r).abs();
            max_step_at_doorway = max_step_at_doorway.max(dl).max(dr);
        }
        prev_l = out_l;
        prev_r = out_r;
    }

    assert!(wet_seen_indoors, "reverb wet level should ramp up indoors");
    // A 440 Hz sine at 0.35 amp has max per-sample delta ~ 0.020; any click/pop would exceed 0.15.
    assert!(
        max_step_at_doorway < 0.08,
        "doorway transition produced click/step discontinuity: max delta = {max_step_at_doorway}"
    );

    // Adversarial NaN / Inf injection must never poison subsequent output
    proc.set_preset(AudioReverbPreset::CaveIce);
    let (l_nan, r_nan) = proc.process_frame(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN);
    assert!(l_nan.is_finite() && r_nan.is_finite());
    for i in 0..4_096 {
        let (l, r) = proc.process_frame(0.0, 0.0, 0.0, 0.0);
        assert!(l.is_finite() && r.is_finite(), "poisoned after NaN at {i}");
        assert!(l == 0.0 || l.abs() >= 1e-20, "denormal after NaN at {i}: {l}");
        assert!(r == 0.0 || r.abs() >= 1e-20, "denormal after NaN at {i}: {r}");
    }
}

#[test]
fn indoor_reverb_produces_audible_tail_and_muffles_outdoor_ambient_wind() {
    let sr = 48_000;
    // 1. Impulse produces a decaying reverb tail indoors (and zero tail outdoors)
    let mut impulse_samples = vec![0.0_f32; 64 * 2];
    impulse_samples[0] = 0.8;
    impulse_samples[1] = 0.8;
    let impulse = Arc::new(PcmClip {
        sample_rate: sr,
        channels: 2,
        samples: impulse_samples,
    });

    let mut mixer = AudioMixer::new(sr);
    mixer.set_reverb_preset(AudioReverbPreset::CaveIce);
    // Warm up the wet ramp first
    let mut warmup = vec![0.0_f32; 16_000 * 2];
    mixer.mix_into_stereo(&mut warmup);
    assert!(mixer.reverb_wet_level() > 0.25);

    mixer.push_oneshot(impulse, 1.0, 0.0);
    let mut tail_buf = vec![0.0_f32; 8_000 * 2];
    mixer.mix_into_stereo(&mut tail_buf);
    // After the 64-frame impulse ends, frames 1000..8000 must contain non-zero reverb reflections
    let tail_energy: f32 = tail_buf[1_000 * 2..]
        .iter()
        .map(|s| s * s)
        .sum();
    assert!(
        tail_energy > 1e-4,
        "expected audible indoor reverb tail after impulse, got energy={tail_energy}"
    );

    // 2. High-frequency outdoor wind bed (`replicated_amb:0`) is low-pass muffled when indoors
    let hf_wind = make_sine_stereo_clip(sr, 4_096, 6_000.0, 0.4);
    let mut outdoor_mixer = AudioMixer::new(sr);
    outdoor_mixer.set_loop("replicated_amb:0", Arc::clone(&hf_wind), 1.0, 0.0);
    let mut out_dry = vec![0.0_f32; 16_000 * 2];
    outdoor_mixer.mix_into_stereo(&mut out_dry);
    let dry_rms = sqrt_f64(
        out_dry[8_000 * 2..]
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / (8_000 * 2) as f64,
    ) as f32;

    let mut indoor_mixer = AudioMixer::new(sr);
    indoor_mixer.set_indoor_acoustic_params(IndoorAcousticParams {
        preset: AudioReverbPreset::CaveIce,
        wet: 0.0, // isolate the outdoor ambient LPF muffling effect
        feedback: 0.0,
        damping: 0.0,
        lpf_cutoff_hz: 7_500.0,
        outdoor_ambient_muffle_hz: 950.0,
    });
    indoor_mixer.set_loop("replicated_amb:0", hf_wind, 1.0, 0.0);
    let mut out_muffled = vec![0.0_f32; 16_000 * 2];
    indoor_mixer.mix_into_stereo(&mut out_muffled);
    let muffled_rms = sqrt_f64(
        out_muffled[8_000 * 2..]
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / (8_000 * 2) as f64,
    ) as f32;

    assert!(
        muffled_rms < dry_rms * 0.45,
        "expected 6 kHz outdoor wind bed to be strongly muffled indoors: dry_rms={dry_rms}, muffled_rms={muffled_rms}"
    );
}

#[test]
fn low_health_warning_enforces_25_to_35_percent_hysteresis() {
    // Verify catalog metadata for LowHealthWarning
    assert_eq!(PlayAudioCue::LowHealthWarning.label(), "low_health_warning");
    assert!(!cue_candidates(PlayAudioCue::LowHealthWarning).is_empty());
    assert!(cue_default_gain(PlayAudioCue::LowHealthWarning) > 0.0);

    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");

    // 1. Start healthy at 80% HP -> no warning
    bridge.sync_snapshot(&snapshot_with_health(80.0, 100.0, DownPhase::Alive, None), 0.016);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::LowHealthWarning));

    // 2. Drop from 80% -> 20% (< 25%) -> emits LowHealthWarning once
    bridge.sync_snapshot(&snapshot_with_health(20.0, 100.0, DownPhase::Alive, None), 0.016);
    assert!(bridge.last_frame_cues().contains(&PlayAudioCue::LowHealthWarning));

    // 3. Stay at 20% -> does NOT repeat
    bridge.sync_snapshot(&snapshot_with_health(20.0, 100.0, DownPhase::Alive, None), 0.016);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::LowHealthWarning));

    // 4. Minor regen 20% -> 30% (still < 35% hysteresis reset) -> then drop back to 22% -> MUST NOT spam!
    bridge.sync_snapshot(&snapshot_with_health(30.0, 100.0, DownPhase::Alive, None), 0.016);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::LowHealthWarning));
    bridge.sync_snapshot(&snapshot_with_health(22.0, 100.0, DownPhase::Alive, None), 0.016);
    assert!(
        !bridge.last_frame_cues().contains(&PlayAudioCue::LowHealthWarning),
        "LowHealthWarning must not re-fire before health heals to >= 35%"
    );

    // 5. Heal to 36% (>= 35% reset) -> re-arms!
    bridge.sync_snapshot(&snapshot_with_health(36.0, 100.0, DownPhase::Alive, None), 0.016);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::LowHealthWarning));

    // 6. Drop from 36% -> 20% -> fires LowHealthWarning again!
    bridge.sync_snapshot(&snapshot_with_health(20.0, 100.0, DownPhase::Alive, None), 0.016);
    assert!(
        bridge.last_frame_cues().contains(&PlayAudioCue::LowHealthWarning),
        "LowHealthWarning should re-fire after healing >= 35% and dropping < 25% again"
    );
}

#[test]
fn ffyl_heartbeat_accelerates_as_bleedout_drops_and_stops_on_revive_menu_death_or_reset() {
    // Pure cadence curve checks
    assert!((ffyl_heartbeat_interval_sec(1.0) - FFYL_HEARTBEAT_MAX_CADENCE_SEC).abs() < 1e-5);
    assert!((ffyl_heartbeat_interval_sec(0.0) - FFYL_HEARTBEAT_MIN_CADENCE_SEC).abs() < 1e-5);
    assert!(ffyl_heartbeat_interval_sec(0.2) < ffyl_heartbeat_interval_sec(0.8));

    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "SouthernShelf_P");

    // 1. FFYL at high bleed-out (ratio = 1.0 -> ~1.00 s cadence) over 2.5 seconds -> 2 beats
    let mut high_bleed_beats = 0usize;
    let dt = 0.05_f32;
    for _ in 0..50 {
        let snap = snapshot_with_health(0.0, 100.0, DownPhase::Downed, Some(1.0));
        bridge.sync_snapshot(&snap, dt);
        if bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat) {
            high_bleed_beats += 1;
        }
    }
    assert_eq!(
        high_bleed_beats, 2,
        "expected 2 heartbeats in 2.5s at 1.00s cadence, got {high_bleed_beats}"
    );
    assert!(
        (bridge.last_heartbeat_gain() - cue_default_gain(PlayAudioCue::FfylHeartbeat)).abs() < 1e-5
    );

    // 2. FFYL near bleed-out (ratio = 0.05 -> ~0.449 s cadence) over 2.5 seconds -> 5 beats (faster!)
    bridge.reset_health_audio_state();
    let mut low_bleed_beats = 0usize;
    for _ in 0..50 {
        let snap = snapshot_with_health(0.0, 100.0, DownPhase::Downed, Some(0.05));
        bridge.sync_snapshot(&snap, dt);
        if bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat) {
            low_bleed_beats += 1;
        }
    }
    assert!(
        low_bleed_beats > high_bleed_beats && low_bleed_beats >= 5,
        "expected accelerating FFYL heartbeat near bleed-out: low_bleed_beats={low_bleed_beats}, high_bleed_beats={high_bleed_beats}"
    );

    // 3. Critical low-health alive (< 25% HP) -> softer, slower 1.15 s heartbeat pulse
    bridge.reset_health_audio_state();
    bridge.sync_snapshot(&snapshot_with_health(80.0, 100.0, DownPhase::Alive, None), 0.016);
    let mut low_hp_beats = 0usize;
    let steps = ((LOW_HEALTH_HEARTBEAT_CADENCE_SEC * 2.5) / dt) as usize;
    for _ in 0..steps {
        let snap = snapshot_with_health(18.0, 100.0, DownPhase::Alive, None);
        bridge.sync_snapshot(&snap, dt);
        if bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat) {
            low_hp_beats += 1;
        }
    }
    assert_eq!(
        low_hp_beats, 2,
        "expected 2 softer low-health heartbeats over 2.5x cadence, got {low_hp_beats}"
    );
    let expected_soft_gain =
        cue_default_gain(PlayAudioCue::FfylHeartbeat) * LOW_HEALTH_HEARTBEAT_GAIN_SCALE;
    assert!(
        (bridge.last_heartbeat_gain() - expected_soft_gain).abs() < 1e-5,
        "expected softer low-HP heartbeat gain {expected_soft_gain}, got {}",
        bridge.last_heartbeat_gain()
    );

    // 4. Healing to >= 30% stops heartbeat immediately
    for _ in 0..40 {
        let snap = snapshot_with_health(30.0, 100.0, DownPhase::Alive, None);
        bridge.sync_snapshot(&snap, dt);
        assert!(
            !bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat),
            "heartbeat must stop immediately at >= 30% HP"
        );
    }

    // 5. Entering pause menu silences heartbeat immediately (even while < 25% HP)
    for _ in 0..40 {
        let mut snap = snapshot_with_health(15.0, 100.0, DownPhase::Alive, None);
        snap.pause_menu = Some(PauseMenuState::default());
        bridge.sync_snapshot(&snap, dt);
        assert!(
            !bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat),
            "heartbeat must stay silent in pause menu"
        );
    }

    // 6. Entering BleedingOut / Respawning silences heartbeat immediately
    for phase in [DownPhase::BleedingOut, DownPhase::Respawning] {
        for _ in 0..30 {
            let snap = snapshot_with_health(0.0, 100.0, phase, Some(0.0));
            bridge.sync_snapshot(&snap, dt);
            assert!(
                !bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat),
                "heartbeat must stay silent in {phase:?}"
            );
        }
    }

    // 7. Map reset (`set_soundscape`) clears timer so no immediate stale beat fires
    bridge.sync_snapshot(&snapshot_with_health(15.0, 100.0, DownPhase::Alive, None), 0.5);
    bridge.set_soundscape(MapSoundscapeExtraction {
        sound_volumes: Vec::new(),
        replicated_ambient_sounds: Vec::new(),
    });
    bridge.sync_snapshot(&snapshot_with_health(100.0, 100.0, DownPhase::Alive, None), 0.5);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::FfylHeartbeat));
}
