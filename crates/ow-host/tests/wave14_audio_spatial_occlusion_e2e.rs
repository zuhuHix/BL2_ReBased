//! Wave 14 #3 end-to-end verification for 3D stereo spatialization, per-emitter occlusion LPF,
//! `WwiseSoundVolume` indoor/outdoor occlusion, `VoicePriority` polyphony budget, and Wave 12-14
//! combat/shield/hitmarker/hub audio cues.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lane `lane/swarm-w14-audio-spatial`.

use std::sync::Arc;

use ow_assets::sound_volumes::{
    DEFAULT_DIFFERENT_ROOM_OCCLUSION, DEFAULT_INDOOR_OUTDOOR_OCCLUSION, MapSoundscapeExtraction,
    SoundVolumeOcclusion, WwiseSoundVolumeZone, compute_sound_volume_occlusion,
};
use ow_core::num::{sin_f64, sqrt_f64};
use ow_host::audio::cues::{
    PlayAudioBridge, PlayAudioCue, cue_candidates, cue_cooldown_sec, cue_default_gain,
    synthesize_cue_fallback_clip,
};
use ow_host::audio::{
    AudioBus, AudioMixer, MAX_ONESHOT_VOICES, PcmClip, SoundVolumeManager, SpatialAudioListener,
    SpatialMixGains, VoicePriority, compute_spatial_3d, compute_spatial_gain_pan,
    equal_power_pan_gains, occlusion_gain_scale, occlusion_lpf_cutoff_hz,
};

fn synth_sine_stereo(freq_hz: f64, sample_rate: u32, frames: usize, amp: f32) -> Arc<PcmClip> {
    let mut samples = Vec::with_capacity(frames * 2);
    let tau = std::f64::consts::TAU;
    let sr = f64::from(sample_rate);
    for i in 0..frames {
        let s = (sin_f64(tau * freq_hz * (i as f64) / sr) as f32) * amp;
        samples.push(s);
        samples.push(s);
    }
    Arc::new(PcmClip {
        sample_rate,
        channels: 2,
        samples,
    })
}

fn stereo_rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = buf.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    sqrt_f64(sum_sq / (buf.len() as f64)) as f32
}

