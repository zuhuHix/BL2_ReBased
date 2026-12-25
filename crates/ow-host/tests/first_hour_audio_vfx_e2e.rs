//! Synthetic and real-install E2E suite for first-hour maps audio soundscapes and Cascade VFX:
//! `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P`.
//!
//! AI-assisted (Antigravity / Gemini Helium). Lane `swarm-w1-audio-vfx-maps`.

use std::path::{Path, PathBuf};

use ow_assets::sound_volumes::{
    MapSoundscapeExtraction, SoundVolumeOcclusion, WwiseSoundVolumeZone,
    extract_soundscape_from_package,
};
use ow_assets::wwise::{
    HIRC_ACTION, HIRC_ACTION_PLAY, HIRC_EVENT, HIRC_SOUND, WwiseAudioStore, fnv1_32,
};
use ow_host::ambient_vfx::{
    AmbientEmitter, AmbientEmitterKind, AmbientQuadShape, AmbientVfxState, AmbientWeatherPreset,
    classify_emitter_template, load_cooked_glacial_weather_textures,
    load_cooked_map_weather_textures,
};
use ow_host::audio::{
    AudioEngine, MUSIC_AMBIENT_LOOP_TAG, MUSIC_COMBAT_LOOP_TAG, SoundVolumeManager,
    SpatialAudioListener, cues, map_music_event_candidates, zone_music_track_for_map,
};
use ow_host::vfx::{VFX_VERTEX_BYTES, build_ambient_vfx_vertices};
use ow_package::package::Package;

