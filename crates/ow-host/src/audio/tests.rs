use super::*;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

fn build_pcm16_wav(sample_rate: u32, channels: u16, samples_i16: &[i16]) -> Vec<u8> {
    let mut fmt_body = Vec::new();
    fmt_body.extend_from_slice(&WAVE_FORMAT_PCM.to_le_bytes());
    fmt_body.extend_from_slice(&channels.to_le_bytes());
    fmt_body.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * u32::from(channels) * 2;
    fmt_body.extend_from_slice(&byte_rate.to_le_bytes());
    fmt_body.extend_from_slice(&(channels * 2).to_le_bytes());
    fmt_body.extend_from_slice(&16u16.to_le_bytes());

    let mut data_body = Vec::with_capacity(samples_i16.len() * 2);
    for &s in samples_i16 {
        data_body.extend_from_slice(&s.to_le_bytes());
    }

    let mut wave = Vec::new();
    wave.extend_from_slice(b"WAVE");
    wave.extend_from_slice(b"fmt ");
    wave.extend_from_slice(&(fmt_body.len() as u32).to_le_bytes());
    wave.extend_from_slice(&fmt_body);
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&(data_body.len() as u32).to_le_bytes());
    wave.extend_from_slice(&data_body);

    let mut riff = Vec::new();
    riff.extend_from_slice(b"RIFF");
    riff.extend_from_slice(&(wave.len() as u32).to_le_bytes());
    riff.extend_from_slice(&wave);
    riff
}

#[test]
fn decodes_plain_pcm16_wav_and_resamples_to_stereo() {
    let raw_samples = [0i16, 16_384, 32_767, -16_384, -32_768, 0];
    let wav = build_pcm16_wav(24_000, 1, &raw_samples);

    let clip = decode_wem_to_pcm(&wav).expect("decode PCM16 WAV");
    assert_eq!(clip.sample_rate, 24_000);
    assert_eq!(clip.channels, 1);
    assert_eq!(clip.frame_count(), 6);
    assert!((clip.samples[1] - 0.5).abs() < 1e-4);
    assert!((clip.samples[4] + 1.0).abs() < 1e-4);
    assert!(clip.peak_amplitude() >= 0.999);

    let stereo = clip.to_stereo_at_rate(48_000);
    assert_eq!(stereo.sample_rate, 48_000);
    assert_eq!(stereo.channels, 2);
    assert_eq!(stereo.frame_count(), 12);
    for frame in 0..stereo.frame_count() {
        assert_eq!(stereo.samples[frame * 2], stereo.samples[frame * 2 + 1]);
    }
}

#[test]
fn mixer_mixes_oneshots_loops_pan_and_clamps_output() {
    let mut mixer = AudioMixer::new(48_000);
    let clip_a = Arc::new(PcmClip {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![0.8, 0.8, 0.4, 0.4],
    });
    let clip_b = Arc::new(PcmClip {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![0.6, 0.6, 0.6, 0.6],
    });

    // Pan clip_a hard left (-1.0) and clip_b hard right (+1.0).
    mixer.push_oneshot(Arc::clone(&clip_a), 1.0, -1.0);
    mixer.push_oneshot(Arc::clone(&clip_b), 1.0, 1.0);
    assert_eq!(mixer.active_voice_count(), 2);

    let mut out = [0.0f32; 6]; // 3 stereo frames
    mixer.mix_into_stereo(&mut out);
    assert!((out[0] - 0.8).abs() < 1e-5);
    assert!((out[1] - 0.6).abs() < 1e-5);
    assert!((out[2] - 0.4).abs() < 1e-5);
    assert!((out[3] - 0.6).abs() < 1e-5);
    assert_eq!(out[4], 0.0);
    assert_eq!(out[5], 0.0);
    // Both 2-frame one-shots drained and retired.
    assert_eq!(mixer.active_voice_count(), 0);

    // Clipping test: two loud center voices clamp cleanly to 1.0.
    mixer.push_oneshot(Arc::clone(&clip_a), 1.0, 0.0);
    mixer.push_oneshot(Arc::clone(&clip_b), 1.0, 0.0);
    let mut loud = [0.0f32; 2];
    mixer.mix_into_stereo(&mut loud);
    assert_eq!(loud[0], 1.0);
    assert_eq!(loud[1], 1.0);
}

#[test]
fn mixer_enforces_32_voice_cap_and_loops_seamlessly() {
    let mut mixer = AudioMixer::new(48_000);
    let short_clip = Arc::new(PcmClip {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![0.25, -0.25, 0.5, -0.5],
    });
    for _ in 0..40 {
        mixer.push_oneshot(Arc::clone(&short_clip), 0.1, 0.0);
    }
    assert_eq!(mixer.oneshot_voice_count(), MAX_ONESHOT_VOICES);

    mixer.set_loop("ambience", Arc::clone(&short_clip), 0.5, 0.0);
    assert_eq!(mixer.loop_voice_count(), 1);
    assert_eq!(mixer.active_voice_count(), MAX_ONESHOT_VOICES + 1);

    // Drain the 2-frame one-shots; the loop keeps wrapping cleanly across 5 frames.
    let mut buf = [0.0f32; 10];
    mixer.mix_into_stereo(&mut buf);
    assert_eq!(mixer.oneshot_voice_count(), 0);
    assert_eq!(mixer.loop_voice_count(), 1);
    // Frame 2 (after one-shots ended) is loop index 0 * 0.5 -> (0.125, -0.125).
    assert!((buf[4] - 0.125).abs() < 1e-5);
    assert!((buf[5] + 0.125).abs() < 1e-5);
    // Frame 3 is loop index 1 * 0.5 -> (0.25, -0.25).
    assert!((buf[6] - 0.25).abs() < 1e-5);
    assert!((buf[7] + 0.25).abs() < 1e-5);

    assert!(mixer.stop_loop("ambience"));
    assert!(!mixer.stop_loop("ambience"));
    assert_eq!(mixer.active_voice_count(), 0);
}

#[test]
fn audio_engine_degrades_gracefully_without_archives() {
    let missing = std::env::temp_dir().join(format!("ow-host-audio-missing-{}", std::process::id()));
    let _ = fs::remove_dir_all(&missing);

    let mut headless = AudioEngine::new_headless(Some(&missing), 48_000);
    assert!(!headless.has_output_device());
    assert!(headless.store().is_none());
    assert_eq!(headless.output_sample_rate(), 48_000);
    assert!(!headless.play_event("Ak_Play_Door_Wood_Open", 1.0));
    assert!(!headless.play_looping_event("bg", "Ak_Play_Door_Wood_Open", 0.5));
    assert!(!headless.stop_loop("bg"));
    assert_eq!(headless.active_voice_count(), 0);

    // new_optional must also never panic on a missing cooked dir (whether or not a hardware audio device exists).
    let mut optional = AudioEngine::new_optional(&missing);
    assert!(optional.store().is_none());
    assert!(!optional.play_event("Ak_Play_Door_Wood_Open", 1.0));
}

#[test]
fn audio_engine_plays_and_caches_synthetic_pck_event() {
    let dir = std::env::temp_dir().join(format!("ow-host-audio-synth-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    // Build a minimal synthetic Audio_Banks.pck with 1 bank containing 1 PCM16 .wem event.
    let bank_name = "Synth_Audio_Bank";
    let bank_id = ow_assets::wwise::fnv1_32(bank_name);
    let event_name = "Play_Synth_Tone";
    let event_id = ow_assets::wwise::fnv1_32(event_name);
    let wav = build_pcm16_wav(48_000, 1, &[16_384, -16_384, 16_384, -16_384]);

    let chunk = |tag: &[u8; 4], payload: &[u8]| {
        let mut c = Vec::with_capacity(8 + payload.len());
        c.extend_from_slice(tag);
        c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        c.extend_from_slice(payload);
        c
    };

    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());

    let mut didx = Vec::new();
    didx.extend_from_slice(&777u32.to_le_bytes());
    didx.extend_from_slice(&0u32.to_le_bytes());
    didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());

    let mut hirc = Vec::new();
    hirc.extend_from_slice(&3u32.to_le_bytes());
    // Sound 10 -> in-bank 777
    hirc.push(ow_assets::wwise::HIRC_SOUND);
    hirc.extend_from_slice(&16u32.to_le_bytes());
    hirc.extend_from_slice(&10u32.to_le_bytes());
    hirc.extend_from_slice(&0x0001_0001u32.to_le_bytes());
    hirc.extend_from_slice(&0u32.to_le_bytes());
    hirc.extend_from_slice(&777u32.to_le_bytes());
    // Action 20 (Play) -> 10
    hirc.push(ow_assets::wwise::HIRC_ACTION);
    hirc.extend_from_slice(&17u32.to_le_bytes());
    hirc.extend_from_slice(&20u32.to_le_bytes());
    hirc.extend_from_slice(&ow_assets::wwise::HIRC_ACTION_PLAY.to_le_bytes());
    hirc.extend_from_slice(&10u32.to_le_bytes());
    hirc.extend_from_slice(&[0, 0, 4]);
    hirc.extend_from_slice(&bank_id.to_le_bytes());
    // Event -> [20]
    hirc.push(ow_assets::wwise::HIRC_EVENT);
    hirc.extend_from_slice(&12u32.to_le_bytes());
    hirc.extend_from_slice(&event_id.to_le_bytes());
    hirc.extend_from_slice(&1u32.to_le_bytes());
    hirc.extend_from_slice(&20u32.to_le_bytes());

    let mut bnk = Vec::new();
    bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
    bnk.extend_from_slice(&chunk(b"DIDX", &didx));
    bnk.extend_from_slice(&chunk(b"DATA", &wav));
    bnk.extend_from_slice(&chunk(b"HIRC", &hirc));

    // Minimal AKPK with 0 languages, 1 bank, 0 streams, 0 externals.
    let lang_size = 4u32;
    let bank_size = 24u32;
    let stream_size = 4u32;
    let ext_size = 4u32;
    let header_size = 20 + lang_size + bank_size + stream_size + ext_size;
    let data_offset = 8 + header_size;

    let mut pck = Vec::new();
    pck.extend_from_slice(b"AKPK");
    pck.extend_from_slice(&header_size.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&lang_size.to_le_bytes());
    pck.extend_from_slice(&bank_size.to_le_bytes());
    pck.extend_from_slice(&stream_size.to_le_bytes());
    pck.extend_from_slice(&ext_size.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes()); // lang count
    pck.extend_from_slice(&1u32.to_le_bytes()); // bank count
    pck.extend_from_slice(&bank_id.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&(bnk.len() as u32).to_le_bytes());
    pck.extend_from_slice(&data_offset.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes()); // stream count
    pck.extend_from_slice(&0u32.to_le_bytes()); // ext count
    pck.extend_from_slice(&bnk);

    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let mut engine = AudioEngine::new_headless(Some(&dir), 48_000);
    assert!(engine.play_event("Ak_Play_Synth_Tone", 0.5));
    assert_eq!(engine.cached_clip_count(), 1);
    assert_eq!(engine.active_voice_count(), 1);

    let mut buf = [0.0f32; 8];
    engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
    assert!((buf[0] - 0.25).abs() < 1e-4);
    assert!((buf[1] - 0.25).abs() < 1e-4);
    assert!((buf[2] + 0.25).abs() < 1e-4);
    assert_eq!(engine.active_voice_count(), 0);

    // Looping event + stop_loop
    assert!(engine.play_looping_event("hum", event_name, 0.25));
    assert_eq!(engine.active_voice_count(), 1);
    assert!(engine.stop_loop("hum"));
    assert_eq!(engine.active_voice_count(), 0);

    let _ = fs::remove_dir_all(&dir);
}

fn real_bl2_cooked_dir() -> PathBuf {
    let root = std::env::var_os("OPENWILLOW_BL2")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
    ow_core::install::cooked_or_join(&root).unwrap()
}

#[test]
#[ignore = "requires local Borderlands 2 installation"]
fn real_install_decodes_bl2_wem_files_and_verifies_codebooks_and_mixer() {
    let cooked = real_bl2_cooked_dir();
    assert!(cooked.is_dir(), "BL2 CookedPCConsole not found at {}", cooked.display());

    let store = WwiseAudioStore::open(&cooked).expect("open BL2 WwiseAudioStore");
    let test_events = [
        "Ak_Play_Wep_Pistol_Maliwan_Shot",
        "Ak_Play_Door_Wood_Open",
        "Ak_Play_Door_Wood_Close",
        "Ak_Play_Obj_Pickup_Equip_Pistol",
        "Ak_Play_Wep_Pistol_Maliwan_Clip_Out",
        "Ak_Play_Wep_Pistol_Maliwan_Clip_In",
        "Ak_Play_VOSQ_RockPaperGeno_01_EchoX_Marcus",
    ];

    let mut aotuv_ok = 0usize;
    let mut aotuv_validate_ok = 0usize;
    let mut default_ok = 0usize;
    let mut default_validate_ok = 0usize;
    let mut total_wems = 0usize;

    for event in test_events {
        let sources = store.resolve_event_sources(event);
        assert!(!sources.is_empty(), "event {event} resolved 0 sources");
        for src in sources {
            total_wems += 1;
            let wem = store.read_wem(&src).expect("read_wem");
            let hdr = parse_wem_header(&wem).expect("parse_wem_header");

            // Test aoTuV codebooks explicitly
            if let Ok(ogg) = convert_wem_to_ogg(&wem, WwiseCodebooks::Aotuv) {
                if ww2ogg::validate(&ogg).is_ok() {
                    aotuv_validate_ok += 1;
                }
                if decode_ogg_to_pcm(&ogg).is_ok() {
                    aotuv_ok += 1;
                }
            }
            // Test default codebooks explicitly
            if let Ok(ogg) = convert_wem_to_ogg(&wem, WwiseCodebooks::Default) {
                if ww2ogg::validate(&ogg).is_ok() {
                    default_validate_ok += 1;
                }
                if decode_ogg_to_pcm(&ogg).is_ok() {
                    default_ok += 1;
                }
            }

            let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
            assert_eq!(clip.sample_rate, hdr.sample_rate);
            assert_eq!(clip.channels, hdr.channels);
            assert!(clip.frame_count() > 0);
            if let Some(expected_frames) = hdr.vorbis_samples {
                assert_eq!(
                    clip.frame_count(),
                    expected_frames as usize,
                    "decoded frame count mismatch for {event} src={}",
                    src.source_id
                );
            }
            let peak = clip.peak_amplitude();
            assert!(peak > 0.01 && peak <= 2.0, "unexpected peak amplitude {peak} for {event}");
            assert!(clip.samples.iter().all(|s| s.is_finite()), "non-finite PCM sample in {event}");

            let hdr_dur = hdr.vorbis_samples.map(|s| f64::from(s) / f64::from(hdr.sample_rate)).unwrap_or(0.0);
            let dec_dur = clip.duration_seconds();
            eprintln!(
                "  DECODED {event} src={} in_bank={}: {}Hz {}ch frames={} (hdr={:?}) dur={}s (hdr={}s) peak={}",
                src.source_id,
                src.in_bank,
                clip.sample_rate,
                clip.channels,
                clip.frame_count(),
                hdr.vorbis_samples,
                ow_core::fmt::fmt_f(dec_dur, 3),
                ow_core::fmt::fmt_f(hdr_dur, 3),
                ow_core::fmt::fmt_f(f64::from(peak), 4),
            );
        }
    }

    eprintln!(
        "CODEBOOK COMPARISON across {total_wems} real BL2 .wem files: aotuv decode={aotuv_ok}/{total_wems} validate={aotuv_validate_ok}/{total_wems}; default decode={default_ok}/{total_wems} validate={default_validate_ok}/{total_wems}"
    );
    assert!(total_wems >= 11);
    assert_eq!(aotuv_ok, total_wems, "all BL2 .wem files should decode with aoTuV codebooks");
    assert_eq!(aotuv_validate_ok, total_wems, "all BL2 .wem files should pass ww2ogg::validate with aoTuV codebooks");
    assert_eq!(default_ok, 0, "default codebooks should not match BL2 aoTuV streams");

    // Test headless AudioEngine caching, sub-millisecond re-trigger, and stereo mix output.
    let mut engine = AudioEngine::new_headless(Some(&cooked), 48_000);
    assert!(engine.play_event("Ak_Play_Door_Wood_Open", 0.8));
    assert_eq!(engine.cached_clip_count(), 1);
    assert_eq!(engine.active_voice_count(), 1);

    // Warmed cache re-trigger latency check (< 1 ms).
    let t_retrigger = Instant::now();
    assert!(engine.play_event("Ak_Play_Door_Wood_Open", 0.8));
    let retrigger_us = t_retrigger.elapsed().as_micros();
    eprintln!("Cached re-trigger latency: {retrigger_us} us");
    assert!(retrigger_us < 1_000, "cached re-trigger took {retrigger_us} us, expected < 1000 us");

    let mut mix_buf = vec![0.0f32; 4_800 * 2]; // 100 ms of stereo 48 kHz audio
    engine.mixer().lock().unwrap().mix_into_stereo(&mut mix_buf);
    let mix_peak = mix_buf.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
    eprintln!("Mixed 100ms stereo buffer peak={}", ow_core::fmt::fmt_f(f64::from(mix_peak), 4));
    assert!(mix_peak > 0.01 && mix_peak <= 1.0);
}

