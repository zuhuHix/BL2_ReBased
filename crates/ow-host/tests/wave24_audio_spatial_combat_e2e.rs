//! Wave 24 #1 end-to-end verification for outdoor distance air-absorption LPF cutoff,
//! zero-alloc vehicle engine/turbo/skid synth parameters (`Outrunner` / `BanditTechnical`),
//! and the 10 Wave 24 combat feedback stereo cues (`ALL_W24` + existing `LevelUpFanfare`).
//!
//! AI-assisted (Antigravity / Gemini Helium). Lane `lane/swarm-w24-audio-spatial`.

use ow_core::num::sqrt_f64;
use ow_host::audio::cues::{
    PlayAudioBridge, PlayAudioCue, cue_candidates, cue_cooldown_sec, cue_default_gain,
    synthesize_cue_fallback_clip,
};
use ow_host::audio::{
    AIR_ABSORPTION_FAR_DISTANCE_UU, AIR_ABSORPTION_MAX_LPF_HZ, AIR_ABSORPTION_MIN_LPF_HZ,
    AIR_ABSORPTION_NEAR_DISTANCE_UU, BANDIT_TECH_IDLE_RPM_HZ, BANDIT_TECH_MAX_RPM_HZ,
    OUTRUNNER_BOOST_RPM_BONUS_HZ, OUTRUNNER_IDLE_RPM_HZ, OUTRUNNER_MAX_RPM_HZ, PcmClip,
    VehicleEngineAudioParams, VehicleEngineChassis, VoicePriority,
    compute_distance_air_absorption_lpf_hz,
};

fn assert_send_sync_copy<T: Send + Sync + Copy + 'static>() {}

fn stereo_rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = buf.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    sqrt_f64(sum_sq / (buf.len() as f64)) as f32
}

#[test]
fn distance_air_absorption_is_monotonic_bounded_and_nan_safe() {
    // Near-field & boundary stay at full-bandwidth bypass cutoff.
    for d in [-500.0_f32, -1e-20, 0.0, 420.0, AIR_ABSORPTION_NEAR_DISTANCE_UU] {
        let hz = compute_distance_air_absorption_lpf_hz(d);
        assert_eq!(hz, AIR_ABSORPTION_MAX_LPF_HZ, "expected bypass at distance {d}");
    }

    // Strict monotonic rolloff across Pandora snow valley distances.
    let distances = [
        AIR_ABSORPTION_NEAR_DISTANCE_UU,
        2_500.0_f32,
        5_000.0,
        10_000.0,
        AIR_ABSORPTION_FAR_DISTANCE_UU,
        40_000.0,
        120_000.0,
    ];
    let mut prev_hz = f32::INFINITY;
    for d in distances {
        let hz = compute_distance_air_absorption_lpf_hz(d);
        assert!(hz.is_finite(), "cutoff must be finite at distance {d}");
        assert!(
            (AIR_ABSORPTION_MIN_LPF_HZ..=AIR_ABSORPTION_MAX_LPF_HZ).contains(&hz),
            "cutoff {hz} out of bounds at distance {d}"
        );
        assert!(
            hz < prev_hz,
            "air absorption must strictly roll off: d={d} hz={hz} prev={prev_hz}"
        );
        prev_hz = hz;
    }

    // Special IEEE-754 edge cases.
    assert_eq!(
        compute_distance_air_absorption_lpf_hz(f32::NAN),
        AIR_ABSORPTION_MAX_LPF_HZ
    );
    assert_eq!(
        compute_distance_air_absorption_lpf_hz(f32::NEG_INFINITY),
        AIR_ABSORPTION_MAX_LPF_HZ
    );
    assert_eq!(
        compute_distance_air_absorption_lpf_hz(f32::INFINITY),
        AIR_ABSORPTION_MIN_LPF_HZ
    );
    // Tiny subnormal positive distance stays full-bandwidth finite.
    let tiny = compute_distance_air_absorption_lpf_hz(1e-30);
    assert!(tiny.is_finite() && tiny == AIR_ABSORPTION_MAX_LPF_HZ);
}