#[test]
fn spatial_3d_equal_power_panning_attenuation_and_nan_zero_dist_guards() {
    let listener = SpatialAudioListener {
        eye: [100.0, 200.0, 50.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };

    // Zero distance: no divide-by-zero, full attenuation, center pan.
    let at_eye = compute_spatial_3d(&listener, listener.eye, 200.0, 2_000.0, 1.0);
    assert_eq!(at_eye.attenuation, 1.0);
    assert_eq!(at_eye.pan, 0.0);
    let power_center = at_eye.left_gain * at_eye.left_gain + at_eye.right_gain * at_eye.right_gain;
    assert!((power_center - 1.0).abs() < 1e-4, "equal-power center invariant");

    // Hard right (+Y) vs hard left (-Y).
    let right_src = compute_spatial_3d(&listener, [100.0, 300.0, 50.0], 200.0, 2_000.0, 1.0);
    assert!((right_src.pan - 1.0).abs() < 1e-5);
    assert!(right_src.right_gain > 0.99 && right_src.left_gain < 1e-4);

    let left_src = compute_spatial_3d(&listener, [100.0, 100.0, 50.0], 200.0, 2_000.0, 1.0);
    assert!((left_src.pan + 1.0).abs() < 1e-5);
    assert!(left_src.left_gain > 0.99 && left_src.right_gain < 1e-4);

    // Equal-power law across [-1, 1].
    for step in -10..=10 {
        let p = (step as f32) / 10.0;
        let (gl, gr) = equal_power_pan_gains(p);
        let energy = gl * gl + gr * gr;
        assert!((energy - 1.0).abs() < 1e-4, "pan={p} energy={energy}");
    }

    // Monotonic distance rolloff and exact silence at/beyond max_dist.
    let d1 = compute_spatial_3d(&listener, [500.0, 200.0, 50.0], 200.0, 2_000.0, 1.0);
    let d2 = compute_spatial_3d(&listener, [1_200.0, 200.0, 50.0], 200.0, 2_000.0, 1.0);
    let d_max = compute_spatial_3d(&listener, [2_100.0, 200.0, 50.0], 200.0, 2_000.0, 1.0);
    assert!(d1.attenuation > d2.attenuation && d2.attenuation > 0.0);
    assert_eq!(d_max, SpatialMixGains::SILENT);

    // NaN / Inf / degenerate right vector safety.
    assert_eq!(
        compute_spatial_3d(&listener, [f64::NAN, 0.0, 0.0], 200.0, 2_000.0, 1.0),
        SpatialMixGains::SILENT
    );
    assert_eq!(
        compute_spatial_3d(&listener, [f64::INFINITY, 0.0, 0.0], 200.0, 2_000.0, 1.0),
        SpatialMixGains::SILENT
    );
    assert_eq!(
        compute_spatial_3d(&listener, [200.0, 200.0, 50.0], 200.0, f32::NAN, 1.0),
        SpatialMixGains::SILENT
    );
    let bad_right = SpatialAudioListener {
        eye: [0.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 0.0, 0.0],
    };
    let deg = compute_spatial_3d(&bad_right, [0.0, 100.0, 0.0], 200.0, 2_000.0, 1.0);
    assert_eq!(deg.pan, 0.0);
    assert!(deg.left_gain.is_finite() && deg.right_gain.is_finite());

    let (g_nan, p_nan) = compute_spatial_gain_pan(&listener, [f64::NAN, 0.0, 0.0], 1.0, 200.0, 2_000.0);
    assert_eq!((g_nan, p_nan), (0.0, 0.0));
}

#[test]
fn per_emitter_occlusion_lpf_attenuates_high_frequencies_and_ramps_smoothly() {
    let sr = 48_000;
    let hi_tone = synth_sine_stereo(6_000.0, sr, 4_096, 0.8);

    // Dry (occlusion = 0.0) vs heavily occluded (occlusion = 0.9).
    let mut dry_mixer = AudioMixer::new(sr);
    assert!(dry_mixer.push_oneshot_spatial_occluded(
        Arc::clone(&hi_tone),
        1.0,
        1.0,
        AudioBus::Sfx,
        VoicePriority::PlayerCombat,
        0.0,
    ));
    let mut dry_buf = vec![0.0_f32; 4_096 * 2];
    dry_mixer.mix_into_stereo(&mut dry_buf);

    let mut occ_mixer = AudioMixer::new(sr);
    assert!(occ_mixer.push_oneshot_spatial_occluded(
        Arc::clone(&hi_tone),
        1.0,
        1.0,
        AudioBus::Sfx,
        VoicePriority::PlayerCombat,
        0.9,
    ));
    let mut occ_buf = vec![0.0_f32; 4_096 * 2];
    occ_mixer.mix_into_stereo(&mut occ_buf);

    let dry_rms = stereo_rms(&dry_buf[512..]);
    let occ_rms = stereo_rms(&occ_buf[512..]);
    assert!(dry_rms > 0.5, "dry 6 kHz tone should have strong RMS, got {dry_rms}");
    assert!(
        occ_rms < dry_rms * 0.25,
        "occluded 6 kHz tone must be strongly low-pass damped (dry={dry_rms}, occ={occ_rms})"
    );
    assert!(occ_buf.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));

    // Verify monotonic cutoff and gain curves.
    assert!(occlusion_lpf_cutoff_hz(0.0) > occlusion_lpf_cutoff_hz(0.5));
    assert!(occlusion_lpf_cutoff_hz(0.5) > occlusion_lpf_cutoff_hz(1.0));
    assert!(occlusion_gain_scale(0.0) > occlusion_gain_scale(0.5));
    assert!(occlusion_gain_scale(0.5) > occlusion_gain_scale(1.0));

    // Smooth doorway transition on a looping voice: toggling occlusion 0.0 -> 1.0 -> 0.0 must not
    // produce a large instantaneous sample jump (click).
    let dc_tone = synth_sine_stereo(440.0, sr, 4_800, 0.6);
    let mut loop_mixer = AudioMixer::new(sr);
    loop_mixer.set_loop("doorway_emitter", dc_tone, 1.0, 0.0);
    let mut block_a = vec![0.0_f32; 1_024 * 2];
    loop_mixer.mix_into_stereo(&mut block_a);
    let last_l_before = block_a[block_a.len() - 2];

    assert!(loop_mixer.set_loop_occlusion("doorway_emitter", 1.0));
    assert_eq!(loop_mixer.loop_occlusion("doorway_emitter"), Some(1.0));
    let mut block_b = vec![0.0_f32; 4_096 * 2];
    loop_mixer.mix_into_stereo(&mut block_b);
    let first_l_after = block_b[0];
    assert!(
        (first_l_after - last_l_before).abs() < 0.15,
        "occlusion transition must ramp smoothly without harsh click (before={last_l_before}, after={first_l_after})"
    );
    assert!(block_b.iter().all(|s| s.is_finite()));
}