#[test]
fn mixer_sanitizes_non_finite_values_and_caps_loops() {
    let mut mixer = AudioMixer::new(48_000);
    let dirty_clip = Arc::new(PcmClip {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.5],
    });
    mixer.set_master_gain(f32::NAN);
    assert_eq!(mixer.master_gain(), 0.0);
    mixer.set_master_gain(f32::INFINITY);
    assert_eq!(mixer.master_gain(), 0.0);
    mixer.set_master_gain(1.0);

    mixer.push_oneshot(Arc::clone(&dirty_clip), f32::INFINITY, f32::NAN);
    mixer.push_oneshot(Arc::clone(&dirty_clip), 1.0, 0.0);

    for i in 0..(MAX_LOOP_VOICES + 4) {
        mixer.set_loop(&format!("loop_{i:02}"), Arc::clone(&dirty_clip), 0.25, 0.0);
    }
    assert_eq!(mixer.loop_voice_count(), MAX_LOOP_VOICES);

    let mut out = [0.0f32; 4];
    mixer.mix_into_stereo(&mut out);
    for &s in &out {
        assert!(s.is_finite(), "mixed output must be finite, got {s}");
        assert!((-1.0..=1.0).contains(&s), "mixed output out of range: {s}");
    }
}

#[test]
fn decodes_ieee_float_wav_with_non_finite_samples_and_data_before_fmt() {
    let mut fmt_body = Vec::new();
    fmt_body.extend_from_slice(&WAVE_FORMAT_IEEE_FLOAT.to_le_bytes());
    fmt_body.extend_from_slice(&1u16.to_le_bytes());
    fmt_body.extend_from_slice(&48_000u32.to_le_bytes());
    fmt_body.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
    fmt_body.extend_from_slice(&4u16.to_le_bytes());
    fmt_body.extend_from_slice(&32u16.to_le_bytes());

    let mut data_body = Vec::new();
    for s in [0.5f32, f32::NAN, f32::INFINITY, -0.25f32] {
        data_body.extend_from_slice(&s.to_le_bytes());
    }

    let mut wave = Vec::new();
    wave.extend_from_slice(b"WAVE");
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&(data_body.len() as u32).to_le_bytes());
    wave.extend_from_slice(&data_body);
    wave.extend_from_slice(b"fmt ");
    wave.extend_from_slice(&(fmt_body.len() as u32).to_le_bytes());
    wave.extend_from_slice(&fmt_body);

    let mut riff = Vec::new();
    riff.extend_from_slice(b"RIFF");
    riff.extend_from_slice(&(wave.len() as u32).to_le_bytes());
    riff.extend_from_slice(&wave);

    let clip = decode_wem_to_pcm(&riff).expect("decode float WAV with data before fmt");
    assert_eq!(clip.samples, vec![0.5, 0.0, 0.0, -0.25]);
}

#[test]
fn audio_engine_filters_v62_switches_and_layers_multi_action_events() {
    use ow_assets::wwise::{
        HIRC_ACTION, HIRC_ACTION_PLAY, HIRC_EVENT, HIRC_SOUND, HIRC_SWITCH_CNTR, SWITCH_FIRST_PERSON,
        SWITCH_GROUP_FIRST_OR_THIRD_PERSON, SWITCH_THIRD_PERSON, fnv1_32,
    };

    let dir = std::env::temp_dir().join(format!("ow-host-audio-switch-layers-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let bank_id = fnv1_32("Synth_Switch_Layer_Bank");
    let wav_fp = build_pcm16_wav(48_000, 1, &[16_384, 16_384]); // +0.5
    let wav_tp = build_pcm16_wav(48_000, 1, &[-16_384, -16_384]); // -0.5
    let wav_layer2 = build_pcm16_wav(48_000, 1, &[8_192, 8_192]); // +0.25

    let mut data = Vec::new();
    let mut didx = Vec::new();
    for (sid, w) in [(101u32, &wav_fp), (102u32, &wav_tp), (103u32, &wav_layer2)] {
        let off = data.len() as u32;
        data.extend_from_slice(w);
        didx.extend_from_slice(&sid.to_le_bytes());
        didx.extend_from_slice(&off.to_le_bytes());
        didx.extend_from_slice(&(w.len() as u32).to_le_bytes());
    }

    let mut sw_body = Vec::new();
    sw_body.extend_from_slice(&50u32.to_le_bytes());
    sw_body.extend_from_slice(&[0, 0]); // FX
    sw_body.extend_from_slice(&0u32.to_le_bytes()); // bus
    sw_body.extend_from_slice(&0u32.to_le_bytes()); // parent
    sw_body.extend_from_slice(&[0, 0]); // prio
    sw_body.extend_from_slice(&[0, 0, 0]); // props, ranged, pos_override
    sw_body.extend_from_slice(&[0; 9]); // AdvSettings
    sw_body.extend_from_slice(&0u32.to_le_bytes()); // StateChunk
    sw_body.extend_from_slice(&0u16.to_le_bytes()); // RTPC
    sw_body.extend_from_slice(&0u32.to_le_bytes()); // eGroupType = Switch
    sw_body.extend_from_slice(&SWITCH_GROUP_FIRST_OR_THIRD_PERSON.to_le_bytes());
    sw_body.extend_from_slice(&SWITCH_THIRD_PERSON.to_le_bytes());
    sw_body.push(0); // bIsContinuousValidation
    sw_body.extend_from_slice(&2u32.to_le_bytes()); // Children: [10, 11]
    sw_body.extend_from_slice(&10u32.to_le_bytes());
    sw_body.extend_from_slice(&11u32.to_le_bytes());
    sw_body.extend_from_slice(&2u32.to_le_bytes()); // SwitchList
    sw_body.extend_from_slice(&SWITCH_FIRST_PERSON.to_le_bytes());
    sw_body.extend_from_slice(&1u32.to_le_bytes());
    sw_body.extend_from_slice(&10u32.to_le_bytes());
    sw_body.extend_from_slice(&SWITCH_THIRD_PERSON.to_le_bytes());
    sw_body.extend_from_slice(&1u32.to_le_bytes());
    sw_body.extend_from_slice(&11u32.to_le_bytes());
    sw_body.extend_from_slice(&2u32.to_le_bytes()); // SwitchParams
    for cid in [10u32, 11u32] {
        sw_body.extend_from_slice(&cid.to_le_bytes());
        sw_body.extend_from_slice(&[0, 0]);
        sw_body.extend_from_slice(&1u32.to_le_bytes());
        sw_body.extend_from_slice(&0u32.to_le_bytes());
        sw_body.extend_from_slice(&0u32.to_le_bytes());
    }

    let mut hirc = Vec::new();
    hirc.extend_from_slice(&9u32.to_le_bytes());
    let push_snd = |buf: &mut Vec<u8>, id: u32, src: u32| {
        buf.push(HIRC_SOUND);
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&id.to_le_bytes());
        buf.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&src.to_le_bytes());
    };
    push_snd(&mut hirc, 10, 101); // FP (+0.5)
    push_snd(&mut hirc, 11, 102); // TP (-0.5)
    push_snd(&mut hirc, 12, 103); // Layer 2 (+0.25)

    hirc.push(HIRC_SWITCH_CNTR);
    hirc.extend_from_slice(&(sw_body.len() as u32).to_le_bytes());
    hirc.extend_from_slice(&sw_body);

    let push_act = |buf: &mut Vec<u8>, id: u32, kind: u16, target: u32| {
        buf.push(HIRC_ACTION);
        buf.extend_from_slice(&17u32.to_le_bytes());
        buf.extend_from_slice(&id.to_le_bytes());
        buf.extend_from_slice(&kind.to_le_bytes());
        buf.extend_from_slice(&target.to_le_bytes());
        buf.extend_from_slice(&[0, 0, 4]);
        buf.extend_from_slice(&bank_id.to_le_bytes());
    };
    push_act(&mut hirc, 20, HIRC_ACTION_PLAY, 50);
    push_act(&mut hirc, 21, HIRC_ACTION_PLAY, 12);
    push_act(&mut hirc, 22, 0x1204, 11); // non-Play ignored

    let push_ev = |buf: &mut Vec<u8>, name: &str, acts: &[u32]| {
        buf.push(HIRC_EVENT);
        buf.extend_from_slice(&((8 + acts.len() * 4) as u32).to_le_bytes());
        buf.extend_from_slice(&fnv1_32(name).to_le_bytes());
        buf.extend_from_slice(&(acts.len() as u32).to_le_bytes());
        for &a in acts {
            buf.extend_from_slice(&a.to_le_bytes());
        }
    };
    push_ev(&mut hirc, "Play_Switch_Single", &[20, 22]);
    push_ev(&mut hirc, "Play_Switch_Layered", &[20, 21, 22]);

    let chunk = |tag: &[u8; 4], payload: &[u8]| {
        let mut c = Vec::with_capacity(8 + payload.len());
        c.extend_from_slice(tag);
        c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        c.extend_from_slice(payload);
        c
    };
    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());
    let mut bnk = Vec::new();
    bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
    bnk.extend_from_slice(&chunk(b"DIDX", &didx));
    bnk.extend_from_slice(&chunk(b"DATA", &data));
    bnk.extend_from_slice(&chunk(b"HIRC", &hirc));

    let header_size = 20 + 4 + 24 + 4 + 4u32;
    let data_offset = 8 + header_size;
    let mut pck = Vec::new();
    pck.extend_from_slice(b"AKPK");
    pck.extend_from_slice(&header_size.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&24u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&bank_id.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&(bnk.len() as u32).to_le_bytes());
    pck.extend_from_slice(&data_offset.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&bnk);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let mut engine = AudioEngine::new_headless(Some(&dir), 48_000);

    // FirstPerson selects +0.5 (never -0.5 TP!)
    assert!(engine.play_event_with_switches("Play_Switch_Single", &[SWITCH_FIRST_PERSON], 1.0));
    assert_eq!(engine.active_voice_count(), 1);
    let mut buf = [0.0f32; 4];
    engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
    assert!((buf[0] - 0.5).abs() < 1e-4, "expected FP +0.5, got {}", buf[0]);

    // Default/empty switches selects ThirdPerson (-0.5)
    assert!(engine.play_event_with_switches("Play_Switch_Single", &[], 1.0));
    engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
    assert!((buf[0] + 0.5).abs() < 1e-4, "expected TP -0.5, got {}", buf[0]);

    // Multi-action layered event queues 2 simultaneous voices (+0.5 and +0.25, equal-power scaled by 1/sqrt(2))
    assert!(engine.play_event_with_switches("Play_Switch_Layered", &[SWITCH_FIRST_PERSON], 1.0));
    assert_eq!(engine.active_voice_count(), 2);
    engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
    let expected = (0.5 + 0.25) / (ow_core::num::sqrt_f64(2.0) as f32);
    assert!((buf[0] - expected).abs() < 1e-3, "expected layered {expected}, got {}", buf[0]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn compute_spatial_gain_pan_handles_directions_attenuation_and_non_finite_inputs() {
    let listener = SpatialAudioListener {
        eye: [0.0, 0.0, 100.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };

    // Within ref_distance_uu (200 uu): full base_gain, centered ahead/behind, panned left/right.
    let (g_front, p_front) = compute_spatial_gain_pan(&listener, [150.0, 0.0, 100.0], 0.8, 200.0, 2000.0);
    assert!((g_front - 0.8).abs() < 1e-5, "front within ref should keep full gain, got {g_front}");
    assert!(p_front.abs() < 1e-5, "front should be center-panned, got {p_front}");

    let (g_behind, p_behind) = compute_spatial_gain_pan(&listener, [-150.0, 0.0, 100.0], 0.8, 200.0, 2000.0);
    assert!((g_behind - 0.8).abs() < 1e-5, "behind within ref should keep full gain, got {g_behind}");
    assert!(p_behind.abs() < 1e-5, "directly behind should be center-panned, got {p_behind}");

    let (g_right, p_right) = compute_spatial_gain_pan(&listener, [0.0, 150.0, 100.0], 0.8, 200.0, 2000.0);
    assert!((g_right - 0.8).abs() < 1e-5);
    assert!((p_right - SPATIAL_MAX_PAN).abs() < 1e-5, "hard right should clamp to +0.85, got {p_right}");

    let (g_left, p_left) = compute_spatial_gain_pan(&listener, [0.0, -150.0, 100.0], 0.8, 200.0, 2000.0);
    assert!((g_left - 0.8).abs() < 1e-5);
    assert!((p_left + SPATIAL_MAX_PAN).abs() < 1e-5, "hard left should clamp to -0.85, got {p_left}");

    // Diagonal front-right (~45 deg): dot = ~0.7071 inside [-0.85, 0.85].
    let (_, p_diag) = compute_spatial_gain_pan(&listener, [100.0, 100.0, 100.0], 1.0, 200.0, 2000.0);
    let expected_diag = (1.0 / ow_core::num::sqrt_f64(2.0)) as f32;
    assert!((p_diag - expected_diag).abs() < 1e-4, "45-deg front-right pan={p_diag}, expected {expected_diag}");

    // Smooth monotonic inverse-clamped attenuation between ref_distance_uu and max_distance_uu.
    let (g_ref, _) = compute_spatial_gain_pan(&listener, [200.0, 0.0, 100.0], 1.0, 200.0, 2000.0);
    let (g_mid, _) = compute_spatial_gain_pan(&listener, [600.0, 0.0, 100.0], 1.0, 200.0, 2000.0);
    let (g_far, _) = compute_spatial_gain_pan(&listener, [1500.0, 0.0, 100.0], 1.0, 200.0, 2000.0);
    let (g_at_max, p_at_max) = compute_spatial_gain_pan(&listener, [2000.0, 0.0, 100.0], 1.0, 200.0, 2000.0);
    let (g_beyond, p_beyond) = compute_spatial_gain_pan(&listener, [5000.0, 500.0, 100.0], 1.0, 200.0, 2000.0);
    assert!((g_ref - 1.0).abs() < 1e-5);
    assert!(g_mid < g_ref && g_mid > g_far && g_far > 0.0, "gains must decay smoothly: {g_ref} > {g_mid} > {g_far} > 0");
    assert_eq!((g_at_max, p_at_max), (0.0, 0.0), "exact max_distance must be silent");
    assert_eq!((g_beyond, p_beyond), (0.0, 0.0), "beyond max_distance must be silent");

    // Zero-distance safety: source coinciding with listener eye gives full gain and centered pan.
    let (g_zero, p_zero) = compute_spatial_gain_pan(&listener, listener.eye, 0.6, 200.0, 2000.0);
    assert!((g_zero - 0.6).abs() < 1e-5);
    assert_eq!(p_zero, 0.0);

    // Zero-length right axis degrades safely to center pan.
    let zero_right = SpatialAudioListener { right: [0.0, 0.0, 0.0], ..listener };
    let (g_zr, p_zr) = compute_spatial_gain_pan(&zero_right, [0.0, 100.0, 100.0], 0.5, 200.0, 2000.0);
    assert!((g_zr - 0.5).abs() < 1e-5);
    assert_eq!(p_zr, 0.0);

    // NaN / Inf / negative / zero-max guards always return (0.0, 0.0).
    let nan_listener = SpatialAudioListener { eye: [f64::NAN, 0.0, 0.0], ..listener };
    assert_eq!(compute_spatial_gain_pan(&nan_listener, [10.0, 0.0, 0.0], 1.0, 200.0, 2000.0), (0.0, 0.0));
    assert_eq!(compute_spatial_gain_pan(&listener, [f64::INFINITY, 0.0, 0.0], 1.0, 200.0, 2000.0), (0.0, 0.0));
    assert_eq!(compute_spatial_gain_pan(&listener, [10.0, 0.0, 0.0], f32::NAN, 200.0, 2000.0), (0.0, 0.0));
    assert_eq!(compute_spatial_gain_pan(&listener, [10.0, 0.0, 0.0], 1.0, f32::NAN, 2000.0), (0.0, 0.0));
    assert_eq!(compute_spatial_gain_pan(&listener, [10.0, 0.0, 0.0], 1.0, 200.0, f32::INFINITY), (0.0, 0.0));
    assert_eq!(compute_spatial_gain_pan(&listener, [10.0, 0.0, 0.0], 1.0, 200.0, 0.0), (0.0, 0.0));
    assert_eq!(compute_spatial_gain_pan(&listener, [10.0, 0.0, 0.0], -0.5, 200.0, 2000.0), (0.0, 0.0));
}

#[test]
fn audio_engine_play_event_spatial_pans_attenuates_and_reuses_clip_cache() {
    let dir = std::env::temp_dir().join(format!("ow-host-audio-spatial-synth-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let bank_name = "Synth_Spatial_Bank";
    let bank_id = ow_assets::wwise::fnv1_32(bank_name);
    let event_name = "Play_Imp_Bullets";
    let event_id = ow_assets::wwise::fnv1_32(event_name);
    let wav = build_pcm16_wav(48_000, 1, &[16_384, 16_384]); // +0.5 mono

    let chunk = |tag: &[u8; 4], payload: &[u8]| {
        let mut c = Vec::with_capacity(8 + payload.len());
        c.extend_from_slice(tag);
        c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        c.extend_from_slice(payload);
        c
    };
    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());
    let mut didx = Vec::new();
    didx.extend_from_slice(&901u32.to_le_bytes());
    didx.extend_from_slice(&0u32.to_le_bytes());
    didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());
    let mut hirc = Vec::new();
    hirc.extend_from_slice(&3u32.to_le_bytes());
    hirc.push(ow_assets::wwise::HIRC_SOUND);
    hirc.extend_from_slice(&16u32.to_le_bytes());
    hirc.extend_from_slice(&10u32.to_le_bytes());
    hirc.extend_from_slice(&0x0001_0001u32.to_le_bytes());
    hirc.extend_from_slice(&0u32.to_le_bytes());
    hirc.extend_from_slice(&901u32.to_le_bytes());
    hirc.push(ow_assets::wwise::HIRC_ACTION);
    hirc.extend_from_slice(&17u32.to_le_bytes());
    hirc.extend_from_slice(&20u32.to_le_bytes());
    hirc.extend_from_slice(&ow_assets::wwise::HIRC_ACTION_PLAY.to_le_bytes());
    hirc.extend_from_slice(&10u32.to_le_bytes());
    hirc.extend_from_slice(&[0, 0, 4]);
    hirc.extend_from_slice(&bank_id.to_le_bytes());
    hirc.push(ow_assets::wwise::HIRC_EVENT);
    hirc.extend_from_slice(&12u32.to_le_bytes());
    hirc.extend_from_slice(&event_id.to_le_bytes());
    hirc.extend_from_slice(&1u32.to_le_bytes());
    hirc.extend_from_slice(&20u32.to_le_bytes());

    let mut bnk = Vec::new();
    bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
    bnk.extend_from_slice(&chunk(b"DIDX", &didx));
    bnk.extend_from_slice(&chunk(b"DATA", &wav));
    bnk.extend_from_slice(&chunk(b"HIRC", &hirc));

    let header_size = 20 + 4 + 24 + 4 + 4u32;
    let data_offset = 8 + header_size;
    let mut pck = Vec::new();
    pck.extend_from_slice(b"AKPK");
    pck.extend_from_slice(&header_size.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&24u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&bank_id.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&(bnk.len() as u32).to_le_bytes());
    pck.extend_from_slice(&data_offset.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&bnk);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let listener = SpatialAudioListener {
        eye: [0.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };

    let mut engine = AudioEngine::new_headless(Some(&dir), 48_000);
    // Hard right source -> right channel louder than left channel.
    assert!(engine.play_event_spatial("Ak_Play_Imp_Bullets", &[SWITCH_FIRST_PERSON], &listener, [0.0, 100.0, 0.0], 1.0, 2000.0));
    assert_eq!(engine.cached_clip_count(), 1);
    let mut right_buf = [0.0f32; 4];
    engine.mixer().lock().unwrap().mix_into_stereo(&mut right_buf);
    assert!(right_buf[1] > right_buf[0] * 3.0, "right source must pan right: L={} R={}", right_buf[0], right_buf[1]);

    // Hard left source -> left channel louder than right channel, reusing the cached clip.
    assert!(engine.play_event_spatial("Ak_Play_Imp_Bullets", &[SWITCH_FIRST_PERSON], &listener, [0.0, -100.0, 0.0], 1.0, 2000.0));
    assert_eq!(engine.cached_clip_count(), 1);
    let mut left_buf = [0.0f32; 4];
    engine.mixer().lock().unwrap().mix_into_stereo(&mut left_buf);
    assert!(left_buf[0] > left_buf[1] * 3.0, "left source must pan left: L={} R={}", left_buf[0], left_buf[1]);

    // Beyond max_distance -> returns false without queueing a voice.
    assert!(!engine.play_event_spatial("Ak_Play_Imp_Bullets", &[SWITCH_FIRST_PERSON], &listener, [3000.0, 0.0, 0.0], 1.0, 2000.0));
    assert_eq!(engine.active_voice_count(), 0);

    // Bridge spatial & direct cue helpers work cleanly against the synthetic bank.
    let mut bridge = cues::PlayAudioBridge::new_headless(Some(&dir), 48_000, "TestMap");
    assert!(bridge.trigger_cue(cues::PlayAudioCue::EnemyHit));
    assert!(bridge.trigger_spatial_cue(cues::PlayAudioCue::EnemyHit, &listener, [0.0, 100.0, 0.0], 2000.0));
    assert!(!bridge.trigger_spatial_cue(cues::PlayAudioCue::EnemyHit, &listener, [5000.0, 0.0, 0.0], 2000.0));
    assert_eq!(bridge.stats().total_triggered, 2);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn play_audio_bridge_detects_shield_ffyl_pause_and_level_up_edges_without_spam() {
    use crate::audio::cues::{PlayAudioBridge, PlayAudioCue};
    use crate::down::DownPhase;
    use crate::pause_movie::PauseMenuState;
    use crate::sim::{HudSnapshot, Snapshot};

    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P");

    // 1. Shield lifecycle: seed -> partial hit -> break -> delay -> recharge start -> recharging -> full -> steady.
    let mut snap = Snapshot::default();
    snap.hud = Some(HudSnapshot {
        shield: Some(100.0),
        max_shield: Some(100.0),
        exp_level: Some(1),
        ..HudSnapshot::default()
    });
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0, "initial seed must emit zero cues");

    // Partial hit (100 -> 45): no break yet.
    snap.hud.as_mut().unwrap().shield = Some(45.0);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);

    // Shield depleted (45 -> 0): fires ShieldDepleted ONCE.
    snap.hud.as_mut().unwrap().shield = Some(0.0);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::ShieldDepleted]);

    // Holding at 0 during recharge delay: never spams.
    for _ in 0..5 {
        assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);
    }

    // Recharge begins (0 -> 8): fires ShieldRechargeStart ONCE.
    snap.hud.as_mut().unwrap().shield = Some(8.0);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::ShieldRechargeStart]);

    // Continued recharge ticks (8 -> 25 -> 60 -> 92): never spams.
    for val in [25.0, 60.0, 92.0] {
        snap.hud.as_mut().unwrap().shield = Some(val);
        assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);
    }

    // Shield reaches full (92 -> 100): fires ShieldFull ONCE.
    snap.hud.as_mut().unwrap().shield = Some(100.0);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::ShieldFull]);

    // Staying full: never spams.
    for _ in 0..3 {
        assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);
    }

    // Partial damage interrupts recharge and re-arms ShieldRechargeStart.
    snap.hud.as_mut().unwrap().shield = Some(50.0);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);
    snap.hud.as_mut().unwrap().shield = Some(55.0);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::ShieldRechargeStart]);
    snap.hud.as_mut().unwrap().shield = Some(30.0);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);
    snap.hud.as_mut().unwrap().shield = Some(35.0);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::ShieldRechargeStart]);

    // 2. FFYL Enter (Alive -> Downed) -> hold -> Second Wind -> hold -> RespawnWarp -> hold.
    snap.down_phase = DownPhase::Downed;
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::FfylEnter]);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0, "FFYL must not spam while Downed");

    snap.down_phase = DownPhase::Alive;
    snap.second_wind_active = true;
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::SecondWind]);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0, "SecondWind must not spam while held");

    snap.second_wind_active = false;
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);

    snap.down_phase = DownPhase::Downed;
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::FfylEnter]);
    snap.down_phase = DownPhase::BleedingOut;
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);
    snap.down_phase = DownPhase::Respawning;
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::RespawnWarp]);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0, "RespawnWarp must not spam while Respawning");
    snap.down_phase = DownPhase::Alive;
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);

    // 3. Pause menu open / close toggle edges.
    snap.pause_menu = Some(PauseMenuState::default());
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::PauseOpen]);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0, "PauseOpen must not spam while open");

    snap.pause_menu = None;
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::PauseClose]);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0, "PauseClose must not spam while closed");

    // 4. Level up edge detection (1 -> 2 -> 2 -> 3).
    snap.hud.as_mut().unwrap().exp_level = Some(2);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::LevelUp]);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0, "LevelUp must not spam at same level");

    snap.hud.as_mut().unwrap().exp_level = Some(3);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::LevelUp]);
}

