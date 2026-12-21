//! Synthetic and real-install E2E proof for Wave A1-2:
//! - Real cooked `WillowReplicatedAmbientSound` & `WwiseSoundVolume` extraction (`Glacial_Audio.upk`)
//! - Multi-layer Wwise `0x0403` Play action resolution (`Ak_Play_Map_Glacial_Wind_Blizzard_Start`, 2 layers)
//! - Case-insensitive `Audio/` & `Audio/Windows/` `.pck` discovery + explicit open-failure diagnostics
//! - `SoundVolumeManager` exterior blizzard <-> interior igloo crossfade & `SpatialAmbientLoopManager`
//!   randomized natural-interval one-shot scheduling (`Wind_Haunting`, `Ice_Crack`, `Ice_Creak`)
//! - Real cooked Cascade SubUV weather textures (`Snow_Flakes_Dif` 4x4, `Snow_Panner_Dif` 8x4,
//!   `Snow_FlakesScreen_Dif` 4x4, `Snow_Dissipate_Mask`) + `PSA_Velocity` + `Part_Snow_Screen` lens splats.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lane `A1-2` (`lane/a1-2-cooked-blizzard-soundscape-and-cascade-subuv`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ow_assets::sound_volumes::{
    MapSoundscapeExtraction, ReplicatedAmbientSoundPlacement, SoundVolumeOcclusion,
    WwiseSoundVolumeZone, extract_soundscape_from_package,
};
use ow_assets::wwise::{
    HIRC_ACTION, HIRC_ACTION_PLAY, HIRC_EVENT, HIRC_RAN_SEQ_CNTR, HIRC_SOUND, SWITCH_FIRST_PERSON,
    WwiseAudioStore, WwiseBank, fnv1_32,
};
use ow_host::ambient_vfx::{
    AmbientQuadShape, AmbientVfxState, COOKED_SNOW_DISSIPATE_MASK_PATH, COOKED_SNOW_FLAKES_TEX_PATH,
    COOKED_SNOW_PANNER_TEX_PATH, COOKED_SNOW_SCREEN_TEX_PATH, CookedGlacialWeatherTextures,
    CookedWeatherTexture, SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD, SCREEN_SPLAT_CENTER_KEEPOUT_NDC,
    load_cooked_glacial_weather_textures,
};
use ow_host::audio::cues::{PlayAudioCue, cue_default_gain};
use ow_host::audio::{
    AMBIENCE_DIALOG_DUCK_GAIN, AMBIENT_ONESHOT_GAP_MAX_SEC, AMBIENT_ONESHOT_GAP_MIN_SEC, AudioBus,
    AudioEngine, AudioMixer, DIALOG_DUCK_GAIN, PcmClip, SoundVolumeManager, SpatialAmbientLoopManager,
    SpatialAudioListener, is_ambient_oneshot_event,
};
use ow_host::frame::Mat4;
use ow_host::render::{DEPTH_FORMAT, SCENE_HDR_FORMAT};
use ow_host::vfx::{VfxRenderer, VfxState, build_screen_splat_vertices};
use ow_package::package::Package;

