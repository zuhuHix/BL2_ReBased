use super::*;
use std::fs;
use std::time::Instant;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ow-assets-wwise-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn push_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn push_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn build_chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(tag);
    push_u32(&mut out, payload.len() as u32);
    out.extend_from_slice(payload);
    out
}

fn build_hirc_object(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + body.len());
    out.push(kind);
    push_u32(&mut out, body.len() as u32);
    out.extend_from_slice(body);
    out
}

fn build_synth_wem(sample_rate: u32, channels: u16, payload: &[u8]) -> Vec<u8> {
    let mut fmt_body = Vec::new();
    push_u16(&mut fmt_body, 0x0001); // PCM
    push_u16(&mut fmt_body, channels);
    push_u32(&mut fmt_body, sample_rate);
    push_u32(&mut fmt_body, sample_rate * u32::from(channels) * 2);
    push_u16(&mut fmt_body, channels * 2);
    push_u16(&mut fmt_body, 16);

    let mut body = Vec::new();
    body.extend_from_slice(b"WAVE");
    body.extend_from_slice(&build_chunk(b"fmt ", &fmt_body));
    body.extend_from_slice(&build_chunk(b"data", payload));

    let mut riff = Vec::new();
    riff.extend_from_slice(b"RIFF");
    push_u32(&mut riff, body.len() as u32);
    riff.extend_from_slice(&body);
    riff
}

fn build_synth_pck(
    langs: &[(u32, &str)],
    banks: &[(u32, u32, &[u8])],
    streams: &[(u32, u32, &[u8])],
) -> Vec<u8> {
    // Language map: u32 count, (u32 offset, u32 id) * count, UTF-16LE strings.
    let mut lang_buf = Vec::new();
    push_u32(&mut lang_buf, langs.len() as u32);
    let mut string_offset = 4 + langs.len() * 8;
    let mut encoded_strings: Vec<Vec<u8>> = Vec::new();
    for &(id, name) in langs {
        push_u32(&mut lang_buf, string_offset as u32);
        push_u32(&mut lang_buf, id);
        let mut s = Vec::new();
        for unit in name.encode_utf16() {
            push_u16(&mut s, unit);
        }
        push_u16(&mut s, 0);
        string_offset += s.len();
        encoded_strings.push(s);
    }
    for s in encoded_strings {
        lang_buf.extend_from_slice(&s);
    }

    let bank_table_size = 4 + banks.len() * 20;
    let stream_table_size = 4 + streams.len() * 20;
    let ext_table_size = 4usize;
    let header_size = 20 + lang_buf.len() + bank_table_size + stream_table_size + ext_table_size;
    let payload_start = 8 + header_size;

    let mut cursor = payload_start;
    let mut bank_table = Vec::with_capacity(bank_table_size);
    push_u32(&mut bank_table, banks.len() as u32);
    for &(id, lang_id, bytes) in banks {
        push_u32(&mut bank_table, id);
        push_u32(&mut bank_table, 1); // block_size = 1
        push_u32(&mut bank_table, bytes.len() as u32);
        push_u32(&mut bank_table, cursor as u32);
        push_u32(&mut bank_table, lang_id);
        cursor += bytes.len();
    }

    let mut stream_table = Vec::with_capacity(stream_table_size);
    push_u32(&mut stream_table, streams.len() as u32);
    for &(id, lang_id, bytes) in streams {
        push_u32(&mut stream_table, id);
        push_u32(&mut stream_table, 1);
        push_u32(&mut stream_table, bytes.len() as u32);
        push_u32(&mut stream_table, cursor as u32);
        push_u32(&mut stream_table, lang_id);
        cursor += bytes.len();
    }

    let mut out = Vec::with_capacity(cursor);
    out.extend_from_slice(b"AKPK");
    push_u32(&mut out, header_size as u32);
    push_u32(&mut out, 1); // version
    push_u32(&mut out, lang_buf.len() as u32);
    push_u32(&mut out, bank_table.len() as u32);
    push_u32(&mut out, stream_table.len() as u32);
    push_u32(&mut out, ext_table_size as u32);
    out.extend_from_slice(&lang_buf);
    out.extend_from_slice(&bank_table);
    out.extend_from_slice(&stream_table);
    push_u32(&mut out, 0); // externals count = 0
    for &(_, _, bytes) in banks {
        out.extend_from_slice(bytes);
    }
    for &(_, _, bytes) in streams {
        out.extend_from_slice(bytes);
    }
    out
}