#[test]
fn all_play_audio_cues_including_wa2_have_candidates_and_positive_gains() {
    use crate::audio::cues::{PlayAudioCue, cue_candidates, cue_default_gain};

    const WA2_CUES: &[PlayAudioCue] = &[
        PlayAudioCue::ShieldDepleted,
        PlayAudioCue::ShieldRechargeStart,
        PlayAudioCue::ShieldFull,
        PlayAudioCue::CritHit,
        PlayAudioCue::EnemyHit,
        PlayAudioCue::EnemyDeath,
        PlayAudioCue::FfylEnter,
        PlayAudioCue::SecondWind,
        PlayAudioCue::RespawnWarp,
        PlayAudioCue::MissionAccept,
        PlayAudioCue::MissionObjective,
        PlayAudioCue::MissionComplete,
        PlayAudioCue::LevelUp,
        PlayAudioCue::SkillSpend,
        PlayAudioCue::FastTravelOpen,
        PlayAudioCue::PauseOpen,
        PlayAudioCue::PauseClose,
    ];
    for &cue in WA2_CUES {
        assert!(PlayAudioCue::ALL.contains(&cue), "missing {:?} from PlayAudioCue::ALL", cue);
    }
    for &cue in PlayAudioCue::ALL {
        let candidates = cue_candidates(cue);
        assert!(!candidates.is_empty(), "{:?} must have non-empty cue_candidates", cue);
        for &c in candidates {
            assert!(!c.is_empty(), "empty candidate name for {:?}", cue);
        }
        let gain = cue_default_gain(cue);
        assert!(gain.is_finite() && gain > 0.0 && gain <= 1.0, "invalid default gain {gain} for {:?}", cue);
    }
}

#[test]
#[ignore = "requires local Borderlands 2 installation"]
fn real_install_verifies_wa2_combat_shield_ffyl_mission_and_ui_cues_decode_cleanly() {
    use crate::audio::cues::{PlayAudioCue, cue_candidates, cue_switches};
    use ow_assets::wwise::SWITCH_THIRD_PERSON;

    let cooked = real_bl2_cooked_dir();
    assert!(cooked.is_dir(), "BL2 CookedPCConsole not found at {}", cooked.display());
    let store = WwiseAudioStore::open(&cooked).expect("open BL2 WwiseAudioStore");

    const WA2_CUES: &[PlayAudioCue] = &[
        PlayAudioCue::ShieldDepleted,
        PlayAudioCue::ShieldRechargeStart,
        PlayAudioCue::ShieldFull,
        PlayAudioCue::CritHit,
        PlayAudioCue::EnemyHit,
        PlayAudioCue::EnemyDeath,
        PlayAudioCue::FfylEnter,
        PlayAudioCue::SecondWind,
        PlayAudioCue::RespawnWarp,
        PlayAudioCue::MissionAccept,
        PlayAudioCue::MissionObjective,
        PlayAudioCue::MissionComplete,
        PlayAudioCue::LevelUp,
        PlayAudioCue::SkillSpend,
        PlayAudioCue::FastTravelOpen,
        PlayAudioCue::PauseOpen,
        PlayAudioCue::PauseClose,
    ];

    let mut cues_passed = 0usize;
    let mut cues_failed = 0usize;
    let mut candidates_passed = 0usize;
    let mut candidates_failed = 0usize;

    eprintln!(
        "\n{:<22} | {:<46} | {:<22} | {:>4} | {:>10} | {:>8} | {:>6} | STATUS",
        "WA2 CUE", "AKEVENT CANDIDATE", "BANK", "SRCS", "RATE/CH", "DUR(ms)", "PEAK"
    );
    eprintln!("{}", "-".repeat(142));

    for &cue in WA2_CUES {
        let switches = cue_switches(cue);
        let mut cue_ok = true;
        for &cand in cue_candidates(cue) {
            let Some(trace) = store.resolve_event_trace_with_switches(cand, switches) else {
                eprintln!("{:<22} | {:<46} | {:<22} | {:>4} | {:>10} | {:>8} | {:>6} | FAIL(no-event)", cue.label(), cand, "-", 0, "-", "-", "-");
                candidates_failed += 1;
                cue_ok = false;
                continue;
            };
            let tp_hit = trace.matched_switches.iter().any(|ms| ms.matched_switch == Some(SWITCH_THIRD_PERSON));
            if trace.sources.is_empty() || tp_hit {
                eprintln!(
                    "{:<22} | {:<46} | {:<22} | {:>4} | {:>10} | {:>8} | {:>6} | FAIL(srcs={},tp={})",
                    cue.label(),
                    cand,
                    trace.bank_name.as_deref().unwrap_or("-"),
                    trace.sources.len(),
                    "-",
                    "-",
                    "-",
                    trace.sources.len(),
                    tp_hit
                );
                candidates_failed += 1;
                cue_ok = false;
                continue;
            }
            let wem = store.read_wem(&trace.sources[0]);
            let decoded = wem.ok().and_then(|bytes| decode_wem_to_pcm(&bytes).ok());
            match decoded {
                Some(clip)
                    if clip.frame_count() > 0
                        && clip.samples.iter().all(|s| s.is_finite())
                        && clip.peak_amplitude() > 0.01
                        && clip.peak_amplitude() <= 2.5 =>
                {
                    let peak = clip.peak_amplitude();
                    eprintln!(
                        "{:<22} | {:<46} | {:<22} | {:>4} | {:>5}Hz {}c | {:>8} | {:>6} | OK",
                        cue.label(),
                        cand,
                        trace.bank_name.as_deref().unwrap_or("-"),
                        trace.sources.len(),
                        clip.sample_rate,
                        clip.channels,
                        ow_core::fmt::fmt_f(clip.duration_seconds() * 1_000.0, 1),
                        ow_core::fmt::fmt_f(f64::from(peak), 4),
                    );
                    candidates_passed += 1;
                }
                Some(clip) => {
                    eprintln!(
                        "{:<22} | {:<46} | {:<22} | {:>4} | {:>5}Hz {}c | {:>8} | {:>6} | FAIL(bad-pcm)",
                        cue.label(),
                        cand,
                        trace.bank_name.as_deref().unwrap_or("-"),
                        trace.sources.len(),
                        clip.sample_rate,
                        clip.channels,
                        ow_core::fmt::fmt_f(clip.duration_seconds() * 1_000.0, 1),
                        ow_core::fmt::fmt_f(f64::from(clip.peak_amplitude()), 4),
                    );
                    candidates_failed += 1;
                    cue_ok = false;
                }
                None => {
                    eprintln!(
                        "{:<22} | {:<46} | {:<22} | {:>4} | {:>10} | {:>8} | {:>6} | FAIL(decode)",
                        cue.label(),
                        cand,
                        trace.bank_name.as_deref().unwrap_or("-"),
                        trace.sources.len(),
                        "-",
                        "-",
                        "-",
                    );
                    candidates_failed += 1;
                    cue_ok = false;
                }
            }
        }
        if cue_ok {
            cues_passed += 1;
        } else {
            cues_failed += 1;
        }
    }

    eprintln!(
        "\nWA2 REAL BL2 SUMMARY: cues {cues_passed}/{} passed ({cues_failed} failed); candidates {candidates_passed}/{} passed ({candidates_failed} failed)",
        WA2_CUES.len(),
        candidates_passed + candidates_failed,
    );
    assert_eq!(cues_failed, 0, "every WA2 cue must resolve and decode cleanly");
    assert_eq!(candidates_failed, 0, "every WA2 candidate must resolve and decode cleanly");
    assert_eq!(cues_passed, WA2_CUES.len());
}

#[test]
fn wd8_cues_are_present_in_all_with_candidates_switches_and_gains() {
    use std::collections::BTreeSet;
    use crate::audio::cues::{PlayAudioCue, cue_candidates, cue_default_gain, cue_switches};
    use ow_assets::wwise::{
        SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE, SWITCH_PM_DIRT, SWITCH_PM_METAL_SOLID, SWITCH_PM_SNOW,
    };

    const WD8_CUES: &[PlayAudioCue] = &[
        PlayAudioCue::GrenadeThrow,
        PlayAudioCue::GrenadeBounce,
        PlayAudioCue::GrenadeExplosion,
        PlayAudioCue::MeleeSwing,
        PlayAudioCue::MeleeImpact,
        PlayAudioCue::HitmarkerNormal,
        PlayAudioCue::HitmarkerCrit,
        PlayAudioCue::ChestOpen,
        PlayAudioCue::ActionSkillTurretDeploy,
        PlayAudioCue::ActionSkillCloak,
        PlayAudioCue::FootstepSnow,
        PlayAudioCue::FootstepMetal,
        PlayAudioCue::FootstepDirt,
    ];

    assert_eq!(
        PlayAudioCue::ALL.len(),
        75,
        "expected 61 baseline (through WD8) + 11 WF3 cues + 2 Glacial audio cues + 1 PhaselockLoop = 75"
    );

    let mut labels = BTreeSet::new();
    for &cue in PlayAudioCue::ALL {
        assert!(labels.insert(cue.label()), "duplicate cue label {}", cue.label());
    }

    for &cue in WD8_CUES {
        assert!(PlayAudioCue::ALL.contains(&cue), "missing {:?} from PlayAudioCue::ALL", cue);
        let candidates = cue_candidates(cue);
        assert!(!candidates.is_empty(), "{:?} must have non-empty cue_candidates", cue);
        for &c in candidates {
            assert!(!c.is_empty(), "empty candidate name for {:?}", cue);
        }
        let gain = cue_default_gain(cue);
        assert!(gain.is_finite() && gain > 0.0 && gain <= 1.0, "invalid default gain {gain} for {:?}", cue);
    }

    assert_eq!(cue_switches(PlayAudioCue::Footstep), &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE]);
    assert_eq!(cue_switches(PlayAudioCue::FootstepSnow), &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW]);
    assert_eq!(cue_switches(PlayAudioCue::FootstepMetal), &[SWITCH_FIRST_PERSON, SWITCH_PM_METAL_SOLID]);
    assert_eq!(cue_switches(PlayAudioCue::FootstepDirt), &[SWITCH_FIRST_PERSON, SWITCH_PM_DIRT]);
    assert_eq!(cue_switches(PlayAudioCue::GrenadeThrow), &[SWITCH_FIRST_PERSON]);
    assert_eq!(cue_switches(PlayAudioCue::ActionSkillTurretDeploy), &[SWITCH_FIRST_PERSON]);
    assert_eq!(cue_switches(PlayAudioCue::ActionSkillCloak), &[SWITCH_FIRST_PERSON]);
}

