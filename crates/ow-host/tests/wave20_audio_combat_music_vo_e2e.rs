//! Wave 20 #1 end-to-end verification for zero-alloc ECHO/Dialogue voice ducking (`-4.5 dB` / `0.60x`),
//! dynamic combat/boss music intensity state machine (`Explore` / `AmbientTension` / `Combat` /
//! `BossFight` / `VictoryStinger`), and the 12 Wave 17-19 combat/Phaselock/barrel/hub audio cues.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lane `lane/swarm-w20-audio-music-vo`.

use std::sync::Arc;

use ow_core::num::{sin_f64, sqrt_f64};
use ow_host::audio::cues::{
    PlayAudioBridge, PlayAudioCue, cue_candidates, cue_cooldown_sec, cue_default_gain,
    synthesize_cue_fallback_clip,
};
use ow_host::audio::{
    AudioBus, AudioMixer, DIALOGUE_PRIORITY_DUCK_ATTACK_SEC, DIALOGUE_PRIORITY_DUCK_GAIN,
    DIALOGUE_PRIORITY_DUCK_RELEASE_SEC, DialogueDuckEnvelope, DynamicMusicStateMachine,
    MUSIC_COMBAT_DECAY_COOLDOWN_SEC, MUSIC_VICTORY_STINGER_DURATION_SEC, MusicIntensitySignals,
    MusicIntensityState, PcmClip, VoicePriority,
};

fn synth_const_stereo(val: f32, sample_rate: u32, frames: usize) -> Arc<PcmClip> {
    Arc::new(PcmClip {
        sample_rate,
        channels: 2,
        samples: vec![val; frames * 2],
    })
}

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
fn dialogue_duck_envelope_attack_release_and_nan_zero_dt_guards() {
    assert!((DIALOGUE_PRIORITY_DUCK_GAIN - 0.60).abs() < 1e-6);
    assert!((DIALOGUE_PRIORITY_DUCK_ATTACK_SEC - 0.08).abs() < 1e-6);
    assert!((DIALOGUE_PRIORITY_DUCK_RELEASE_SEC - 0.45).abs() < 1e-6);

    let mut env = DialogueDuckEnvelope::new();
    assert!((env.gain() - 1.0).abs() < 1e-6);

    // NaN / Inf / zero / negative dt must leave state finite and unchanged.
    assert!((env.step(true, f32::NAN) - 1.0).abs() < 1e-6);
    assert!((env.step(true, f32::INFINITY) - 1.0).abs() < 1e-6);
    assert!((env.step(true, f32::NEG_INFINITY) - 1.0).abs() < 1e-6);
    assert!((env.step(true, 0.0) - 1.0).abs() < 1e-6);
    assert!((env.step(true, -0.5) - 1.0).abs() < 1e-6);

    // Mid-attack (half of 0.08 s = 0.04 s) should be halfway between 1.0 and 0.60 (~0.80).
    let mid_attack = env.step(true, 0.04);
    assert!(
        (mid_attack - 0.80).abs() < 1e-3,
        "expected ~0.80 at mid-attack, got {mid_attack}"
    );

    // Completing attack (another 0.04 s) settles cleanly at 0.60x (-4.5 dB).
    let settled_duck = env.step(true, 0.04);
    assert!(
        (settled_duck - DIALOGUE_PRIORITY_DUCK_GAIN).abs() < 1e-5,
        "expected settled duck 0.60, got {settled_duck}"
    );

    // Mid-release (half of 0.45 s = 0.225 s) should be halfway back to 1.0 (~0.80).
    let mid_release = env.step(false, 0.225);
    assert!(
        (mid_release - 0.80).abs() < 1e-3,
        "expected ~0.80 at mid-release, got {mid_release}"
    );

    // Completing release (another 0.25 s) returns to exact 1.0.
    let recovered = env.step(false, 0.25);
    assert!(
        (recovered - 1.0).abs() < 1e-5,
        "expected recovered gain 1.0, got {recovered}"
    );

    // Tiny subnormal dt must remain finite and never produce NaN/Inf.
    let tiny = env.step(true, 1e-30);
    assert!(tiny.is_finite() && (DIALOGUE_PRIORITY_DUCK_GAIN..=1.0).contains(&tiny));
}