fn build_synth_bank(bank_name: &str) -> (u32, Vec<u8>, Vec<u8>, Vec<u8>) {
    let bank_id = fnv1_32(bank_name);
    let wem_a = build_synth_wem(44_100, 1, &[1, 2, 3, 4]);
    let wem_b = build_synth_wem(48_000, 2, &[5, 6, 7, 8, 9, 10, 11, 12]);

    // BKHD: version=62, bank_id
    let mut bkhd = Vec::new();
    push_u32(&mut bkhd, 62);
    push_u32(&mut bkhd, bank_id);

    // DIDX + DATA for two in-bank wems (source IDs 1001 and 1002)
    let mut didx = Vec::new();
    push_u32(&mut didx, 1001);
    push_u32(&mut didx, 0);
    push_u32(&mut didx, wem_a.len() as u32);
    push_u32(&mut didx, 1002);
    push_u32(&mut didx, wem_a.len() as u32);
    push_u32(&mut didx, wem_b.len() as u32);

    let mut data = Vec::new();
    data.extend_from_slice(&wem_a);
    data.extend_from_slice(&wem_b);

    // HIRC objects:
    // - Sound 10 -> in-bank 1001
    // - Sound 11 -> in-bank 1002
    // - Sound 12 -> streamed 2001
    // - Sound 13 -> media-less generator 0x0065_0002 (should be skipped)
    // - RanSeqCntr 20 -> [10, 11]
    // - LayerCntr 21 -> [11, 12]
    // - SwitchCntr 22 -> [21, 13]
    // - Action 30 (Play) -> 10
    // - Action 31 (Play) -> 20
    // - Action 32 (Play) -> 22
    // - Action 33 (Stop = 0x0102, ignored) -> 10
    // - Event "Play_Direct" -> [30, 33]
    // - Event "Play_Random" -> [31]
    // - Event "Play_SwitchLayer" -> [32]
    let mut hirc_objects: Vec<Vec<u8>> = Vec::new();

    let sound_body = |id: u32, plugin: u32, stream: u32, src: u32| {
        let mut b = Vec::new();
        push_u32(&mut b, id);
        push_u32(&mut b, plugin);
        push_u32(&mut b, stream);
        push_u32(&mut b, src);
        b
    };
    hirc_objects.push(build_hirc_object(HIRC_SOUND, &sound_body(10, 0x0004_0001, 0, 1001)));
    hirc_objects.push(build_hirc_object(HIRC_SOUND, &sound_body(11, 0x0004_0001, 0, 1002)));
    hirc_objects.push(build_hirc_object(HIRC_SOUND, &sound_body(12, 0x0004_0001, 2, 2001)));
    hirc_objects.push(build_hirc_object(HIRC_SOUND, &sound_body(13, WWISE_PLUGIN_GENERATOR, 0, 0)));

    let container_body = |id: u32, pad: &[u8], children: &[u32]| {
        let mut b = Vec::new();
        push_u32(&mut b, id);
        b.extend_from_slice(pad);
        push_u32(&mut b, children.len() as u32);
        for &c in children {
            push_u32(&mut b, c);
        }
        b
    };
    hirc_objects.push(build_hirc_object(HIRC_RAN_SEQ_CNTR, &container_body(20, &[0xAA; 11], &[10, 11])));
    hirc_objects.push(build_hirc_object(HIRC_LAYER_CNTR, &container_body(21, &[0xBB; 7], &[11, 12])));
    hirc_objects.push(build_hirc_object(HIRC_SWITCH_CNTR, &container_body(22, &[0xCC; 15], &[21, 13])));

    let action_body = |id: u32, kind: u16, target: u32| {
        let mut b = Vec::new();
        push_u32(&mut b, id);
        push_u16(&mut b, kind);
        push_u32(&mut b, target);
        b.extend_from_slice(&[0, 0, 4]);
        push_u32(&mut b, bank_id);
        b
    };
    hirc_objects.push(build_hirc_object(HIRC_ACTION, &action_body(30, HIRC_ACTION_PLAY, 10)));
    hirc_objects.push(build_hirc_object(HIRC_ACTION, &action_body(31, HIRC_ACTION_PLAY, 20)));
    hirc_objects.push(build_hirc_object(HIRC_ACTION, &action_body(32, HIRC_ACTION_PLAY, 22)));
    hirc_objects.push(build_hirc_object(HIRC_ACTION, &action_body(33, 0x0102, 10)));

    let event_body = |name: &str, actions: &[u32]| {
        let mut b = Vec::new();
        push_u32(&mut b, fnv1_32(name));
        push_u32(&mut b, actions.len() as u32);
        for &a in actions {
            push_u32(&mut b, a);
        }
        b
    };
    hirc_objects.push(build_hirc_object(HIRC_EVENT, &event_body("Play_Direct", &[30, 33])));
    hirc_objects.push(build_hirc_object(HIRC_EVENT, &event_body("Play_Random", &[31])));
    hirc_objects.push(build_hirc_object(HIRC_EVENT, &event_body("Play_SwitchLayer", &[32])));

    let mut hirc = Vec::new();
    push_u32(&mut hirc, hirc_objects.len() as u32);
    for obj in hirc_objects {
        hirc.extend_from_slice(&obj);
    }

    // STID: string_type=1, count=1, (bank_id, len, name)
    let mut stid = Vec::new();
    push_u32(&mut stid, 1);
    push_u32(&mut stid, 1);
    push_u32(&mut stid, bank_id);
    stid.push(bank_name.len() as u8);
    stid.extend_from_slice(bank_name.as_bytes());

    let mut bnk = Vec::new();
    bnk.extend_from_slice(&build_chunk(b"BKHD", &bkhd));
    bnk.extend_from_slice(&build_chunk(b"DIDX", &didx));
    bnk.extend_from_slice(&build_chunk(b"DATA", &data));
    bnk.extend_from_slice(&build_chunk(b"HIRC", &hirc));
    bnk.extend_from_slice(&build_chunk(b"STID", &stid));

    (bank_id, bnk, wem_a, wem_b)
}

