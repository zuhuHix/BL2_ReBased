//! First-hour combat, boss, vehicle, vendor, UI, and Wwise `RanSeqCntr` layer-metadata E2E tests.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium). Lane `w4-sound-foley` (`lane/swarm-w4-sound-foley`).

use std::path::PathBuf;

use ow_assets::wwise::{
    HIRC_ACTION, HIRC_ACTION_PLAY, HIRC_EVENT, HIRC_RAN_SEQ_CNTR, HIRC_SOUND, SWITCH_FIRST_PERSON,
    WwiseAudioStore, WwiseBank, fnv1_32, parse_ran_seq_container_v62,
};
use ow_host::audio::cues::{
    BOOM_BEWM_CANNON_FIRE_SFX, BULLYMONG_GROUND_POUND_SFX, BULLYMONG_ICE_BREAK_SFX,
    BULLYMONG_ROAR_SFX, BULLYMONG_ROCK_IMPACT_SFX, EYE_RIP_STOLEN_SFX, HAMMERLOCK_EYE_FIX_SFX,
    PlayAudioCue, TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM, TITLECARD_FLAVORTEXT_SFX_FLYNT,
    TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK, TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER,
    TITLECARD_SFX_BOOM_BEWM, TITLECARD_SFX_FLYNT, TITLECARD_SFX_HAMMERLOCK,
    TITLECARD_SFX_KNUCKLE_DRAGGER, cue_candidates, cue_switches, titlecard_sfx_events,
};

fn cooked_dir_from_env() -> Option<PathBuf> {
    let vars = ["OPENWILLOW_BL2", "BL2_DIR", "BL2_PATH", "BORDERLANDS2_DIR"];
    for var in vars {
        if let Ok(val) = std::env::var(var) {
            let root = PathBuf::from(val);
            for rel in [
                "WillowGame/CookedPCConsole",
                "steamassets/willowgame/cookedpcconsole",
                "",
            ] {
                let candidate = if rel.is_empty() {
                    root.clone()
                } else {
                    root.join(rel)
                };
                if candidate.join("Audio_Banks.pck").is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

fn push_hirc_obj(out: &mut Vec<u8>, kind: u8, body: &[u8]) {
    out.push(kind);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
}

/// Builds a minimal valid v62 `NodeBaseParams` block (0 FX, 0 props, 0 ranged, no pos override, 0 states, 0 RTPC).
fn minimal_node_base_params() -> Vec<u8> {
    let mut b = Vec::new();
    b.push(0); // bIsOverrideParentFX
    b.push(0); // uNumFx
    b.extend_from_slice(&0u32.to_le_bytes()); // OverrideBusId
    b.extend_from_slice(&0u32.to_le_bytes()); // DirectParentID
    b.extend_from_slice(&[0u8; 2]); // priority flags
    b.push(0); // cProps
    b.push(0); // cRanged
    b.push(0); // bPositioningInfoOverrideParent
    b.extend_from_slice(&[0u8; 9]); // AdvSettingsParams
    b.extend_from_slice(&0u32.to_le_bytes()); // ulNumStateGroups
    b.extend_from_slice(&0u16.to_le_bytes()); // uNumRTPC
    b
}

/// Builds a valid v62 `CAkRanSeqCntr` (`0x05`) HIRC body.
fn build_ran_seq_body(id: u32, loop_count: u16, mode: u8, children: &[u32]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&id.to_le_bytes());
    body.extend_from_slice(&minimal_node_base_params());
    body.extend_from_slice(&loop_count.to_le_bytes());
    body.extend_from_slice(&0u16.to_le_bytes()); // sLoopModMin
    body.extend_from_slice(&0u16.to_le_bytes()); // sLoopModMax
    body.extend_from_slice(&0f32.to_le_bytes()); // fTransitionTime
    body.extend_from_slice(&0f32.to_le_bytes()); // fTransitionTimeModMin
    body.extend_from_slice(&0f32.to_le_bytes()); // fTransitionTimeModMax
    body.extend_from_slice(&0u16.to_le_bytes()); // wAvoidRepeatCount
    body.push(0); // eTransitionMode
    body.push(0); // eRandomMode
    body.push(mode); // eMode (0 = sequence, 1 = random)
    body.push(0); // byBitVector
    body.extend_from_slice(&(children.len() as u32).to_le_bytes());
    for &cid in children {
        body.extend_from_slice(&cid.to_le_bytes());
    }
    body.extend_from_slice(&(children.len() as u16).to_le_bytes());
    for &cid in children {
        body.extend_from_slice(&cid.to_le_bytes());
        body.extend_from_slice(&50_000i32.to_le_bytes());
    }
    body
}

fn build_sound_body(id: u32, source_id: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&id.to_le_bytes());
    b.extend_from_slice(&0x0004_0001u32.to_le_bytes()); // Vorbis plugin
    b.extend_from_slice(&1u32.to_le_bytes()); // streamed
    b.extend_from_slice(&source_id.to_le_bytes());
    b
}

fn build_play_action_body(id: u32, target_id: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&id.to_le_bytes());
    b.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
    b.extend_from_slice(&target_id.to_le_bytes());
    b.extend_from_slice(&[0u8; 7]);
    b
}

fn build_event_body(id: u32, action_ids: &[u32]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&id.to_le_bytes());
    b.extend_from_slice(&(action_ids.len() as u32).to_le_bytes());
    for &aid in action_ids {
        b.extend_from_slice(&aid.to_le_bytes());
    }
    b
}