#[test]
fn footstep_surface_for_map_and_cue_routing_cover_all_surfaces() {
    use crate::audio::cues::{PlayAudioBridge, PlayAudioCue};
    use crate::sim::{Snapshot, ViewPose};
    use ow_core::units::Rotator;

    for map in ["Ice_P", "ice_p.upk", "Glacial_P", "SouthernShelf_P", "southern_shelf", "Frostburn_P", "TundraExpress_P"] {
        assert_eq!(footstep_surface_for_map(map), FootstepSurface::Snow, "map {map} should be Snow");
    }
    for map in ["Sanctuary_P", "Sanctuary", "SanctuaryAir_P", "maps/Sanctuary_P.upk"] {
        assert_eq!(footstep_surface_for_map(map), FootstepSurface::Concrete, "map {map} should be Concrete");
    }
    for map in ["Hyperion", "HyperionCity_P", "Opportunity", "Opportunity_P", "HypInterlude_P"] {
        assert_eq!(footstep_surface_for_map(map), FootstepSurface::Metal, "map {map} should be Metal");
    }
    for map in ["Grass_P", "BanditSlaughter_P", "DryGulch_P", "Service_P", ""] {
        assert_eq!(footstep_surface_for_map(map), FootstepSurface::Dirt, "map {map} should default to Dirt");
    }

    assert_eq!(footstep_cue_for_surface(FootstepSurface::Concrete), PlayAudioCue::Footstep);
    assert_eq!(footstep_cue_for_surface(FootstepSurface::Metal), PlayAudioCue::FootstepMetal);
    assert_eq!(footstep_cue_for_surface(FootstepSurface::Snow), PlayAudioCue::FootstepSnow);
    assert_eq!(footstep_cue_for_surface(FootstepSurface::Dirt), PlayAudioCue::FootstepDirt);

    assert_eq!(ambient_cue_for_map("Sanctuary_P"), Some(PlayAudioCue::SanctuaryAmbience));
    assert_eq!(ambient_cue_for_map("Glacial_P"), Some(PlayAudioCue::GlacialAmbience));
    assert_eq!(ambient_cue_for_map("Grass_P"), None);

    // Verify PlayAudioBridge dispatches surface-specific footstep cues for snow, metal, and dirt maps.
    for (map, expected_cue) in [
        ("Glacial_P", PlayAudioCue::FootstepSnow),
        ("Opportunity_P", PlayAudioCue::FootstepMetal),
        ("Grass_P", PlayAudioCue::FootstepDirt),
        ("Sanctuary_P", PlayAudioCue::Footstep),
    ] {
        let mut bridge = PlayAudioBridge::new_headless(None, 48_000, map);
        assert_eq!(bridge.footstep_surface(), footstep_surface_for_map(map));
        let mut snap = Snapshot::default();
        snap.view = Some(ViewPose { eye: [0.0, 0.0, 100.0], rotation: Rotator::default(), fly: false });
        assert_eq!(bridge.sync_snapshot(&snap, 0.05), 0);

        let mut emitted = Vec::new();
        let mut x = 0.0f32;
        for _ in 0..10 {
            x += 10.0; // 200 uu/s over 0.50 s -> 1 stride (> 0.42 s)
            snap.view = Some(ViewPose { eye: [x, 0.0, 100.0], rotation: Rotator::default(), fly: false });
            bridge.sync_snapshot(&snap, 0.05);
            emitted.extend_from_slice(bridge.last_frame_cues());
        }
        assert_eq!(emitted, vec![expected_cue], "unexpected footstep cue for map {map}");
    }
}

#[test]
fn action_skill_cue_for_class_maps_all_six_vault_hunters() {
    use crate::audio::cues::PlayAudioCue;

    for key in ["Siren", "siren", "Maya", "GD_Siren.Character.CharClass_Siren"] {
        assert_eq!(action_skill_cue_for_class(key), PlayAudioCue::PhaselockCast, "key {key}");
    }
    for key in ["Commando", "Axton", "Soldier", "GD_Soldier.Character.CharClass_Soldier"] {
        assert_eq!(action_skill_cue_for_class(key), PlayAudioCue::ActionSkillTurretDeploy, "key {key}");
    }
    for key in ["Assassin", "Zer0", "zero", "GD_Assassin.Character.CharClass_Assassin"] {
        assert_eq!(action_skill_cue_for_class(key), PlayAudioCue::ActionSkillCloak, "key {key}");
    }
    for key in ["Gunzerker", "Salvador", "Mercenary", "GD_Mercenary.Character.CharClass_Mercenary"] {
        assert_eq!(action_skill_cue_for_class(key), PlayAudioCue::WeaponEquip, "key {key}");
    }
    for key in ["Mechromancer", "Gaige", "GD_Tulip_Mechromancer.Character.CharClass_Mechromancer"] {
        assert_eq!(action_skill_cue_for_class(key), PlayAudioCue::ActionSkillTurretDeploy, "key {key}");
    }
    for key in ["Psycho", "Krieg", "GD_Lilac_Psycho.Character.CharClass_Psycho"] {
        assert_eq!(action_skill_cue_for_class(key), PlayAudioCue::MeleeSwing, "key {key}");
    }
    assert_eq!(action_skill_cue_for_class("Unknown"), PlayAudioCue::PhaselockCast);
    assert_eq!(action_skill_cue_for_class(""), PlayAudioCue::PhaselockCast);
}

#[test]
#[ignore = "requires local Borderlands 2 installation"]
fn real_install_verifies_wd8_combat_skill_and_surface_footstep_cues_decode_cleanly() {
    use crate::audio::cues::{PlayAudioCue, cue_candidates, cue_switches};
    use ow_assets::wwise::{SWITCH_PM_DIRT, SWITCH_PM_METAL_SOLID, SWITCH_PM_SNOW, SWITCH_THIRD_PERSON};

    let cooked = real_bl2_cooked_dir();
    assert!(cooked.is_dir(), "BL2 CookedPCConsole not found at {}", cooked.display());
    let store = WwiseAudioStore::open(&cooked).expect("open BL2 WwiseAudioStore");

    const WD8_CUES: &[PlayAudioCue] = &[
        PlayAudioCue::GrenadeThrow,
        PlayAudioCue::GrenadeBounce,
        PlayAudioCue::GrenadeExplosion,
        PlayAudioCue::MeleeSwing,
        PlayAudioCue::MeleeImpact,
        PlayAudioCue::HitmarkerNormal,
        PlayAudioCue::HitmarkerCrit,
        PlayAudioCue::ChestOpen,
        PlayAudioCue::ActionSkillTurretDeploy,
        PlayAudioCue::ActionSkillCloak,
        PlayAudioCue::FootstepSnow,
        PlayAudioCue::FootstepMetal,
        PlayAudioCue::FootstepDirt,
    ];

    let mut cues_passed = 0usize;
    let mut cues_failed = 0usize;
    let mut candidates_passed = 0usize;
    let mut candidates_failed = 0usize;

    eprintln!(
        "\n{:<26} | {:<46} | {:<26} | {:>4} | {:>10} | {:>8} | {:>6} | STATUS",
        "WD8 CUE", "AKEVENT CANDIDATE", "BANK", "SRCS", "RATE/CH", "DUR(ms)", "PEAK"
    );
    eprintln!("{}", "-".repeat(150));

    for &cue in WD8_CUES {
        let switches = cue_switches(cue);
        let mut cue_ok = true;
        for &cand in cue_candidates(cue) {
            let Some(trace) = store.resolve_event_trace_with_switches(cand, switches) else {
                eprintln!(
                    "{:<26} | {:<46} | {:<26} | {:>4} | {:>10} | {:>8} | {:>6} | FAIL(no-event)",
                    cue.label(), cand, "-", 0, "-", "-", "-"
                );
                candidates_failed += 1;
                cue_ok = false;
                continue;
            };
            let tp_hit = trace.matched_switches.iter().any(|ms| ms.matched_switch == Some(SWITCH_THIRD_PERSON));
            if trace.sources.is_empty() || tp_hit {
                eprintln!(
                    "{:<26} | {:<46} | {:<26} | {:>4} | {:>10} | {:>8} | {:>6} | FAIL(srcs={},tp={})",
                    cue.label(),
                    cand,
                    trace.bank_name.as_deref().unwrap_or("-"),
                    trace.sources.len(),
                    "-",
                    "-",
                    "-",
                    trace.sources.len(),
                    tp_hit
                );
                candidates_failed += 1;
                cue_ok = false;
                continue;
            }
            let wem = store.read_wem(&trace.sources[0]);
            let decoded = wem.ok().and_then(|bytes| decode_wem_to_pcm(&bytes).ok());
            match decoded {
                Some(clip)
                    if clip.frame_count() > 0
                        && clip.samples.iter().all(|s| s.is_finite())
                        && clip.peak_amplitude() > 0.01
                        && clip.peak_amplitude() <= 2.5 =>
                {
                    let peak = clip.peak_amplitude();
                    eprintln!(
                        "{:<26} | {:<46} | {:<26} | {:>4} | {:>5}Hz {}c | {:>8} | {:>6} | OK",
                        cue.label(),
                        cand,
                        trace.bank_name.as_deref().unwrap_or("-"),
                        trace.sources.len(),
                        clip.sample_rate,
                        clip.channels,
                        ow_core::fmt::fmt_f(clip.duration_seconds() * 1_000.0, 1),
                        ow_core::fmt::fmt_f(f64::from(peak), 4),
                    );
                    candidates_passed += 1;
                }
                Some(clip) => {
                    eprintln!(
                        "{:<26} | {:<46} | {:<26} | {:>4} | {:>5}Hz {}c | {:>8} | {:>6} | FAIL(bad-pcm)",
                        cue.label(),
                        cand,
                        trace.bank_name.as_deref().unwrap_or("-"),
                        trace.sources.len(),
                        clip.sample_rate,
                        clip.channels,
                        ow_core::fmt::fmt_f(clip.duration_seconds() * 1_000.0, 1),
                        ow_core::fmt::fmt_f(f64::from(clip.peak_amplitude()), 4),
                    );
                    candidates_failed += 1;
                    cue_ok = false;
                }
                None => {
                    eprintln!(
                        "{:<26} | {:<46} | {:<26} | {:>4} | {:>10} | {:>8} | {:>6} | FAIL(decode)",
                        cue.label(),
                        cand,
                        trace.bank_name.as_deref().unwrap_or("-"),
                        trace.sources.len(),
                        "-",
                        "-",
                        "-",
                    );
                    candidates_failed += 1;
                    cue_ok = false;
                }
            }
        }
        if cue_ok {
            cues_passed += 1;
        } else {
            cues_failed += 1;
        }
    }

    // Verify surface-specific footstep switches match their exact Ground_Textures branch in Audio_Banks.pck.
    for (cue, expected_sw) in [
        (PlayAudioCue::FootstepSnow, SWITCH_PM_SNOW),
        (PlayAudioCue::FootstepMetal, SWITCH_PM_METAL_SOLID),
        (PlayAudioCue::FootstepDirt, SWITCH_PM_DIRT),
    ] {
        let trace = store
            .resolve_event_trace_with_switches("Ak_Play_Fs_Walk", cue_switches(cue))
            .unwrap_or_else(|| panic!("{cue:?} failed to resolve Ak_Play_Fs_Walk"));
        assert!(
            trace.matched_switches.iter().any(|ms| ms.matched_switch == Some(expected_sw)),
            "{cue:?} must match expected Ground_Textures switch 0x{expected_sw:08x}"
        );
    }

    eprintln!(
        "\nWD8 REAL BL2 SUMMARY: cues {cues_passed}/{} passed ({cues_failed} failed); candidates {candidates_passed}/{} passed ({candidates_failed} failed)",
        WD8_CUES.len(),
        candidates_passed + candidates_failed,
    );
    assert_eq!(cues_failed, 0, "every WD8 cue must resolve and decode cleanly");
    assert_eq!(candidates_failed, 0, "every WD8 candidate must resolve and decode cleanly");
    assert_eq!(cues_passed, WD8_CUES.len());
}

#[test]
fn wf3_cues_have_non_empty_candidates_gains_switches_and_unique_labels() {
    use std::collections::BTreeSet;
    use crate::audio::cues::{
        PlayAudioCue, ZoneMusicTrack, cue_candidates, cue_default_gain, cue_switches,
    };
    use ow_assets::wwise::SWITCH_FIRST_PERSON;

    const WF3_CUES: &[PlayAudioCue] = &[
        PlayAudioCue::MenumapMusic,
        PlayAudioCue::SanctuaryMusic,
        PlayAudioCue::CombatMusic,
        PlayAudioCue::NpcVoiceMarcus,
        PlayAudioCue::NpcVoiceMoxxi,
        PlayAudioCue::NpcVoiceScooter,
        PlayAudioCue::NpcVoiceClaptrap,
        PlayAudioCue::NpcVoiceRoland,
        PlayAudioCue::NpcVoiceLilith,
        PlayAudioCue::ScopeZoomIn,
        PlayAudioCue::ScopeZoomOut,
        PlayAudioCue::ChestOpen,
    ];

    let mut labels = BTreeSet::new();
    for &cue in PlayAudioCue::ALL {
        assert!(labels.insert(cue.label()), "duplicate cue label {}", cue.label());
    }

    for &cue in WF3_CUES {
        assert!(PlayAudioCue::ALL.contains(&cue), "missing {:?} from PlayAudioCue::ALL", cue);
        let candidates = cue_candidates(cue);
        assert!(!candidates.is_empty(), "{:?} must have non-empty cue_candidates", cue);
        for &c in candidates {
            assert!(!c.is_empty(), "empty candidate name for {:?}", cue);
        }
        let gain = cue_default_gain(cue);
        assert!(gain.is_finite() && gain > 0.0 && gain <= 1.0, "invalid default gain {gain} for {:?}", cue);
    }

    for cue in [
        PlayAudioCue::MenumapMusic,
        PlayAudioCue::SanctuaryMusic,
        PlayAudioCue::CombatMusic,
    ] {
        assert!(cue.is_zone_music());
        assert!(!cue.is_npc_voice());
        assert!(cue_switches(cue).is_empty());
    }

    for cue in [
        PlayAudioCue::NpcVoiceMarcus,
        PlayAudioCue::NpcVoiceMoxxi,
        PlayAudioCue::NpcVoiceScooter,
        PlayAudioCue::NpcVoiceClaptrap,
        PlayAudioCue::NpcVoiceRoland,
        PlayAudioCue::NpcVoiceLilith,
    ] {
        assert!(cue.is_npc_voice());
        assert!(!cue.is_zone_music());
        assert!(cue_switches(cue).is_empty());
    }

    for cue in [PlayAudioCue::ScopeZoomIn, PlayAudioCue::ScopeZoomOut, PlayAudioCue::ChestOpen] {
        assert!(!cue.is_npc_voice());
        assert!(!cue.is_zone_music());
        assert_eq!(cue_switches(cue), &[SWITCH_FIRST_PERSON]);
    }

    assert_eq!(ZoneMusicTrack::None.cue(), None);
    assert_eq!(ZoneMusicTrack::Menumap.cue(), Some(PlayAudioCue::MenumapMusic));
    assert_eq!(ZoneMusicTrack::Sanctuary.cue(), Some(PlayAudioCue::SanctuaryMusic));
    assert_eq!(ZoneMusicTrack::Combat.cue(), Some(PlayAudioCue::CombatMusic));
    assert_eq!(ZoneMusicTrack::None.label(), "none");
    assert_eq!(ZoneMusicTrack::Menumap.label(), "menumap");
    assert_eq!(ZoneMusicTrack::Sanctuary.label(), "sanctuary");
    assert_eq!(ZoneMusicTrack::Combat.label(), "combat");
}