#[test]
fn fnv1_32_matches_known_wwise_ids() {
    assert_eq!(fnv1_32(""), 0x811c_9dc5);
    assert_eq!(fnv1_32("Startup_SFX"), 0xf394_9abc);
    assert_eq!(fnv1_32("startup_sfx"), 0xf394_9abc);
    assert_eq!(fnv1_32("Sanctuary_P_SFX"), 0x425d_3044);
    assert_eq!(fnv1_32("Startup_Voice"), 0x549a_a87b);

    // Verified BL2 switch groups and switch names.
    assert_eq!(fnv1_32("FirstOrThirdPerson"), SWITCH_GROUP_FIRST_OR_THIRD_PERSON);
    assert_eq!(fnv1_32("FirstPerson"), SWITCH_FIRST_PERSON);
    assert_eq!(fnv1_32("ThirdPerson"), SWITCH_THIRD_PERSON);
    assert_eq!(fnv1_32("Ground_Textures"), SWITCH_GROUP_GROUND_TEXTURES);
    assert_eq!(fnv1_32("PM_Concrete"), SWITCH_PM_CONCRETE);
    assert_eq!(fnv1_32("PM_Metal_Solid"), SWITCH_PM_METAL_SOLID);
    assert_eq!(fnv1_32("PM_Rock"), SWITCH_PM_ROCK);
    assert_eq!(fnv1_32("PM_Carapace"), SWITCH_PM_CARAPACE);
    assert_eq!(fnv1_32("PM_Gravel"), SWITCH_PM_GRAVEL);
    assert_eq!(fnv1_32("PM_Dirt"), SWITCH_PM_DIRT);
    assert_eq!(fnv1_32("PM_Grass"), SWITCH_PM_GRASS);
    assert_eq!(fnv1_32("PM_Mud"), SWITCH_PM_MUD);
    assert_eq!(fnv1_32("PM_Wood"), SWITCH_PM_WOOD);
    assert_eq!(fnv1_32("PM_Glass"), SWITCH_PM_GLASS);
    assert_eq!(fnv1_32("PM_Water"), SWITCH_PM_WATER);
    assert_eq!(fnv1_32("PM_Snow"), SWITCH_PM_SNOW);
    assert_eq!(fnv1_32("PM_Ice"), SWITCH_PM_ICE);
    assert_eq!(fnv1_32("PM_Sand"), SWITCH_PM_SAND);
    assert_eq!(known_switch_name(SWITCH_FIRST_PERSON), Some("FirstPerson"));
    assert_eq!(known_switch_name(SWITCH_PM_CONCRETE), Some("PM_Concrete"));
    assert_eq!(known_switch_name(0xDEAD_BEEF), None);
}