#[test]
fn vehicle_engine_audio_params_outrunner_technical_boost_skid_and_sanitization() {
    assert_send_sync_copy::<VehicleEngineChassis>();
    assert_send_sync_copy::<VehicleEngineAudioParams>();

    let idle_out = VehicleEngineAudioParams::from_outrunner(0.0, 0.0, false, 0.0);
    let idle_tech = VehicleEngineAudioParams::from_bandit_technical(0.0, 0.0, false, 0.0);
    assert_eq!(idle_out.rpm_pitch_hz, OUTRUNNER_IDLE_RPM_HZ);
    assert_eq!(idle_tech.rpm_pitch_hz, BANDIT_TECH_IDLE_RPM_HZ);
    assert!(idle_out.rpm_pitch_hz > idle_tech.rpm_pitch_hz);
    assert_eq!(idle_out.turbo_whine_gain, 0.0);
    assert_eq!(idle_out.skid_screech_gain, 0.0);

    // Speed & throttle smoothly raise RPM on both chassis.
    let cruise_out = VehicleEngineAudioParams::from_outrunner(0.5, 0.6, false, 0.0);
    let redline_out = VehicleEngineAudioParams::from_outrunner(1.0, 1.0, false, 0.0);
    let boost_out = VehicleEngineAudioParams::from_outrunner(1.0, 1.0, true, 0.0);
    assert!(cruise_out.rpm_pitch_hz > idle_out.rpm_pitch_hz);
    assert!(redline_out.rpm_pitch_hz > cruise_out.rpm_pitch_hz);
    assert!((redline_out.rpm_pitch_hz - OUTRUNNER_MAX_RPM_HZ).abs() < 1e-4);
    assert!((boost_out.rpm_pitch_hz - (OUTRUNNER_MAX_RPM_HZ + OUTRUNNER_BOOST_RPM_BONUS_HZ)).abs() < 1e-4);
    assert!(boost_out.turbo_whine_gain > redline_out.turbo_whine_gain);
    assert!((boost_out.turbo_whine_gain - 1.0).abs() < 1e-6);

    let cruise_tech = VehicleEngineAudioParams::from_bandit_technical(0.5, 0.6, false, 0.0);
    let redline_tech = VehicleEngineAudioParams::from_bandit_technical(1.0, 1.0, false, 0.0);
    let boost_tech = VehicleEngineAudioParams::from_bandit_technical(1.0, 1.0, true, 0.0);
    assert!(cruise_tech.rpm_pitch_hz > idle_tech.rpm_pitch_hz);
    assert!((redline_tech.rpm_pitch_hz - BANDIT_TECH_MAX_RPM_HZ).abs() < 1e-4);
    assert!(boost_tech.rpm_pitch_hz > redline_tech.rpm_pitch_hz);
    assert!(cruise_out.rpm_pitch_hz > cruise_tech.rpm_pitch_hz);

    // Tire skid stays silent when stationary and engages during moving powerslides.
    let parked_slip = VehicleEngineAudioParams::from_outrunner(0.0, 0.0, false, 1.0);
    assert_eq!(parked_slip.skid_screech_gain, 0.0);
    let drifting = VehicleEngineAudioParams::from_outrunner(0.8, 0.5, false, 0.75);
    assert!(drifting.skid_screech_gain > 0.5 && drifting.skid_screech_gain <= 1.0);

    // NaN / Inf / negative / over-range / subnormal guards.
    let dirty = VehicleEngineAudioParams::from_vehicle_state(
        VehicleEngineChassis::Outrunner,
        f32::NAN,
        f32::INFINITY,
        false,
        -5.0,
    );
    assert_eq!(dirty.speed_ratio_01, 0.0);
    assert_eq!(dirty.throttle_01, 0.0);
    assert_eq!(dirty.skid_screech_gain, 0.0);
    assert_eq!(dirty.turbo_whine_gain, 0.0);
    assert!(dirty.rpm_pitch_hz.is_finite());

    let over = VehicleEngineAudioParams::from_outrunner(9.0, 5.0, true, 1e-30);
    assert_eq!(over.speed_ratio_01, 1.0);
    assert_eq!(over.throttle_01, 1.0);
    assert_eq!(over.skid_screech_gain, 0.0); // denormal flushed
    assert!(over.rpm_pitch_hz.is_finite());

    let repaired = VehicleEngineAudioParams {
        speed_ratio_01: f32::NEG_INFINITY,
        throttle_01: f32::NAN,
        boost_active: true,
        rpm_pitch_hz: f32::NAN,
        turbo_whine_gain: 4.0,
        skid_screech_gain: -1.0,
    }
    .sanitized();
    assert_eq!(repaired.speed_ratio_01, 0.0);
    assert_eq!(repaired.throttle_01, 0.0);
    assert_eq!(repaired.rpm_pitch_hz, OUTRUNNER_IDLE_RPM_HZ);
    assert_eq!(repaired.turbo_whine_gain, 1.0);
    assert_eq!(repaired.skid_screech_gain, 0.0);
}