#[test]
fn mixer_dialogue_priority_ducks_music_ambient_and_foley_click_free() {
    let sr = 48_000_u32;
    let mut mixer = AudioMixer::new(sr);

    // Steady DC music loop (0.5) so envelope gain is directly observable in output samples.
    let music_clip = synth_const_stereo(0.5, sr, 4_800);
    mixer.set_loop_on_bus("zone_music", music_clip, 1.0, 0.0, AudioBus::Music);

    // Baseline unducked block.
    let mut pre_buf = vec![0.0_f32; 512 * 2];
    mixer.mix_into_stereo(&mut pre_buf);
    assert!((pre_buf[pre_buf.len() - 2] - 0.5).abs() < 1e-4);
    assert!((mixer.dialogue_priority_duck_gain() - 1.0).abs() < 1e-5);
    assert!(!mixer.has_active_dialogue_voice());

    // Push a silent 0.20 s VoicePriority::Dialogue voice so we observe pure ducking of music.
    let dlg_frames = (sr as usize) / 5; // 0.20 s = 9600 frames (> 0.08 s attack)
    let silent_dlg = synth_const_stereo(0.0, sr, dlg_frames);
    assert!(mixer.push_oneshot_with_priority(
        silent_dlg,
        1.0,
        0.0,
        AudioBus::Dialogue,
        VoicePriority::Dialogue,
    ));
    assert!(mixer.has_active_dialogue_voice());

    // Mix across the full 0.20 s dialogue duration and verify smooth click-free attack to 0.60x.
    let mut attack_buf = vec![0.0_f32; dlg_frames * 2];
    mixer.mix_into_stereo(&mut attack_buf);
    assert!(attack_buf.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));

    // Check max adjacent sample delta across attack (no clicks!).
    let mut max_step_attack = 0.0_f32;
    let mut prev_l = pre_buf[pre_buf.len() - 2];
    for frame in 0..dlg_frames {
        let cur_l = attack_buf[frame * 2];
        max_step_attack = max_step_attack.max((cur_l - prev_l).abs());
        prev_l = cur_l;
    }
    assert!(
        max_step_attack < 0.005,
        "dialogue ducking attack must be click-free (max_step={max_step_attack})"
    );

    // At end of 0.20 s dialogue clip, music (0.5) must be ducked to 0.5 * 0.60 = 0.30.
    let settled_l = attack_buf[(dlg_frames - 1) * 2];
    assert!(
        (settled_l - 0.5 * DIALOGUE_PRIORITY_DUCK_GAIN).abs() < 1e-3,
        "expected ducked music sample 0.30, got {settled_l}"
    );
    assert!(
        (mixer.dialogue_priority_duck_gain() - DIALOGUE_PRIORITY_DUCK_GAIN).abs() < 1e-4
    );

    // Dialogue clip finished; mix 0.50 s (> 0.45 s release) and verify smooth click-free recovery to 0.50.
    let release_frames = (sr as usize) / 2;
    let mut release_buf = vec![0.0_f32; release_frames * 2];
    mixer.mix_into_stereo(&mut release_buf);
    let mut max_step_release = 0.0_f32;
    for frame in 0..release_frames {
        let cur_l = release_buf[frame * 2];
        max_step_release = max_step_release.max((cur_l - prev_l).abs());
        prev_l = cur_l;
    }
    assert!(
        max_step_release < 0.005,
        "dialogue ducking release must be click-free (max_step={max_step_release})"
    );
    let recovered_l = release_buf[(release_frames - 1) * 2];
    assert!(
        (recovered_l - 0.5).abs() < 1e-3,
        "expected recovered music sample 0.50, got {recovered_l}"
    );
    assert!((mixer.dialogue_priority_duck_gain() - 1.0).abs() < 1e-4);

    // Verify WorldAmbient and FootstepFoley oneshots are ducked while PlayerCombat stays unducked.
    let mut oneshot_mixer = AudioMixer::new(sr);
    let long_dlg = synth_const_stereo(0.0, sr, sr as usize);
    assert!(oneshot_mixer.push_oneshot_with_priority(
        long_dlg,
        1.0,
        0.0,
        AudioBus::Dialogue,
        VoicePriority::Dialogue,
    ));
    // Settle ducking for 0.12 s (> 0.08 s attack).
    let mut settle = vec![0.0_f32; ((sr as usize) * 12 / 100) * 2];
    oneshot_mixer.mix_into_stereo(&mut settle);
    assert!((oneshot_mixer.dialogue_priority_duck_gain() - DIALOGUE_PRIORITY_DUCK_GAIN).abs() < 1e-4);

    // FootstepFoley oneshot (0.5) should mix at 0.5 * 0.60 = 0.30.
    let step_clip = synth_const_stereo(0.5, sr, 256);
    assert!(oneshot_mixer.push_oneshot_with_priority(
        step_clip,
        1.0,
        0.0,
        AudioBus::Sfx,
        VoicePriority::FootstepFoley,
    ));
    let mut foley_buf = vec![0.0_f32; 256 * 2];
    oneshot_mixer.mix_into_stereo(&mut foley_buf);
    assert!(
        (foley_buf[128 * 2] - 0.5 * DIALOGUE_PRIORITY_DUCK_GAIN).abs() < 1e-3,
        "FootstepFoley must duck to 0.60x during dialogue, got {}",
        foley_buf[128 * 2]
    );

    // WorldAmbient oneshot (0.5) should mix at 0.5 * 0.60 = 0.30.
    let amb_clip = synth_const_stereo(0.5, sr, 256);
    assert!(oneshot_mixer.push_oneshot_with_priority(
        amb_clip,
        1.0,
        0.0,
        AudioBus::Sfx,
        VoicePriority::WorldAmbient,
    ));
    let mut amb_buf = vec![0.0_f32; 256 * 2];
    oneshot_mixer.mix_into_stereo(&mut amb_buf);
    assert!(
        (amb_buf[128 * 2] - 0.5 * DIALOGUE_PRIORITY_DUCK_GAIN).abs() < 1e-3,
        "WorldAmbient must duck to 0.60x during dialogue, got {}",
        amb_buf[128 * 2]
    );

    // PlayerCombat oneshot (0.5) must NOT be ducked (stays 0.50).
    let gun_clip = synth_const_stereo(0.5, sr, 256);
    assert!(oneshot_mixer.push_oneshot_with_priority(
        gun_clip,
        1.0,
        0.0,
        AudioBus::Sfx,
        VoicePriority::PlayerCombat,
    ));
    let mut gun_buf = vec![0.0_f32; 256 * 2];
    oneshot_mixer.mix_into_stereo(&mut gun_buf);
    assert!(
        (gun_buf[128 * 2] - 0.5).abs() < 1e-3,
        "PlayerCombat must remain unducked during dialogue, got {}",
        gun_buf[128 * 2]
    );
}