/// Builds a strictly valid Wwise bank version 62 `SwitchCntr` (`0x06`) HIRC body (starting at `ulID`).
fn build_v62_switch_cntr_body(
    id: u32,
    group_type: u32,
    group_id: u32,
    default_switch: u32,
    children: &[u32],
    switch_list: &[(u32, &[u32])],
) -> Vec<u8> {
    let mut b = Vec::new();
    push_u32(&mut b, id);
    // NodeBaseParams (minimal v62: 0 FX, bus=0, parent=0, prio=0, 0 props, 0 ranged, pos_override=0,
    // 9-byte AdvSettings, 0 states, 0 RTPCs).
    b.extend_from_slice(&[0, 0]); // FX
    push_u32(&mut b, 0); // OverrideBusId
    push_u32(&mut b, 0); // DirectParentID
    b.extend_from_slice(&[0, 0]); // Priority flags
    b.push(0); // cProps
    b.push(0); // cRanged
    b.push(0); // bPositioningInfoOverrideParent
    b.extend_from_slice(&[0; 9]); // AdvSettingsParams
    push_u32(&mut b, 0); // StateChunk
    push_u16(&mut b, 0); // uNumRTPC

    // SwitchCntr fields
    push_u32(&mut b, group_type);
    push_u32(&mut b, group_id);
    push_u32(&mut b, default_switch);
    b.push(0); // bIsContinuousValidation

    // Children
    push_u32(&mut b, children.len() as u32);
    for &c in children {
        push_u32(&mut b, c);
    }

    // SwitchList
    push_u32(&mut b, switch_list.len() as u32);
    for &(sw_id, items) in switch_list {
        push_u32(&mut b, sw_id);
        push_u32(&mut b, items.len() as u32);
        for &nid in items {
            push_u32(&mut b, nid);
        }
    }

    // SwitchParams (18 bytes per child)
    push_u32(&mut b, children.len() as u32);
    for &c in children {
        push_u32(&mut b, c);
        b.extend_from_slice(&[0, 0]); // bIsFirstOnly, bContinuePlayback
        push_u32(&mut b, 1); // eOnSwitchMode
        push_u32(&mut b, 0); // FadeOutTime
        push_u32(&mut b, 0); // FadeInTime
    }
    b
}