#[test]
fn zone_music_controller_switches_crossfades_clamps_and_avoids_duplicate_restarts() {
    use crate::audio::cues::{
        DEFAULT_ZONE_MUSIC_CROSSFADE_SECONDS, ZoneMusicAction, ZoneMusicController, ZoneMusicTrack,
    };

    let mut ctrl = ZoneMusicController::with_crossfade_seconds(2.0);
    assert_eq!(ctrl.active_track(), ZoneMusicTrack::None);
    assert_eq!(ctrl.desired_track(), ZoneMusicTrack::None);
    assert_eq!(ctrl.crossfade_gain(), 0.0);
    assert_eq!(ctrl.update(0.5), ZoneMusicAction::None);

    // None -> Menumap: adopts Menumap immediately at gain 0.0 and ramps smoothly up to 1.0.
    assert!(ctrl.set_desired_track(ZoneMusicTrack::Menumap));
    assert_eq!(ctrl.active_track(), ZoneMusicTrack::Menumap);
    assert_eq!(ctrl.desired_track(), ZoneMusicTrack::Menumap);
    assert_eq!(ctrl.crossfade_gain(), 0.0);

    // Duplicate request returns false (zero restart).
    assert!(!ctrl.set_desired_track(ZoneMusicTrack::Menumap));

    // NaN, Inf, negative, and zero dt never corrupt state.
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        assert_eq!(ctrl.update(bad_dt), ZoneMusicAction::None);
        assert!(ctrl.crossfade_gain().is_finite());
        assert!((0.0..=1.0).contains(&ctrl.crossfade_gain()));
    }

    assert_eq!(
        ctrl.update(1.0),
        ZoneMusicAction::SetGain { track: ZoneMusicTrack::Menumap, gain: 0.5 }
    );
    assert!((ctrl.crossfade_gain() - 0.5).abs() < 1e-6);

    assert_eq!(
        ctrl.update(1.0),
        ZoneMusicAction::SetGain { track: ZoneMusicTrack::Menumap, gain: 1.0 }
    );
    assert_eq!(ctrl.crossfade_gain(), 1.0);
    assert_eq!(ctrl.update(0.5), ZoneMusicAction::None, "steady state emits no action");
    assert!(!ctrl.set_desired_track(ZoneMusicTrack::Menumap));

    // Menumap -> Sanctuary: smoothly fades Menumap down, switches active track, then ramps Sanctuary up.
    assert!(ctrl.set_desired_track(ZoneMusicTrack::Sanctuary));
    assert_eq!(ctrl.active_track(), ZoneMusicTrack::Menumap);
    assert_eq!(ctrl.desired_track(), ZoneMusicTrack::Sanctuary);

    assert_eq!(
        ctrl.update(1.0),
        ZoneMusicAction::SetGain { track: ZoneMusicTrack::Menumap, gain: 0.5 }
    );
    // Changing mind mid-fade-out back to Menumap resumes fade-in without restarting.
    assert!(ctrl.set_desired_track(ZoneMusicTrack::Menumap));
    assert_eq!(ctrl.active_track(), ZoneMusicTrack::Menumap);
    assert_eq!(
        ctrl.update(0.5),
        ZoneMusicAction::SetGain { track: ZoneMusicTrack::Menumap, gain: 0.75 }
    );

    // Now switch Menumap -> Combat with a large single dt that crosses zero and clamps at 1.0.
    assert!(ctrl.set_desired_track(ZoneMusicTrack::Combat));
    let action = ctrl.update(10.0);
    assert_eq!(action, ZoneMusicAction::Start { track: ZoneMusicTrack::Combat, gain: 1.0 });
    assert_eq!(ctrl.active_track(), ZoneMusicTrack::Combat);
    assert_eq!(ctrl.crossfade_gain(), 1.0);

    // Combat -> None: fades out and stops cleanly.
    assert!(ctrl.set_desired_track(ZoneMusicTrack::None));
    assert_eq!(
        ctrl.update(1.0),
        ZoneMusicAction::SetGain { track: ZoneMusicTrack::Combat, gain: 0.5 }
    );
    assert_eq!(ctrl.update(1.0), ZoneMusicAction::Stop);
    assert_eq!(ctrl.active_track(), ZoneMusicTrack::None);
    assert_eq!(ctrl.crossfade_gain(), 0.0);

    // Sanitized constructor guards (NaN falls back to default, negative clamps to 0.0 instant switch).
    let nan_ctrl = ZoneMusicController::with_crossfade_seconds(f32::NAN);
    assert_eq!(nan_ctrl.crossfade_seconds(), DEFAULT_ZONE_MUSIC_CROSSFADE_SECONDS);

    let mut instant = ZoneMusicController::with_crossfade_seconds(-5.0);
    assert_eq!(instant.crossfade_seconds(), 0.0);
    assert!(instant.set_desired_track(ZoneMusicTrack::Sanctuary));
    assert_eq!(instant.active_track(), ZoneMusicTrack::Sanctuary);
    assert_eq!(instant.crossfade_gain(), 1.0);
    assert!(instant.set_desired_track(ZoneMusicTrack::None));
    assert_eq!(instant.update(0.016), ZoneMusicAction::Stop);
    assert_eq!(instant.active_track(), ZoneMusicTrack::None);
    assert_eq!(instant.crossfade_gain(), 0.0);
}

#[test]
fn npc_voice_director_enforces_per_npc_cooldown_and_single_voice_overlap_guard() {
    use crate::audio::cues::{
        DEFAULT_NPC_VOICE_COOLDOWN_SECONDS, DEFAULT_NPC_VOICE_DURATION_SECONDS, NpcVoiceDirector,
        PlayAudioCue,
    };

    let mut dir = NpcVoiceDirector::with_timings(12.0, 4.0);
    assert_eq!(dir.cooldown_seconds(), 12.0);
    assert_eq!(dir.voice_lock_seconds(), 4.0);
    assert!(!dir.is_speaking(0.0));
    assert_eq!(dir.active_speaker(0.0), None);

    // Non-NPC cues and non-finite timestamps are always rejected.
    assert!(!dir.try_begin(PlayAudioCue::UiClick, 0.0));
    assert!(!dir.try_begin(PlayAudioCue::SanctuaryMusic, 0.0));
    assert!(!dir.try_begin(PlayAudioCue::NpcVoiceMarcus, f64::NAN));
    assert!(!dir.try_begin(PlayAudioCue::NpcVoiceMarcus, f64::INFINITY));
    assert!(!dir.try_begin(PlayAudioCue::NpcVoiceMarcus, f64::NEG_INFINITY));

    // Marcus starts speaking at t = 0.0 (locked until 4.0, cooldown until 12.0).
    assert!(dir.try_begin(PlayAudioCue::NpcVoiceMarcus, 0.0));
    assert!(dir.is_speaking(0.0));
    assert!(dir.is_speaking(3.99));
    assert_eq!(dir.active_speaker(2.0), Some(PlayAudioCue::NpcVoiceMarcus));
    assert!(!dir.is_speaking(4.0));
    assert_eq!(dir.active_speaker(4.0), None);

    // Single-voice non-overlapping guard blocks Moxxi and Scooter while Marcus is speaking.
    assert!(!dir.try_begin(PlayAudioCue::NpcVoiceMoxxi, 1.5));
    assert!(!dir.try_begin(PlayAudioCue::NpcVoiceScooter, 3.9));
    assert!(!dir.try_begin(PlayAudioCue::NpcVoiceMarcus, 2.0));

    // Once Marcus's 4.0 s voice window ends, Moxxi can speak at t = 4.0 (locked until 8.0).
    assert!(dir.try_begin(PlayAudioCue::NpcVoiceMoxxi, 4.0));
    assert_eq!(dir.active_speaker(5.0), Some(PlayAudioCue::NpcVoiceMoxxi));
    assert!(!dir.try_begin(PlayAudioCue::NpcVoiceClaptrap, 7.5));

    // At t = 9.0 nobody is speaking, so Roland succeeds, while Marcus is still on his 12.0 s cooldown.
    assert!(!dir.is_speaking(9.0));
    assert!((dir.remaining_cooldown_s(PlayAudioCue::NpcVoiceMarcus, 9.0) - 3.0).abs() < 1e-9);
    assert!(!dir.try_begin(PlayAudioCue::NpcVoiceMarcus, 9.0));
    assert!(dir.try_begin_with_duration(PlayAudioCue::NpcVoiceRoland, 9.0, 2.5));
    assert!(dir.is_speaking(11.0));
    assert!(!dir.is_speaking(11.5));

    // At t = 12.0 both Roland's 2.5 s lock and Marcus's 12.0 s cooldown have elapsed -> Marcus allowed again!
    assert_eq!(dir.remaining_cooldown_s(PlayAudioCue::NpcVoiceMarcus, 12.0), 0.0);
    assert!(dir.try_begin(PlayAudioCue::NpcVoiceMarcus, 12.0));

    // Reset clears both active lock and per-NPC cooldowns.
    dir.reset();
    assert!(!dir.is_speaking(12.5));
    assert_eq!(dir.remaining_cooldown_s(PlayAudioCue::NpcVoiceMarcus, 12.5), 0.0);
    assert!(dir.try_begin(PlayAudioCue::NpcVoiceLilith, 12.5));

    // Sanitized constructor guards.
    let nan_dir = NpcVoiceDirector::with_timings(f64::NAN, f64::INFINITY);
    assert_eq!(nan_dir.cooldown_seconds(), DEFAULT_NPC_VOICE_COOLDOWN_SECONDS);
    assert_eq!(nan_dir.voice_lock_seconds(), DEFAULT_NPC_VOICE_DURATION_SECONDS);
    let neg_dir = NpcVoiceDirector::with_timings(-3.0, -2.0);
    assert_eq!(neg_dir.cooldown_seconds(), 0.0);
    assert_eq!(neg_dir.voice_lock_seconds(), 0.0);

    // Extreme-finite overflow guards: never permanently lock with +inf or return +inf cooldown.
    let mut extreme = NpcVoiceDirector::with_timings(10.0, 4.0);
    assert!(!extreme.try_begin_with_duration(PlayAudioCue::NpcVoiceMarcus, f64::MAX, f64::MAX));
    assert!(!extreme.is_speaking(0.0));
    assert!(extreme.try_begin(PlayAudioCue::NpcVoiceMarcus, 10.0));
    assert!(extreme.remaining_cooldown_s(PlayAudioCue::NpcVoiceMarcus, -f64::MAX).is_finite());
}

#[test]
fn play_audio_bridge_zone_music_and_npc_voice_work_with_synthetic_pck_and_degrade_without_store() {
    use crate::audio::cues::{PlayAudioBridge, PlayAudioCue, ZoneMusicTrack};
    use crate::sim::{Snapshot, ViewPose};
    use ow_core::units::Rotator;

    // 1. Deterministic headless behavior when NO audio device or Wwise store is attached.
    let mut no_store = PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P");
    assert_eq!(no_store.active_zone_music(), ZoneMusicTrack::None);
    no_store.set_zone_music(ZoneMusicTrack::Sanctuary);
    assert_eq!(no_store.active_zone_music(), ZoneMusicTrack::Sanctuary);
    no_store.update_zone_music(1.5);
    assert_eq!(no_store.zone_music_controller().crossfade_gain(), 1.0);
    no_store.set_zone_music(ZoneMusicTrack::Combat);
    no_store.update_zone_music(3.0);
    assert_eq!(no_store.active_zone_music(), ZoneMusicTrack::Combat);
    no_store.set_zone_music(ZoneMusicTrack::None);
    no_store.update_zone_music(2.0);
    assert_eq!(no_store.active_zone_music(), ZoneMusicTrack::None);
    assert!(!no_store.try_play_npc_voice(PlayAudioCue::NpcVoiceMarcus, 0.0, None));
    assert!(!no_store.try_play_npc_voice(PlayAudioCue::NpcVoiceMoxxi, 5.0, Some([100.0, 50.0, 100.0])));
    assert_eq!(no_store.stats().total_triggered, 0);
    assert_eq!(no_store.engine().active_voice_count(), 0);

    // 2. Full synthetic Audio_Banks.pck round-trip: zone music crossfade, zero duplicate restart,
    //    NPC voice director gating + spatial panning, and scope zoom SFX.
    let dir = std::env::temp_dir().join(format!("ow-host-audio-wf3-synth-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let entries: &[(&str, &[i16])] = &[
        ("Play_Mus_MainMenu_100", &[12_000, 12_000, -12_000, -12_000]),
        ("Play_Music_Act1_Sanctuary", &[16_000, 16_000, -16_000, -16_000]),
        ("Play_Mus_Slaughter_Bandit_126", &[20_000, 20_000, -20_000, -20_000]),
        ("Play_VOCT_Marcus_Quest_New", &[24_000, 24_000]),
        ("Play_VOCT_Moxxi_Quest_New", &[20_000, 20_000]),
        ("Play_Wep_Scope_Zoom_In", &[18_000, -18_000]),
        ("Play_Wep_Scope_Zoom_Out", &[14_000, -14_000]),
    ];

    let bank_id = ow_assets::wwise::fnv1_32("Synth_WF3_Bank");
    let chunk = |tag: &[u8; 4], payload: &[u8]| {
        let mut c = Vec::with_capacity(8 + payload.len());
        c.extend_from_slice(tag);
        c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        c.extend_from_slice(payload);
        c
    };
    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());

    let mut didx = Vec::new();
    let mut data = Vec::new();
    let mut hirc_bodies = Vec::new();
    let mut hirc_count = 0u32;
    for (idx, &(ev_name, pcm)) in entries.iter().enumerate() {
        let source_id = 3_000u32 + idx as u32;
        let sound_id = 30_000u32 + idx as u32;
        let action_id = 40_000u32 + idx as u32;
        let wav = build_pcm16_wav(48_000, 1, pcm);
        let offset = data.len() as u32;
        data.extend_from_slice(&wav);
        didx.extend_from_slice(&source_id.to_le_bytes());
        didx.extend_from_slice(&offset.to_le_bytes());
        didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());

        hirc_bodies.push(ow_assets::wwise::HIRC_SOUND);
        hirc_bodies.extend_from_slice(&16u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&0u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&source_id.to_le_bytes());

        hirc_bodies.push(ow_assets::wwise::HIRC_ACTION);
        hirc_bodies.extend_from_slice(&17u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&ow_assets::wwise::HIRC_ACTION_PLAY.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&[0, 0, 4]);
        hirc_bodies.extend_from_slice(&bank_id.to_le_bytes());

        hirc_bodies.push(ow_assets::wwise::HIRC_EVENT);
        hirc_bodies.extend_from_slice(&12u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&ow_assets::wwise::fnv1_32(ev_name).to_le_bytes());
        hirc_bodies.extend_from_slice(&1u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
        hirc_count += 3;
    }
    let mut hirc = Vec::with_capacity(4 + hirc_bodies.len());
    hirc.extend_from_slice(&hirc_count.to_le_bytes());
    hirc.extend_from_slice(&hirc_bodies);

    let mut bnk = Vec::new();
    bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
    bnk.extend_from_slice(&chunk(b"DIDX", &didx));
    bnk.extend_from_slice(&chunk(b"DATA", &data));
    bnk.extend_from_slice(&chunk(b"HIRC", &hirc));

    let header_size = 20 + 4 + 24 + 4 + 4u32;
    let data_offset = 8 + header_size;
    let mut pck = Vec::new();
    pck.extend_from_slice(b"AKPK");
    pck.extend_from_slice(&header_size.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&24u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&bank_id.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&(bnk.len() as u32).to_le_bytes());
    pck.extend_from_slice(&data_offset.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&bnk);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let mut bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "TestMap");
    assert_eq!(bridge.active_zone_music(), ZoneMusicTrack::None);

    // Start Menumap music; repeated request does not restart or re-trigger.
    bridge.set_zone_music(ZoneMusicTrack::Menumap);
    assert_eq!(bridge.active_zone_music(), ZoneMusicTrack::Menumap);
    assert_eq!(bridge.stats().total_triggered, 1);
    bridge.set_zone_music(ZoneMusicTrack::Menumap);
    assert_eq!(bridge.stats().total_triggered, 1, "duplicate set_zone_music must not restart");

    // Ramp crossfade gain to 1.0 and verify non-silent stereo PCM output.
    bridge.update_zone_music(1.5);
    assert_eq!(bridge.stats().total_triggered, 1);
    let mut music_buf = [0.0f32; 8];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut music_buf);
    let peak = music_buf.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
    assert!(peak > 0.01 && peak <= 1.0, "expected audible zone music PCM, got peak={peak}");

    // Crossfade Menumap -> Sanctuary -> None.
    bridge.set_zone_music(ZoneMusicTrack::Sanctuary);
    bridge.update_zone_music(3.0);
    assert_eq!(bridge.active_zone_music(), ZoneMusicTrack::Sanctuary);
    assert_eq!(bridge.stats().total_triggered, 2);
    assert_eq!(
        bridge.resolved_event_name(PlayAudioCue::SanctuaryMusic),
        Some("Ak_Play_Music_Act1_Sanctuary")
    );
    bridge.set_zone_music(ZoneMusicTrack::None);
    bridge.update_zone_music(2.0);
    assert_eq!(bridge.active_zone_music(), ZoneMusicTrack::None);
    assert_eq!(bridge.engine().active_voice_count(), 0);

    // Seed listener pose at origin facing +X (right = +Y) via sync_snapshot.
    let mut snap = Snapshot::default();
    snap.view = Some(ViewPose { eye: [0.0, 0.0, 100.0], rotation: Rotator::default(), fly: false });
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 0);

    // Sanctuary NPC voice playback with overlap guard, per-NPC cooldown, and spatial panning.
    assert!(bridge.try_play_npc_voice(PlayAudioCue::NpcVoiceMarcus, 0.0, None));
    assert!(!bridge.try_play_npc_voice(PlayAudioCue::NpcVoiceMoxxi, 1.0, None));
    assert!(!bridge.try_play_npc_voice(PlayAudioCue::UiClick, 10.0, None));
    assert!(!bridge.try_play_npc_voice(PlayAudioCue::NpcVoiceMoxxi, f64::NAN, None));
    assert!(!bridge.try_play_npc_voice(PlayAudioCue::NpcVoiceMoxxi, 5.0, Some([f32::NAN, 0.0, 0.0])));

    // Drain Marcus's one-shot before checking Moxxi's right-panned spatial mix.
    let mut drain = [0.0f32; 4];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut drain);

    // Out-of-range spatial voice returns false without locking out Moxxi.
    assert!(!bridge.try_play_npc_voice(PlayAudioCue::NpcVoiceMoxxi, 5.0, Some([50_000.0, 0.0, 0.0])));

    // In-range right-side Moxxi plays and pans right.
    assert!(bridge.try_play_npc_voice(PlayAudioCue::NpcVoiceMoxxi, 5.0, Some([0.0, 200.0, 100.0])));
    let mut voice_buf = [0.0f32; 4];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut voice_buf);
    assert!(
        voice_buf[1] > voice_buf[0] * 3.0,
        "right-side NPC voice must pan right: L={} R={}",
        voice_buf[0],
        voice_buf[1]
    );

    // Marcus still on 12 s cooldown at t = 10.0, then admitted at t = 12.0.
    assert!(!bridge.try_play_npc_voice(PlayAudioCue::NpcVoiceMarcus, 10.0, None));
    assert!(bridge.try_play_npc_voice(PlayAudioCue::NpcVoiceMarcus, 12.0, None));

    // ScopeZoomIn / ScopeZoomOut trigger cleanly.
    assert!(bridge.trigger(PlayAudioCue::ScopeZoomIn));
    assert!(bridge.trigger(PlayAudioCue::ScopeZoomOut));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn glacial_map_selects_blizzard_ambience_glacial_music_and_angel_vo_candidates() {
    use super::cues::{PlayAudioCue, ZoneMusicTrack, cue_candidates, cue_switches};

    assert_eq!(ambient_cue_for_map("Glacial_P"), Some(PlayAudioCue::GlacialAmbience));
    assert_eq!(ambient_cue_for_map("glacial_intro_p"), Some(PlayAudioCue::GlacialAmbience));
    assert_eq!(ambient_cue_for_map("Sanctuary_P"), Some(PlayAudioCue::SanctuaryAmbience));
    assert_eq!(ZoneMusicTrack::Glacial.cue(), Some(PlayAudioCue::GlacialMusic));
    assert!(PlayAudioCue::GlacialMusic.is_zone_music());
    for &cue in PlayAudioCue::ALL {
        if cue.is_zone_music() {
            assert!(
                cue_switches(cue).is_empty(),
                "zone music cue {cue:?} must not pass FirstPerson switches"
            );
        }
    }
    assert!(cue_switches(PlayAudioCue::GlacialAmbience).is_empty());
    assert!(cue_candidates(PlayAudioCue::GlacialAmbience)
        .contains(&"Ak_Play_Amb_Map_Glacial_Wind_Blizzard"));
    assert!(cue_candidates(PlayAudioCue::GlacialMusic)
        .contains(&"Ak_Play_Music_Act1_Glacial"));
    assert!(speaker_vo_event_candidates("Angel")
        .contains(&"Ak_Play_VO_Ep2_Pt1_01_echo_Angel"));
}