#[test]
fn synthetic_all_first_hour_cue_candidates_are_non_empty() {
    for group in [
        PlayAudioCue::ALL,
        PlayAudioCue::ALL_CH2,
        PlayAudioCue::ALL_WD6,
        PlayAudioCue::ALL_P5_13,
    ] {
        for &cue in group {
            let cands = cue_candidates(cue);
            assert!(
                !cands.is_empty(),
                "cue {:?} must have at least one Wwise event candidate",
                cue
            );
            for &c in cands {
                assert!(
                    !c.trim().is_empty(),
                    "cue {:?} contains an empty candidate string",
                    cue
                );
            }
        }
    }

    assert_eq!(
        titlecard_sfx_events("knuckle_dragger"),
        Some((
            TITLECARD_SFX_KNUCKLE_DRAGGER,
            TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER
        ))
    );
    assert_eq!(
        titlecard_sfx_events("hammerlock"),
        Some((TITLECARD_SFX_HAMMERLOCK, TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK))
    );
    assert_eq!(
        titlecard_sfx_events("boom_bewm"),
        Some((TITLECARD_SFX_BOOM_BEWM, TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM))
    );
    assert_eq!(
        titlecard_sfx_events("flynt"),
        Some((TITLECARD_SFX_FLYNT, TITLECARD_FLAVORTEXT_SFX_FLYNT))
    );
    assert!(!HAMMERLOCK_EYE_FIX_SFX.is_empty());
    assert!(!BOOM_BEWM_CANNON_FIRE_SFX.is_empty());
}