#[test]
fn v62_switch_cntr_filters_first_person_nested_surface_default_and_play_only_actions() {
    let dir = TempDir::new("switch-v62");
    let bank_name = "Synth_Switch_Bank";
    let bank_id = fnv1_32(bank_name);

    // 5 synthetic WEMs:
    // 5001 = FP Concrete step, 5002 = FP Water splash, 5003 = TP Footstep,
    // 5004 = FP Armor foley (Action 1 layer), 5005 = Non-Play action decoy (must never resolve!)
    let mut didx = Vec::new();
    let mut data = Vec::new();
    for (i, sid) in [5001u32, 5002, 5003, 5004, 5005].into_iter().enumerate() {
        let wem = build_synth_wem(48_000, 1, &[(i as u8) + 1, 2, 3, 4]);
        let off = data.len() as u32;
        data.extend_from_slice(&wem);
        push_u32(&mut didx, sid);
        push_u32(&mut didx, off);
        push_u32(&mut didx, wem.len() as u32);
    }

    let mut bkhd = Vec::new();
    push_u32(&mut bkhd, 62);
    push_u32(&mut bkhd, bank_id);

    let sound_body = |id: u32, src: u32| {
        let mut b = Vec::new();
        push_u32(&mut b, id);
        push_u32(&mut b, 0x0004_0001);
        push_u32(&mut b, 0);
        push_u32(&mut b, src);
        b
    };
    let action_body = |id: u32, kind: u16, target: u32| {
        let mut b = Vec::new();
        push_u32(&mut b, id);
        push_u16(&mut b, kind);
        push_u32(&mut b, target);
        b.extend_from_slice(&[0, 0, 4]);
        push_u32(&mut b, bank_id);
        b
    };
    let event_body = |name: &str, actions: &[u32]| {
        let mut b = Vec::new();
        push_u32(&mut b, fnv1_32(name));
        push_u32(&mut b, actions.len() as u32);
        for &a in actions {
            push_u32(&mut b, a);
        }
        b
    };

    let mut hirc_objects = Vec::new();
    // Leaf sounds 101..105
    hirc_objects.push(build_hirc_object(HIRC_SOUND, &sound_body(101, 5001))); // FP Concrete
    hirc_objects.push(build_hirc_object(HIRC_SOUND, &sound_body(102, 5002))); // FP Water
    hirc_objects.push(build_hirc_object(HIRC_SOUND, &sound_body(103, 5003))); // TP
    hirc_objects.push(build_hirc_object(HIRC_SOUND, &sound_body(104, 5004))); // FP Armor
    hirc_objects.push(build_hirc_object(HIRC_SOUND, &sound_body(105, 5005))); // Non-Play decoy

    // Nested surface SwitchCntr 201 under FirstPerson: PM_Concrete -> [101], PM_Water -> [102], PM_Lava -> []
    hirc_objects.push(build_hirc_object(
        HIRC_SWITCH_CNTR,
        &build_v62_switch_cntr_body(
            201,
            0,
            SWITCH_GROUP_GROUND_TEXTURES,
            0,
            &[101, 102],
            &[
                (SWITCH_PM_CONCRETE, &[101]),
                (SWITCH_PM_WATER, &[102]),
                (fnv1_32("PM_Lava"), &[]),
            ],
        ),
    ));

    // Top-level perspective SwitchCntr 200: default=ThirdPerson, FirstPerson -> [201], ThirdPerson -> [103]
    hirc_objects.push(build_hirc_object(
        HIRC_SWITCH_CNTR,
        &build_v62_switch_cntr_body(
            200,
            0,
            SWITCH_GROUP_FIRST_OR_THIRD_PERSON,
            SWITCH_THIRD_PERSON,
            &[201, 103],
            &[(SWITCH_FIRST_PERSON, &[201]), (SWITCH_THIRD_PERSON, &[103])],
        ),
    ));

    // Action 1 armor foley SwitchCntr 202: default=ThirdPerson, FirstPerson -> [104], ThirdPerson -> [103]
    hirc_objects.push(build_hirc_object(
        HIRC_SWITCH_CNTR,
        &build_v62_switch_cntr_body(
            202,
            0,
            SWITCH_GROUP_FIRST_OR_THIRD_PERSON,
            SWITCH_THIRD_PERSON,
            &[104, 103],
            &[(SWITCH_FIRST_PERSON, &[104]), (SWITCH_THIRD_PERSON, &[103])],
        ),
    ));

    // Actions: 300 Play->200, 301 Play->202, 302 SetState(0x1204)->105, 303 Stop(0x0103)->105
    hirc_objects.push(build_hirc_object(HIRC_ACTION, &action_body(300, HIRC_ACTION_PLAY, 200)));
    hirc_objects.push(build_hirc_object(HIRC_ACTION, &action_body(301, HIRC_ACTION_PLAY, 202)));
    hirc_objects.push(build_hirc_object(HIRC_ACTION, &action_body(302, 0x1204, 105)));
    hirc_objects.push(build_hirc_object(HIRC_ACTION, &action_body(303, 0x0103, 105)));

    hirc_objects.push(build_hirc_object(
        HIRC_EVENT,
        &event_body("Play_Synth_Footstep", &[300, 301, 302, 303]),
    ));
    hirc_objects.push(build_hirc_object(
        HIRC_EVENT,
        &event_body("Play_Synth_PerspectiveOnly", &[300, 302]),
    ));

    let mut hirc = Vec::new();
    push_u32(&mut hirc, hirc_objects.len() as u32);
    for obj in hirc_objects {
        hirc.extend_from_slice(&obj);
    }

    let mut bnk = Vec::new();
    bnk.extend_from_slice(&build_chunk(b"BKHD", &bkhd));
    bnk.extend_from_slice(&build_chunk(b"DIDX", &didx));
    bnk.extend_from_slice(&build_chunk(b"DATA", &data));
    bnk.extend_from_slice(&build_chunk(b"HIRC", &hirc));

    let pck = build_synth_pck(&[(0, "SFX")], &[(bank_id, 0, &bnk)], &[]);
    fs::write(dir.0.join("Audio_Banks.pck"), &pck).unwrap();

    let store = WwiseAudioStore::open(&dir.0).unwrap();
    let bank = store.bank(bank_id).unwrap();
    assert_eq!(bank.switch_containers.len(), 3, "all 3 v62 SwitchCntr objects must parse strictly");

    // 1. FirstPerson + PM_Concrete selects ONLY Concrete (5001) + FP Armor (5004), ignoring Water (5002),
    //    ThirdPerson (5003), and non-Play decoy actions 0x1204/0x0103 (5005).
    let concrete = store.resolve_event_sources_with_switches(
        "Ak_Play_Synth_Footstep",
        &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE],
    );
    assert_eq!(
        concrete.iter().map(|s| s.source_id).collect::<Vec<_>>(),
        vec![5001, 5004]
    );

    // 2. Per-action layers return 2 distinct layers ([5001], [5004]) and trace records both Play & ignored actions.
    let trace = store
        .resolve_event_trace_with_switches("Play_Synth_Footstep", &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE])
        .unwrap();
    assert_eq!(trace.play_action_count, 2);
    assert_eq!(trace.ignored_action_count, 2);
    assert_eq!(trace.action_layers.len(), 2);
    assert_eq!(trace.action_layers[0][0].source_id, 5001);
    assert_eq!(trace.action_layers[1][0].source_id, 5004);
    assert_eq!(trace.matched_switches.len(), 3);
    assert_eq!(trace.matched_switches[0].matched_switch, Some(SWITCH_FIRST_PERSON));
    assert_eq!(trace.matched_switches[1].matched_switch, Some(SWITCH_PM_CONCRETE));
    assert_eq!(trace.matched_switches[2].matched_switch, Some(SWITCH_FIRST_PERSON));

    // 3. FirstPerson + PM_Water selects Water (5002) instead of Concrete (5001).
    let water = store.resolve_event_sources_with_switches(
        "Play_Synth_PerspectiveOnly",
        &[SWITCH_FIRST_PERSON, SWITCH_PM_WATER],
    );
    assert_eq!(water.iter().map(|s| s.source_id).collect::<Vec<_>>(), vec![5002]);

    // 4. Priority order: [PM_Water, PM_Concrete] picks Water first; empty branch (PM_Lava) falls through to PM_Concrete.
    let prio = store.resolve_event_sources_with_switches(
        "Play_Synth_PerspectiveOnly",
        &[SWITCH_FIRST_PERSON, fnv1_32("PM_Lava"), SWITCH_PM_CONCRETE],
    );
    assert_eq!(prio.iter().map(|s| s.source_id).collect::<Vec<_>>(), vec![5001]);

    // 5. Empty preferred_switches falls back to ulDefaultSwitch (ThirdPerson -> 5003).
    let default_tp = store.resolve_event_sources_with_switches("Play_Synth_PerspectiveOnly", &[]);
    assert_eq!(default_tp.iter().map(|s| s.source_id).collect::<Vec<_>>(), vec![5003]);
}