/// Helper building a synthetic `Audio_Banks.pck` with flat Play -> Sound entries.
fn build_p3_synth_pck(entries: &[(&str, &[i16])]) -> Vec<u8> {
    let bank_id = ow_assets::wwise::fnv1_32("Synth_P3_Audio_Bank");
    let chunk = |tag: &[u8; 4], payload: &[u8]| {
        let mut c = Vec::with_capacity(8 + payload.len());
        c.extend_from_slice(tag);
        c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        c.extend_from_slice(payload);
        c
    };
    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());

    let mut didx = Vec::new();
    let mut data = Vec::new();
    let mut hirc_bodies = Vec::new();
    let mut hirc_count = 0u32;
    for (idx, &(ev_name, pcm)) in entries.iter().enumerate() {
        let source_id = 5_000u32 + idx as u32;
        let sound_id = 50_000u32 + idx as u32;
        let action_id = 60_000u32 + idx as u32;
        let wav = build_pcm16_wav(48_000, 1, pcm);
        let offset = data.len() as u32;
        data.extend_from_slice(&wav);
        didx.extend_from_slice(&source_id.to_le_bytes());
        didx.extend_from_slice(&offset.to_le_bytes());
        didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());

        hirc_bodies.push(ow_assets::wwise::HIRC_SOUND);
        hirc_bodies.extend_from_slice(&16u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&0u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&source_id.to_le_bytes());

        hirc_bodies.push(ow_assets::wwise::HIRC_ACTION);
        hirc_bodies.extend_from_slice(&17u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&ow_assets::wwise::HIRC_ACTION_PLAY.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&[0, 0, 4]);
        hirc_bodies.extend_from_slice(&bank_id.to_le_bytes());

        hirc_bodies.push(ow_assets::wwise::HIRC_EVENT);
        hirc_bodies.extend_from_slice(&12u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&ow_assets::wwise::fnv1_32(ev_name).to_le_bytes());
        hirc_bodies.extend_from_slice(&1u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
        hirc_count += 3;
    }
    let mut hirc = Vec::with_capacity(4 + hirc_bodies.len());
    hirc.extend_from_slice(&hirc_count.to_le_bytes());
    hirc.extend_from_slice(&hirc_bodies);

    let mut bnk = Vec::new();
    bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
    bnk.extend_from_slice(&chunk(b"DIDX", &didx));
    bnk.extend_from_slice(&chunk(b"DATA", &data));
    bnk.extend_from_slice(&chunk(b"HIRC", &hirc));

    let header_size = 20 + 4 + 24 + 4 + 4u32;
    let data_offset = 8 + header_size;
    let mut pck = Vec::new();
    pck.extend_from_slice(b"AKPK");
    pck.extend_from_slice(&header_size.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&24u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&bank_id.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&(bnk.len() as u32).to_le_bytes());
    pck.extend_from_slice(&data_offset.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&bnk);
    pck
}

/// Helper building a synthetic `Audio_Banks.pck` with a `Ground_Textures` `SwitchCntr` routing
/// `PM_Snow` (+0.5 PCM) vs `PM_Concrete` (-0.5 PCM) for `Play_Fs_Jump` and `Play_Fs_Land`.
fn build_p3_surface_switch_pck() -> Vec<u8> {
    use ow_assets::wwise::{
        HIRC_ACTION, HIRC_ACTION_PLAY, HIRC_EVENT, HIRC_SOUND, HIRC_SWITCH_CNTR, SWITCH_GROUP_GROUND_TEXTURES,
        SWITCH_PM_CONCRETE, SWITCH_PM_SNOW, fnv1_32,
    };

    let bank_id = fnv1_32("Synth_P3_Surface_Switch_Bank");
    let wav_snow = build_pcm16_wav(48_000, 1, &[16_384, 16_384]); // +0.5
    let wav_concrete = build_pcm16_wav(48_000, 1, &[-16_384, -16_384]); // -0.5

    let mut data = Vec::new();
    let mut didx = Vec::new();
    for (sid, w) in [(201u32, &wav_snow), (202u32, &wav_concrete)] {
        let off = data.len() as u32;
        data.extend_from_slice(w);
        didx.extend_from_slice(&sid.to_le_bytes());
        didx.extend_from_slice(&off.to_le_bytes());
        didx.extend_from_slice(&(w.len() as u32).to_le_bytes());
    }

    let mut sw_body = Vec::new();
    sw_body.extend_from_slice(&50u32.to_le_bytes());
    sw_body.extend_from_slice(&[0, 0]);
    sw_body.extend_from_slice(&0u32.to_le_bytes());
    sw_body.extend_from_slice(&0u32.to_le_bytes());
    sw_body.extend_from_slice(&[0, 0]);
    sw_body.extend_from_slice(&[0, 0, 0]);
    sw_body.extend_from_slice(&[0; 9]);
    sw_body.extend_from_slice(&0u32.to_le_bytes());
    sw_body.extend_from_slice(&0u16.to_le_bytes());
    sw_body.extend_from_slice(&0u32.to_le_bytes());
    sw_body.extend_from_slice(&SWITCH_GROUP_GROUND_TEXTURES.to_le_bytes());
    sw_body.extend_from_slice(&SWITCH_PM_CONCRETE.to_le_bytes());
    sw_body.push(0);
    sw_body.extend_from_slice(&2u32.to_le_bytes());
    sw_body.extend_from_slice(&10u32.to_le_bytes());
    sw_body.extend_from_slice(&11u32.to_le_bytes());
    sw_body.extend_from_slice(&2u32.to_le_bytes());
    sw_body.extend_from_slice(&SWITCH_PM_SNOW.to_le_bytes());
    sw_body.extend_from_slice(&1u32.to_le_bytes());
    sw_body.extend_from_slice(&10u32.to_le_bytes());
    sw_body.extend_from_slice(&SWITCH_PM_CONCRETE.to_le_bytes());
    sw_body.extend_from_slice(&1u32.to_le_bytes());
    sw_body.extend_from_slice(&11u32.to_le_bytes());
    sw_body.extend_from_slice(&2u32.to_le_bytes());
    for cid in [10u32, 11u32] {
        sw_body.extend_from_slice(&cid.to_le_bytes());
        sw_body.extend_from_slice(&[0, 0]);
        sw_body.extend_from_slice(&1u32.to_le_bytes());
        sw_body.extend_from_slice(&0u32.to_le_bytes());
        sw_body.extend_from_slice(&0u32.to_le_bytes());
    }

    let mut hirc = Vec::new();
    hirc.extend_from_slice(&6u32.to_le_bytes());
    for (id, src) in [(10u32, 201u32), (11u32, 202u32)] {
        hirc.push(HIRC_SOUND);
        hirc.extend_from_slice(&16u32.to_le_bytes());
        hirc.extend_from_slice(&id.to_le_bytes());
        hirc.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        hirc.extend_from_slice(&0u32.to_le_bytes());
        hirc.extend_from_slice(&src.to_le_bytes());
    }
    hirc.push(HIRC_SWITCH_CNTR);
    hirc.extend_from_slice(&(sw_body.len() as u32).to_le_bytes());
    hirc.extend_from_slice(&sw_body);

    hirc.push(HIRC_ACTION);
    hirc.extend_from_slice(&17u32.to_le_bytes());
    hirc.extend_from_slice(&20u32.to_le_bytes());
    hirc.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
    hirc.extend_from_slice(&50u32.to_le_bytes());
    hirc.extend_from_slice(&[0, 0, 4]);
    hirc.extend_from_slice(&bank_id.to_le_bytes());

    for ev_name in ["Play_Fs_Jump", "Play_Fs_Land"] {
        hirc.push(HIRC_EVENT);
        hirc.extend_from_slice(&12u32.to_le_bytes());
        hirc.extend_from_slice(&fnv1_32(ev_name).to_le_bytes());
        hirc.extend_from_slice(&1u32.to_le_bytes());
        hirc.extend_from_slice(&20u32.to_le_bytes());
    }

    let chunk = |tag: &[u8; 4], payload: &[u8]| {
        let mut c = Vec::with_capacity(8 + payload.len());
        c.extend_from_slice(tag);
        c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        c.extend_from_slice(payload);
        c
    };
    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());
    let mut bnk = Vec::new();
    bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
    bnk.extend_from_slice(&chunk(b"DIDX", &didx));
    bnk.extend_from_slice(&chunk(b"DATA", &data));
    bnk.extend_from_slice(&chunk(b"HIRC", &hirc));

    let header_size = 20 + 4 + 24 + 4 + 4u32;
    let data_offset = 8 + header_size;
    let mut pck = Vec::new();
    pck.extend_from_slice(b"AKPK");
    pck.extend_from_slice(&header_size.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&24u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&bank_id.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&(bnk.len() as u32).to_le_bytes());
    pck.extend_from_slice(&data_offset.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&bnk);
    pck
}