#[test]
fn sound_volume_indoor_outdoor_occlusion_integrates_with_manager_and_bridge() {
    let exterior = WwiseSoundVolumeZone {
        level: "SouthernShelf_Audio".into(),
        actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_Exterior".into(),
        name: "WwiseSoundVolume_Exterior".into(),
        location: [0.0, 0.0, 0.0],
        midpoint_uu: [0.0, 0.0, 0.0],
        radius_uu: 8_000.0,
        bounds_min: None,
        bounds_max: None,
        convex_hulls: Vec::new(),
        ambient_sound_event: Some("Ak_Play_Map_Southern_Shelf_Wind".into()),
        ambient_sound_event_path: None,
        reverb_effect: None,
        effect_sound_bank: None,
        auto_play: true,
        occluded_volumes: Vec::new(),
        suppressed_environments: Vec::new(),
    };
    let liars_berg_shack = WwiseSoundVolumeZone {
        level: "SouthernShelf_Audio".into(),
        actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_Shack".into(),
        name: "WwiseSoundVolume_Shack".into(),
        location: [1_000.0, 0.0, 0.0],
        midpoint_uu: [1_000.0, 0.0, 0.0],
        radius_uu: 300.0,
        bounds_min: None,
        bounds_max: None,
        convex_hulls: Vec::new(),
        ambient_sound_event: Some("Ak_Play_Interior_Shack".into()),
        ambient_sound_event_path: None,
        reverb_effect: Some("Reverb_Small_Room".into()),
        effect_sound_bank: None,
        auto_play: true,
        occluded_volumes: vec![SoundVolumeOcclusion {
            sound_volume_path: Some(exterior.actor_path.clone()),
            max_occlusion: 0.80,
            fade_distance: 120.0,
            fade_in: true,
            external_fade: false,
        }],
        suppressed_environments: Vec::new(),
    };
    let flynt_hold = WwiseSoundVolumeZone {
        level: "SouthernShelf_Audio".into(),
        actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_ShipHold".into(),
        name: "WwiseSoundVolume_ShipHold".into(),
        location: [-1_000.0, 0.0, 0.0],
        midpoint_uu: [-1_000.0, 0.0, 0.0],
        radius_uu: 300.0,
        bounds_min: None,
        bounds_max: None,
        convex_hulls: Vec::new(),
        ambient_sound_event: Some("Ak_Play_Interior_MetalShip".into()),
        ambient_sound_event_path: None,
        reverb_effect: Some("Reverb_Metal_Ship".into()),
        effect_sound_bank: None,
        auto_play: true,
        occluded_volumes: Vec::new(),
        suppressed_environments: Vec::new(),
    };

    let soundscape = MapSoundscapeExtraction {
        replicated_ambient_sounds: Vec::new(),
        sound_volumes: vec![exterior, liars_berg_shack, flynt_hold],
    };

    assert_eq!(
        compute_sound_volume_occlusion(&soundscape.sound_volumes, [1_000.0, 0.0, 0.0], [1_050.0, 0.0, 0.0]),
        0.0
    );
    assert!(
        (soundscape.compute_occlusion([1_000.0, 0.0, 0.0], [0.0, 500.0, 0.0]) - 0.80).abs() < 1e-6
    );
    assert!(
        (soundscape.compute_occlusion([0.0, 500.0, 0.0], [-1_000.0, 0.0, 0.0])
            - DEFAULT_INDOOR_OUTDOOR_OCCLUSION)
            .abs()
            < 1e-6
    );
    assert!(
        soundscape.compute_occlusion([1_000.0, 0.0, 0.0], [-1_000.0, 0.0, 0.0])
            >= DEFAULT_DIFFERENT_ROOM_OCCLUSION
    );

    let mut mgr = SoundVolumeManager::new();
    mgr.set_soundscape(soundscape.clone());
    assert!((mgr.compute_emitter_occlusion([1_000.0, 0.0, 0.0], [0.0, 500.0, 0.0]) - 0.80).abs() < 1e-6);

    // End-to-end headless PlayAudioBridge with soundscape triggers a 3D occluded synth cue cleanly.
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "SouthernShelf_P");
    bridge.set_soundscape(soundscape);
    bridge.set_listener_pose([1_000.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    assert!(bridge.trigger_cue_3d_with_sound_volumes(
        PlayAudioCue::FlyntFlameGrateWhoosh,
        [1_000.0, 600.0, 0.0],
        3_000.0,
    ));
    assert!(bridge.engine().active_voice_count() >= 1);
}

#[test]
fn voice_priority_budget_protects_critical_cues_during_firefight_flood() {
    let sr = 48_000;
    let clip = synth_sine_stereo(440.0, sr, 2_048, 0.2);
    let mut mixer = AudioMixer::new(sr);

    // Fill all MAX_ONESHOT_VOICES slots with CriticalUi + Dialogue voices.
    for i in 0..MAX_ONESHOT_VOICES {
        let prio = if i % 2 == 0 {
            VoicePriority::CriticalUi
        } else {
            VoicePriority::Dialogue
        };
        assert!(mixer.push_oneshot_with_priority(Arc::clone(&clip), 0.2, 0.0, AudioBus::Sfx, prio));
    }
    assert_eq!(mixer.oneshot_voice_count(), MAX_ONESHOT_VOICES);

    // Flood 64 FootstepFoley + WorldAmbient impacts: none may evict CriticalUi or Dialogue.
    for i in 0..64 {
        let low_prio = if i % 2 == 0 {
            VoicePriority::FootstepFoley
        } else {
            VoicePriority::WorldAmbient
        };
        assert!(!mixer.push_oneshot_with_priority(Arc::clone(&clip), 0.2, 0.0, AudioBus::Sfx, low_prio));
    }
    assert_eq!(mixer.dropped_low_priority_count(), 64);
    assert_eq!(mixer.evicted_voice_count(), 0);
    assert_eq!(mixer.oneshot_count_with_priority(VoicePriority::CriticalUi), MAX_ONESHOT_VOICES / 2);
    assert_eq!(mixer.oneshot_count_with_priority(VoicePriority::Dialogue), MAX_ONESHOT_VOICES / 2);

    // Now test the reverse: fill all slots with FootstepFoley, then push CriticalUi cues ->
    // they must evict FootstepFoley voices and never be dropped!
    let mut firefight = AudioMixer::new(sr);
    for _ in 0..MAX_ONESHOT_VOICES {
        assert!(firefight.push_oneshot_with_priority(
            Arc::clone(&clip),
            0.15,
            0.0,
            AudioBus::Sfx,
            VoicePriority::FootstepFoley,
        ));
    }
    for _ in 0..4 {
        assert!(firefight.push_oneshot_with_priority(
            Arc::clone(&clip),
            0.5,
            0.0,
            AudioBus::Sfx,
            VoicePriority::CriticalUi,
        ));
    }
    assert_eq!(firefight.oneshot_voice_count(), MAX_ONESHOT_VOICES);
    assert_eq!(firefight.oneshot_count_with_priority(VoicePriority::CriticalUi), 4);
    assert_eq!(firefight.oneshot_count_with_priority(VoicePriority::FootstepFoley), MAX_ONESHOT_VOICES - 4);
    assert_eq!(firefight.evicted_voice_count(), 4);

    let mut out = vec![0.0_f32; 512 * 2];
    firefight.mix_into_stereo(&mut out);
    assert!(out.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
}

#[test]
fn wave14_cues_have_distinct_synth_fallbacks_priorities_and_dedup_cooldowns() {
    assert_eq!(PlayAudioCue::ALL_W14.len(), 14);
    assert_eq!(PlayAudioCue::WAVE14_SYNTH_CUES.len(), 15);

    let sr = 48_000;
    let mut signatures: Vec<(PlayAudioCue, usize, f32)> = Vec::new();
    for &cue in PlayAudioCue::WAVE14_SYNTH_CUES {
        assert!(!cue.label().is_empty());
        assert!(!cue_candidates(cue).is_empty(), "{cue:?} must have Wwise candidates");
        assert!(cue_default_gain(cue) > 0.0 && cue_default_gain(cue) <= 1.0);

        let clip = synthesize_cue_fallback_clip(cue, sr)
            .unwrap_or_else(|| panic!("expected synth fallback for {cue:?}"));
        assert_eq!(clip.channels, 2);
        assert_eq!(clip.sample_rate, sr);
        assert!(clip.frame_count() >= 64);
        assert!(clip.samples.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        let peak = clip.peak_amplitude();
        assert!(peak > 0.05, "{cue:?} synth clip must be audibly non-silent (peak={peak})");
        signatures.push((cue, clip.frame_count(), stereo_rms(&clip.samples)));
    }

    // Verify the three hitmarkers (Crit, Shield, Blocked) have distinct waveforms.
    let crit = synthesize_cue_fallback_clip(PlayAudioCue::HitmarkerCrit, sr);
    let shield = synthesize_cue_fallback_clip(PlayAudioCue::HitmarkerShield, sr);
    let blocked = synthesize_cue_fallback_clip(PlayAudioCue::HitmarkerBlocked, sr);
    assert!(crit.is_some() && shield.is_some() && blocked.is_some());
    if let (Some(c), Some(s), Some(b)) = (crit, shield, blocked) {
        assert_ne!(c.samples, s.samples);
        assert_ne!(s.samples, b.samples);
        assert_ne!(c.samples, b.samples);
    }

    // Verify priority tiers for key Wave 14 cues.
    assert_eq!(PlayAudioCue::LevelUpFanfare.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::BadassRankUp.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::ChallengeCompleted.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::SlotMachineJackpot.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::GoldenChestOpen.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::FlyntFlameGrateWhoosh.voice_priority(), VoicePriority::BossAndThreat);
    assert_eq!(PlayAudioCue::RiotShieldRicochet.voice_priority(), VoicePriority::PlayerCombat);
    assert_eq!(PlayAudioCue::FootstepSnow.voice_priority(), VoicePriority::FootstepFoley);

    // Headless PlayAudioBridge triggers all 14 new ALL_W14 cues via auto synth fallback (plus
    // HitmarkerCrit via trigger_with_synth_fallback) and enforces deterministic per-cue dedup cooldowns.
    let mut bridge = PlayAudioBridge::new_headless(None, sr, "Sanctuary_P");
    assert!(bridge.trigger_with_synth_fallback(PlayAudioCue::HitmarkerCrit));
    for &cue in PlayAudioCue::ALL_W14 {
        assert!(bridge.trigger(cue), "headless synth fallback must fire for {cue:?}");
        if cue_cooldown_sec(cue) > 0.0 {
            assert!(
                !bridge.trigger(cue),
                "immediate duplicate of {cue:?} must be deduped by cooldown"
            );
            assert!(bridge.cue_cooldown_remaining(cue) > 0.0);
        }
    }
    bridge.tick_cue_cooldowns(0.5);
    assert_eq!(bridge.cue_cooldown_remaining(PlayAudioCue::HitmarkerShield), 0.0);
    assert!(bridge.trigger(PlayAudioCue::HitmarkerShield));
    assert!(bridge.trigger(PlayAudioCue::MoxxiTipChime));
    assert_eq!(signatures.len(), 15);
}