#[test]
fn pck_archive_parses_tables_and_reads_ranges_with_bounds_checks() {
    let dir = TempDir::new("pck");
    let (bank_id, bnk, _, _) = build_synth_bank("Test_Bank");
    let streamed = build_synth_wem(32_000, 1, &[42, 43, 44, 45]);
    let pck_bytes = build_synth_pck(&[(0, "SFX")], &[(bank_id, 0, &bnk)], &[(2001, 0, &streamed)]);
    let path = dir.0.join("Audio_Banks.pck");
    fs::write(&path, &pck_bytes).unwrap();

    let pck = PckArchive::open(&path).unwrap();
    assert_eq!(pck.version(), 1);
    assert_eq!(pck.languages().get(&0).map(String::as_str), Some("SFX"));
    assert_eq!(pck.banks().len(), 1);
    assert_eq!(pck.streams().len(), 1);
    assert_eq!(pck.externals().len(), 0);
    assert_eq!(pck.read_bank(bank_id).unwrap(), bnk);
    assert_eq!(pck.read_stream(2001).unwrap(), streamed);

    assert!(matches!(pck.read_bank(0xDEAD_BEEF), Err(WwiseError::NotFound { kind: "bank", .. })));
    assert!(matches!(
        pck.read_range(pck.file_size(), 4),
        Err(WwiseError::Truncated { context: "AKPK read_range", .. })
    ));

    // Reject bad magic.
    let bad_path = dir.0.join("Bad.pck");
    let mut bad = pck_bytes.clone();
    bad[0..4].copy_from_slice(b"NOPE");
    fs::write(&bad_path, &bad).unwrap();
    assert!(matches!(PckArchive::open(&bad_path), Err(WwiseError::InvalidMagic { expected: "AKPK", .. })));
}

#[test]
fn wwise_bank_parses_all_chunks_and_walks_containers() {
    let (bank_id, bnk, wem_a, wem_b) = build_synth_bank("Synth_SFX");
    let bank = WwiseBank::parse(&bnk).unwrap();
    assert_eq!(bank.version, 62);
    assert_eq!(bank.bank_id, bank_id);
    assert_eq!(bank.name(), Some("Synth_SFX"));
    assert_eq!(bank.didx.len(), 2);
    assert_eq!(bank.read_in_bank_wem(1001).unwrap(), wem_a.as_slice());
    assert_eq!(bank.read_in_bank_wem(1002).unwrap(), wem_b.as_slice());

    assert_eq!(bank.container_children(20), vec![10, 11]);
    assert_eq!(bank.container_children(21), vec![11, 12]);
    assert_eq!(bank.container_children(22), vec![21, 13]);

    let direct = bank.resolve_event_sounds(fnv1_32("play_direct"));
    assert_eq!(direct.len(), 1);
    assert_eq!(direct[0].source_id, 1001);

    let rand_sounds = bank.resolve_event_sounds(fnv1_32("Play_Random"));
    assert_eq!(rand_sounds.iter().map(|s| s.source_id).collect::<Vec<_>>(), vec![1001, 1002]);

    let nested = bank.resolve_event_sounds(fnv1_32("Play_SwitchLayer"));
    assert_eq!(nested.iter().map(|s| s.source_id).collect::<Vec<_>>(), vec![1002, 2001, 0]);
}

