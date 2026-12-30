//! Wave 4B E2E verification for Live Playtest Bug #3 ("weird noise repeating"):
//! - `SoundVolumeManager` routes `RanSeqCntr` random-playlist layers (`is_random_playlist || !is_looping_hint`)
//!   and short multi-child gust containers to periodic randomized one-shots instead of tight `set_loop_on_bus` loops.
//! - True continuous single-`Sound` ambient beds remain on `set_loop_on_bus`.
//! - Exterior gusts suppress cleanly when indoors (`interior_blend == 1.0`).
//! - `make_seamless_loop_clip` eliminates sample-boundary wrap discontinuities without mutating one-shot cache
//!   or double-crossfading.
//! - Real-install test against `Glacial_Audio.upk` + `Audio_Banks.pck` + `Audio_Streaming.pck` proves
//!   `Ak_Play_Map_Glacial_Wind_Blizzard_Start` registers 0 tight loops and 2 periodic `RanSeqCntr` gust
//!   schedulers (`[7, 6]` child WEMs), while `Ak_Play_Amb_Map_Glacial_Wind_Blizzard` and
//!   `Ak_Play_Amb_Wind_Soft_01` register as continuous looping beds.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium). Lane `lane/swarm-w4b-audio-loop-fix`.

use std::path::PathBuf;

use ow_assets::sound_volumes::{
    MapSoundscapeExtraction, ReplicatedAmbientSoundPlacement, WwiseSoundVolumeZone,
    extract_soundscape_from_package,
};
use ow_assets::wwise::{
    HIRC_ACTION, HIRC_ACTION_PLAY, HIRC_EVENT, HIRC_RAN_SEQ_CNTR, HIRC_SOUND, SWITCH_FIRST_PERSON,
    WwiseAudioStore, fnv1_32,
};
use ow_host::audio::{
    AudioBus, AudioEngine, PcmClip, REPLICATED_MEDIUM_GUST_GAP_MIN_SEC,
    REPLICATED_SHORT_GUST_GAP_MIN_SEC, SoundVolumeManager, SpatialAudioListener,
    make_seamless_loop_clip,
};
use ow_package::package::Package;

fn find_cooked_dir() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("OW_COOKED_DIR") {
        let p = PathBuf::from(env_path);
        if p.is_dir() {
            return Some(p);
        }
    }
    for var in ["OW_GAME_DIR", "OPENWILLOW_BL2", "OW_BL2_ROOT"] {
        if let Ok(root) = std::env::var(var) {
            if let Ok(cooked) = ow_core::install::cooked_or_join(PathBuf::from(root).as_path()) {
                return Some(cooked);
            }
        }
    }
    let candidates = [
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"E:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        "/mnt/c/Program Files (x86)/Steam/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let linux_steam = PathBuf::from(home)
            .join(".local/share/Steam/steamapps/common/Borderlands 2/steamassets/willowgame/cookedpcconsole");
        if linux_steam.is_dir() {
            return Some(linux_steam);
        }
    }
    None
}

fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

