//! Wave 28 regression tests: verify `early_campaign` and `audio` handle malformed WAV PCM inputs,
//! sentinel director-camera `ObjRef` resolution, and non-finite / negative `dt` values cleanly
//! without panicking.
//!
//! AI-assisted (Antigravity / swarm worker w28-glac-aud).

use ow_host::audio::{
    AudioEngine, AudioError, DialogQueueState, DialogueDuckEnvelope, decode_wem_to_pcm,
};
use ow_host::doors::DoorsState;
use ow_host::early_campaign::EarlyCampaignController;
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_save::CampaignSaveState;

fn build_wav(format_tag: u16, channels: u16, sample_rate: u32, bits_per_sample: u16, data: &[u8]) -> Vec<u8> {
    let block_align = channels.saturating_mul(bits_per_sample / 8);
    let byte_rate = sample_rate.saturating_mul(u32::from(block_align));
    let mut fmt = Vec::with_capacity(16);
    fmt.extend_from_slice(&format_tag.to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&sample_rate.to_le_bytes());
    fmt.extend_from_slice(&byte_rate.to_le_bytes());
    fmt.extend_from_slice(&block_align.to_le_bytes());
    fmt.extend_from_slice(&bits_per_sample.to_le_bytes());

    let riff_body_len = 4u32 + 8 + fmt.len() as u32 + 8 + data.len() as u32 + (data.len() as u32 & 1);
    let mut out = Vec::with_capacity(8 + riff_body_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_body_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    out.extend_from_slice(&fmt);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if !data.len().is_multiple_of(2) {
        out.push(0);
    }
    out
}

#[test]
fn malformed_wav_headers_and_bit_depths_return_err_without_panic() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("short_riff", b"RIFF\x04\x00\x00\x00".to_vec()),
        ("bad_magic", b"NOTW\x10\x00\x00\x00WAVEfmt \x00\x00\x00\x00".to_vec()),
        ("unsupported_format_adpcm", build_wav(0x0002, 1, 44_100, 16, &[0; 4])),
        ("pcm_12bit_unsupported", build_wav(0x0001, 1, 44_100, 12, &[0; 4])),
        ("pcm_64bit_unsupported", build_wav(0x0001, 1, 44_100, 64, &[0; 8])),
        ("float_16bit_unsupported", build_wav(0x0003, 1, 44_100, 16, &[0; 4])),
        ("float_64bit_unsupported", build_wav(0x0003, 1, 44_100, 64, &[0; 8])),
        ("zero_channels", build_wav(0x0001, 0, 44_100, 16, &[0; 4])),
        ("zero_sample_rate", build_wav(0x0001, 1, 0, 16, &[0; 4])),
        ("misaligned_pcm16_frame", build_wav(0x0001, 2, 48_000, 16, &[0; 3])),
        ("misaligned_pcm24_frame", build_wav(0x0001, 1, 48_000, 24, &[0; 4])),
        ("missing_data_chunk", {
            let mut wav = build_wav(0x0001, 1, 44_100, 16, &[]);
            // Truncate off the trailing `data` chunk header (8 bytes).
            wav.truncate(wav.len().saturating_sub(8));
            wav
        }),
        ("truncated_data_chunk", {
            let mut wav = build_wav(0x0001, 1, 44_100, 16, &[0; 16]);
            wav.truncate(wav.len().saturating_sub(5));
            wav
        }),
    ];

    for (label, bytes) in cases {
        let res = decode_wem_to_pcm(&bytes);
        assert!(res.is_err(), "expected Err for malformed WAV case `{label}`, got {res:?}");
    }

    // Explicitly check unsupported bit-depth returns AudioError::UnsupportedBitDepth.
    let wav_12 = build_wav(0x0001, 1, 44_100, 12, &[0; 4]);
    match decode_wem_to_pcm(&wav_12) {
        Err(AudioError::UnsupportedBitDepth(12)) | Err(AudioError::InvalidPcm(_)) => {}
        other => panic!("unexpected result for 12-bit PCM WAV: {other:?}"),
    }
}

#[test]
fn valid_float_wav_sanitizes_non_finite_samples() {
    let mut data = Vec::new();
    for s in [0.25_f32, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5_f32] {
        data.extend_from_slice(&s.to_le_bytes());
    }
    let wav = build_wav(0x0003, 1, 48_000, 32, &data);
    let clip = decode_wem_to_pcm(&wav).expect("valid float32 WAV decodes cleanly");
    assert_eq!(clip.samples.len(), 5);
    assert!(clip.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn audio_tick_helpers_survive_non_finite_and_negative_dt() {
    let mut duck = DialogueDuckEnvelope::default();
    for dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 0.016] {
        let g = duck.step(true, dt);
        assert!(g.is_finite() && (0.0..=1.0).contains(&g), "bad duck gain {g} for dt={dt}");
    }

    let mut queue = DialogQueueState::new();
    for dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 0.0, 0.1] {
        let _ = queue.advance(dt);
    }

    let mut engine = AudioEngine::new_headless(None, 48_000);
    for dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.0, 0.0, 0.016] {
        engine.tick_dialog(dt);
        let gains = engine.tick_music_crossfade(dt);
        assert!(gains.0.is_finite() && gains.1.is_finite(), "non-finite crossfade gains for dt={dt}");
    }
}

#[test]
fn glacial_controller_step_survives_non_finite_and_negative_dt() {
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        CampaignSaveState::default(),
        LevelTravelPortalSet::default(),
    );
    let mut doors = DoorsState::default();

    for dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0, 0.0, 0.016] {
        let frame = ctrl.step(dt, [0.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(frame.actors.iter().all(|a| a.feet_pos_uu.iter().all(|v| v.is_finite())));
        if let Some(cam) = frame.director_camera {
            assert!(cam.location.iter().all(|v| v.is_finite()));
        }
    }

    // Also probe with non-finite player position and yaw.
    let frame = ctrl.step(
        f32::NAN,
        [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        f32::NAN,
        &mut doors,
    );
    assert!(frame.actors.iter().all(|a| a.feet_pos_uu.iter().all(|v| v.is_finite())));
}