fn find_cooked_dir() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("OW_COOKED_DIR") {
        let p = PathBuf::from(env_path);
        if p.is_dir() {
            return Some(p);
        }
    }
    let candidates = [
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"E:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

fn build_synthetic_pcm_wem(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 4 + (8 + 16) + (8 + data_bytes);
    let mut out = Vec::with_capacity((riff_size + 8) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn build_synthetic_multi_layer_bank(event_name: &str, bank_id: u32, wem_a: &[u8], wem_b: &[u8]) -> Vec<u8> {
    let event_id = fnv1_32(event_name);
    let src_a: u32 = 1001;
    let src_b: u32 = 1002;
    let snd_a_id: u32 = 2001;
    let snd_b_id: u32 = 2002;
    let ranseq_a_id: u32 = 3001;
    let ranseq_b_id: u32 = 3002;
    let act_a_id: u32 = 4001;
    let act_b_id: u32 = 4002;

    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());

    let mut didx = Vec::new();
    didx.extend_from_slice(&src_a.to_le_bytes());
    didx.extend_from_slice(&0u32.to_le_bytes());
    didx.extend_from_slice(&(wem_a.len() as u32).to_le_bytes());
    didx.extend_from_slice(&src_b.to_le_bytes());
    didx.extend_from_slice(&(wem_a.len() as u32).to_le_bytes());
    didx.extend_from_slice(&(wem_b.len() as u32).to_le_bytes());

    let mut data = Vec::with_capacity(wem_a.len() + wem_b.len());
    data.extend_from_slice(wem_a);
    data.extend_from_slice(wem_b);

    let mut hirc = Vec::new();
    hirc.extend_from_slice(&7u32.to_le_bytes()); // 2 sounds + 2 ranseq + 2 actions + 1 event

    let push_hirc_obj = |buf: &mut Vec<u8>, kind: u8, body: &[u8]| {
        buf.push(kind);
        buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
        buf.extend_from_slice(body);
    };

    for (sid, src_id) in [(snd_a_id, src_a), (snd_b_id, src_b)] {
        let mut body = Vec::new();
        body.extend_from_slice(&sid.to_le_bytes());
        body.extend_from_slice(&0x0001_0001u32.to_le_bytes()); // plugin
        body.extend_from_slice(&0u32.to_le_bytes()); // stream_type = 0 (in-bank)
        body.extend_from_slice(&src_id.to_le_bytes());
        body.extend_from_slice(&src_id.to_le_bytes()); // file_id
        body.extend_from_slice(&0u32.to_le_bytes());
        push_hirc_obj(&mut hirc, HIRC_SOUND, &body);
    }

    for (cid, child_snd) in [(ranseq_a_id, snd_a_id), (ranseq_b_id, snd_b_id)] {
        let mut body = Vec::new();
        body.extend_from_slice(&cid.to_le_bytes());
        body.extend_from_slice(&1u32.to_le_bytes()); // count = 1
        body.extend_from_slice(&child_snd.to_le_bytes());
        push_hirc_obj(&mut hirc, HIRC_RAN_SEQ_CNTR, &body);
    }

    for (aid, target) in [(act_a_id, ranseq_a_id), (act_b_id, ranseq_b_id)] {
        let mut body = Vec::new();
        body.extend_from_slice(&aid.to_le_bytes());
        body.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
        body.extend_from_slice(&target.to_le_bytes());
        body.extend_from_slice(&[0u8; 3]);
        body.extend_from_slice(&bank_id.to_le_bytes());
        push_hirc_obj(&mut hirc, HIRC_ACTION, &body);
    }

    let mut ev_body = Vec::new();
    ev_body.extend_from_slice(&event_id.to_le_bytes());
    ev_body.extend_from_slice(&2u32.to_le_bytes());
    ev_body.extend_from_slice(&act_a_id.to_le_bytes());
    ev_body.extend_from_slice(&act_b_id.to_le_bytes());
    push_hirc_obj(&mut hirc, HIRC_EVENT, &ev_body);

    let mut bnk = Vec::new();
    push_chunk(&mut bnk, b"BKHD", &bkhd);
    push_chunk(&mut bnk, b"DIDX", &didx);
    push_chunk(&mut bnk, b"DATA", &data);
    push_chunk(&mut bnk, b"HIRC", &hirc);
    bnk
}

fn build_synthetic_pck(bank_id: u32, bank_bytes: &[u8]) -> Vec<u8> {
    let lang_table = 0u32.to_le_bytes(); // 0 languages
    let mut bank_table = Vec::new();
    bank_table.extend_from_slice(&1u32.to_le_bytes());
    let sound_table = 0u32.to_le_bytes();
    let ext_table = 0u32.to_le_bytes();

    let header_end: u32 = 28 + 4 + (4 + 20) + 4 + 4;
    let header_size = header_end - 8;

    bank_table.extend_from_slice(&bank_id.to_le_bytes());
    bank_table.extend_from_slice(&1u32.to_le_bytes()); // block_size = 1
    bank_table.extend_from_slice(&(bank_bytes.len() as u32).to_le_bytes());
    bank_table.extend_from_slice(&header_end.to_le_bytes()); // start_block = header_end
    bank_table.extend_from_slice(&0u32.to_le_bytes()); // lang_id = 0

    let mut out = Vec::new();
    out.extend_from_slice(b"AKPK");
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(lang_table.len() as u32).to_le_bytes());
    out.extend_from_slice(&(bank_table.len() as u32).to_le_bytes());
    out.extend_from_slice(&(sound_table.len() as u32).to_le_bytes());
    out.extend_from_slice(&(ext_table.len() as u32).to_le_bytes());
    out.extend_from_slice(&lang_table);
    out.extend_from_slice(&bank_table);
    out.extend_from_slice(&sound_table);
    out.extend_from_slice(&ext_table);
    assert_eq!(out.len() as u32, header_end);
    out.extend_from_slice(bank_bytes);
    out
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ow_a1_2_{tag}_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn make_synth_weather_textures() -> CookedGlacialWeatherTextures {
    let make_tex = |path: &str, w: u32, h: u32, cols: u32, rows: u32, fill: [u8; 4]| {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            rgba.extend_from_slice(&fill);
        }
        CookedWeatherTexture {
            path: path.to_string(),
            width: w,
            height: h,
            subuv_cols: cols,
            subuv_rows: rows,
            rgba,
        }
    };
    CookedGlacialWeatherTextures {
        snow_flakes: Some(make_tex(COOKED_SNOW_FLAKES_TEX_PATH, 32, 32, 4, 4, [230, 240, 255, 255])),
        snow_panner: Some(make_tex(COOKED_SNOW_PANNER_TEX_PATH, 64, 32, 8, 4, [210, 225, 245, 255])),
        snow_screen: Some(make_tex(COOKED_SNOW_SCREEN_TEX_PATH, 32, 32, 4, 4, [240, 248, 255, 255])),
        snow_dissipate_mask: Some(make_tex(COOKED_SNOW_DISSIPATE_MASK_PATH, 16, 16, 1, 1, [200, 200, 200, 255])),
    }
}

#[test]
fn multi_layer_play_actions_and_audio_windows_subfolder_discovery() {
    let wem_a = build_synthetic_pcm_wem(24_000, &[4000, -4000, 4000, -4000, 2000, -2000]);
    let wem_b = build_synthetic_pcm_wem(24_000, &[3000, 3000, -3000, -3000, 1500, -1500]);
    let bnk_bytes = build_synthetic_multi_layer_bank(
        "Play_Map_Glacial_Wind_Blizzard_Start",
        0xCAFE_BABE,
        &wem_a,
        &wem_b,
    );

    let bank = WwiseBank::parse(&bnk_bytes).expect("parse synthetic multi-layer bank");
    let layers = bank.collect_play_action_layers(
        fnv1_32("Play_Map_Glacial_Wind_Blizzard_Start"),
        &[SWITCH_FIRST_PERSON],
    );
    assert_eq!(layers.len(), 2, "must preserve BOTH simultaneous 0x0403 Play action layers");
    assert_eq!(layers[0][0].source_id, 1001);
    assert_eq!(layers[1][0].source_id, 1002);

    // Verify case-insensitive Audio/Windows/ fallback (Linux steamassets layout).
    let root = temp_test_dir("audio_windows_pck");
    let audio_win = root.join("audio").join("windows");
    std::fs::create_dir_all(&audio_win).expect("create audio/windows");
    let pck_bytes = build_synthetic_pck(0xCAFE_BABE, &bnk_bytes);
    std::fs::write(audio_win.join("audio_banks.pck"), &pck_bytes).expect("write synthetic pck");

    let store = WwiseAudioStore::open(&root).expect("WwiseAudioStore::open must probe Audio/Windows/");
    let resolved_layers = store.resolve_event_action_layers("Ak_Play_Map_Glacial_Wind_Blizzard_Start");
    assert_eq!(resolved_layers.len(), 2);

    let mut engine = AudioEngine::new_headless(Some(&root), 48_000);
    assert!(engine.store_open_error().is_none());
    let started = engine.play_looping_event_all_layers_panned_on_bus_with_switches(
        "replicated_amb:0",
        "Ak_Play_Map_Glacial_Wind_Blizzard_Start",
        &[SWITCH_FIRST_PERSON],
        0.42,
        0.0,
        AudioBus::Sfx,
    );
    assert_eq!(started, 2, "must start BOTH simultaneous layers in mixer");

    // Verify missing directory reports explicit diagnostic error instead of silent swallow.
    let empty_dir = temp_test_dir("missing_pck");
    let failed_engine = AudioEngine::new_headless(Some(&empty_dir), 48_000);
    assert!(
        failed_engine.store_open_error().is_some(),
        "missing .pck directory must record an explicit diagnostic open error"
    );

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&empty_dir);
}