#[test]
fn wave24_ten_cues_have_distinct_synth_fallbacks_priorities_and_cooldowns() {
    assert_eq!(PlayAudioCue::ALL_W24.len(), 9);
    assert_eq!(PlayAudioCue::WAVE24_SYNTH_CUES.len(), 10);

    let sr = 48_000_u32;
    let mut clips: Vec<(PlayAudioCue, PcmClip)> = Vec::with_capacity(10);
    for &cue in PlayAudioCue::WAVE24_SYNTH_CUES {
        assert!(!cue.label().is_empty());
        assert!(
            !cue_candidates(cue).is_empty(),
            "{cue:?} must have Wwise candidates"
        );
        let gain = cue_default_gain(cue);
        assert!(gain > 0.0 && gain <= 1.0, "{cue:?} gain out of range: {gain}");

        let Some(clip) = synthesize_cue_fallback_clip(cue, sr) else {
            panic!("expected procedural synth fallback for {cue:?}");
        };
        assert_eq!(clip.channels, 2);
        assert_eq!(clip.sample_rate, sr);
        assert!(clip.frame_count() >= 64);
        assert!(
            clip.samples.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)),
            "{cue:?} synth samples must be finite and clamped to [-1.0, 1.0]"
        );
        let peak = clip.peak_amplitude();
        assert!(
            peak > 0.05,
            "{cue:?} synth clip must be audibly non-silent (peak={peak})"
        );
        assert!(stereo_rms(&clip.samples) > 0.01);

        // Zero sample_rate guard must return None safely for every cue.
        assert!(synthesize_cue_fallback_clip(cue, 0).is_none());

        clips.push((cue, clip));
    }

    // All 10 Wave 24 waveforms must be pairwise distinct.
    for i in 0..clips.len() {
        for j in (i + 1)..clips.len() {
            assert_ne!(
                clips[i].1.samples, clips[j].1.samples,
                "{:?} and {:?} must have distinct synth waveforms",
                clips[i].0, clips[j].0
            );
        }
    }

    // Verify VoicePriority tier mappings for all 10 Wave 24 cues.
    assert_eq!(PlayAudioCue::CritHitDing.voice_priority(), VoicePriority::PlayerCombat);
    assert_eq!(PlayAudioCue::ShieldBreakShatter.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::ShieldRechargeHum.voice_priority(), VoicePriority::PlayerCombat);
    assert_eq!(PlayAudioCue::LowHealthHeartbeat.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::LevelUpFanfare.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::BadassRankChime.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::SecondWindSurge.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::KillSkillProc.voice_priority(), VoicePriority::PlayerCombat);
    assert_eq!(PlayAudioCue::VendorBuybackChime.voice_priority(), VoicePriority::CriticalUi);
    assert_eq!(PlayAudioCue::BoulderMidairShatter.voice_priority(), VoicePriority::BossAndThreat);

    // Headless PlayAudioBridge triggers all 10 Wave 24 cues via cached stereo synth fallback
    // with deterministic dedup cooldowns.
    let mut bridge = PlayAudioBridge::new_headless(None, sr, "Glacial_P");
    for &cue in PlayAudioCue::WAVE24_SYNTH_CUES {
        assert!(
            cue_cooldown_sec(cue) > 0.0,
            "{cue:?} must have a positive dedup cooldown"
        );
        assert!(bridge.trigger(cue), "headless synth fallback must fire for {cue:?}");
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
    assert!(bridge.cue_cooldown_remaining(PlayAudioCue::LowHealthHeartbeat) > 0.0);

    // Advancing past max Wave 24 cooldown (0.35 s) re-arms every cue cleanly.
    bridge.tick_cue_cooldowns(0.45);
    for &cue in PlayAudioCue::WAVE24_SYNTH_CUES {
        assert_eq!(bridge.cue_cooldown_remaining(cue), 0.0);
        assert!(bridge.trigger(cue), "{cue:?} must re-fire after cooldown expires");
    }

    // Verify mixed stereo output with active Wave 24 voices is finite, clamped, and audible.
    let mut mix = vec![0.0_f32; 1_024 * 2];
    if let Ok(mut mixer) = bridge.engine().mixer().lock() {
        mixer.mix_into_stereo(&mut mix);
    }
    assert!(mix.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert!(stereo_rms(&mix) > 0.01);
}