#[test]
fn dynamic_music_state_machine_transitions_hysteresis_victory_and_nan_guards() {
    let mut sm = DynamicMusicStateMachine::new();
    assert_eq!(sm.state(), MusicIntensityState::Explore);
    assert!((sm.explore_gain() - 1.0).abs() < 1e-6);
    assert!((sm.combat_gain() - 0.0).abs() < 1e-6);

    // NaN / Inf / zero / negative dt leave state and gains finite and valid.
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0] {
        let tr = sm.update(MusicIntensitySignals::default(), bad_dt);
        assert_eq!(tr.state, MusicIntensityState::Explore);
        assert!(tr.explore_gain.is_finite() && tr.combat_gain.is_finite());
    }

    // Explore -> AmbientTension on nearby alerted threat.
    let tr_tension = sm.update(
        MusicIntensitySignals {
            tension_active: true,
            ..Default::default()
        },
        0.1,
    );
    assert_eq!(tr_tension.state, MusicIntensityState::AmbientTension);
    assert!(tr_tension.state_changed);
    assert!(!tr_tension.victory_stinger_triggered);

    // Immediate rise on combat engage -> Combat with 6.0 s hysteresis cooldown.
    let tr_combat = sm.update(
        MusicIntensitySignals {
            combat_active: true,
            ..Default::default()
        },
        0.016,
    );
    assert_eq!(tr_combat.state, MusicIntensityState::Combat);
    assert!(tr_combat.state_changed);
    assert!(
        (tr_combat.cooldown_remaining_sec - MUSIC_COMBAT_DECAY_COOLDOWN_SEC).abs() < 1e-5
    );

    // Combat ends: must stay in Combat during 6.0 s hysteresis cooldown.
    let tr_hold = sm.update(MusicIntensitySignals::default(), 5.5);
    assert_eq!(tr_hold.state, MusicIntensityState::Combat);
    assert!((tr_hold.cooldown_remaining_sec - 0.5).abs() < 1e-3);

    // Re-engaging combat refreshes the full 6.0 s cooldown.
    let tr_refresh = sm.update(
        MusicIntensitySignals {
            combat_active: true,
            ..Default::default()
        },
        0.1,
    );
    assert_eq!(tr_refresh.state, MusicIntensityState::Combat);
    assert!((tr_refresh.cooldown_remaining_sec - 6.0).abs() < 1e-5);

    // Decay all the way past 6.0 s -> smooth return to Explore.
    let tr_decay = sm.update(MusicIntensitySignals::default(), 6.0);
    assert_eq!(tr_decay.state, MusicIntensityState::Explore);
    assert!(tr_decay.state_changed);

    // Immediate rise on boss engage -> BossFight.
    let tr_boss = sm.update(
        MusicIntensitySignals {
            boss_active: true,
            ..Default::default()
        },
        0.016,
    );
    assert_eq!(tr_boss.state, MusicIntensityState::BossFight);
    assert!(tr_boss.state.is_high_intensity());
    assert!(tr_boss.state_changed);

    // Advance so combat layer ramps up cleanly toward 1.0.
    let tr_boss_full = sm.update(
        MusicIntensitySignals {
            boss_active: true,
            ..Default::default()
        },
        1.0,
    );
    assert!((tr_boss_full.combat_gain - 1.0).abs() < 1e-4);

    // Boss defeat triggers crisp VictoryStinger pulse.
    let tr_victory = sm.update(
        MusicIntensitySignals {
            boss_defeated: true,
            ..Default::default()
        },
        0.016,
    );
    assert_eq!(tr_victory.state, MusicIntensityState::VictoryStinger);
    assert!(tr_victory.victory_stinger_triggered);
    assert!((sm.victory_remaining_sec() - MUSIC_VICTORY_STINGER_DURATION_SEC).abs() < 1e-5);

    // Hold VictoryStinger mid-pulse, then complete pulse -> smooth return to Explore.
    let tr_mid_v = sm.update(MusicIntensitySignals::default(), 1.0);
    assert_eq!(tr_mid_v.state, MusicIntensityState::VictoryStinger);
    assert!(!tr_mid_v.victory_stinger_triggered);

    let tr_post_v = sm.update(MusicIntensitySignals::default(), 2.0);
    assert_eq!(tr_post_v.state, MusicIntensityState::Explore);
    assert!(tr_post_v.state_changed);

    // Settle crossfade back to pure exploration mix.
    let tr_settled = sm.update(MusicIntensitySignals::default(), 3.0);
    assert!((tr_settled.explore_gain - 1.0).abs() < 1e-4);
    assert!((tr_settled.combat_gain - 0.0).abs() < 1e-4);
}