#[test]
fn synthetic_ran_seq_playlist_metadata_distinguishes_random_gusts_from_loops() {
    let rs_rand_body = build_ran_seq_body(100, 0, 1, &[10, 11, 12]);
    let rs_rand = parse_ran_seq_container_v62(&rs_rand_body).expect("parse random RanSeqCntr");
    assert!(rs_rand.is_random_mode());
    assert!(rs_rand.is_infinite_loop());
    assert!(rs_rand.is_multi_child_random_playlist());
    assert_eq!(rs_rand.children, vec![10, 11, 12]);
    assert_eq!(rs_rand.playlist_item_count, 3);

    // Truncated body must be rejected cleanly.
    assert!(parse_ran_seq_container_v62(&rs_rand_body[..rs_rand_body.len() - 1]).is_none());

    let rs_seq_body = build_ran_seq_body(200, 0, 0, &[20, 21]);
    let rs_seq = parse_ran_seq_container_v62(&rs_seq_body).expect("parse sequence RanSeqCntr");
    assert!(!rs_seq.is_random_mode());
    assert!(!rs_seq.is_multi_child_random_playlist());

    // Build a synthetic bank containing:
    // - Event "ev_gust": Play -> multi-child random RanSeqCntr (100) -> 3 sounds
    // - Event "ev_bed":  Play -> single Sound (30)
    // - Event "ev_seq":  Play -> infinite sequence RanSeqCntr (200) -> 2 sounds
    let ev_gust = fnv1_32("ev_gust");
    let ev_bed = fnv1_32("ev_bed");
    let ev_seq = fnv1_32("ev_seq");

    let mut hirc = Vec::new();
    hirc.extend_from_slice(&14u32.to_le_bytes());
    push_hirc_obj(&mut hirc, HIRC_SOUND, &build_sound_body(10, 1001));
    push_hirc_obj(&mut hirc, HIRC_SOUND, &build_sound_body(11, 1002));
    push_hirc_obj(&mut hirc, HIRC_SOUND, &build_sound_body(12, 1003));
    push_hirc_obj(&mut hirc, HIRC_SOUND, &build_sound_body(20, 2001));
    push_hirc_obj(&mut hirc, HIRC_SOUND, &build_sound_body(21, 2002));
    push_hirc_obj(&mut hirc, HIRC_SOUND, &build_sound_body(30, 3001));
    push_hirc_obj(&mut hirc, HIRC_RAN_SEQ_CNTR, &rs_rand_body);
    push_hirc_obj(&mut hirc, HIRC_RAN_SEQ_CNTR, &rs_seq_body);
    push_hirc_obj(&mut hirc, HIRC_ACTION, &build_play_action_body(501, 100));
    push_hirc_obj(&mut hirc, HIRC_ACTION, &build_play_action_body(502, 30));
    push_hirc_obj(&mut hirc, HIRC_ACTION, &build_play_action_body(503, 200));
    push_hirc_obj(&mut hirc, HIRC_EVENT, &build_event_body(ev_gust, &[501]));
    push_hirc_obj(&mut hirc, HIRC_EVENT, &build_event_body(ev_bed, &[502]));
    push_hirc_obj(&mut hirc, HIRC_EVENT, &build_event_body(ev_seq, &[503]));

    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&0x1234_5678u32.to_le_bytes());

    let mut bnk = Vec::new();
    push_chunk(&mut bnk, b"BKHD", &bkhd);
    push_chunk(&mut bnk, b"HIRC", &hirc);

    let bank = WwiseBank::parse(&bnk).expect("parse synthetic bank");

    let gust_metas = bank.resolve_event_action_layer_metas(ev_gust, &[SWITCH_FIRST_PERSON]);
    assert_eq!(gust_metas.len(), 1);
    assert!(gust_metas[0].is_ran_seq_container);
    assert!(gust_metas[0].is_random_playlist);
    assert!(gust_metas[0].is_infinite_loop);
    assert_eq!(gust_metas[0].layer_sound_count, 3);
    assert!(
        !gust_metas[0].is_looping_hint,
        "multi-child random RanSeqCntr gust playlist must NOT hint naive single-clip looping"
    );

    let bed_metas = bank.resolve_event_action_layer_metas(ev_bed, &[SWITCH_FIRST_PERSON]);
    assert_eq!(bed_metas.len(), 1);
    assert!(!bed_metas[0].is_ran_seq_container);
    assert!(!bed_metas[0].is_random_playlist);
    assert_eq!(bed_metas[0].layer_sound_count, 1);
    assert!(bed_metas[0].is_looping_hint);

    let seq_metas = bank.resolve_event_action_layer_metas(ev_seq, &[SWITCH_FIRST_PERSON]);
    assert_eq!(seq_metas.len(), 1);
    assert!(seq_metas[0].is_ran_seq_container);
    assert!(!seq_metas[0].is_random_playlist);
    assert!(seq_metas[0].is_infinite_loop);
    assert_eq!(seq_metas[0].layer_sound_count, 2);
    assert!(seq_metas[0].is_looping_hint);
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_first_hour_wwise_cues_and_ranseq_metadata() {
    let cooked = cooked_dir_from_env()
        .expect("set OPENWILLOW_BL2 (or BL2_DIR / BL2_PATH / BORDERLANDS2_DIR) to BL2 install");
    let store = WwiseAudioStore::open(&cooked).expect("open WwiseAudioStore");

    let mut total_cues = 0usize;
    let mut resolved_cues = 0usize;
    let mut primary_hits = 0usize;

    for group in [
        PlayAudioCue::ALL,
        PlayAudioCue::ALL_CH2,
        PlayAudioCue::ALL_WD6,
        PlayAudioCue::ALL_P5_13,
    ] {
        for &cue in group {
            total_cues += 1;
            let cands = cue_candidates(cue);
            let switches = cue_switches(cue);
            let mut matched = None;
            for (idx, &cand) in cands.iter().enumerate() {
                let srcs = store.resolve_event_sources_with_switches(cand, switches);
                if !srcs.is_empty() {
                    matched = Some((idx, cand, srcs.len()));
                    break;
                }
            }
            if let Some((idx, _cand, _count)) = matched {
                resolved_cues += 1;
                if idx == 0 {
                    primary_hits += 1;
                }
            } else {
                panic!("cue {:?} failed to resolve any candidate: {:?}", cue, cands);
            }
        }
    }

    println!(
        "PlayAudioCue resolution: {resolved_cues}/{total_cues} resolved, {primary_hits}/{total_cues} on primary candidate"
    );
    assert_eq!(resolved_cues, total_cues);
    assert_eq!(primary_hits, total_cues);

    // First-hour boss & story sequence stings.
    let story_events = [
        EYE_RIP_STOLEN_SFX,
        BULLYMONG_ICE_BREAK_SFX,
        BULLYMONG_ROAR_SFX,
        BULLYMONG_GROUND_POUND_SFX,
        BULLYMONG_ROCK_IMPACT_SFX,
        TITLECARD_SFX_KNUCKLE_DRAGGER,
        TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER,
        TITLECARD_SFX_HAMMERLOCK,
        TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK,
        TITLECARD_SFX_BOOM_BEWM,
        TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM,
        TITLECARD_SFX_FLYNT,
        TITLECARD_FLAVORTEXT_SFX_FLYNT,
        HAMMERLOCK_EYE_FIX_SFX,
        BOOM_BEWM_CANNON_FIRE_SFX,
    ];
    for ev in story_events {
        let srcs = store.resolve_event_sources_with_switches(ev, &[]);
        assert!(!srcs.is_empty(), "story/boss event {ev} did not resolve to playable .wem");
    }
    println!("Story/boss events resolved: {}/{}", story_events.len(), story_events.len());

    // RanSeqCntr metadata check on Glacial blizzard vs Phaselock loop.
    let blizzard_metas =
        store.resolve_event_layer_metas_with_switches("Ak_Play_Map_Glacial_Wind_Blizzard_Start", &[]);
    println!("Glacial_Wind_Blizzard_Start layer metas: {blizzard_metas:?}");
    assert!(
        blizzard_metas.len() >= 2,
        "expected >= 2 simultaneous layers on Blizzard_Start"
    );
    assert!(
        blizzard_metas.iter().all(|m| m.is_random_playlist && !m.is_looping_hint),
        "expected multi-child random RanSeqCntr playlists on Blizzard_Start"
    );

    let phaselock_metas =
        store.resolve_event_layer_metas("Ak_Play_FX_Player_Phaselock_Loop");
    println!("Phaselock_Loop layer metas: {phaselock_metas:?}");
    assert!(!phaselock_metas.is_empty());
    assert!(
        phaselock_metas.iter().all(|m| !m.is_random_playlist && m.is_looping_hint),
        "expected non-random looping hint on Phaselock_Loop"
    );
}