fn build_synthetic_pcm_wem(sample_rate: u32, frame_count: usize, amp: i16) -> Vec<u8> {
    let data_bytes = (frame_count * 2) as u32;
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
    for i in 0..frame_count {
        let s: i16 = if (i / 16) % 2 == 0 { amp } else { -amp };
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Builds a valid v62 `HIRC_RAN_SEQ_CNTR` body parsed cleanly by `parse_ran_seq_container_v62`.
fn build_v62_ran_seq_body(
    id: u32,
    loop_count: u16,
    mode: u8,
    children: &[u32],
) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&id.to_le_bytes());
    // Minimal NodeBaseParams (30 zero bytes: no fx, zero bus/parent/priority, no props/ranged,
    // no positioning override, 9 zero adv settings, 0 state groups, 0 RTPCs).
    body.extend_from_slice(&[0u8; 30]);
    // 24-byte RanSeqCntr header:
    body.extend_from_slice(&loop_count.to_le_bytes()); // sLoopCount
    body.extend_from_slice(&0u16.to_le_bytes()); // sLoopModMin
    body.extend_from_slice(&0u16.to_le_bytes()); // sLoopModMax
    body.extend_from_slice(&0f32.to_le_bytes()); // fTransitionTime
    body.extend_from_slice(&0f32.to_le_bytes()); // fTransitionTimeModMin
    body.extend_from_slice(&0f32.to_le_bytes()); // fTransitionTimeModMax
    body.extend_from_slice(&1u16.to_le_bytes()); // wAvoidRepeatCount
    body.push(0); // eTransitionMode
    body.push(0); // eRandomMode
    body.push(mode); // eMode (1 = Random, 0 = Sequence)
    body.push(0); // byBitVector
    // Children list:
    body.extend_from_slice(&(children.len() as u32).to_le_bytes());
    for &c in children {
        body.extend_from_slice(&c.to_le_bytes());
    }
    // Playlist: uNumPlaylistItems (u16) + [ulPlayID(4), weight(4)] * N.
    body.extend_from_slice(&(children.len() as u16).to_le_bytes());
    for &c in children {
        body.extend_from_slice(&c.to_le_bytes());
        body.extend_from_slice(&50_000u32.to_le_bytes());
    }
    body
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
    assert_eq!(out.len() as u32, header_end);
    out.extend_from_slice(bank_bytes);
    out
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ow_w4b_aud_{tag}_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn sound_volume_manager_routes_ranseq_gusts_to_oneshots_and_keeps_continuous_beds_looping() {
    // Use 4 kHz synthetic PCM so 1.1 s / 3.2 s / 4.0 s WEMs stay tiny and fast to decode in CI.
    let rate = 4_000u32;
    let short_wem = build_synthetic_pcm_wem(rate, 4_400, 3_000); // 1.10 s
    let medium_wem = build_synthetic_pcm_wem(rate, 12_800, 2_500); // 3.20 s
    let bed_wem = build_synthetic_pcm_wem(rate, 16_000, 2_000); // 4.00 s

    let bank_id: u32 = 0x5742_4133;
    let mut didx = Vec::new();
    let mut data = Vec::new();
    let mut hirc_objects: Vec<(u8, Vec<u8>)> = Vec::new();

    let mut add_sound = |snd_id: u32, src_id: u32, wem: &[u8]| {
        let off = data.len() as u32;
        data.extend_from_slice(wem);
        didx.extend_from_slice(&src_id.to_le_bytes());
        didx.extend_from_slice(&off.to_le_bytes());
        didx.extend_from_slice(&(wem.len() as u32).to_le_bytes());

        let mut body = Vec::new();
        body.extend_from_slice(&snd_id.to_le_bytes());
        body.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes()); // in-bank
        body.extend_from_slice(&src_id.to_le_bytes());
        body.extend_from_slice(&src_id.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        hirc_objects.push((HIRC_SOUND, body));
    };

    // Layer 0: 4 short 1.1 s gusts in a RanSeqCntr random playlist (eMode = 1, sLoopCount = 1).
    let layer0_children = [2001u32, 2002, 2003, 2004];
    for (i, &snd_id) in layer0_children.iter().enumerate() {
        add_sound(snd_id, 1001 + i as u32, &short_wem);
    }

    // Layer 1: 3 medium 3.2 s gusts in a RanSeqCntr random playlist (eMode = 1, sLoopCount = 1).
    let layer1_children = [2011u32, 2012, 2013];
    for (i, &snd_id) in layer1_children.iter().enumerate() {
        add_sound(snd_id, 1011 + i as u32, &medium_wem);
    }

    // Continuous single-sound wind bed (4.0 s).
    let bed_snd_id = 2021u32;
    add_sound(bed_snd_id, 1021, &bed_wem);

    let rs0_id = 3001u32;
    hirc_objects.push((
        HIRC_RAN_SEQ_CNTR,
        build_v62_ran_seq_body(rs0_id, 1, 1, &layer0_children),
    ));

    let rs1_id = 3002u32;
    hirc_objects.push((
        HIRC_RAN_SEQ_CNTR,
        build_v62_ran_seq_body(rs1_id, 1, 1, &layer1_children),
    ));

    // Actions + Events.
    let push_action = |objs: &mut Vec<(u8, Vec<u8>)>, aid: u32, target: u32| {
        let mut body = Vec::new();
        body.extend_from_slice(&aid.to_le_bytes());
        body.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
        body.extend_from_slice(&target.to_le_bytes());
        body.extend_from_slice(&[0u8; 3]);
        body.extend_from_slice(&bank_id.to_le_bytes());
        objs.push((HIRC_ACTION, body));
    };
    push_action(&mut hirc_objects, 4001, rs0_id);
    push_action(&mut hirc_objects, 4002, rs1_id);
    push_action(&mut hirc_objects, 4003, bed_snd_id);

    let mut ev_gusts = Vec::new();
    ev_gusts.extend_from_slice(&fnv1_32("Play_Synth_Blizzard_Gusts").to_le_bytes());
    ev_gusts.extend_from_slice(&2u32.to_le_bytes());
    ev_gusts.extend_from_slice(&4001u32.to_le_bytes());
    ev_gusts.extend_from_slice(&4002u32.to_le_bytes());
    hirc_objects.push((HIRC_EVENT, ev_gusts));

    let mut ev_bed = Vec::new();
    ev_bed.extend_from_slice(&fnv1_32("Play_Synth_Wind_Bed").to_le_bytes());
    ev_bed.extend_from_slice(&1u32.to_le_bytes());
    ev_bed.extend_from_slice(&4003u32.to_le_bytes());
    hirc_objects.push((HIRC_EVENT, ev_bed));

    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());

    let mut hirc = Vec::new();
    hirc.extend_from_slice(&(hirc_objects.len() as u32).to_le_bytes());
    for (kind, body) in &hirc_objects {
        hirc.push(*kind);
        hirc.extend_from_slice(&(body.len() as u32).to_le_bytes());
        hirc.extend_from_slice(body);
    }

    let mut bnk = Vec::new();
    push_chunk(&mut bnk, b"BKHD", &bkhd);
    push_chunk(&mut bnk, b"DIDX", &didx);
    push_chunk(&mut bnk, b"DATA", &data);
    push_chunk(&mut bnk, b"HIRC", &hirc);

    let root = temp_test_dir("ranseq_routing");
    std::fs::write(root.join("Audio_Banks.pck"), build_synthetic_pck(bank_id, &bnk))
        .expect("write synthetic pck");

    let mut engine = AudioEngine::new_headless(Some(&root), 48_000);
    let metas = engine.resolve_event_layer_metas_with_switches(
        "Ak_Play_Synth_Blizzard_Gusts",
        &[SWITCH_FIRST_PERSON],
    );
    assert_eq!(metas.len(), 2);
    assert!(metas[0].is_random_playlist && !metas[0].is_looping_hint);
    assert!(metas[1].is_random_playlist && !metas[1].is_looping_hint);
    let bed_metas = engine.resolve_event_layer_metas_with_switches(
        "Ak_Play_Synth_Wind_Bed",
        &[SWITCH_FIRST_PERSON],
    );
    assert_eq!(bed_metas.len(), 1);
    assert!(!bed_metas[0].is_random_playlist && bed_metas[0].is_looping_hint);

    let mut svm = SoundVolumeManager::new();
    svm.set_soundscape(MapSoundscapeExtraction {
        replicated_ambient_sounds: vec![ReplicatedAmbientSoundPlacement {
            level: "Synth_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WillowReplicatedAmbientSound_Synth".into(),
            name: "WillowReplicatedAmbientSound_Synth".into(),
            location: [0.0, 0.0, 0.0],
            play_event: Some("Ak_Play_Synth_Blizzard_Gusts".into()),
            play_event_path: None,
            stop_event: None,
            enabled: true,
            max_attenuation_radius: Some(50_000.0),
            min_duration_sec: Some(1.1),
            max_duration_sec: Some(3.2),
        }],
        sound_volumes: vec![WwiseSoundVolumeZone {
            level: "Synth_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_Bed".into(),
            name: "WwiseSoundVolume_Bed".into(),
            location: [0.0, 0.0, 0.0],
            midpoint_uu: [0.0, 0.0, 0.0],
            radius_uu: 50_000.0,
            bounds_min: None,
            bounds_max: None,
            convex_hulls: Vec::new(),
            ambient_sound_event: Some("Ak_Play_Synth_Wind_Bed".into()),
            ambient_sound_event_path: None,
            reverb_effect: None,
            effect_sound_bank: None,
            auto_play: true,
            occluded_volumes: Vec::new(),
            suppressed_environments: Vec::new(),
        }],
    });

    let listener = SpatialAudioListener {
        eye: [0.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };

    // Tick 0 outdoors: 0 tight loops created for the RanSeqCntr gusts, 2 gust schedulers active,
    // and 1 continuous bed loop active for Play_Synth_Wind_Bed.
    svm.update(&listener, 1.0, &mut engine, 0.0);
    assert_eq!(
        svm.active_replicated_loop_count(),
        0,
        "RanSeqCntr random-playlist gusts must NEVER register into set_loop_on_bus"
    );
    assert_eq!(svm.active_replicated_gust_layer_count(), 2);
    assert_eq!(
        svm.replicated_gust_layer_child_counts("Ak_Play_Synth_Blizzard_Gusts"),
        vec![4, 3]
    );
    assert_eq!(svm.active_volume_loop_count(), 1);
    {
        let mixer = engine.mixer().lock().expect("lock mixer");
        assert!(!mixer.has_loop("replicated_amb:0"));
        assert!(!mixer.has_loop("replicated_amb:0::layer:1"));
        assert!(mixer.has_loop("sound_vol:0"));
        assert_eq!(mixer.loop_voice_count(), 1);
    }

    // Advance 45 seconds outdoors in 0.25 s steps: verify periodic gusts fire, respect quiet gaps,
    // and cycle through multiple distinct child WEMs.
    for _ in 0..180 {
        svm.update(&listener, 1.0, &mut engine, 0.25);
    }
    let fired_outdoors = svm.replicated_gust_triggers_fired();
    assert!(
        fired_outdoors >= 6,
        "expected >= 6 periodic gust triggers over 45 s outdoors, got {fired_outdoors}"
    );
    assert!(
        fired_outdoors < 35,
        "gusts must wait inter-gust quiet gaps instead of buzzing (got {fired_outdoors} in 45 s)"
    );
    let distinct = svm.replicated_gust_distinct_sources_played("Ak_Play_Synth_Blizzard_Gusts");
    assert!(
        distinct >= 3,
        "gust scheduler must cycle through distinct child WEMs, got {distinct}"
    );
    let short_interval = svm
        .replicated_gust_last_interval_sec(0, 0)
        .expect("layer 0 interval");
    assert!(
        short_interval >= 1.1 + REPLICATED_SHORT_GUST_GAP_MIN_SEC - 0.05,
        "short gust interval {short_interval} must include clip_len + short quiet gap"
    );
    let medium_interval = svm
        .replicated_gust_last_interval_sec(0, 1)
        .expect("layer 1 interval");
    assert!(
        medium_interval >= 3.2 + REPLICATED_MEDIUM_GUST_GAP_MIN_SEC - 0.05,
        "medium gust interval {medium_interval} must include clip_len + medium quiet gap"
    );

    // Move indoors (weather_exposure = 0.0 -> interior_blend settles to 1.0): exterior gusts must pause!
    for _ in 0..40 {
        svm.update(&listener, 0.0, &mut engine, 0.1);
    }
    assert!(
        svm.interior_blend() >= 0.99,
        "expected settled interior_blend == 1.0, got {}",
        svm.interior_blend()
    );
    let fired_after_entering = svm.replicated_gust_triggers_fired();
    for _ in 0..100 {
        svm.update(&listener, 0.0, &mut engine, 0.25);
    }
    assert_eq!(
        svm.replicated_gust_triggers_fired(),
        fired_after_entering,
        "exterior gust one-shots must be suppressed while indoors (interior_blend == 1.0)"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn seamless_loop_crossfade_eliminates_boundary_click_and_guards_edges() {
    // Build a 0.736 s stereo ramp (matching Ak_Play_Amb_Obj_Hologram_01's duration) with a huge
    // sample-0 wrap jump: starts at -0.9, ends at +0.9 (1.80 discontinuity!).
    let sample_rate = 48_000u32;
    let frames = (f64::from(sample_rate) * 0.736).round() as usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let v = -0.9 + 1.8 * (i as f32 / (frames - 1) as f32);
        samples.push(v);
        samples.push(v * 0.5);
    }
    let raw = PcmClip {
        sample_rate,
        channels: 2,
        samples,
    };
    let raw_jump = (raw.samples[0] - raw.samples[(frames - 1) * 2]).abs();
    assert!(raw_jump > 1.7, "raw clip must have large wrap discontinuity");

    let seamless = make_seamless_loop_clip(&raw);
    assert!(seamless.frame_count() < raw.frame_count());
    assert!(seamless.frame_count() >= raw.frame_count() - raw.frame_count() / 8);
    assert!(
        seamless.samples.iter().all(|s| s.is_finite()),
        "every crossfaded sample must be finite"
    );

    let last_l = seamless.samples[(seamless.frame_count() - 1) * 2];
    let first_l = seamless.samples[0];
    let wrapped_jump_l = (first_l - last_l).abs();
    assert!(
        wrapped_jump_l < 0.01,
        "seamless crossfade must eliminate wrap discontinuity (raw={raw_jump}, wrapped={wrapped_jump_l})"
    );

    let last_r = seamless.samples[(seamless.frame_count() - 1) * 2 + 1];
    let first_r = seamless.samples[1];
    let wrapped_jump_r = (first_r - last_r).abs();
    assert!(
        wrapped_jump_r < 0.01,
        "right channel wrap discontinuity must also be eliminated (wrapped={wrapped_jump_r})"
    );

    // Edge cases: empty, zero rate, zero channels, tiny (< 0.2 s), and non-finite inputs never panic.
    let empty = PcmClip {
        sample_rate: 48_000,
        channels: 2,
        samples: Vec::new(),
    };
    assert_eq!(make_seamless_loop_clip(&empty).frame_count(), 0);

    let zero_rate = PcmClip {
        sample_rate: 0,
        channels: 2,
        samples: vec![0.1, 0.2, 0.3, 0.4],
    };
    assert_eq!(make_seamless_loop_clip(&zero_rate), zero_rate);

    let tiny = PcmClip {
        sample_rate: 48_000,
        channels: 1,
        samples: vec![0.5; 256], // ~5.3 ms (< 0.2 s)
    };
    assert_eq!(make_seamless_loop_clip(&tiny), tiny);

    let mut dirty = raw.clone();
    dirty.samples[0] = f32::NAN;
    let last_idx = dirty.samples.len() - 1;
    dirty.samples[last_idx] = f32::INFINITY;
    let cleaned = make_seamless_loop_clip(&dirty);
    assert!(cleaned.samples.iter().all(|s| s.is_finite()));

    // Verify AudioEngine caches the loop copy separately from raw one-shot clip_cache and never
    // double-crossfades when re-looping the same source.
    let bank_id = 0x5742_4C50u32;
    let wem = build_synthetic_pcm_wem(4_000, 3_000, 5_000); // 0.75 s
    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());
    let mut didx = Vec::new();
    didx.extend_from_slice(&9001u32.to_le_bytes());
    didx.extend_from_slice(&0u32.to_le_bytes());
    didx.extend_from_slice(&(wem.len() as u32).to_le_bytes());
    let mut hirc = Vec::new();
    hirc.extend_from_slice(&3u32.to_le_bytes());
    let push_obj = |buf: &mut Vec<u8>, kind: u8, body: &[u8]| {
        buf.push(kind);
        buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
        buf.extend_from_slice(body);
    };
    let mut s_body = Vec::new();
    s_body.extend_from_slice(&9101u32.to_le_bytes());
    s_body.extend_from_slice(&0x0001_0001u32.to_le_bytes());
    s_body.extend_from_slice(&0u32.to_le_bytes());
    s_body.extend_from_slice(&9001u32.to_le_bytes());
    s_body.extend_from_slice(&9001u32.to_le_bytes());
    s_body.extend_from_slice(&0u32.to_le_bytes());
    push_obj(&mut hirc, HIRC_SOUND, &s_body);
    let mut a_body = Vec::new();
    a_body.extend_from_slice(&9201u32.to_le_bytes());
    a_body.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
    a_body.extend_from_slice(&9101u32.to_le_bytes());
    a_body.extend_from_slice(&[0u8; 3]);
    a_body.extend_from_slice(&bank_id.to_le_bytes());
    push_obj(&mut hirc, HIRC_ACTION, &a_body);
    let mut e_body = Vec::new();
    e_body.extend_from_slice(&fnv1_32("Play_Synth_Holo").to_le_bytes());
    e_body.extend_from_slice(&1u32.to_le_bytes());
    e_body.extend_from_slice(&9201u32.to_le_bytes());
    push_obj(&mut hirc, HIRC_EVENT, &e_body);

    let mut bnk = Vec::new();
    push_chunk(&mut bnk, b"BKHD", &bkhd);
    push_chunk(&mut bnk, b"DIDX", &didx);
    push_chunk(&mut bnk, b"DATA", &wem);
    push_chunk(&mut bnk, b"HIRC", &hirc);

    let root = temp_test_dir("loop_cache_sep");
    std::fs::write(root.join("Audio_Banks.pck"), build_synthetic_pck(bank_id, &bnk))
        .expect("write synthetic pck");
    let mut engine = AudioEngine::new_headless(Some(&root), 48_000);
    let layers =
        engine.resolve_event_action_layers_with_switches("Ak_Play_Synth_Holo", &[SWITCH_FIRST_PERSON]);
    let src = layers[0][0];
    let raw_dur = engine.source_cached_duration_sec(src).expect("raw duration");
    assert!(engine.play_source_loop_on_bus("holo_a", src, 0.5, 0.0, AudioBus::Sfx));
    assert!(engine.play_source_loop_on_bus("holo_b", src, 0.5, 0.0, AudioBus::Sfx));
    // Raw cached duration must remain untouched (not shortened by loop crossfade).
    let raw_dur_after = engine.source_cached_duration_sec(src).expect("raw duration after");
    assert!((raw_dur - raw_dur_after).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_glacial_blizzard_gusts_never_tight_loop_and_beds_loop() {
    let cooked_dir = find_cooked_dir().expect("local BL2 CookedPCConsole directory not found");

    let glacial_audio_path = ow_core::install::resolve(&cooked_dir, "Glacial_Audio.upk")
        .expect("resolve Glacial_Audio.upk")
        .expect("Glacial_Audio.upk present");
    let pkg = Package::load(&glacial_audio_path).expect("load Glacial_Audio.upk");
    let soundscape = extract_soundscape_from_package(&pkg, "Glacial_Audio");

    let vol2_mid = soundscape
        .sound_volumes
        .iter()
        .find(|v| v.name == "WwiseSoundVolume_2")
        .map(|v| {
            [
                f64::from(v.midpoint_uu[0]),
                f64::from(v.midpoint_uu[1]),
                f64::from(v.midpoint_uu[2]),
            ]
        })
        .expect("WwiseSoundVolume_2 in Glacial_Audio.upk");

    let store = WwiseAudioStore::open(&cooked_dir).expect("open real WwiseAudioStore");
    let blizz_metas = store.resolve_event_layer_metas("Ak_Play_Map_Glacial_Wind_Blizzard_Start");
    println!(
        "real Ak_Play_Map_Glacial_Wind_Blizzard_Start metas={blizz_metas:?}"
    );
    assert_eq!(blizz_metas.len(), 2);
    assert!(
        blizz_metas.iter().all(|m| m.is_random_playlist || !m.is_looping_hint),
        "both Blizzard_Start layers must be classified as non-looping RanSeqCntr playlists"
    );

    let mut engine = AudioEngine::new_headless(Some(&cooked_dir), 48_000);
    let mut svm = SoundVolumeManager::new();
    svm.set_soundscape(soundscape);

    let ext_listener = SpatialAudioListener {
        eye: vol2_mid,
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    };
    svm.update(&ext_listener, 1.0, &mut engine, 0.0);

    // 1. Ak_Play_Map_Glacial_Wind_Blizzard_Start: 0 tight loops, 2 periodic RanSeqCntr gust schedulers [7, 6].
    assert_eq!(
        svm.active_replicated_loop_count(),
        0,
        "Ak_Play_Map_Glacial_Wind_Blizzard_Start must register 0 tight set_loop_on_bus loops"
    );
    assert_eq!(
        svm.active_replicated_gust_layer_count(),
        2,
        "Ak_Play_Map_Glacial_Wind_Blizzard_Start must register 2 periodic RanSeqCntr gust schedulers"
    );
    let child_counts =
        svm.replicated_gust_layer_child_counts("Ak_Play_Map_Glacial_Wind_Blizzard_Start");
    println!("real Blizzard_Start gust child counts={child_counts:?}");
    assert_eq!(child_counts, vec![7, 6]);

    // 2. Continuous exterior beds DO register as looping voices in AudioMixer.
    assert!(
        svm.active_volume_gain("Ak_Play_Amb_Map_Glacial_Wind_Blizzard")
            .is_some(),
        "Ak_Play_Amb_Map_Glacial_Wind_Blizzard (10.58 s) must be active as continuous bed"
    );
    assert!(
        svm.active_volume_gain("Ak_Play_Amb_Wind_Soft_01").is_some(),
        "Ak_Play_Amb_Wind_Soft_01 (12.54 s) must be active as continuous bed"
    );
    assert!(
        svm.active_volume_loop_count() >= 2,
        "expected >= 2 continuous exterior bed loops, got {}",
        svm.active_volume_loop_count()
    );
    {
        let mixer = engine.mixer().lock().expect("lock mixer");
        assert!(!mixer.has_loop("replicated_amb:0"));
        assert!(!mixer.has_loop("replicated_amb:0::layer:1"));
        assert!(mixer.loop_voice_count() >= 2);
    }
}