#[test]
fn wwise_audio_store_resolves_in_bank_and_streamed_events() {
    let dir = TempDir::new("store");
    let (bank_id, bnk, wem_a, wem_b) = build_synth_bank("Synth_SFX");
    let streamed = build_synth_wem(44_100, 1, &[9, 8, 7, 6]);

    let banks_pck = build_synth_pck(&[(0, "SFX")], &[(bank_id, 0, &bnk)], &[]);
    let stream_pck = build_synth_pck(&[(0, "SFX")], &[], &[(2001, 0, &streamed)]);
    fs::write(dir.0.join("Audio_Banks.pck"), banks_pck).unwrap();
    fs::write(dir.0.join("Audio_Streaming.pck"), stream_pck).unwrap();

    let store = WwiseAudioStore::open(&dir.0).unwrap();
    assert_eq!(store.pck_count(), 2);
    assert_eq!(store.bank_count(), 1);
    assert_eq!(store.stream_count(), 1);
    assert_eq!(store.event_count(), 3);
    assert_eq!(store.list_bank_names(), vec![(bank_id, "Synth_SFX".to_string())]);

    let direct = store.resolve_event_sources("Play_Direct");
    assert_eq!(direct, vec![WwiseSourceRef { bank_id, source_id: 1001, in_bank: true }]);
    // UE3 AkEvent object-name prefix ("Ak_") falls back to the Wwise name.
    assert_eq!(store.resolve_event_sources("Ak_Play_Direct"), direct);
    assert_eq!(store.read_wem(&direct[0]).unwrap(), wem_a);

    let random = store.resolve_event_sources("Play_Random");
    assert_eq!(
        random,
        vec![
            WwiseSourceRef { bank_id, source_id: 1001, in_bank: true },
            WwiseSourceRef { bank_id, source_id: 1002, in_bank: true },
        ]
    );
    assert_eq!(store.read_wem(&random[1]).unwrap(), wem_b);

    // Nested Switch -> Layer -> (in-bank 1002, streamed 2001) with generator 13 filtered out.
    let nested = store.resolve_event_sources("Play_SwitchLayer");
    assert_eq!(
        nested,
        vec![
            WwiseSourceRef { bank_id, source_id: 1002, in_bank: true },
            WwiseSourceRef { bank_id, source_id: 2001, in_bank: false },
        ]
    );
    assert_eq!(store.read_wem(&nested[0]).unwrap(), wem_b);
    assert_eq!(store.read_wem(&nested[1]).unwrap(), streamed);

    let hdr = parse_wem_header(&streamed).unwrap();
    assert_eq!(hdr.format_tag, 0x0001);
    assert_eq!(hdr.sample_rate, 44_100);
    assert_eq!(hdr.channels, 1);
    assert_eq!(hdr.data_size, 4);

    // Empty directory returns NoArchivesFound.
    let empty = TempDir::new("empty");
    assert!(matches!(WwiseAudioStore::open(&empty.0), Err(WwiseError::NoArchivesFound(_))));
}

fn real_bl2_cooked_dir() -> PathBuf {
    let root = std::env::var_os("OPENWILLOW_BL2")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
    ow_core::install::cooked_or_join(&root).unwrap()
}