#[test]
fn wave20_twelve_cues_have_distinct_synth_fallbacks_priorities_and_cooldowns() {
    assert_eq!(PlayAudioCue::ALL_W20.len(), 11);
    assert_eq!(PlayAudioCue::WAVE20_SYNTH_CUES.len(), 12);

    let sr = 48_000_u32;
    let mut clips: Vec<(PlayAudioCue, PcmClip)> = Vec::with_capacity(12);
    for &cue in PlayAudioCue::WAVE20_SYNTH_CUES {
        assert!(!cue.label().is_empty());
        assert!(
            !cue_candidates(cue).is_empty(),
            "{cue:?} must have Wwise candidates"
        );
        let gain = cue_default_gain(cue);
        assert!(gain > 0.0 && gain <= 1.0, "{cue:?} gain out of range: {gain}");

        let clip = synthesize_cue_fallback_clip(cue, sr)
            .unwrap_or_else(|| panic!("expected procedural synth fallback for {cue:?}"));
        assert_eq!(clip.channels, 2);
        assert_eq!(clip.sample_rate, sr);
        assert!(clip.frame_count() >= 64);
        assert!(
            clip.samples.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)),
            "{cue:?} synth samples must be finite and clamped"
        );
        let peak = clip.peak_amplitude();
        assert!(
            peak > 0.05,
            "{cue:?} synth clip must be audibly non-silent (peak={peak})"
        );
        assert!(stereo_rms(&clip.samples) > 0.01);
        clips.push((cue, clip));
    }

    // All 12 Wave 20 synth waveforms must be pairwise distinct.
    for i in 0..clips.len() {
        for j in (i + 1)..clips.len() {
            assert_ne!(
                clips[i].1.samples, clips[j].1.samples,
                "{:?} and {:?} must have distinct synth waveforms",
                clips[i].0, clips[j].0
            );
        }
    }

    // Zero sample rate must return None safely (no panic/div-by-zero).
    assert!(synthesize_cue_fallback_clip(PlayAudioCue::BarrelDetonateElemental, 0).is_none());

    // Verify VoicePriority tier mappings for all 12 cues.
    assert_eq!(PlayAudioCue::BarrelLeakHiss.voice_priority(), VoicePriority::WorldAmbient);
    assert_eq!(PlayAudioCue::PileSmash.voice_priority(), VoicePriority::WorldAmbient);
    assert_eq!(
        PlayAudioCue::BarrelDetonateElemental.voice_priority(),
        VoicePriority::BossAndThreat
    );
    assert_eq!(
        PlayAudioCue::BadassEnemySpawnHorn.voice_priority(),
        VoicePriority::BossAndThreat
    );
    assert_eq!(
        PlayAudioCue::SuicidePsychoBeep.voice_priority(),
        VoicePriority::BossAndThreat
    );
    assert_eq!(PlayAudioCue::PhaselockCast.voice_priority(), VoicePriority::PlayerCombat);
    assert_eq!(
        PlayAudioCue::PhaselockConvergePull.voice_priority(),
        VoicePriority::PlayerCombat
    );
    assert_eq!(
        PlayAudioCue::PhaselockRuinBurst.voice_priority(),
        VoicePriority::PlayerCombat
    );
    assert_eq!(
        PlayAudioCue::SweetReleaseHealOrb.voice_priority(),
        VoicePriority::PlayerCombat
    );
    assert_eq!(PlayAudioCue::CloudKillAcid.voice_priority(), VoicePriority::PlayerCombat);
    assert_eq!(PlayAudioCue::QuickChangeChime.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::SkillRespecWhoosh.voice_priority(), VoicePriority::CriticalUi);

    // Headless PlayAudioBridge triggers all 11 new ALL_W20 cues via auto synth fallback (and
    // PhaselockCast via trigger_with_synth_fallback) with deterministic dedup cooldowns.
    let mut bridge = PlayAudioBridge::new_headless(None, sr, "Sanctuary_P");
    assert_eq!(bridge.music_intensity_state(), MusicIntensityState::Explore);
    assert!(bridge.trigger_with_synth_fallback(PlayAudioCue::PhaselockCast));

    for &cue in PlayAudioCue::ALL_W20 {
        assert!(
            cue_cooldown_sec(cue) > 0.0,
            "{cue:?} must have a positive dedup cooldown"
        );
        assert!(
            bridge.trigger(cue),
            "headless synth fallback must fire for {cue:?}"
        );
        assert!(
            !bridge.trigger(cue),
            "immediate duplicate of {cue:?} must be deduped by cooldown"
        );
        assert!(bridge.cue_cooldown_remaining(cue) > 0.0);
    }

    // NaN / zero / negative dt must not clear cooldowns.
    bridge.tick_cue_cooldowns(f32::NAN);
    bridge.tick_cue_cooldowns(0.0);
    bridge.tick_cue_cooldowns(-1.0);
    assert!(bridge.cue_cooldown_remaining(PlayAudioCue::BadassEnemySpawnHorn) > 0.0);

    // Advancing past max Wave 20 cooldown (0.40 s) re-arms every cue cleanly.
    bridge.tick_cue_cooldowns(0.50);
    for &cue in PlayAudioCue::ALL_W20 {
        assert_eq!(bridge.cue_cooldown_remaining(cue), 0.0);
        assert!(bridge.trigger(cue), "{cue:?} must re-fire after cooldown expires");
    }

    // Verify mixed stereo output with active Wave 20 voices + dialogue voice is finite and bounded.
    let sine_dlg = synth_sine_stereo(440.0, sr, 2_048, 0.35);
    assert!(bridge.engine_mut().play_pcm_clip_on_bus_with_priority(
        sine_dlg,
        1.0,
        0.0,
        AudioBus::Dialogue,
        VoicePriority::Dialogue,
    ));
    let mut mix = vec![0.0_f32; 1_024 * 2];
    if let Ok(mut mixer) = bridge.engine().mixer().lock() {
        mixer.mix_into_stereo(&mut mix);
    }
    assert!(mix.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert!(stereo_rms(&mix) > 0.01);
}