fn find_cooked_dir() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("OW_COOKED_DIR") {
        let p = PathBuf::from(env_path);
        if p.is_dir() {
            return Some(p);
        }
    }
    for c in [
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"E:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
    ] {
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
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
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

fn build_synthetic_bank(event_names: &[&str], bank_id: u32) -> Vec<u8> {
    let wem = build_synthetic_pcm_wem(24_000, &[4000, -4000, 3000, -3000, 2000, -2000]);
    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());

    let mut didx = Vec::new();
    let mut data = Vec::new();
    let mut hirc = Vec::new();
    hirc.extend_from_slice(&((event_names.len() * 3) as u32).to_le_bytes());

    let push_hirc_obj = |buf: &mut Vec<u8>, kind: u8, body: &[u8]| {
        buf.push(kind);
        buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
        buf.extend_from_slice(body);
    };

    for (idx, name) in event_names.iter().enumerate() {
        let src_id = 1000 + idx as u32;
        let snd_id = 2000 + idx as u32;
        let act_id = 3000 + idx as u32;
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
    bnk
}

fn build_synthetic_pck(bank_id: u32, bank_bytes: &[u8]) -> Vec<u8> {
    let lang_table = 0u32.to_le_bytes();
    let mut bank_table = Vec::new();
    bank_table.extend_from_slice(&1u32.to_le_bytes());
    let sound_table = 0u32.to_le_bytes();
    let ext_table = 0u32.to_le_bytes();
    let header_end: u32 = 28 + 4 + (4 + 20) + 4 + 4;
    let header_size = header_end - 8;
    bank_table.extend_from_slice(&bank_id.to_le_bytes());
    bank_table.extend_from_slice(&1u32.to_le_bytes());
    bank_table.extend_from_slice(&(bank_bytes.len() as u32).to_le_bytes());
    bank_table.extend_from_slice(&header_end.to_le_bytes());
    bank_table.extend_from_slice(&0u32.to_le_bytes());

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
    out.extend_from_slice(bank_bytes);
    out
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ow_avm_{tag}_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn synth_zone(
    name: &str,
    mid: [f32; 3],
    radius_uu: f32,
    event: Option<&str>,
    reverb: Option<&str>,
    auto_play: bool,
    suppressed: Vec<String>,
    occluded: Vec<SoundVolumeOcclusion>,
) -> WwiseSoundVolumeZone {
    WwiseSoundVolumeZone {
        level: "Synth_Audio".into(),
        actor_path: format!("TheWorld.PersistentLevel.{name}"),
        name: name.into(),
        location: mid,
        midpoint_uu: mid,
        radius_uu,
        bounds_min: None,
        bounds_max: None,
        convex_hulls: Vec::new(),
        ambient_sound_event: event.map(str::to_string),
        ambient_sound_event_path: None,
        reverb_effect: reverb.map(str::to_string),
        effect_sound_bank: None,
        auto_play,
        occluded_volumes: occluded,
        suppressed_environments: suppressed,
    }
}

#[test]
fn nested_interior_suppression_fractional_occlusion_and_reverb_resolution() {
    // Models Sanctuary_Audio.upk's real topology:
    // - Exterior volume 0 (r=30000, AkEffect_Exterior_open)
    // - Outer interior volume 5 (Zed's office, r=2000, AkEffect_Interior_MD_Room)
    // - Nested inner interior volume 7 (Moxxi's bath, r=600, AkEffect_Interior_SM_Bath)
    //   suppressing volume 5 (1.0) AND partially occluding volume 0 (0.6).
    let ext = synth_zone(
        "WwiseSoundVolume_0",
        [0.0, 0.0, 0.0],
        30_000.0,
        Some("Ak_Play_Ext_Wind"),
        Some("AkEffect_Exterior_open"),
        true,
        Vec::new(),
        Vec::new(),
    );
    let outer_int = synth_zone(
        "WwiseSoundVolume_5",
        [0.0, 0.0, 0.0],
        2_000.0,
        Some("Ak_Play_Int_Office"),
        Some("AkEffect_Interior_MD_Room"),
        false,
        vec![ext.actor_path.clone()],
        Vec::new(),
    );
    let inner_int = synth_zone(
        "WwiseSoundVolume_7",
        [0.0, 0.0, 0.0],
        600.0,
        Some("Ak_Play_Int_Bath"),
        Some("AkEffect_Interior_SM_Bath"),
        false,
        vec![outer_int.actor_path.clone()],
        vec![SoundVolumeOcclusion {
            sound_volume_path: Some(ext.actor_path.clone()),
            max_occlusion: 0.6,
            fade_distance: 100.0,
            fade_in: false,
            external_fade: false,
        }],
    );

    assert!(inner_int.is_interior_zone());
    assert!(outer_int.is_interior_zone());
    assert!(!ext.is_interior_zone());
    assert_eq!(inner_int.occlusion_for_volume(&outer_int.actor_path), Some(1.0));
    assert_eq!(inner_int.occlusion_for_volume(&ext.actor_path), Some(0.6));
    assert_eq!(inner_int.occlusion_for_volume("TheWorld.PersistentLevel.Other"), None);

    let mut engine = AudioEngine::new_headless(None, 48_000);
    let mut svm = SoundVolumeManager::new();
    svm.set_soundscape(MapSoundscapeExtraction {
        replicated_ambient_sounds: Vec::new(),
        sound_volumes: vec![ext.clone(), outer_int.clone(), inner_int.clone()],
    });

    // Outside both interiors: exterior wind & exterior reverb active.
    let outside = SpatialAudioListener {
        eye: [10_000.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    svm.update(&outside, 1.0, &mut engine, 0.0);
    assert_eq!(svm.active_reverb_effect(), Some("AkEffect_Exterior_open"));
    assert!(svm.active_interior_zone().is_none());
    let ext_full = svm.active_volume_gain("Ak_Play_Ext_Wind").expect("ext wind active");

    // Step into outer interior only: office fades in, exterior suppressed to wind floor.
    let in_outer = SpatialAudioListener {
        eye: [1_200.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    for _ in 0..30 {
        svm.update(&in_outer, 0.0, &mut engine, 0.1);
    }
    assert_eq!(svm.active_reverb_effect(), Some("AkEffect_Interior_MD_Room"));
    assert_eq!(svm.active_interior_zone(), Some(outer_int.actor_path.as_str()));
    assert!(svm.active_volume_gain("Ak_Play_Int_Office").is_some_and(|g| g > 0.30));

    // Step into nested inner interior: inner bath takes reverb & zone priority, outer office fades OUT!
    let in_inner = SpatialAudioListener {
        eye: [0.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    for _ in 0..60 {
        svm.update(&in_inner, 0.0, &mut engine, 0.1);
    }
    assert_eq!(svm.active_reverb_effect(), Some("AkEffect_Interior_SM_Bath"));
    assert_eq!(svm.active_interior_zone(), Some(inner_int.actor_path.as_str()));
    assert!(svm.active_volume_gain("Ak_Play_Int_Bath").is_some_and(|g| g > 0.30));
    assert!(
        svm.active_volume_gain("Ak_Play_Int_Office").is_none(),
        "nested interior volume_7 must suppress and stop volume_5"
    );
    // Notice volume_5's suppression (1.0) on ext beats volume_7's fractional occlusion (0.6) because both contain the listener.
    let ext_nested = svm.active_volume_gain("Ak_Play_Ext_Wind").unwrap_or(0.0);
    assert!(ext_nested < ext_full * 0.05);

    // Verify pure fractional occlusion (without outer_int) scales exterior wind smoothly to ~0.4x.
    let mut svm_frac = SoundVolumeManager::new();
    svm_frac.set_soundscape(MapSoundscapeExtraction {
        replicated_ambient_sounds: Vec::new(),
        sound_volumes: vec![ext, inner_int],
    });
    for _ in 0..40 {
        svm_frac.update(&in_inner, 0.0, &mut engine, 0.1);
    }
    let ext_frac = svm_frac.active_volume_gain("Ak_Play_Ext_Wind").expect("partially occluded ext");
    let ratio = ext_frac / ext_full;
    assert!(
        (ratio - 0.40).abs() < 0.05,
        "fractional MaxOcclusion=0.6 should attenuate exterior wind to ~0.40x, got {ratio}"
    );
}

#[test]
fn missing_event_interior_volume_cleans_up_volume_envelopes() {
    // Helium A1-2 polish regression test: entering an interior WwiseSoundVolume whose event does
    // not exist in WwiseAudioStore must NOT leave a stale entry in `volume_envelopes`.
    let bnk = build_synthetic_bank(&["Play_Existing_Event"], 0xBEEF_0001);
    let root = temp_test_dir("missing_env_cleanup");
    std::fs::write(root.join("Audio_Banks.pck"), build_synthetic_pck(0xBEEF_0001, &bnk))
        .expect("write synth pck");

    let mut engine = AudioEngine::new_headless(Some(&root), 48_000);
    let missing_vol = synth_zone(
        "WwiseSoundVolume_Missing",
        [0.0, 0.0, 0.0],
        1_000.0,
        Some("Ak_Play_Does_Not_Exist_Anywhere"),
        Some("AkEffect_Interior_MD_Room"),
        false,
        Vec::new(),
        Vec::new(),
    );
    let mut svm = SoundVolumeManager::new();
    svm.set_soundscape(MapSoundscapeExtraction {
        replicated_ambient_sounds: Vec::new(),
        sound_volumes: vec![missing_vol],
    });

    let inside = SpatialAudioListener {
        eye: [0.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    svm.update(&inside, 0.0, &mut engine, 0.1);
    assert!(svm.is_event_blacklisted("Ak_Play_Does_Not_Exist_Anywhere"));
    assert_eq!(
        svm.volume_envelope_count(),
        0,
        "failed interior volume must remove its volume_envelopes entry immediately"
    );
    // Subsequent ticks must keep envelope count at 0.
    svm.update(&inside, 0.0, &mut engine, 0.1);
    assert_eq!(svm.volume_envelope_count(), 0);
    assert_eq!(svm.active_reverb_effect(), Some("AkEffect_Interior_MD_Room"));

    // Regression check: a missing WillowReplicatedAmbientSound at index 0 MUST NOT wipe the
    // envelope of an unrelated valid interior WwiseSoundVolume at index 0.
    let valid_int_vol = synth_zone(
        "WwiseSoundVolume_Valid",
        [0.0, 0.0, 0.0],
        1_000.0,
        Some("Ak_Play_Existing_Event"),
        Some("AkEffect_Interior_MD_Room"),
        false,
        Vec::new(),
        Vec::new(),
    );
    let missing_rep = ow_assets::sound_volumes::ReplicatedAmbientSoundPlacement {
        level: "Synth_Audio".into(),
        actor_path: "TheWorld.PersistentLevel.WillowReplicatedAmbientSound_Missing".into(),
        name: "WillowReplicatedAmbientSound_Missing".into(),
        location: [0.0, 0.0, 0.0],
        play_event: Some("Ak_Play_Missing_Rep_Event".into()),
        play_event_path: None,
        stop_event: None,
        enabled: true,
        max_attenuation_radius: Some(50_000.0),
        min_duration_sec: None,
        max_duration_sec: None,
    };
    let mut svm_rep = SoundVolumeManager::new();
    svm_rep.set_soundscape(MapSoundscapeExtraction {
        replicated_ambient_sounds: vec![missing_rep],
        sound_volumes: vec![valid_int_vol],
    });
    for _ in 0..25 {
        svm_rep.update(&inside, 0.0, &mut engine, 0.1);
    }
    assert!(svm_rep.is_event_blacklisted("Ak_Play_Missing_Rep_Event"));
    assert_eq!(svm_rep.volume_envelope_count(), 1);
    assert!(
        svm_rep.active_volume_gain("Ak_Play_Existing_Event").is_some_and(|g| g > 0.30),
        "missing replicated ambient at idx 0 must not wipe interior volume envelope at idx 0"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn per_map_music_switching_across_all_four_first_hour_maps_has_no_overlap() {
    let all_events = [
        "Play_Music_Act1_Glacial",
        "Play_Music_Act1_Southern_Shelf",
        "Play_Music_Act1_Ice",
        "Play_Music_Act1_Sanctuary",
        "Play_Mus_Slaughter_Bandit_126",
    ];
    let bnk = build_synthetic_bank(&all_events, 0xCAFE_1234);
    let root = temp_test_dir("map_music_switch");
    std::fs::write(root.join("Audio_Banks.pck"), build_synthetic_pck(0xCAFE_1234, &bnk))
        .expect("write synth pck");

    let mut engine = AudioEngine::new_headless(Some(&root), 48_000);
    // Verify Ice_P prefers Ak_Play_Music_Act1_Ice with Glacial fallback.
    let (ice_amb, ice_com) = map_music_event_candidates("Ice_P");
    assert_eq!(ice_amb.first().copied(), Some("Ak_Play_Music_Act1_Ice"));
    assert!(!ice_com.is_empty());
    assert_eq!(
        zone_music_track_for_map("SouthernShelf_P"),
        cues::ZoneMusicTrack::SouthernShelf
    );

    let expectations = [
        ("Glacial_P", "Ak_Play_Music_Act1_Glacial"),
        ("SouthernShelf_P", "Ak_Play_Music_Act1_Southern_Shelf"),
        ("Ice_P", "Ak_Play_Music_Act1_Ice"),
        ("Sanctuary_P", "Ak_Play_Music_Act1_Sanctuary"),
    ];

    for (map, expected_amb) in expectations {
        // Put combat music at 1.0 before switching to confirm switch resets combat blend cleanly.
        engine.set_combat_music_active(true);
        let _ = engine.tick_music_crossfade(5.0);
        assert!(engine.music_state().combat_blend() > 0.99);

        let (amb_ok, com_ok) = engine.switch_map_music(map, 0.25, 0.30);
        assert!(amb_ok, "expected ambient music started for {map}");
        assert!(com_ok, "expected combat music started for {map}");
        assert_eq!(engine.music_state().ambient_event(), Some(expected_amb));
        assert_eq!(engine.music_state().combat_blend(), 0.0);
        assert_eq!(engine.music_state().combat_target(), 0.0);
        // Only the 2 dual-slot music loops (ambient + combat) may be active — zero overlapping old beds.
        assert_eq!(
            engine.active_voice_count(),
            2,
            "switching to {map} must stop previous map loops ({MUSIC_AMBIENT_LOOP_TAG} + {MUSIC_COMBAT_LOOP_TAG} only)"
        );
    }

    engine.stop_map_audio();
    assert_eq!(engine.active_voice_count(), 0);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn map_aware_weather_texture_fallback_and_non_arctic_isolation() {
    let empty = temp_test_dir("empty_weather");
    assert_eq!(load_cooked_glacial_weather_textures(&empty).loaded_count(), 0);
    assert_eq!(load_cooked_map_weather_textures(&empty, "SouthernShelf_P").loaded_count(), 0);
    assert_eq!(load_cooked_map_weather_textures(&empty, "Ice_P").loaded_count(), 0);
    assert_eq!(load_cooked_map_weather_textures(&empty, "Sanctuary_P").loaded_count(), 0);
    assert_eq!(AmbientWeatherPreset::for_map("SouthernShelf_P"), AmbientWeatherPreset::ArcticBlizzard);
    assert_eq!(AmbientWeatherPreset::for_map("Ice_P"), AmbientWeatherPreset::ArcticBlizzard);
    assert_eq!(AmbientWeatherPreset::for_map("Sanctuary_P"), AmbientWeatherPreset::SunlitDust);
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn first_hour_fire_ember_and_snow_templates_classify_and_align_velocity() {
    // Real template paths observed across Glacial_P, SouthernShelf_P, Ice_P, and Ice_FX.
    assert_eq!(
        classify_emitter_template("FX_ENV_Fire.Particles.Part_Fire_Camp"),
        Some(AmbientEmitterKind::FireFlame)
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Fire.Particles.Part_Fire_Camp_Lg"),
        Some(AmbientEmitterKind::FireFlame)
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Fire.Particles.Part_Brazier_Flame"),
        Some(AmbientEmitterKind::FireFlame)
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Weather.Particles.Snow.Part_FallingSnow_Single"),
        Some(AmbientEmitterKind::Snowfall)
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Weather.Particles.Snow.Part_World_Snow_Trap"),
        Some(AmbientEmitterKind::Snowfall)
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Weather.Particles.Snow.Part_SnowBlowing_Small"),
        Some(AmbientEmitterKind::BlowingSnow)
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Weather.Particles.Snow.Part_Snow_Swirl"),
        Some(AmbientEmitterKind::BlowingSnow)
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Weather.Particles.Snow.Part_SnowRoad"),
        Some(AmbientEmitterKind::BlowingSnow)
    );
    assert_eq!(
        classify_emitter_template("FX_ENV_Weather.Particles.Snow.Part_SnowRidge"),
        Some(AmbientEmitterKind::BlowingSnow)
    );

    // Fire/ember/smoke staging: upright additive FlameWisp + velocity-aligned stretched Spark embers + alpha SmokeWisp.
    let mut amb = AmbientVfxState::from_emitters(
        vec![AmbientEmitter {
            level: "SouthernShelf_P".into(),
            path: "TheWorld.PersistentLevel.Emitter_FlyntFire".into(),
            template: "FX_ENV_Fire.Particles.Part_Fire_Camp_Lg".into(),
            kind: AmbientEmitterKind::FireFlame,
            location: [400.0, 0.0, 0.0],
            rotation: ow_core::units::Rotator::default(),
            scale: 1.2,
            seed: 0xF1AE_0001,
        }],
        false,
    );
    amb.step(0.6);
    let (alpha_q, add_q) = amb.collect_quads([0.0, 0.0, 40.0]);
    let flames: Vec<_> = add_q
        .iter()
        .filter(|q| q.shape == AmbientQuadShape::FlameWisp)
        .collect();
    let embers: Vec<_> = add_q
        .iter()
        .filter(|q| q.shape == AmbientQuadShape::Spark)
        .collect();
    let smoke: Vec<_> = alpha_q
        .iter()
        .filter(|q| q.shape == AmbientQuadShape::SmokeWisp)
        .collect();
    assert!(!flames.is_empty(), "fire emitter must emit additive FlameWisp quads");
    assert!(!embers.is_empty(), "fire emitter must emit additive Spark ember quads");
    assert!(!smoke.is_empty(), "fire emitter must emit alpha SmokeWisp quads");
    for f in &flames {
        assert!(
            (f.stretch - 1.0).abs() < 1e-5,
            "FlameWisp must remain upright (stretch=1.0) because SHAPE_FLAME_WISP is Y-axis oriented"
        );
    }
    for e in &embers {
        assert!(
            e.stretch >= 1.6 && e.stretch <= 2.4,
            "rising embers must carry velocity-aligned stretch, got {}",
            e.stretch
        );
        assert!(
            e.velocity[2] > 10.0,
            "rising embers must have positive upward velocity, got {:?}",
            e.velocity
        );
    }

    let (alpha_bytes, alpha_n, add_bytes, add_n) =
        build_ambient_vfx_vertices([0.0, 0.0, 40.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &amb)
            .expect("pack fire/ember/smoke ambient vertices");
    assert_eq!(alpha_bytes.len(), alpha_n * 4 * VFX_VERTEX_BYTES);
    assert_eq!(add_bytes.len(), add_n * 4 * VFX_VERTEX_BYTES);
    assert!(alpha_n > 0 && add_n > 0);
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_first_hour_soundscapes_music_and_weather_textures_all_four_maps() {
    let cooked_dir = find_cooked_dir().expect("local BL2 CookedPCConsole directory not found");
    let store = WwiseAudioStore::open(&cooked_dir).expect("open real WwiseAudioStore");

    let expected = [
        ("Glacial_Audio.upk", "Glacial_Audio", 1usize, 3usize),
        ("SouthernShelf_Audio.upk", "SouthernShelf_Audio", 0usize, 3usize),
        ("Ice_Audio.upk", "Ice_Audio", 2usize, 4usize),
        ("Sanctuary_Audio.upk", "Sanctuary_Audio", 13usize, 14usize),
    ];

    let mut sanc_soundscape = None;
    for (audio_upk, level_name, exp_rep, exp_vol) in expected {
        let path = ow_core::install::resolve(&cooked_dir, audio_upk)
            .expect("resolve audio upk")
            .unwrap_or_else(|| panic!("{audio_upk} missing"));
        let pkg = Package::load(&path).unwrap_or_else(|e| panic!("load {audio_upk}: {e}"));
        let soundscape = extract_soundscape_from_package(&pkg, level_name);

        let playable_reps = soundscape
            .replicated_ambient_sounds
            .iter()
            .filter(|r| {
                r.play_event
                    .as_deref()
                    .is_some_and(|e| !store.resolve_event_action_layers(e).is_empty())
            })
            .count();
        let playable_vols = soundscape
            .sound_volumes
            .iter()
            .filter(|v| {
                v.ambient_sound_event
                    .as_deref()
                    .is_some_and(|e| !store.resolve_event_action_layers(e).is_empty())
            })
            .count();
        let hull_vols = soundscape
            .sound_volumes
            .iter()
            .filter(|v| !v.convex_hulls.is_empty())
            .count();
        println!(
            "{audio_upk}: rep={}/{exp_rep} (playable={playable_reps}) vol={}/{exp_vol} (playable={playable_vols}, hulls={hull_vols})",
            soundscape.replicated_ambient_sounds.len(),
            soundscape.sound_volumes.len(),
        );
        assert_eq!(soundscape.replicated_ambient_sounds.len(), exp_rep, "{audio_upk} rep count");
        assert_eq!(soundscape.sound_volumes.len(), exp_vol, "{audio_upk} vol count");
        assert_eq!(hull_vols, exp_vol, "{audio_upk} every WwiseSoundVolume must decode BrushAggGeom hulls");

        if audio_upk == "Sanctuary_Audio.upk" {
            sanc_soundscape = Some(soundscape);
        }
    }

    // Verify Sanctuary_Audio nested interior suppression (WwiseSoundVolume_7 suppresses _5 & _0).
    let sanc = sanc_soundscape.expect("Sanctuary_Audio soundscape");
    let vol7 = sanc
        .sound_volumes
        .iter()
        .find(|v| v.name == "WwiseSoundVolume_7")
        .expect("WwiseSoundVolume_7");
    assert!(vol7.suppresses_volume("TheWorld.PersistentLevel.WwiseSoundVolume_0"));
    assert!(vol7.suppresses_volume("TheWorld.PersistentLevel.WwiseSoundVolume_5"));

    let vol7_mid = [
        f64::from(vol7.midpoint_uu[0]),
        f64::from(vol7.midpoint_uu[1]),
        f64::from(vol7.midpoint_uu[2]),
    ];
    let mut engine = AudioEngine::new_headless(Some(&cooked_dir), 48_000);
    let mut svm = SoundVolumeManager::new();
    svm.set_soundscape(sanc);
    let inside_vol7 = SpatialAudioListener {
        eye: vol7_mid,
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    for _ in 0..30 {
        svm.update(&inside_vol7, 0.0, &mut engine, 0.1);
    }
    assert_eq!(svm.active_reverb_effect(), Some("AkEffect_Interior_MD_Room"));
    assert!(
        svm.active_volume_gain("Ak_Play_map_Sanctuary_amb_Zed_office").is_none(),
        "WwiseSoundVolume_5 must stay suppressed inside WwiseSoundVolume_7"
    );

    // Verify map_music_event_candidates resolves playable exploration + combat music for all 4 maps.
    for map in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
        let (amb_cands, com_cands) = map_music_event_candidates(map);
        let amb_hit = amb_cands
            .iter()
            .copied()
            .find(|e| !store.resolve_event_action_layers(e).is_empty());
        let com_hit = com_cands
            .iter()
            .copied()
            .find(|e| !store.resolve_event_action_layers(e).is_empty());
        println!("{map} music: amb_hit={amb_hit:?} com_hit={com_hit:?}");
        assert!(amb_hit.is_some(), "{map} must resolve a playable exploration music event");
        assert!(com_hit.is_some(), "{map} must resolve a playable combat music event");
    }

    // Verify map-aware cooked Cascade weather texture decoding across all 4 first-hour maps.
    for (map, exp_count) in [
        ("Glacial_P", 4usize),
        ("SouthernShelf_P", 4usize),
        ("Ice_P", 4usize),
        ("Sanctuary_P", 0usize),
    ] {
        let tex = load_cooked_map_weather_textures(Path::new(&cooked_dir), map);
        println!("{map} weather textures: loaded={}/4", tex.loaded_count());
        assert_eq!(tex.loaded_count(), exp_count, "{map} cooked weather texture count");
    }
}