#[test]
#[ignore = "requires local Borderlands 2 installation"]
fn real_install_indexes_banks_and_resolves_slice_events() {
    let cooked = real_bl2_cooked_dir();
    assert!(cooked.is_dir(), "BL2 CookedPCConsole not found at {}", cooked.display());

    let t0 = Instant::now();
    let store = WwiseAudioStore::open(&cooked).expect("open BL2 WwiseAudioStore");
    let elapsed_ms = t0.elapsed().as_millis();
    eprintln!(
        "WwiseAudioStore::open: {} pcks, {} banks, {} streams, {} distinct events in {} ms",
        store.pck_count(),
        store.bank_count(),
        store.stream_count(),
        store.event_count(),
        elapsed_ms
    );

    assert_eq!(store.pck_count(), 4);
    assert_eq!(store.bank_count(), 100);
    assert_eq!(store.stream_count(), 15_252);
    assert_eq!(store.event_count(), 8_013);
    assert!(elapsed_ms < 250, "indexing took {elapsed_ms} ms, expected < 250 ms");

    let startup = store.find_bank_by_name("Startup_SFX").expect("Startup_SFX bank");
    assert_eq!(startup.version, 62);
    assert_eq!(startup.bank_id, 0xf394_9abc);
    let sanctuary = store.find_bank_by_name("Sanctuary_P_SFX").expect("Sanctuary_P_SFX bank");
    assert_eq!(sanctuary.version, 62);
    assert_eq!(sanctuary.bank_id, 0x425d_3044);

    // Verify 100% of all SwitchCntr (0x06) objects across all 100 base-game banks parse cleanly!
    let mut total_switch_raw = 0usize;
    let mut total_switch_parsed = 0usize;
    for bank in store.banks() {
        total_switch_raw += bank.containers.values().filter(|c| c.kind == HIRC_SWITCH_CNTR).count();
        total_switch_parsed += bank.switch_containers.len();
    }
    eprintln!("Parsed v62 SwitchCntr objects across all 100 banks: {total_switch_parsed}/{total_switch_raw}");
    assert_eq!(total_switch_raw, 995);
    assert_eq!(total_switch_parsed, total_switch_raw, "100% of BL2 SwitchCntr objects must parse strictly");

    // Verify Play_Fs_Walk drops from 147 unfiltered mixed sources to 24 (12 PM_Concrete footsteps + 12 FP armor foley).
    let fs_trace = store
        .resolve_event_trace_with_switches("Ak_Play_Fs_Walk", &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE])
        .expect("Play_Fs_Walk trace");
    assert_eq!(fs_trace.play_action_count, 2);
    assert_eq!(fs_trace.action_layers.len(), 2);
    assert_eq!(fs_trace.action_layers[0].len(), 12, "Action 0 must be 12 FirstPerson + PM_Concrete footsteps");
    assert_eq!(fs_trace.action_layers[1].len(), 12, "Action 1 must be 12 FirstPerson armor foley clips");
    assert_eq!(fs_trace.sources.len(), 24, "Play_Fs_Walk must drop from 147 mixed sources to 24");
    assert_eq!(fs_trace.matched_switches[0].matched_switch, Some(SWITCH_FIRST_PERSON));
    assert_eq!(fs_trace.matched_switches[1].matched_switch, Some(SWITCH_PM_CONCRETE));
    assert_eq!(fs_trace.matched_switches[2].matched_switch, Some(SWITCH_FIRST_PERSON));

    let events = [
        ("Ak_Play_Wep_Pistol_Maliwan_Shot", 5usize, true),
        ("Ak_Play_Door_Wood_Open", 1, true),
        ("Ak_Play_Door_Wood_Close", 1, true),
        ("Ak_Play_Obj_Pickup_Equip_Pistol", 1, true),
        ("Ak_Play_Wep_Pistol_Maliwan_Clip_Out", 1, true),
        ("Ak_Play_Wep_Pistol_Maliwan_Clip_In", 1, true),
        ("Ak_Play_VOSQ_RockPaperGeno_01_EchoX_Marcus", 1, false),
    ];

    for (name, min_sources, expect_in_bank) in events {
        let sources = store.resolve_event_sources(name);
        assert!(
            sources.len() >= min_sources,
            "event {name}: expected >= {min_sources} sources, got {}",
            sources.len()
        );
        for src in &sources {
            if expect_in_bank {
                assert!(src.in_bank, "event {name} source {} expected in_bank", src.source_id);
            } else {
                assert!(!src.in_bank, "event {name} source {} expected streamed", src.source_id);
            }
            let wem = store.read_wem(src).expect("read_wem");
            assert!(wem.starts_with(b"RIFF"), "event {name} source {} missing RIFF header", src.source_id);
            let hdr = parse_wem_header(&wem).expect("parse_wem_header");
            assert_eq!(hdr.format_tag, 0xFFFF, "event {name} expected Wwise Vorbis 0xFFFF");
            assert!(hdr.sample_rate >= 8_000 && hdr.sample_rate <= 96_000);
            assert!(hdr.channels == 1 || hdr.channels == 2);
            let dur = hdr.vorbis_samples.map(|s| f64::from(s) / f64::from(hdr.sample_rate)).unwrap_or(0.0);
            eprintln!(
                "  {name}: bank=0x{:08x} src={} in_bank={} bytes={} {}Hz {}ch dur={}s",
                src.bank_id,
                src.source_id,
                src.in_bank,
                wem.len(),
                hdr.sample_rate,
                hdr.channels,
                ow_core::fmt::fmt_f(dur, 3)
            );
        }
    }
}