#[test]
fn p3_audio_menumap_combat_music_candidates_and_phaselock_loop_lifecycle() {
    use crate::audio::cues::{PlayAudioBridge, PlayAudioCue, cue_candidates};
    use crate::sim::Snapshot;
    use crate::vfx::PhaselockOrb;

    // 1. MenumapMusic first candidate is bank-verified Ak_Play_Mus_MainMenu_100 (never dead Play_Music_FrontEnd).
    assert_eq!(cue_candidates(PlayAudioCue::MenumapMusic)[0], "Ak_Play_Mus_MainMenu_100");
    assert_eq!(cue_candidates(PlayAudioCue::CombatMusic)[0], "Ak_Play_Mus_Slaughter_Bandit_126");
    assert_eq!(cue_candidates(PlayAudioCue::PhaselockLoop), &["Ak_Play_FX_Player_Phaselock_Loop"]);

    // 2. Synthetic PhaselockLoop starts on lock-on and stops cleanly on release.
    let dir = std::env::temp_dir().join(format!("ow-host-p3-phaselock-loop-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let pck = build_p3_synth_pck(&[
        ("Play_FX_Player_Phaselock_Loop", &[16_000, 16_000, -16_000, -16_000]),
        ("Play_FX_Player_Phaselock_Collapse", &[24_000, -24_000]),
    ]);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let mut bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Glacial_P");
    assert!(!bridge.phaselock_loop_active());

    let orb = PhaselockOrb::new([100.0, 200.0, 300.0], 55.0, 5.0).unwrap();
    let mut locked = Snapshot::default();
    locked.phaselock_orb = Some(orb);
    bridge.sync_snapshot(&locked, 0.016);
    assert!(bridge.phaselock_loop_active(), "PhaselockLoop must activate on lock-on");
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_FX_Player_Phaselock_Loop"));
    assert_eq!(bridge.engine().mixer().lock().unwrap().loop_voice_count(), 1);

    // Release orb -> loop stops immediately and PhaselockEnd fires.
    let released = Snapshot::default();
    bridge.sync_snapshot(&released, 0.016);
    assert!(!bridge.phaselock_loop_active(), "PhaselockLoop must stop on release");
    assert_eq!(bridge.engine().mixer().lock().unwrap().loop_voice_count(), 0);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::PhaselockEnd]);
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_FX_Player_Phaselock_Collapse"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p3_audio_surface_aware_jump_land_switches_and_300_fall_threshold() {
    use crate::audio::cues::{
        FALL_MIN_SPEED_UU, PlayAudioBridge, PlayAudioCue, cue_switches_for_surface,
    };
    use crate::sim::{Snapshot, ViewPose};
    use ow_assets::wwise::{
        SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE, SWITCH_PM_DIRT, SWITCH_PM_METAL_SOLID, SWITCH_PM_SNOW,
    };
    use ow_core::units::Rotator;

    assert_eq!(FALL_MIN_SPEED_UU, 300.0);

    for (surface, expected_pm) in [
        (FootstepSurface::Snow, SWITCH_PM_SNOW),
        (FootstepSurface::Metal, SWITCH_PM_METAL_SOLID),
        (FootstepSurface::Dirt, SWITCH_PM_DIRT),
        (FootstepSurface::Concrete, SWITCH_PM_CONCRETE),
    ] {
        assert_eq!(cue_switches_for_surface(PlayAudioCue::Jump, surface), &[SWITCH_FIRST_PERSON, expected_pm]);
        assert_eq!(cue_switches_for_surface(PlayAudioCue::Land, surface), &[SWITCH_FIRST_PERSON, expected_pm]);
    }

    // Verify Glacial_P bridge actually selects the PM_Snow SwitchCntr branch (+0.5 PCM) instead of PM_Concrete (-0.5)
    // for BOTH Jump and Land!
    let dir = std::env::temp_dir().join(format!("ow-host-p3-snow-jump-land-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Audio_Banks.pck"), build_p3_surface_switch_pck()).unwrap();

    let mut snow_bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Glacial_P");
    assert_eq!(snow_bridge.footstep_surface(), FootstepSurface::Snow);
    assert_eq!(snow_bridge.switches_for_cue(PlayAudioCue::Jump), &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW]);
    assert_eq!(snow_bridge.switches_for_cue(PlayAudioCue::Land), &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW]);
    assert!(snow_bridge.stats().prewarmed_clips > 0, "Jump/Land on Snow should prewarm");

    assert!(snow_bridge.trigger(PlayAudioCue::Jump));
    let mut jump_buf = [0.0f32; 4];
    snow_bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut jump_buf);
    assert!(jump_buf[0] > 0.05, "Glacial_P Jump must play +PM_Snow branch, got {}", jump_buf[0]);

    assert!(snow_bridge.trigger(PlayAudioCue::Land));
    let mut land_buf = [0.0f32; 4];
    snow_bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut land_buf);
    assert!(land_buf[0] > 0.05, "Glacial_P Land must play +PM_Snow branch, got {}", land_buf[0]);

    // Verify non-jump fall below 300 uu/s (-200 uu/s) does NOT trigger Land, while >= 300 uu/s (-360 uu/s) DOES.
    let mut snap = Snapshot::default();
    snap.view = Some(ViewPose { eye: [0.0, 0.0, 200.0], rotation: Rotator::default(), fly: false });
    assert_eq!(snow_bridge.sync_snapshot(&snap, 0.05), 0);

    // Drop at -200 uu/s (-10 uu in 0.05 s) then touchdown -> silent (below 300 uu/s LandedMinVel).
    snap.view = Some(ViewPose { eye: [0.0, 0.0, 190.0], rotation: Rotator::default(), fly: false });
    assert_eq!(snow_bridge.sync_snapshot(&snap, 0.05), 0);
    snap.view = Some(ViewPose { eye: [0.0, 0.0, 190.0], rotation: Rotator::default(), fly: false });
    assert_eq!(snow_bridge.sync_snapshot(&snap, 0.05), 0);

    // Drop at -360 uu/s (-18 uu in 0.05 s) then touchdown -> triggers Land once!
    snap.view = Some(ViewPose { eye: [0.0, 0.0, 172.0], rotation: Rotator::default(), fly: false });
    assert_eq!(snow_bridge.sync_snapshot(&snap, 0.05), 0);
    snap.view = Some(ViewPose { eye: [0.0, 0.0, 172.0], rotation: Rotator::default(), fly: false });
    assert_eq!(snow_bridge.sync_snapshot(&snap, 0.05), 1);
    assert_eq!(snow_bridge.last_frame_cues(), &[PlayAudioCue::Land]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p3_audio_sprint_footsteps_emit_fs_run_at_faster_bobtime_cadence() {
    use crate::audio::cues::{
        FOOTSTEP_MIN_HORIZ_SPEED_UU, PlayAudioBridge, PlayAudioCue, SPRINT_FOOTSTEP_EVENT,
    };
    use crate::sim::{Snapshot, ViewPose};
    use ow_core::units::Rotator;

    assert_eq!(FOOTSTEP_MIN_HORIZ_SPEED_UU, 10.0);

    let dir = std::env::temp_dir().join(format!("ow-host-p3-sprint-fs-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let pck = build_p3_synth_pck(&[
        ("Play_Fs_Walk", &[8_192, 8_192]),
        ("Play_Fs_Run", &[24_576, 24_576]),
    ]);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    // 1. Run (non-sprinting) at 440 uu/s over 2.0 s -> Ak_Play_Fs_Walk (~0.349 s cadence -> 5 or 6 steps).
    let mut walk_bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Glacial_P");
    assert!(walk_bridge.stats().prewarmed_clips >= 2, "Glacial_P should prewarm snow walk and sprint footsteps");
    let mut snap = Snapshot::default();
    snap.view = Some(ViewPose { eye: [0.0, 0.0, 100.0], rotation: Rotator::default(), fly: false });
    walk_bridge.sync_snapshot(&snap, 0.02);

    let mut walk_steps = 0usize;
    let mut x = 0.0f32;
    for _ in 0..100 {
        x += 440.0 * 0.02;
        snap.player_sprinting = false;
        snap.view = Some(ViewPose { eye: [x, 0.0, 100.0], rotation: Rotator::default(), fly: false });
        walk_bridge.sync_snapshot(&snap, 0.02);
        if !walk_bridge.last_frame_cues().is_empty() {
            assert_eq!(walk_bridge.last_frame_cues(), &[PlayAudioCue::FootstepSnow]);
            assert_eq!(walk_bridge.last_triggered_event(), Some("Ak_Play_Fs_Walk"));
            walk_steps += 1;
        }
    }

    // 2. Sprint at 600 uu/s (player_sprinting = true) over 2.0 s -> Ak_Play_Fs_Run at faster cadence (~0.278 s).
    let mut sprint_bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Glacial_P");
    let mut ssnap = Snapshot::default();
    ssnap.view = Some(ViewPose { eye: [0.0, 0.0, 100.0], rotation: Rotator::default(), fly: false });
    sprint_bridge.sync_snapshot(&ssnap, 0.02);

    let mut sprint_steps = 0usize;
    let mut sx = 0.0f32;
    for _ in 0..100 {
        sx += 600.0 * 0.02;
        ssnap.player_sprinting = true;
        ssnap.view = Some(ViewPose { eye: [sx, 0.0, 100.0], rotation: Rotator::default(), fly: false });
        sprint_bridge.sync_snapshot(&ssnap, 0.02);
        if !sprint_bridge.last_frame_cues().is_empty() {
            assert_eq!(sprint_bridge.last_frame_cues(), &[PlayAudioCue::FootstepSnow]);
            assert_eq!(sprint_bridge.last_triggered_event(), Some(SPRINT_FOOTSTEP_EVENT));
            sprint_steps += 1;
        }
    }

    assert!(
        sprint_steps > walk_steps && (5..=6).contains(&walk_steps) && (7..=8).contains(&sprint_steps),
        "expected sprint ({sprint_steps}) strictly faster than walk ({walk_steps}) over 2.0 s"
    );

    // 3. Below 10 uu/s produces zero footsteps.
    let mut slow_bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Glacial_P");
    let mut slow_snap = Snapshot::default();
    slow_snap.view = Some(ViewPose { eye: [0.0, 0.0, 100.0], rotation: Rotator::default(), fly: false });
    slow_bridge.sync_snapshot(&slow_snap, 0.05);
    let mut cx = 0.0f32;
    for _ in 0..40 {
        cx += 5.0 * 0.05; // 5 uu/s < 10 uu/s
        slow_snap.view = Some(ViewPose { eye: [cx, 0.0, 100.0], rotation: Rotator::default(), fly: false });
        assert_eq!(slow_bridge.sync_snapshot(&slow_snap, 0.05), 0);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p3_audio_reload_notify_scheduling_emits_clip_out_then_clip_in_and_cancels_on_abort() {
    use crate::anim::arms::ArmsAction;
    use crate::audio::cues::{
        PlayAudioBridge, RELOAD_NOTIFY_BASE_DURATION_SEC, RELOAD_NOTIFY_CLIP_IN_SEC,
        RELOAD_NOTIFY_CLIP_OUT_SEC, RELOAD_NOTIFY_FAST_BASE_DURATION_SEC,
        RELOAD_NOTIFY_FAST_CLIP_IN_SEC, RELOAD_NOTIFY_FAST_CLIP_OUT_SEC, ReloadNotifyKind,
        ReloadNotifyScheduler, WeaponAudioProfile, WeaponManufacturerAudio,
    };
    use crate::loadout::WeaponFamily;
    use crate::sim::{LoadoutHudView, PhaselockHudState, Snapshot};

    // 1. Scheduler timing & fast-mode scaling + NaN safety.
    let profile = WeaponAudioProfile {
        family: WeaponFamily::Pistol,
        manufacturer: WeaponManufacturerAudio::Maliwan,
        is_etech: false,
    };
    let mut sched = ReloadNotifyScheduler::new();
    sched.start(profile, RELOAD_NOTIFY_BASE_DURATION_SEC);
    assert!((sched.clip_out_time() - RELOAD_NOTIFY_CLIP_OUT_SEC).abs() < 1e-5);
    assert!((sched.clip_in_time() - RELOAD_NOTIFY_CLIP_IN_SEC).abs() < 1e-5);
    assert!(sched.advance(f32::NAN).is_empty());
    assert!(sched.advance(-0.5).is_empty());
    assert!(sched.advance(0.30).is_empty());
    assert_eq!(sched.advance(0.10), vec![ReloadNotifyKind::ClipOut]);
    assert!(sched.advance(0.80).is_empty());
    assert_eq!(sched.advance(0.20), vec![ReloadNotifyKind::ClipIn]);
    assert!(!sched.is_active());

    // Fast reload profile (0.209 s / 0.677 s).
    sched.start(profile, RELOAD_NOTIFY_FAST_BASE_DURATION_SEC);
    assert!((sched.clip_out_time() - RELOAD_NOTIFY_FAST_CLIP_OUT_SEC).abs() < 1e-5);
    assert!((sched.clip_in_time() - RELOAD_NOTIFY_FAST_CLIP_IN_SEC).abs() < 1e-5);
    assert!(sched.advance(0.20).is_empty());
    assert_eq!(sched.advance(0.05), vec![ReloadNotifyKind::ClipOut]);
    sched.cancel();
    assert!(!sched.is_active());
    assert!(sched.advance(1.0).is_empty(), "cancelled scheduler must not emit ClipIn");

    // 2. Full PlayAudioBridge sync_snapshot round-trip on synthetic bank with Clip_Out + Clip_In.
    let dir = std::env::temp_dir().join(format!("ow-host-p3-reload-notify-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let pck = build_p3_synth_pck(&[
        ("Play_Wep_Pistol_Maliwan_Clip_Out", &[14_000, -14_000]),
        ("Play_Wep_Pistol_Maliwan_Clip_In", &[22_000, -22_000]),
    ]);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let hud = LoadoutHudView {
        slot_index: 0,
        slot_count: 4,
        title: "Test Maliwan Pistol".to_string(),
        manufacturer: "Maliwan".to_string(),
        weapon_type: "Pistol".to_string(),
        weapon_family: WeaponFamily::Pistol,
        rarity_name: "Common".to_string(),
        rarity_color: [0.9, 0.9, 0.9],
        ammo_in_clip: Some(0),
        ammo_clip_size: Some(12),
        ammo_reserve: Some(60),
        reloading: true,
        crosshair_bloom: 0.0,
        phaselock_label: "READY".to_string(),
        phaselock: PhaselockHudState::default(),
    };

    let mut bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Glacial_P");
    let mut reload_snap = Snapshot::default();
    reload_snap.loadout_hud = Some(hud.clone());
    reload_snap.arms_action = Some(ArmsAction::Reload);

    // Rising edge arms scheduler without prematurely firing Clip_Out/Clip_In.
    bridge.sync_snapshot(&reload_snap, 0.05);
    assert!(bridge.reload_scheduler().is_active());
    assert!(bridge.last_reload_notifies().is_empty());
    assert_eq!(bridge.stats().total_triggered, 0);

    // Advance past Clip_Out (0.371 s) -> emits ClipOut + triggers Maliwan Clip_Out.
    let mut emitted_order = Vec::new();
    let mut events_order = Vec::new();
    for _ in 0..35 {
        bridge.sync_snapshot(&reload_snap, 0.05);
        for &n in bridge.last_reload_notifies() {
            emitted_order.push(n);
            if let Some(ev) = bridge.last_triggered_event() {
                events_order.push(ev);
            }
        }
    }
    assert_eq!(emitted_order, vec![ReloadNotifyKind::ClipOut, ReloadNotifyKind::ClipIn]);
    assert_eq!(
        events_order,
        vec!["Ak_Play_Wep_Pistol_Maliwan_Clip_Out", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"]
    );

    // Start a second reload, let Clip_Out fire, then abort reload -> Clip_In must NEVER fire.
    let mut idle_snap = Snapshot::default();
    idle_snap.loadout_hud = Some(hud);
    idle_snap.arms_action = Some(ArmsAction::Idle);
    bridge.sync_snapshot(&idle_snap, 0.05);

    bridge.sync_snapshot(&reload_snap, 0.05);
    let mut saw_clip_out = false;
    for _ in 0..10 {
        bridge.sync_snapshot(&reload_snap, 0.05);
        if bridge.last_reload_notifies().contains(&ReloadNotifyKind::ClipOut) {
            saw_clip_out = true;
            break;
        }
    }
    assert!(saw_clip_out, "expected Clip_Out before abort");
    assert!(bridge.reload_scheduler().is_active());

    // Abort reload by returning to Idle -> cancels immediately; Clip_In never triggers.
    bridge.sync_snapshot(&idle_snap, 0.05);
    assert!(!bridge.reload_scheduler().is_active());
    let triggered_after_abort = bridge.stats().total_triggered;
    for _ in 0..30 {
        bridge.sync_snapshot(&idle_snap, 0.05);
        assert!(bridge.last_reload_notifies().is_empty());
    }
    assert_eq!(bridge.stats().total_triggered, triggered_after_abort);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "requires local Borderlands 2 installation"]
fn real_install_verifies_p3_audio_menumap_combat_snow_sprint_reload_and_phaselock_loop() {
    use crate::audio::cues::{
        PlayAudioBridge, PlayAudioCue, SPRINT_FOOTSTEP_EVENT, WeaponManufacturerAudio, cue_candidates,
        cue_switches_for_surface, weapon_reload_clip_in_candidates, weapon_reload_clip_out_candidates,
    };
    use crate::loadout::WeaponFamily;
    use ow_assets::wwise::{SWITCH_FIRST_PERSON, SWITCH_PM_SNOW, SWITCH_THIRD_PERSON};

    let cooked = real_bl2_cooked_dir();
    assert!(cooked.is_dir(), "BL2 CookedPCConsole not found at {}", cooked.display());

    let t_init = Instant::now();
    let mut bridge = PlayAudioBridge::new_headless(Some(&cooked), 48_000, "Glacial_P");
    let init_ms = t_init.elapsed().as_millis();
    assert!(bridge.stats().prewarmed_clips > 0, "Glacial_P bridge must prewarm cues");

    // Verify first snow step triggers from prewarmed cache in < 1 ms.
    let t_step = Instant::now();
    assert!(bridge.trigger(PlayAudioCue::FootstepSnow));
    let step_us = t_step.elapsed().as_micros();
    eprintln!("Glacial_P init={init_ms} ms, first prewarmed FootstepSnow={step_us} us");
    assert!(step_us < 1_000, "first prewarmed snow step took {step_us} us, expected < 1000 us");

    let store = bridge.engine().store().expect("WwiseAudioStore must be open");

    // 1. Verify MenumapMusic, CombatMusic, FootstepSnow, Jump (snow), Land (snow), Ak_Play_Fs_Run (snow), PhaselockLoop.
    let checks: &[(&str, &str, &[u32], Option<u32>)] = &[
        ("MenumapMusic[0]", cue_candidates(PlayAudioCue::MenumapMusic)[0], &[], None),
        ("MenumapMusic[1]", cue_candidates(PlayAudioCue::MenumapMusic)[1], &[], None),
        ("CombatMusic[0]", cue_candidates(PlayAudioCue::CombatMusic)[0], &[], None),
        ("CombatMusic[1]", cue_candidates(PlayAudioCue::CombatMusic)[1], &[], None),
        ("CombatMusic[2]", cue_candidates(PlayAudioCue::CombatMusic)[2], &[], None),
        ("CombatMusic[3]", cue_candidates(PlayAudioCue::CombatMusic)[3], &[], None),
        ("FootstepSnow", "Ak_Play_Fs_Walk", &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW], Some(SWITCH_PM_SNOW)),
        ("SprintSnow", SPRINT_FOOTSTEP_EVENT, &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW], Some(SWITCH_PM_SNOW)),
        (
            "JumpSnow",
            "Ak_Play_Fs_Jump",
            cue_switches_for_surface(PlayAudioCue::Jump, FootstepSurface::Snow),
            Some(SWITCH_PM_SNOW),
        ),
        (
            "LandSnow",
            "Ak_Play_Fs_Land",
            cue_switches_for_surface(PlayAudioCue::Land, FootstepSurface::Snow),
            Some(SWITCH_PM_SNOW),
        ),
        ("PhaselockLoop", cue_candidates(PlayAudioCue::PhaselockLoop)[0], &[SWITCH_FIRST_PERSON], None),
    ];

    for &(label, ev, switches, expected_sw) in checks {
        let trace = store
            .resolve_event_trace_with_switches(ev, switches)
            .unwrap_or_else(|| panic!("{label} ({ev}) failed to resolve in Audio_Banks.pck"));
        assert!(!trace.sources.is_empty(), "{label} ({ev}) resolved 0 sources");
        for ms in &trace.matched_switches {
            assert_ne!(ms.matched_switch, Some(SWITCH_THIRD_PERSON), "{label} ({ev}) hit ThirdPerson");
        }
        if let Some(req_sw) = expected_sw {
            assert!(
                trace.matched_switches.iter().any(|ms| ms.matched_switch == Some(req_sw)),
                "{label} ({ev}) did not match expected switch 0x{req_sw:08x}"
            );
        }
        let wem = store.read_wem(&trace.sources[0]).expect("read_wem");
        let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
        let peak = clip.peak_amplitude();
        assert!(clip.frame_count() > 0 && clip.samples.iter().all(|s| s.is_finite()));
        assert!(peak > 0.005 && peak <= 2.5, "unexpected peak {peak} for {label} ({ev})");
        eprintln!(
            "  P3-OK {:<16} | {:<38} | bank={:<26} | srcs={:>2} | {}Hz {}c | dur={} ms | peak={}",
            label,
            ev,
            trace.bank_name.as_deref().unwrap_or("-"),
            trace.sources.len(),
            clip.sample_rate,
            clip.channels,
            ow_core::fmt::fmt_f(clip.duration_seconds() * 1_000.0, 1),
            ow_core::fmt::fmt_f(f64::from(peak), 4),
        );
    }

    // 2. Verify all weapon_reload_clip_out_candidates & weapon_reload_clip_in_candidates resolve cleanly.
    let families = [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ];
    let mfgs = [
        WeaponManufacturerAudio::Maliwan,
        WeaponManufacturerAudio::Vladof,
        WeaponManufacturerAudio::Jakobs,
        WeaponManufacturerAudio::Hyperion,
        WeaponManufacturerAudio::Dahl,
        WeaponManufacturerAudio::Torgue,
        WeaponManufacturerAudio::Bandit,
        WeaponManufacturerAudio::Tediore,
        WeaponManufacturerAudio::Unknown,
    ];
    for fam in families {
        for mfg in mfgs {
            for &ev in weapon_reload_clip_out_candidates(fam, mfg)
                .iter()
                .chain(weapon_reload_clip_in_candidates(fam, mfg).iter())
            {
                let trace = store
                    .resolve_event_trace_with_switches(ev, &[SWITCH_FIRST_PERSON])
                    .unwrap_or_else(|| panic!("reload notify event {ev} ({fam:?}/{mfg:?}) failed to resolve"));
                assert!(!trace.sources.is_empty(), "{ev} resolved 0 sources");
            }
        }
    }
    eprintln!("P3-AUDIO REAL BL2 VERIFICATION: ALL CHECKS PASSED");
}

#[test]
fn wd6_compute_spatial_3d_equal_power_pan_distance_rolloff_and_nan_safety() {
    // 1. Equal-power pan law invariance across [-1.0, 1.0]: left^2 + right^2 == 1.0.
    for i in -10..=10 {
        let pan = (i as f32) * 0.1;
        let (l, r) = equal_power_pan_gains(pan);
        let power = l * l + r * r;
        assert!(
            (power - 1.0).abs() < 1e-5,
            "equal-power pan energy invariant violated at pan={pan:?}: L={l:?} R={r:?} L^2+R^2={power:?}"
        );
    }
    assert_eq!(equal_power_pan_gains(-1.0), (1.0, 0.0));
    assert_eq!(equal_power_pan_gains(1.0), (0.0, 1.0));
    let (cl, cr) = equal_power_pan_gains(0.0);
    assert!((cl - cr).abs() < 1e-6);
    assert_eq!(equal_power_pan_gains(f32::NAN), (cl, cr));

    let listener = SpatialAudioListener {
        eye: [0.0, 0.0, 100.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };

    // 2. Left vs Center vs Right vs Behind listener inside inner radius (full attenuation = 1.0).
    let front = compute_spatial_3d(&listener, [150.0, 0.0, 100.0], 250.0, 2_000.0, 0.8);
    assert!((front.attenuation - 1.0).abs() < 1e-6);
    assert!(front.pan.abs() < 1e-6);
    assert!((front.left_gain - front.right_gain).abs() < 1e-6);
    assert!(((front.left_gain * front.left_gain + front.right_gain * front.right_gain) - 0.64).abs() < 1e-5);

    let behind = compute_spatial_3d(&listener, [-150.0, 0.0, 100.0], 250.0, 2_000.0, 0.8);
    assert!((behind.attenuation - 1.0).abs() < 1e-6);
    assert!(behind.pan.abs() < 1e-6);
    assert!((behind.left_gain - behind.right_gain).abs() < 1e-6);

    let right = compute_spatial_3d(&listener, [0.0, 150.0, 100.0], 250.0, 2_000.0, 0.8);
    assert!((right.attenuation - 1.0).abs() < 1e-6);
    assert!((right.pan - 1.0).abs() < 1e-6);
    assert_eq!(right.left_gain, 0.0);
    assert!((right.right_gain - 0.8).abs() < 1e-5);

    let left = compute_spatial_3d(&listener, [0.0, -150.0, 100.0], 250.0, 2_000.0, 0.8);
    assert!((left.attenuation - 1.0).abs() < 1e-6);
    assert!((left.pan + 1.0).abs() < 1e-6);
    assert!((left.left_gain - 0.8).abs() < 1e-5);
    assert_eq!(left.right_gain, 0.0);

    // 45-degree front-right preserves exact equal-power acoustic energy.
    let diag = compute_spatial_3d(&listener, [100.0, 100.0, 100.0], 250.0, 2_000.0, 0.8);
    let expected_pan = (1.0 / ow_core::num::sqrt_f64(2.0)) as f32;
    assert!((diag.pan - expected_pan).abs() < 1e-4);
    assert!(diag.right_gain > diag.left_gain && diag.left_gain > 0.0);
    assert!(((diag.left_gain * diag.left_gain + diag.right_gain * diag.right_gain) - 0.64).abs() < 1e-5);

    // Coincident source -> full attenuation, centered pan.
    let zero = compute_spatial_3d(&listener, listener.eye, 250.0, 2_000.0, 0.8);
    assert!((zero.attenuation - 1.0).abs() < 1e-6);
    assert_eq!(zero.pan, 0.0);
    assert!((zero.left_gain - zero.right_gain).abs() < 1e-6);

    // 3. Distance rolloff monotonicity: near = full, strictly decreasing to 0.0 at/beyond max_dist_uu.
    let inner = compute_spatial_3d(&listener, [250.0, 0.0, 100.0], 250.0, 2_000.0, 1.0);
    assert!((inner.attenuation - 1.0).abs() < 1e-6);
    let mut prev_atten = inner.attenuation;
    for dist in [350.0, 550.0, 800.0, 1_100.0, 1_450.0, 1_800.0, 1_950.0] {
        let sample = compute_spatial_3d(&listener, [dist, 0.0, 100.0], 250.0, 2_000.0, 1.0);
        assert!(
            sample.attenuation < prev_atten && sample.attenuation > 0.0,
            "rolloff must decrease monotonically at dist={dist:?}: prev={prev_atten:?} cur={:?}",
            sample.attenuation
        );
        prev_atten = sample.attenuation;
    }
    let at_max = compute_spatial_3d(&listener, [2_000.0, 0.0, 100.0], 250.0, 2_000.0, 1.0);
    let beyond = compute_spatial_3d(&listener, [4_500.0, 300.0, 100.0], 250.0, 2_000.0, 1.0);
    assert_eq!(at_max, SpatialMixGains::SILENT);
    assert!(!at_max.is_audible());
    assert_eq!(beyond, SpatialMixGains::SILENT);
    assert!(!beyond.is_audible());

    // 4. NaN / Inf / degenerate-axis safety.
    let zero_right = SpatialAudioListener { right: [0.0, 0.0, 0.0], ..listener };
    let zr = compute_spatial_3d(&zero_right, [0.0, 150.0, 100.0], 250.0, 2_000.0, 0.8);
    assert_eq!(zr.pan, 0.0);
    assert!((zr.left_gain - zr.right_gain).abs() < 1e-6);

    let nan_listener = SpatialAudioListener { eye: [f64::NAN, 0.0, 0.0], ..listener };
    assert_eq!(compute_spatial_3d(&nan_listener, [50.0, 0.0, 0.0], 250.0, 2_000.0, 1.0), SpatialMixGains::SILENT);
    assert_eq!(compute_spatial_3d(&listener, [f64::INFINITY, 0.0, 0.0], 250.0, 2_000.0, 1.0), SpatialMixGains::SILENT);
    assert_eq!(compute_spatial_3d(&listener, [50.0, 0.0, 0.0], f32::NAN, 2_000.0, 1.0), SpatialMixGains::SILENT);
    assert_eq!(compute_spatial_3d(&listener, [50.0, 0.0, 0.0], 250.0, f32::INFINITY, 1.0), SpatialMixGains::SILENT);
    assert_eq!(compute_spatial_3d(&listener, [50.0, 0.0, 0.0], 250.0, 0.0, 1.0), SpatialMixGains::SILENT);
    assert_eq!(compute_spatial_3d(&listener, [50.0, 0.0, 0.0], 250.0, 2_000.0, f32::NAN), SpatialMixGains::SILENT);
    assert_eq!(compute_spatial_3d(&listener, [50.0, 0.0, 0.0], 250.0, 2_000.0, -0.5), SpatialMixGains::SILENT);
}

#[test]
fn wd6_audio_engine_set_listener_pose_and_play_cue_3d_sync_and_async() {
    let dir = std::env::temp_dir().join(format!("ow-host-wd6-spatial-3d-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    // Mono +0.5 PCM16 clip mapped to Play_Imp_Bullets (PlayAudioCue::EnemyHit primary candidate).
    let pck = build_p3_synth_pck(&[("Play_Imp_Bullets", &[16_384, 16_384, 16_384, 16_384])]);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    // 1. Synchronous headless engine: listener pose validation + left/right/center/behind/attenuation checks.
    let mut engine = AudioEngine::new_headless(Some(&dir), 48_000);
    engine.set_listener_pose([0.0, 0.0, 100.0], [2.0, 0.0, 0.0], [0.0, 3.0, 0.0]);
    assert_eq!(engine.listener_pose().forward, [1.0, 0.0, 0.0]);
    assert_eq!(engine.listener_pose().right, [0.0, 1.0, 0.0]);
    // NaN pose update must be ignored without corrupting the valid pose.
    engine.set_listener_pose([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    assert_eq!(engine.listener_pose().eye, [0.0, 0.0, 100.0]);

    // Hard right -> pure right channel output (L == 0, R == 0.5); 8 floats drains all 4 stereo frames.
    assert!(engine.play_cue_3d(cues::PlayAudioCue::EnemyHit, [0.0, 150.0, 100.0], 2_000.0, 1.0));
    let mut right_buf = [0.0f32; 8];
    engine.mixer().lock().unwrap().mix_into_stereo(&mut right_buf);
    assert!(right_buf[0].abs() < 1e-5 && (right_buf[1] - 0.5).abs() < 1e-3, "right 3D: L={:?} R={:?}", right_buf[0], right_buf[1]);
    assert_eq!(engine.active_voice_count(), 0);

    // Hard left -> pure left channel output (L == 0.5, R == 0).
    assert!(engine.play_cue_3d(cues::PlayAudioCue::EnemyHit, [0.0, -150.0, 100.0], 2_000.0, 1.0));
    let mut left_buf = [0.0f32; 8];
    engine.mixer().lock().unwrap().mix_into_stereo(&mut left_buf);
    assert!((left_buf[0] - 0.5).abs() < 1e-3 && left_buf[1].abs() < 1e-5, "left 3D: L={:?} R={:?}", left_buf[0], left_buf[1]);
    assert_eq!(engine.active_voice_count(), 0);

    // Directly behind -> equal center stereo (L == R > 0).
    assert!(engine.play_cue_3d(cues::PlayAudioCue::EnemyHit, [-150.0, 0.0, 100.0], 2_000.0, 1.0));
    let mut behind_buf = [0.0f32; 8];
    engine.mixer().lock().unwrap().mix_into_stereo(&mut behind_buf);
    assert!(
        (behind_buf[0] - behind_buf[1]).abs() < 1e-5 && behind_buf[0] > 0.3,
        "behind 3D must center-pan: L={:?} R={:?}",
        behind_buf[0],
        behind_buf[1]
    );
    assert_eq!(engine.active_voice_count(), 0);

    // Mid-distance source is strictly quieter than near source; beyond max_dist_uu returns false.
    assert!(engine.play_cue_3d(cues::PlayAudioCue::EnemyHit, [1_000.0, 0.0, 100.0], 2_000.0, 1.0));
    let mut mid_buf = [0.0f32; 8];
    engine.mixer().lock().unwrap().mix_into_stereo(&mut mid_buf);
    assert!(mid_buf[0] > 0.02 && mid_buf[0] < behind_buf[0]);
    assert_eq!(engine.active_voice_count(), 0);
    assert!(!engine.play_cue_3d(cues::PlayAudioCue::EnemyHit, [2_500.0, 0.0, 100.0], 2_000.0, 1.0));
    assert!(!engine.play_cue_3d(cues::PlayAudioCue::EnemyHit, [f32::NAN, 0.0, 100.0], 2_000.0, 1.0));

    // 2. Async decode compatibility: cache miss enqueues decode and plays with preserved 3D stereo gains on drain.
    let mut async_engine = AudioEngine::new_headless(Some(&dir), 48_000).with_async_decode(true);
    async_engine.set_listener_pose([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);

    // Out-of-range enemy must NOT enqueue any background decode job.
    assert!(!async_engine.play_cue_3d(cues::PlayAudioCue::EnemyHit, [5_000.0, 0.0, 0.0], 2_000.0, 1.0));
    assert_eq!(async_engine.pending_async_decode_count(), 0);

    // In-range enemy on the right enqueues async decode and plays right-panned once drained.
    assert!(async_engine.play_cue_3d(cues::PlayAudioCue::EnemyHit, [0.0, 150.0, 0.0], 2_000.0, 1.0));
    assert_eq!(async_engine.pending_async_decode_count(), 1);
    assert_eq!(async_engine.drain_async_decodes(), 1);
    let mut async_buf = [0.0f32; 8];
    async_engine.mixer().lock().unwrap().mix_into_stereo(&mut async_buf);
    assert!(
        async_buf[0].abs() < 1e-5 && (async_buf[1] - 0.5).abs() < 1e-3,
        "async 3D playback must preserve equal-power stereo gains: L={:?} R={:?}",
        async_buf[0],
        async_buf[1]
    );
    assert_eq!(async_engine.active_voice_count(), 0);

    // 3. PlayAudioBridge::set_listener_pose + play_cue_3d round-trip.
    let mut bridge = cues::PlayAudioBridge::new_headless(Some(&dir), 48_000, "Glacial_P");
    bridge.set_listener_pose([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    assert!(bridge.trigger_cue_3d(cues::PlayAudioCue::EnemyHit, [0.0, -150.0, 0.0], 2_000.0));
    let mut br_buf = [0.0f32; 8];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut br_buf);
    assert!(br_buf[0] > 0.1 && br_buf[1].abs() < 1e-5);
    assert_eq!(bridge.engine().active_voice_count(), 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wd6_dual_slot_music_crossfade_equal_power_and_volume_scaling() {
    // 1. Equal-power crossfade energy invariance across 0.0..=1.0: amb^2 + combat^2 == 1.0.
    for i in 0..=20 {
        let w = (i as f32) / 20.0;
        let (amb, com) = equal_power_crossfade_gains(w);
        let energy = amb * amb + com * com;
        assert!(
            (energy - 1.0).abs() < 1e-5,
            "equal-power invariant violated at w={w:?}: amb={amb:?} com={com:?} energy={energy:?}"
        );
    }
    assert_eq!(equal_power_crossfade_gains(0.0), (1.0, 0.0));
    assert_eq!(equal_power_crossfade_gains(1.0), (0.0, 1.0));
    assert_eq!(equal_power_crossfade_gains(f32::NAN), (1.0, 0.0));

    // 2. Headless without archives: 100% panic-free, deterministic 0.0 -> 1.0 -> 0.0 ramp over 2.0 s.
    let mut no_store = AudioEngine::new_headless(None, 48_000);
    assert!(!no_store.set_ambient_music_event("Ak_Play_Music_Act1_Sanctuary", 1.0));
    assert!(!no_store.set_combat_music_event("Ak_Play_Mus_Slaughter_Bandit_126", 1.0));
    assert_eq!(no_store.music_slot_gains(), (1.0, 0.0));
    assert_eq!(no_store.music_state().crossfade_sec(), DEFAULT_MUSIC_CROSSFADE_SEC);

    no_store.set_combat_music_active(true);
    let mut prev_blend = 0.0f32;
    for step in 1..=20 {
        let (amb, com) = no_store.tick_music_crossfade(0.1);
        let blend = no_store.music_state().combat_blend();
        assert!(blend > prev_blend || step == 20, "blend must increase monotonically at step {step}");
        prev_blend = blend;
        let energy = amb * amb + com * com;
        assert!(
            (energy - 1.0).abs() < 1e-5,
            "energy must stay ~1.0 at step {step}: amb={amb:?} com={com:?} energy={energy:?}"
        );
        if step == 10 {
            assert!((amb - com).abs() < 1e-4, "midpoint gains must match: amb={amb:?} com={com:?}");
        }
    }
    assert_eq!(no_store.music_slot_gains(), (0.0, 1.0));

    // Smooth return 1.0 -> 0.0 over 2.0 s.
    no_store.set_combat_music_active(false);
    for _ in 0..20 {
        let (amb, com) = no_store.tick_music_crossfade(0.1);
        assert!((amb * amb + com * com - 1.0).abs() < 1e-5);
    }
    assert_eq!(no_store.music_slot_gains(), (1.0, 0.0));

    // Partial target + NaN/negative dt safety.
    no_store.set_combat_music_target(0.5);
    no_store.set_combat_music_target(f32::NAN); // ignored
    assert!((no_store.music_state().combat_target() - 0.5).abs() < 1e-6);
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        let _ = no_store.tick_music_crossfade(bad_dt);
        assert!(no_store.music_state().combat_blend().is_finite());
    }
    let (mid_amb, mid_com) = no_store.tick_music_crossfade(1.0);
    assert!((no_store.music_state().combat_blend() - 0.5).abs() < 1e-5);
    assert!((mid_amb - mid_com).abs() < 1e-5);

    // 3. Synthetic .pck end-to-end mixer output + volume multiplier scaling + async decode compatibility.
    let dir = std::env::temp_dir().join(format!("ow-host-wd6-dual-music-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    // Ambient = constant +0.5, Combat = constant -0.5 -> equal-power midpoint cancels cleanly to 0.0!
    let pck = build_p3_synth_pck(&[
        ("Play_Music_Act1_Sanctuary", &[16_384, 16_384, 16_384, 16_384]),
        ("Play_Mus_Slaughter_Bandit_126", &[-16_384, -16_384, -16_384, -16_384]),
    ]);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let mut engine = AudioEngine::new_headless(Some(&dir), 48_000).with_async_decode(true);
    assert!(engine.set_ambient_music_event("Ak_Play_Music_Act1_Sanctuary", 1.0));
    assert!(engine.set_combat_music_event("Ak_Play_Mus_Slaughter_Bandit_126", 1.0));
    assert_eq!(engine.drain_async_decodes(), 2);
    assert_eq!(engine.mixer().lock().unwrap().loop_voice_count(), 2);

    // Re-assigning the same track must not duplicate or restart the slot.
    assert!(engine.set_ambient_music_event("Ak_Play_Music_Act1_Sanctuary", 1.0));
    assert_eq!(engine.mixer().lock().unwrap().loop_voice_count(), 2);

    // At blend = 0.0, music_volume = 1.0 -> pure ambient (+0.5).
    let mut buf = [0.0f32; 4];
    engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
    assert!((buf[0] - 0.5).abs() < 1e-3, "expected pure ambient +0.5, got {:?}", buf[0]);

    // Scale music_volume to 0.5 -> ambient halves to +0.25, and energy scales to 0.25.
    engine.set_music_volume(0.5);
    assert_eq!(engine.music_volume(), 0.5);
    let (v_amb, v_com) = engine.music_slot_gains();
    assert!((v_amb * v_amb + v_com * v_com - 0.25).abs() < 1e-5);
    engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
    assert!((buf[0] - 0.25).abs() < 1e-3, "expected 0.5x scaled ambient +0.25, got {:?}", buf[0]);

    // Restore music_volume = 1.0, crossfade halfway (1.0 s of 2.0 s) -> +0.5*sqrt(0.5) - 0.5*sqrt(0.5) == 0.0!
    engine.set_music_volume(1.0);
    engine.set_combat_music_active(true);
    let (h_amb, h_com) = engine.tick_music_crossfade(1.0);
    assert!((h_amb - h_com).abs() < 1e-5);
    engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
    assert!(
        buf[0].abs() < 1e-3,
        "midpoint equal-power mix of +0.5 and -0.5 must cancel near 0.0, got {:?}",
        buf[0]
    );

    // Finish crossfade to combat (another 1.0 s) -> pure combat (-0.5).
    let _ = engine.tick_music_crossfade(1.0);
    engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
    assert!((buf[0] + 0.5).abs() < 1e-3, "expected pure combat -0.5, got {:?}", buf[0]);

    // Muting music_volume (0.0 or NaN) silences output immediately.
    engine.set_music_volume(0.0);
    engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
    assert_eq!(buf[0], 0.0);
    engine.set_music_volume(f32::NAN);
    assert_eq!(engine.music_volume(), 0.0);

    engine.stop_dual_slot_music();
    assert_eq!(engine.mixer().lock().unwrap().loop_voice_count(), 0);

    let _ = fs::remove_dir_all(&dir);
}