#[test]
fn sound_volume_manager_crossfades_blizzard_to_interior_igloo_and_schedules_oneshots() {
    // 1. Verify GlacialAmbience gain raised to 0.42 and gentler ambience VO ducking (0.70 vs 0.55 music).
    assert!((cue_default_gain(PlayAudioCue::GlacialAmbience) - 0.42).abs() < 1e-5);
    assert!((AMBIENCE_DIALOG_DUCK_GAIN - 0.70).abs() < 1e-5);
    assert!((DIALOG_DUCK_GAIN - 0.55).abs() < 1e-5);

    let mut mixer = AudioMixer::new(1_000);
    let tone = Arc::new(PcmClip {
        sample_rate: 1_000,
        channels: 2,
        samples: vec![0.5; 2_000],
    });
    mixer.set_loop_on_bus("sound_vol:0", Arc::clone(&tone), 1.0, 0.0, AudioBus::Sfx);
    mixer.set_voice_over(1, Arc::clone(&tone), 0.0);
    let mut buf = vec![0.0f32; 400]; // 200 ms -> duck ramp settled
    mixer.mix_into_stereo(&mut buf);
    let tail_sample = buf[buf.len() - 2];
    assert!(
        (tail_sample - 0.5 * AMBIENCE_DIALOG_DUCK_GAIN).abs() < 0.05,
        "ambience loop must duck gently to 0.70 during VO, got sample {tail_sample}"
    );

    // 2. SoundVolumeManager smooth exterior -> interior igloo crossfade.
    let soundscape = MapSoundscapeExtraction {
        replicated_ambient_sounds: vec![ReplicatedAmbientSoundPlacement {
            level: "Glacial_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WillowReplicatedAmbientSound_2".into(),
            name: "WillowReplicatedAmbientSound_2".into(),
            location: [30_328.0, 23_674.0, 10_400.0],
            play_event: Some("Ak_Play_Map_Glacial_Wind_Blizzard_Start".into()),
            play_event_path: None,
            stop_event: None,
            enabled: true,
            max_attenuation_radius: Some(125_000.0),
            min_duration_sec: Some(1.04),
            max_duration_sec: Some(9.47),
        }],
        sound_volumes: vec![
            WwiseSoundVolumeZone {
                level: "Glacial_Audio".into(),
                actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_0".into(),
                name: "WwiseSoundVolume_0".into(),
                location: [23_344.0, 17_216.0, 8_768.0],
                midpoint_uu: [33_336.0, 15_920.0, 7_464.0],
                radius_uu: 60_144.0,
                bounds_min: None,
                bounds_max: None,
                convex_hulls: Vec::new(),
                ambient_sound_event: Some("Ak_Play_Amb_Wind_Soft_01".into()),
                ambient_sound_event_path: None,
                reverb_effect: Some("AkEffect_Exterior_Glacial_Tundra".into()),
                effect_sound_bank: None,
                auto_play: true,
                occluded_volumes: Vec::new(),
                suppressed_environments: Vec::new(),
            },
            WwiseSoundVolumeZone {
                level: "Glacial_Audio".into(),
                actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_1".into(),
                name: "WwiseSoundVolume_1".into(),
                location: [28_432.0, 18_672.0, 7_456.0],
                midpoint_uu: [28_944.0, 19_722.0, 7_902.0],
                radius_uu: 2_000.0,
                bounds_min: None,
                bounds_max: None,
                convex_hulls: Vec::new(),
                ambient_sound_event: Some("Ak_Play_Map_Glacial_Interior_Igloo".into()),
                ambient_sound_event_path: None,
                reverb_effect: Some("AkEffect_Interior_LG_Cave".into()),
                effect_sound_bank: None,
                auto_play: false,
                occluded_volumes: vec![SoundVolumeOcclusion {
                    sound_volume_path: None,
                    max_occlusion: 0.5,
                    fade_distance: 100.0,
                    fade_in: false,
                    external_fade: false,
                }],
                suppressed_environments: vec!["TheWorld.PersistentLevel.WwiseSoundVolume_0".into()],
            },
            WwiseSoundVolumeZone {
                level: "Glacial_Audio".into(),
                actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_2".into(),
                name: "WwiseSoundVolume_2".into(),
                location: [33_184.0, 23_408.0, 8_416.0],
                midpoint_uu: [38_332.0, 29_860.0, 8_080.0],
                radius_uu: 23_755.0,
                bounds_min: None,
                bounds_max: None,
                convex_hulls: Vec::new(),
                ambient_sound_event: Some("Ak_Play_Amb_Map_Glacial_Wind_Blizzard".into()),
                ambient_sound_event_path: None,
                reverb_effect: None,
                effect_sound_bank: None,
                auto_play: true,
                occluded_volumes: Vec::new(),
                suppressed_environments: Vec::new(),
            },
        ],
    };

    let mut engine = AudioEngine::new_headless(None, 48_000);
    let mut mgr = SoundVolumeManager::new();
    mgr.set_soundscape(soundscape);

    // Outdoors on the glacier: exterior blizzard & soft wind active, interior igloo silent.
    let exterior_listener = SpatialAudioListener {
        eye: [38_000.0, 29_000.0, 8_080.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    mgr.update(&exterior_listener, 1.0, &mut engine, 0.0);
    assert!(mgr.interior_blend() < 0.01);
    let ext_blizz_gain = mgr
        .active_replicated_gain("Ak_Play_Map_Glacial_Wind_Blizzard_Start")
        .expect("replicated blizzard active outdoors");
    let ext_soft_gain = mgr
        .active_volume_gain("Ak_Play_Amb_Wind_Soft_01")
        .expect("soft wind active outdoors");
    assert!(mgr.active_volume_gain("Ak_Play_Map_Glacial_Interior_Igloo").is_none());

    // Enter Claptrap's Place (WwiseSoundVolume_1): interior_blend rises smoothly over ~2.5 s.
    let interior_listener = SpatialAudioListener {
        eye: [28_944.0, 19_722.0, 7_902.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    let mut prev_blend = mgr.interior_blend();
    for _ in 0..25 {
        mgr.update(&interior_listener, 0.0, &mut engine, 0.1);
        assert!(mgr.interior_blend() >= prev_blend, "interior crossfade must rise monotonically");
        prev_blend = mgr.interior_blend();
    }
    assert!(mgr.interior_blend() > 0.90, "expected settled interior blend > 0.90");
    let int_igloo_gain = mgr
        .active_volume_gain("Ak_Play_Map_Glacial_Interior_Igloo")
        .expect("interior igloo loop must fade in inside WwiseSoundVolume_1");
    assert!(int_igloo_gain > 0.30);
    let muffled_blizz = mgr
        .active_replicated_gain("Ak_Play_Map_Glacial_Wind_Blizzard_Start")
        .unwrap_or(0.0);
    assert!(
        muffled_blizz < ext_blizz_gain * 0.35,
        "exterior blizzard must muffle indoors ({muffled_blizz} vs {ext_blizz_gain})"
    );
    let suppressed_soft = mgr
        .active_volume_gain("Ak_Play_Amb_Wind_Soft_01")
        .unwrap_or(0.0);
    assert!(
        suppressed_soft < ext_soft_gain * 0.15,
        "suppressed exterior volume WwiseSoundVolume_0 must fade down indoors"
    );

    // 3. SpatialAmbientLoopManager schedules RanSeqCntr ambient one-shots without loop buzzing.
    assert!(is_ambient_oneshot_event("Ak_Play_Amb_Wind_Haunting"));
    assert!(is_ambient_oneshot_event("Ak_Play_Amb_Obj_Ice_Crack"));
    assert!(is_ambient_oneshot_event("Ak_Play_Amb_Obj_Ice_Creak"));
    assert!(!is_ambient_oneshot_event("Ak_Play_Amb_Map_Glacial_Wind_Blizzard"));

    let mut spatial = SpatialAmbientLoopManager::new();
    spatial.push_emitter("Glacial_Audio", "IceCrack_0", [38_100.0, 29_000.0, 8_080.0], 4_000.0, "Ak_Play_Amb_Obj_Ice_Crack");
    spatial.push_emitter("Glacial_Audio", "IceCreak_0", [38_150.0, 29_000.0, 8_080.0], 4_000.0, "Ak_Play_Amb_Obj_Ice_Creak");
    spatial.push_emitter("Glacial_Audio", "WindHaunt_0", [38_200.0, 29_000.0, 8_080.0], 4_000.0, "Ak_Play_Amb_Wind_Haunting");

    for _ in 0..30 {
        spatial.update(&exterior_listener, &mut engine, 0.1);
    }
    assert_eq!(spatial.active_loop_emitter_count(), 0, "one-shots must never run as tight loops");
    assert_eq!(spatial.active_oneshot_emitter_count(), 3);
    assert!(spatial.oneshot_triggers_fired() >= 3, "each one-shot should fire once within 3 s");
    for idx in 0..3 {
        let interval = spatial.oneshot_last_interval_sec(idx).expect("scheduled interval");
        assert!(
            interval >= AMBIENT_ONESHOT_GAP_MIN_SEC && interval <= 30.0 + AMBIENT_ONESHOT_GAP_MAX_SEC,
            "interval {interval} must reflect clip_len + 4..12 s natural gap"
        );
    }
    let fired_at_3s = spatial.oneshot_triggers_fired();
    // Advancing 1.0 more second must NOT buzz-retrigger immediately (all gaps >= 4 s + clip_len).
    for _ in 0..10 {
        spatial.update(&exterior_listener, &mut engine, 0.1);
    }
    assert_eq!(
        spatial.oneshot_triggers_fired(),
        fired_at_3s,
        "one-shots must wait out their natural 4..12 s + clip_len cooldown without buzzing"
    );
}

#[test]
fn cascade_subuv_psa_velocity_and_screen_snow_splats_synthetic_gpu() {
    let mut amb = AmbientVfxState::arctic_blizzard(1.0);
    amb.set_outdoor_density(1.0);
    // Step outdoors while sprinting to verify PSA_Velocity + VelocityInheritParent + Part_Snow_Screen.
    for _ in 0..25 {
        amb.step_with_camera_velocity(0.1, [600.0, 0.0, 0.0]);
    }

    let (alpha_quads, _) = amb.collect_quads([0.0, 0.0, 100.0]);
    let stretched_flakes = alpha_quads
        .iter()
        .filter(|q| q.shape == AmbientQuadShape::Snowflake && q.stretch > 1.05)
        .count();
    let panner_gusts = alpha_quads
        .iter()
        .filter(|q| q.shape == AmbientQuadShape::SnowGust && q.subuv_frame > 0.0)
        .count();
    assert!(stretched_flakes > 0, "sprinting must produce PSA_Velocity stretched flakes");
    assert!(panner_gusts > 0, "blizzard gusts must advance 8x4 SubUV linear frames");

    let splats = amb.collect_screen_snow_splats();
    assert!(!splats.is_empty(), "Part_Snow_Screen must spawn splats when outdoor_density > 0.25");
    for s in &splats {
        let outside_center = s.ndc_pos[0].abs() >= SCREEN_SPLAT_CENTER_KEEPOUT_NDC
            || s.ndc_pos[1].abs() >= SCREEN_SPLAT_CENTER_KEEPOUT_NDC;
        assert!(outside_center, "lens splat must never obscure the center crosshair");
        assert!(s.alpha <= 0.36, "lens splat opacity must remain subtle");
    }

    let (splat_bytes, splat_count) = build_screen_splat_vertices(&amb, true);
    assert_eq!(splat_count, splats.len());
    assert_eq!(splat_bytes.len(), splat_count * 4 * ow_host::vfx::VFX_VERTEX_BYTES);

    // Move indoors (weather_exposure <= 0.25): spawning stops and active splats melt away cleanly.
    amb.set_outdoor_density(SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD * 0.5);
    for _ in 0..20 {
        amb.step(0.1);
    }
    assert_eq!(
        amb.active_screen_splat_count(),
        0,
        "Part_Snow_Screen splats must melt away completely indoors"
    );

    // Exercise GPU pipeline creation, SubUV texture upload, and render pass submission if an adapter exists.
    let instance = wgpu::Instance::default();
    let Ok(adapter) = ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        ..Default::default()
    })) else {
        return;
    };
    let Ok((device, queue)) =
        ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
    else {
        return;
    };

    let mut vfx = VfxRenderer::new(&device, SCENE_HDR_FORMAT).expect("create VfxRenderer");
    assert!(!vfx.has_cooked_weather_textures());
    let uploaded = vfx.upload_cooked_weather_textures(&device, &queue, &make_synth_weather_textures());
    assert_eq!(uploaded, 4);
    assert!(vfx.has_cooked_weather_textures());
    assert!(vfx.has_cooked_screen_textures());

    amb.set_outdoor_density(1.0);
    for _ in 0..20 {
        amb.step_with_camera_velocity(0.1, [500.0, 0.0, 0.0]);
    }
    let state = VfxState::default();
    let total = vfx
        .update_with_ambient(
            &queue,
            &Mat4::IDENTITY,
            [0.0, 0.0, 100.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &state,
            Some(&amb),
        )
        .expect("stage SubUV weather + screen splats");
    assert!(total > 0);
    assert!(vfx.active_weather_subuv_quad_count() > 0);
    assert!(vfx.active_screen_splat_quad_count() > 0);

    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("a1_2 test hdr"),
        size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SCENE_HDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("a1_2 test depth"),
        size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("a1_2 weather subuv pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        vfx.draw(&mut pass);
    }
    queue.submit([enc.finish()]);
}

#[test]
fn interior_volume_fades_out_and_stops_on_exit_even_when_weather_exposure_stays_zero() {
    let soundscape = MapSoundscapeExtraction {
        replicated_ambient_sounds: Vec::new(),
        sound_volumes: vec![WwiseSoundVolumeZone {
            level: "Glacial_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_1".into(),
            name: "WwiseSoundVolume_1".into(),
            location: [28_432.0, 18_672.0, 7_456.0],
            midpoint_uu: [28_944.0, 19_722.0, 7_902.0],
            radius_uu: 1_500.0,
            bounds_min: None,
            bounds_max: None,
            convex_hulls: Vec::new(),
            ambient_sound_event: Some("Ak_Play_Map_Glacial_Interior_Igloo".into()),
            ambient_sound_event_path: None,
            reverb_effect: Some("AkEffect_Interior_LG_Cave".into()),
            effect_sound_bank: None,
            auto_play: false,
            occluded_volumes: Vec::new(),
            suppressed_environments: vec!["TheWorld.PersistentLevel.WwiseSoundVolume_0".into()],
        }],
    };

    let mut engine = AudioEngine::new_headless(None, 48_000);
    let mut mgr = SoundVolumeManager::new();
    mgr.set_soundscape(soundscape);

    let inside_listener = SpatialAudioListener {
        eye: [28_944.0, 19_722.0, 7_902.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    for _ in 0..25 {
        mgr.update(&inside_listener, 0.0, &mut engine, 0.1);
    }
    let settled_gain = mgr
        .active_volume_gain("Ak_Play_Map_Glacial_Interior_Igloo")
        .expect("interior igloo volume active while inside");
    assert!(settled_gain > 0.30);
    assert_eq!(mgr.active_interior_volume_count(), 1);

    // Move outside WwiseSoundVolume_1 while keeping weather_exposure == 0.0 (e.g. under another overhang).
    // The exited interior volume must STILL smoothly fade out and stop rather than staying stuck on.
    let outside_listener = SpatialAudioListener {
        eye: [35_000.0, 25_000.0, 7_902.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    let mut prev_gain = settled_gain;
    for _ in 0..60 {
        mgr.update(&outside_listener, 0.0, &mut engine, 0.1);
        let cur = mgr
            .active_volume_gain("Ak_Play_Map_Glacial_Interior_Igloo")
            .unwrap_or(0.0);
        assert!(cur <= prev_gain + 1e-6, "exited interior volume must decay monotonically");
        prev_gain = cur;
    }
    assert!(
        mgr.active_volume_gain("Ak_Play_Map_Glacial_Interior_Igloo").is_none(),
        "exited interior volume must stop and be removed even when weather_exposure stays 0.0"
    );
    assert_eq!(mgr.active_interior_volume_count(), 0);
}

#[test]
fn transient_async_decode_backpressure_does_not_blacklist_valid_events() {
    // Build a synthetic bank containing 70 distinct playable events so we can deterministically
    // saturate MAX_DEFERRED_DECODE_JOBS (64) in one frame and trigger transient submit_decode_job == false.
    let wem = build_synthetic_pcm_wem(24_000, &[4000, -4000, 3000, -3000, 2000, -2000]);
    let bank_id: u32 = 0x1234_5678;

    let mut event_names: Vec<String> = (0..68).map(|i| format!("Play_Filler_Event_{i}")).collect();
    event_names.push("Play_Map_Glacial_Wind_Blizzard_Start".into());
    event_names.push("Play_Amb_Obj_Ice_Crack".into());

    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());

    let mut didx = Vec::new();
    let mut data = Vec::new();
    let mut hirc = Vec::new();
    let obj_count = (event_names.len() * 3) as u32;
    hirc.extend_from_slice(&obj_count.to_le_bytes());

    let push_hirc_obj = |buf: &mut Vec<u8>, kind: u8, body: &[u8]| {
        buf.push(kind);
        buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
        buf.extend_from_slice(body);
    };

    for (idx, name) in event_names.iter().enumerate() {
        let src_id = 5000 + idx as u32;
        let snd_id = 6000 + idx as u32;
        let act_id = 7000 + idx as u32;
        let ev_id = fnv1_32(name);

        let off = data.len() as u32;
        data.extend_from_slice(&wem);
        didx.extend_from_slice(&src_id.to_le_bytes());
        didx.extend_from_slice(&off.to_le_bytes());
        didx.extend_from_slice(&(wem.len() as u32).to_le_bytes());

        let mut s_body = Vec::new();
        s_body.extend_from_slice(&snd_id.to_le_bytes());
        s_body.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        s_body.extend_from_slice(&0u32.to_le_bytes());
        s_body.extend_from_slice(&src_id.to_le_bytes());
        s_body.extend_from_slice(&src_id.to_le_bytes());
        s_body.extend_from_slice(&0u32.to_le_bytes());
        push_hirc_obj(&mut hirc, HIRC_SOUND, &s_body);

        let mut a_body = Vec::new();
        a_body.extend_from_slice(&act_id.to_le_bytes());
        a_body.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
        a_body.extend_from_slice(&snd_id.to_le_bytes());
        a_body.extend_from_slice(&[0u8; 3]);
        a_body.extend_from_slice(&bank_id.to_le_bytes());
        push_hirc_obj(&mut hirc, HIRC_ACTION, &a_body);

        let mut e_body = Vec::new();
        e_body.extend_from_slice(&ev_id.to_le_bytes());
        e_body.extend_from_slice(&1u32.to_le_bytes());
        e_body.extend_from_slice(&act_id.to_le_bytes());
        push_hirc_obj(&mut hirc, HIRC_EVENT, &e_body);
    }

    let mut bnk = Vec::new();
    push_chunk(&mut bnk, b"BKHD", &bkhd);
    push_chunk(&mut bnk, b"DIDX", &didx);
    push_chunk(&mut bnk, b"DATA", &data);
    push_chunk(&mut bnk, b"HIRC", &hirc);

    let root = temp_test_dir("async_backpressure");
    std::fs::write(root.join("Audio_Banks.pck"), build_synthetic_pck(bank_id, &bnk))
        .expect("write synthetic pck");

    let mut engine = AudioEngine::new_headless(Some(&root), 48_000).with_async_decode(true);
    engine.set_max_decode_submissions_per_frame(1);

    // Saturate the 64-entry deferred decode queue in a single frame without polling.
    for i in 0..68 {
        let _ = engine.play_event(&format!("Play_Filler_Event_{i}"), 0.5);
    }
    assert!(engine.deferred_decode_count() >= 64, "deferred queue must be saturated");

    let mut svm = SoundVolumeManager::new();
    svm.set_soundscape(MapSoundscapeExtraction {
        replicated_ambient_sounds: vec![
            ReplicatedAmbientSoundPlacement {
                level: "Synth".into(),
                actor_path: "TheWorld.PersistentLevel.Rep_Valid".into(),
                name: "Rep_Valid".into(),
                location: [0.0, 0.0, 0.0],
                play_event: Some("Ak_Play_Map_Glacial_Wind_Blizzard_Start".into()),
                play_event_path: None,
                stop_event: None,
                enabled: true,
                max_attenuation_radius: Some(50_000.0),
                min_duration_sec: None,
                max_duration_sec: None,
            },
            ReplicatedAmbientSoundPlacement {
                level: "Synth".into(),
                actor_path: "TheWorld.PersistentLevel.Rep_Missing".into(),
                name: "Rep_Missing".into(),
                location: [0.0, 0.0, 0.0],
                play_event: Some("Ak_Play_Truly_Missing_Event".into()),
                play_event_path: None,
                stop_event: None,
                enabled: true,
                max_attenuation_radius: Some(50_000.0),
                min_duration_sec: None,
                max_duration_sec: None,
            },
        ],
        sound_volumes: Vec::new(),
    });

    let mut spatial = SpatialAmbientLoopManager::new();
    spatial.push_emitter("Synth", "IceCrack_0", [100.0, 0.0, 0.0], 2_000.0, "Ak_Play_Amb_Obj_Ice_Crack");

    let listener = SpatialAudioListener {
        eye: [0.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };

    // Under backpressure, valid events fail submission transiently but MUST NOT be blacklisted,
    // whereas the genuinely missing event IS blacklisted.
    svm.update(&listener, 1.0, &mut engine, 0.0);
    spatial.update(&listener, &mut engine, 0.0);
    assert!(
        !svm.is_event_blacklisted("Ak_Play_Map_Glacial_Wind_Blizzard_Start"),
        "valid event must NOT be permanently blacklisted on transient decode backpressure"
    );
    assert!(
        svm.is_event_blacklisted("Ak_Play_Truly_Missing_Event"),
        "genuinely missing event should be blacklisted"
    );
    assert!(
        !spatial.is_event_blacklisted("Ak_Play_Amb_Obj_Ice_Crack"),
        "valid ambient one-shot must NOT be permanently blacklisted on transient decode backpressure"
    );

    // Drain the decode queue so capacity frees up, then confirm both valid events start cleanly on retry.
    engine.set_max_decode_submissions_per_frame(128);
    let _ = engine.drain_async_decodes();
    svm.update(&listener, 1.0, &mut engine, 0.1);
    assert!(
        svm.active_replicated_gain("Ak_Play_Map_Glacial_Wind_Blizzard_Start").is_some(),
        "valid event must succeed on retry once async decode backpressure clears"
    );
    for _ in 0..5 {
        spatial.update(&listener, &mut engine, 0.1);
    }
    assert!(
        spatial.oneshot_triggers_fired() >= 1,
        "valid one-shot must fire on retry once async decode backpressure clears"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn part_snow_screen_all_corners_respect_keepout_orthogonal_pixel_rect_and_empty_melt() {
    use ow_host::vfx::{VFX_VERTEX_BYTES, build_screen_splat_vertices_into};

    for &aspect in &[4.0_f32 / 3.0, 16.0 / 9.0, 21.0 / 9.0] {
        let mut amb = AmbientVfxState::arctic_blizzard(1.0);
        amb.set_outdoor_density(1.0);
        amb.set_screen_splat_viewport_aspect(aspect);

        let mut inspected = 0usize;
        let mut bytes = Vec::new();
        for _ in 0..120 {
            amb.step(0.15);
            let splats = amb.collect_screen_snow_splats();
            let count = build_screen_splat_vertices_into(&splats, true, &mut bytes);
            assert_eq!(count, splats.len());
            for (i, splat) in splats.iter().enumerate() {
                let base = i * 4 * VFX_VERTEX_BYTES;
                let mut corners = [[0.0_f32; 2]; 4];
                for c in 0..4 {
                    let off = base + c * VFX_VERTEX_BYTES;
                    let x = f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
                    let y = f32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap());
                    corners[c] = [x, y];
                    // Every single rotated corner must stay strictly outside the center crosshair keepout box.
                    assert!(
                        x.abs() > SCREEN_SPLAT_CENTER_KEEPOUT_NDC
                            || y.abs() > SCREEN_SPLAT_CENTER_KEEPOUT_NDC,
                        "aspect={aspect} edge={:?} roll={} corner {c} ({x}, {y}) breached center keepout",
                        splat.edge,
                        splat.roll_rad
                    );
                }
                // Verify zero aspect-ratio shear in pixel space: adjacent quad sides must be orthogonal.
                let px = |pt: [f32; 2]| [f64::from(pt[0]) * f64::from(aspect), f64::from(pt[1])];
                let p0 = px(corners[0]);
                let p1 = px(corners[1]);
                let p2 = px(corners[2]);
                let p3 = px(corners[3]);
                let e01 = [p1[0] - p0[0], p1[1] - p0[1]];
                let e03 = [p3[0] - p0[0], p3[1] - p0[1]];
                let e23 = [p2[0] - p3[0], p2[1] - p3[1]];
                let dot = e01[0] * e03[0] + e01[1] * e03[1];
                assert!(
                    dot.abs() < 1e-4,
                    "rotated screen splat must remain orthogonal in pixel space (dot={dot}, aspect={aspect})"
                );
                assert!((e01[0] - e23[0]).abs() < 1e-4 && (e01[1] - e23[1]).abs() < 1e-4);
                inspected += 1;
            }
        }
        assert!(inspected >= 40, "expected >= 40 inspected splats for aspect {aspect}");
    }

    // Polish check: remaining melting lens splats still render even after snowfall & dust clear indoors.
    let mut amb = AmbientVfxState::arctic_blizzard(1.0).with_dust_motes(false);
    for _ in 0..20 {
        amb.step(0.1);
    }
    assert!(amb.active_screen_splat_count() > 0);
    amb = amb.with_snowfall_intensity(0.0);
    amb.set_outdoor_density(0.0);
    amb.step(0.05);
    assert!(amb.active_screen_splat_count() > 0);
    assert!(!amb.is_empty(), "melting screen splats keep ambient non-empty until melted");

    let instance = wgpu::Instance::default();
    if let Ok(adapter) = ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        ..Default::default()
    })) && let Ok((device, queue)) =
        ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
    {
        let mut vfx = VfxRenderer::new(&device, SCENE_HDR_FORMAT).expect("create VfxRenderer");
        let state = VfxState::default();
        vfx.update_with_ambient(
            &queue,
            &Mat4::IDENTITY,
            [0.0, 0.0, 100.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &state,
            Some(&amb),
        )
        .expect("stage remaining melting splats");
        assert!(
            vfx.active_screen_splat_quad_count() > 0,
            "remaining melting splats must still stage on GPU after snowfall stops"
        );
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_glacial_soundscape_multi_layer_and_cooked_weather_textures() {
    let cooked_dir = find_cooked_dir().expect("local BL2 CookedPCConsole directory not found");

    // 1. Real Glacial_Audio.upk: extract WillowReplicatedAmbientSound_2 + all 3 WwiseSoundVolume zones.
    let glacial_audio_path = ow_core::install::resolve(&cooked_dir, "Glacial_Audio.upk")
        .expect("resolve Glacial_Audio.upk")
        .expect("Glacial_Audio.upk present");
    let pkg = Package::load(&glacial_audio_path).expect("load Glacial_Audio.upk");
    let soundscape = extract_soundscape_from_package(&pkg, "Glacial_Audio");

    println!(
        "Glacial_Audio.upk soundscape: replicated_ambient_sounds={} sound_volumes={}",
        soundscape.replicated_ambient_sounds.len(),
        soundscape.sound_volumes.len()
    );
    for rep in &soundscape.replicated_ambient_sounds {
        println!(
            "  replicated: {} event={:?} enabled={} radius={:?}",
            rep.name, rep.play_event, rep.enabled, rep.max_attenuation_radius
        );
    }
    for vol in &soundscape.sound_volumes {
        println!(
            "  volume: {} event={:?} auto_play={} interior={} radius={} hulls={} reverb={:?} suppressed={:?}",
            vol.name,
            vol.ambient_sound_event,
            vol.auto_play,
            vol.is_interior_zone(),
            vol.radius_uu as i64,
            vol.convex_hulls.len(),
            vol.reverb_effect,
            vol.suppressed_environments
        );
    }

    let rep_blizzard = soundscape
        .replicated_ambient_sounds
        .iter()
        .find(|r| r.name == "WillowReplicatedAmbientSound_2")
        .expect("WillowReplicatedAmbientSound_2 in Glacial_Audio.upk");
    assert_eq!(
        rep_blizzard.play_event.as_deref(),
        Some("Ak_Play_Map_Glacial_Wind_Blizzard_Start")
    );
    assert!(rep_blizzard.enabled);
    assert_eq!(rep_blizzard.max_attenuation_radius, Some(125_000.0));

    assert_eq!(
        soundscape.sound_volumes.len(),
        3,
        "expected all 3 WwiseSoundVolume zones in Glacial_Audio.upk"
    );
    let vol0 = soundscape
        .sound_volumes
        .iter()
        .find(|v| v.name == "WwiseSoundVolume_0")
        .expect("WwiseSoundVolume_0");
    let vol1 = soundscape
        .sound_volumes
        .iter()
        .find(|v| v.name == "WwiseSoundVolume_1")
        .expect("WwiseSoundVolume_1");
    let vol2 = soundscape
        .sound_volumes
        .iter()
        .find(|v| v.name == "WwiseSoundVolume_2")
        .expect("WwiseSoundVolume_2");
    assert_eq!(vol0.ambient_sound_event.as_deref(), Some("Ak_Play_Amb_Wind_Soft_01"));
    assert_eq!(vol1.ambient_sound_event.as_deref(), Some("Ak_Play_Map_Glacial_Interior_Igloo"));
    assert_eq!(vol2.ambient_sound_event.as_deref(), Some("Ak_Play_Amb_Map_Glacial_Wind_Blizzard"));
    assert!(vol1.is_interior_zone());
    assert!(vol1.suppresses_volume(&vol0.actor_path));
    assert!(!vol1.convex_hulls.is_empty(), "WwiseSoundVolume_1 must decode BrushAggGeom hulls");

    // 2. Real Audio_Banks.pck: verify 2 simultaneous Play action layers on Ak_Play_Map_Glacial_Wind_Blizzard_Start!
    let store = WwiseAudioStore::open(&cooked_dir).expect("open real WwiseAudioStore");
    let blizz_layers = store.resolve_event_action_layers("Ak_Play_Map_Glacial_Wind_Blizzard_Start");
    println!(
        "Audio_Banks.pck Ak_Play_Map_Glacial_Wind_Blizzard_Start layers={} counts={:?}",
        blizz_layers.len(),
        blizz_layers.iter().map(Vec::len).collect::<Vec<_>>()
    );
    assert_eq!(
        blizz_layers.len(),
        2,
        "Ak_Play_Map_Glacial_Wind_Blizzard_Start must resolve 2 simultaneous Play action layers"
    );

    // Exercise SoundVolumeManager against real Audio_Banks.pck + real Glacial_Audio.upk soundscape.
    let mut engine = AudioEngine::new_headless(Some(&cooked_dir), 48_000);
    let mut svm = SoundVolumeManager::new();
    let vol1_mid = [
        f64::from(vol1.midpoint_uu[0]),
        f64::from(vol1.midpoint_uu[1]),
        f64::from(vol1.midpoint_uu[2]),
    ];
    let vol2_mid = [
        f64::from(vol2.midpoint_uu[0]),
        f64::from(vol2.midpoint_uu[1]),
        f64::from(vol2.midpoint_uu[2]),
    ];
    svm.set_soundscape(soundscape);

    let ext_listener = SpatialAudioListener {
        eye: vol2_mid,
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    svm.update(&ext_listener, 1.0, &mut engine, 0.0);
    assert_eq!(
        svm.active_replicated_layer_count(),
        2,
        "real SoundVolumeManager must run BOTH simultaneous blizzard layers outdoors"
    );
    let ext_gain = svm
        .active_replicated_gain("Ak_Play_Map_Glacial_Wind_Blizzard_Start")
        .expect("blizzard active outdoors");

    let int_listener = SpatialAudioListener {
        eye: vol1_mid,
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    for _ in 0..25 {
        svm.update(&int_listener, 0.0, &mut engine, 0.1);
    }
    assert!(svm.interior_blend() > 0.90);
    assert!(
        svm.active_volume_gain("Ak_Play_Map_Glacial_Interior_Igloo")
            .is_some_and(|g| g > 0.30),
        "real Interior_Igloo loop must fade in inside Claptrap's Place"
    );
    let int_blizz_gain = svm
        .active_replicated_gain("Ak_Play_Map_Glacial_Wind_Blizzard_Start")
        .unwrap_or(0.0);
    assert!(int_blizz_gain < ext_gain * 0.35);

    // 3. Real Glacial_P.upk: decode all 4 cooked weather Texture2D assets and upload to VfxRenderer.
    let weather_tex = load_cooked_glacial_weather_textures(Path::new(&cooked_dir));
    println!(
        "Glacial_P.upk weather textures loaded={}/4: flakes={:?} panner={:?} screen={:?} dissipate={:?}",
        weather_tex.loaded_count(),
        weather_tex.snow_flakes.as_ref().map(|t| (t.width, t.height, t.subuv_cols, t.subuv_rows)),
        weather_tex.snow_panner.as_ref().map(|t| (t.width, t.height, t.subuv_cols, t.subuv_rows)),
        weather_tex.snow_screen.as_ref().map(|t| (t.width, t.height, t.subuv_cols, t.subuv_rows)),
        weather_tex
            .snow_dissipate_mask
            .as_ref()
            .map(|t| (t.width, t.height, t.subuv_cols, t.subuv_rows)),
    );
    assert_eq!(weather_tex.loaded_count(), 4, "all 4 Glacial_P weather textures must decode");
    assert!(weather_tex.is_complete());

    let instance = wgpu::Instance::default();
    if let Ok(adapter) = ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    })) && let Ok((device, queue)) =
        ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
    {
        let mut vfx = VfxRenderer::new(&device, SCENE_HDR_FORMAT).expect("create VfxRenderer");
        let uploaded = vfx.upload_cooked_weather_textures(&device, &queue, &weather_tex);
        assert_eq!(uploaded, 4);
        assert!(vfx.has_cooked_weather_textures());
        assert!(vfx.has_cooked_screen_textures());

        let mut amb = AmbientVfxState::arctic_blizzard(1.0);
        for _ in 0..25 {
            amb.step_with_camera_velocity(0.1, [550.0, 0.0, 0.0]);
        }
        let state = VfxState::default();
        vfx.update_with_ambient(
            &queue,
            &Mat4::IDENTITY,
            [0.0, 0.0, 100.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &state,
            Some(&amb),
        )
        .expect("stage real cooked weather SubUV quads");
        println!(
            "VfxRenderer real cooked SubUV staged: weather_subuv_quads={} screen_splat_quads={}",
            vfx.active_weather_subuv_quad_count(),
            vfx.active_screen_splat_quad_count()
        );
        assert!(vfx.active_weather_subuv_quad_count() > 0);
        assert!(vfx.active_screen_splat_quad_count() > 0);
    }
}
