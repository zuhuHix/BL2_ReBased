//! Wave 31 (`w31-zuhu-audio-4map`): 5-map cooked Wwise audio, `WwiseSoundVolume`, music,
//! boss sting, vehicle, VO, and foley completeness audit + hardening E2E tests.
//!
//! Pure synthetic tests run always (CI-safe, zero BL2 install required, zero `wgpu`).
//! Real-install 5-map audit tests are strictly `#[ignore = "requires local BL2 install"]`.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ow_assets::sound_volumes::{
    MapSoundscapeExtraction, ReplicatedAmbientSoundPlacement, SoundVolumeOcclusion,
    WwiseSoundVolumeZone, extract_soundscape_from_package,
};
use ow_assets::wwise::{
    HIRC_ACTION, HIRC_ACTION_PLAY, HIRC_EVENT, HIRC_SOUND, WwiseAudioStore, WwiseLayerMeta,
    WwiseSourceRef, WwiseVoCatalog, fnv1_32,
};
use ow_core::install::cooked_or_join;
use ow_host::audio::cues::{
    BOOM_BEWM_CANNON_FIRE_SFX, BULLYMONG_GROUND_POUND_SFX, BULLYMONG_ICE_BREAK_SFX,
    BULLYMONG_ROAR_SFX, BULLYMONG_ROCK_IMPACT_SFX, CONTAINER_AND_STORY_PREWARM_EVENTS,
    CORE_PREWARM_CUES, EXTENDED_BG_PREWARM_CUES, EYE_RIP_STOLEN_SFX,
    GLACIAL_EYE_RIP_PREWARM_EVENTS, GLACIAL_EYE_RIP_VO_PREWARM_EVENTS, HAMMERLOCK_EYE_FIX_SFX,
    PlayAudioCue, SPRINT_FOOTSTEP_EVENT, STARTER_WEAPON_PREWARM_EVENTS,
    TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM, TITLECARD_FLAVORTEXT_SFX_FLYNT,
    TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK, TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER,
    TITLECARD_SFX_BOOM_BEWM, TITLECARD_SFX_FLYNT, TITLECARD_SFX_HAMMERLOCK,
    TITLECARD_SFX_KNUCKLE_DRAGGER, WeaponManufacturerAudio, ZoneMusicTrack, cue_candidates,
    cue_cooldown_sec, cue_default_gain, cue_switches, cue_switches_for_surface,
    titlecard_sfx_events, weapon_dry_fire_candidates, weapon_equip_candidates,
    weapon_fire_candidates, weapon_reload_candidates, weapon_reload_clip_in_candidates,
    weapon_reload_clip_out_candidates,
};
use ow_host::audio::{
    AIR_ABSORPTION_MAX_LPF_HZ, AIR_ABSORPTION_MIN_LPF_HZ, AudioBus, AudioEngine,
    AudioReverbPreset, DialogLineRequest, DialogQueueState, FootstepSurface,
    IndoorReverbProcessor, OCCLUSION_LPF_MAX_HZ, OCCLUSION_LPF_MIN_HZ, OCCLUSION_MIN_GAIN_SCALE,
    PcmClip, SoundVolumeManager, SpatialAudioListener, VehicleEngineAudioParams,
    VehicleEngineChassis, ambient_cue_for_map, compute_distance_air_absorption_lpf_hz,
    compute_spatial_3d, compute_spatial_gain_pan, footstep_cue_for_surface,
    footstep_surface_for_map, is_periodic_gust_layer, make_seamless_loop_clip,
    map_music_event_candidates, occlusion_gain_scale, occlusion_lpf_cutoff_hz,
    zone_music_track_for_map,
};
use ow_host::loadout::WeaponFamily;
use ow_package::package::Package;

const FIVE_MAPS: &[(&str, &[&str])] = &[
    ("Menumap", &["Menumap.upk"]),
    (
        "Glacial_P",
        &[
            "Glacial_Audio.upk",
            "Glacial_P.upk",
            "Glacial_Dynamic.upk",
            "Glacial_Tundra.upk",
        ],
    ),
    (
        "SouthernShelf_P",
        &[
            "SouthernShelf_Audio.upk",
            "SouthernShelf_P.upk",
            "SouthernShelf_Dynamic.upk",
            "SouthernShelf_Combat.upk",
            "SouthernShelf_Freighter.upk",
            "SouthernShelf_LiarsBerg.upk",
            "SouthernShelf_Tundra.upk",
        ],
    ),
    ("Ice_P", &["Ice_Audio.upk", "Ice_P.upk", "Ice_Dynamic.upk"]),
    (
        "Sanctuary_P",
        &[
            "Sanctuary_Audio.upk",
            "Sanctuary_P.upk",
            "Sanctuary_Dynamic.upk",
            "Sanctuary_Combat.upk",
            "Sanctuary_Side.upk",
            "Sanctuary_Outer.upk",
            "Sanctuary_Land.upk",
        ],
    ),
];

const CUE_GROUPS: &[(&str, &[PlayAudioCue])] = &[
    ("ALL", PlayAudioCue::ALL),
    ("ALL_CH2", PlayAudioCue::ALL_CH2),
    ("ALL_WD6", PlayAudioCue::ALL_WD6),
    ("ALL_P5_13", PlayAudioCue::ALL_P5_13),
    ("ALL_W10", PlayAudioCue::ALL_W10),
    ("ALL_W14", PlayAudioCue::ALL_W14),
    ("ALL_W20", PlayAudioCue::ALL_W20),
    ("ALL_W24", PlayAudioCue::ALL_W24),
];

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("{prefix}_{}_{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn synth_pcm16_wav(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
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

fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

fn build_synth_banks_pck(entries: &[(&str, &[i16])]) -> Vec<u8> {
    let bank_id = 0x1122_3344u32;
    let mut didx = Vec::new();
    let mut data = Vec::new();
    let mut hirc_items = Vec::new();
    for (idx, (event_name, samples)) in entries.iter().enumerate() {
        let wav = synth_pcm16_wav(48_000, samples);
        let src_id = 900_000u32 + idx as u32;
        let snd_id = 910_000u32 + idx as u32;
        let act_id = 920_000u32 + idx as u32;
        let evt_id = fnv1_32(event_name);
        let off = data.len() as u32;
        didx.extend_from_slice(&src_id.to_le_bytes());
        didx.extend_from_slice(&off.to_le_bytes());
        didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());
        data.extend_from_slice(&wav);

        let mut snd = Vec::new();
        snd.extend_from_slice(&snd_id.to_le_bytes());
        snd.extend_from_slice(&0x0004_0001u32.to_le_bytes());
        snd.extend_from_slice(&0u32.to_le_bytes()); // in-bank
        snd.extend_from_slice(&src_id.to_le_bytes());
        hirc_items.push((HIRC_SOUND, snd));

        let mut act = Vec::new();
        act.extend_from_slice(&act_id.to_le_bytes());
        act.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
        act.extend_from_slice(&snd_id.to_le_bytes());
        act.extend_from_slice(&[0u8; 7]);
        hirc_items.push((HIRC_ACTION, act));

        let mut evt = Vec::new();
        evt.extend_from_slice(&evt_id.to_le_bytes());
        evt.extend_from_slice(&1u32.to_le_bytes());
        evt.extend_from_slice(&act_id.to_le_bytes());
        hirc_items.push((HIRC_EVENT, evt));
    }

    let mut bank = Vec::new();
    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());
    push_chunk(&mut bank, b"BKHD", &bkhd);
    push_chunk(&mut bank, b"DIDX", &didx);
    push_chunk(&mut bank, b"DATA", &data);
    let mut hirc = Vec::new();
    hirc.extend_from_slice(&(hirc_items.len() as u32).to_le_bytes());
    for (kind, body) in hirc_items {
        hirc.push(kind);
        hirc.extend_from_slice(&(body.len() as u32).to_le_bytes());
        hirc.extend_from_slice(&body);
    }
    push_chunk(&mut bank, b"HIRC", &hirc);

    let mut pck = Vec::new();
    pck.extend_from_slice(b"AKPK");
    pck.extend_from_slice(&0u32.to_le_bytes()); // header_size patched below
    pck.extend_from_slice(&1u32.to_le_bytes()); // version
    let lang_lut_size = 4u32 + 8 + 8; // 1 lang ("SFX")
    let bank_lut_size = 4u32 + 20;
    let empty_lut_size = 4u32;
    pck.extend_from_slice(&lang_lut_size.to_le_bytes());
    pck.extend_from_slice(&bank_lut_size.to_le_bytes());
    pck.extend_from_slice(&empty_lut_size.to_le_bytes());
    pck.extend_from_slice(&empty_lut_size.to_le_bytes());
    // Language LUT
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&12u32.to_le_bytes()); // string offset from start of lang lut
    pck.extend_from_slice(&0u32.to_le_bytes()); // lang id 0
    for ch in "SFX\0".encode_utf16() {
        pck.extend_from_slice(&ch.to_le_bytes());
    }
    let bank_entry_offset_pos = pck.len() + 4 + 12;
    // Bank LUT
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&bank_id.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes()); // blocksize
    pck.extend_from_slice(&(bank.len() as u32).to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes()); // start block patched below
    pck.extend_from_slice(&0u32.to_le_bytes()); // lang id 0
    // Empty streams & externals LUTs
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    let bank_offset = pck.len() as u32;
    let header_size = bank_offset - 8;
    pck[4..8].copy_from_slice(&header_size.to_le_bytes());
    pck[bank_entry_offset_pos..bank_entry_offset_pos + 4]
        .copy_from_slice(&bank_offset.to_le_bytes());
    pck.extend_from_slice(&bank);
    pck
}

// ============================================================================
// Pure synthetic tests (CI-safe, zero BL2 install, zero wgpu)
// ============================================================================

#[test]
fn synthetic_all_5_map_music_ambience_and_footstep_routing() {
    for &(map, expected_track, expect_combat, expected_amb, expected_fs) in &[
        ("Menumap", ZoneMusicTrack::Menumap, false, None, FootstepSurface::Dirt),
        ("Glacial_P", ZoneMusicTrack::Glacial, true, Some(PlayAudioCue::GlacialAmbience), FootstepSurface::Snow),
        ("SouthernShelf_P", ZoneMusicTrack::SouthernShelf, true, Some(PlayAudioCue::GlacialAmbience), FootstepSurface::Snow),
        ("Ice_P", ZoneMusicTrack::Glacial, true, Some(PlayAudioCue::GlacialAmbience), FootstepSurface::Snow),
        ("Sanctuary_P", ZoneMusicTrack::Sanctuary, true, Some(PlayAudioCue::SanctuaryAmbience), FootstepSurface::Concrete),
    ] {
        let (amb_cands, com_cands) = map_music_event_candidates(map);
        assert!(!amb_cands.is_empty(), "{map} must have ambient music candidates");
        assert_eq!(!com_cands.is_empty(), expect_combat, "{map} combat music mismatch");
        assert_eq!(zone_music_track_for_map(map), expected_track, "{map} track mismatch");
        assert_eq!(ambient_cue_for_map(map), expected_amb, "{map} ambience mismatch");
        let fs = footstep_surface_for_map(map);
        assert_eq!(fs, expected_fs, "{map} footstep surface mismatch");
        let fs_cue = footstep_cue_for_surface(fs);
        assert!(!cue_candidates(fs_cue).is_empty());
        assert!(!cue_switches_for_surface(fs_cue, fs).is_empty());
    }

    // Ice_P specifically includes Ak_Play_Music_Act1_Ice as primary.
    let (ice_amb, ice_com) = map_music_event_candidates("maps/ice_p.upk");
    assert_eq!(ice_amb[0], "Ak_Play_Music_Act1_Ice");
    assert!(!ice_com.is_empty());
}

#[test]
fn synthetic_wave31_upgraded_cue_candidates_are_well_formed() {
    for &(label, cues) in CUE_GROUPS {
        for &cue in cues {
            let cands = cue_candidates(cue);
            assert!(!cands.is_empty(), "[{label}] {cue:?} has empty candidates");
            let mut seen = BTreeSet::new();
            for &c in cands {
                assert!(!c.trim().is_empty(), "[{label}] {cue:?} has blank candidate");
                assert!(
                    seen.insert(c),
                    "[{label}] {cue:?} has duplicate candidate {c}"
                );
            }
            let gain = cue_default_gain(cue);
            assert!(gain.is_finite() && gain > 0.0 && gain <= 1.5, "{cue:?} bad gain {gain}");
            let cd = cue_cooldown_sec(cue);
            assert!(cd.is_finite() && cd >= 0.0, "{cue:?} bad cooldown {cd}");
        }
    }

    // Key Wave 31 bank-verified primary promotions.
    assert_eq!(cue_candidates(PlayAudioCue::SanctuaryMusic)[0], "Ak_Play_Music_Act1_Sanctuary");
    assert_eq!(cue_candidates(PlayAudioCue::LowHealthWarning)[0], "Ak_Play_UI_Alert_CoOp_Buddy_Down");
    assert_eq!(cue_candidates(PlayAudioCue::ShieldSpikeZap)[0], "Ak_Play_FX_Player_Shield_Spike_Shock");
    assert_eq!(cue_candidates(PlayAudioCue::SlotMachineSpin)[0], "Ak_Play_Obj_SlotMachine_Pull_Lever");
    assert_eq!(cue_candidates(PlayAudioCue::SlotMachineJackpot)[0], "Ak_Play_Obj_SlotMachine_Jackpot_Fanfare");
    assert_eq!(cue_candidates(PlayAudioCue::MoxxiTipChime)[0], "Ak_Play_Ep5_Moxxi_Tip_Jar");
    assert_eq!(cue_candidates(PlayAudioCue::BarrelLeakHiss)[0], "Ak_Play_Mon_Loader_Hot_Tank_Leak");
    assert_eq!(cue_candidates(PlayAudioCue::PileSmash)[0], "Ak_Play_Obj_BullyMong_Pile_Open");
    assert_eq!(cue_candidates(PlayAudioCue::PhaselockRuinBurst)[0], "Ak_Play_FX_Maya_Ruin");
    assert_eq!(cue_candidates(PlayAudioCue::CloudKillAcid)[0], "Ak_Play_FX_Siren_CloudKill");
    assert_eq!(cue_candidates(PlayAudioCue::QuickChangeChime)[0], "Ak_Play_UI_Customization_Open");
    assert_eq!(cue_candidates(PlayAudioCue::SkillRespecWhoosh)[0], "Ak_Play_UI_Customization_Reset_Skills");
    assert_eq!(cue_candidates(PlayAudioCue::SuicidePsychoBeep)[0], "Ak_Play_Wep_Grenade_Suicide_Timer");
    assert_eq!(cue_candidates(PlayAudioCue::ShieldRechargeHum)[0], "Ak_Play_UI_Shield_Power_Up");
    assert_eq!(cue_candidates(PlayAudioCue::LowHealthHeartbeat)[0], "Ak_Play_FX_Player_Down_State");
    assert_eq!(cue_candidates(PlayAudioCue::SecondWindSurge)[0], "Ak_Play_UI_HUD_Second_Wind");
    assert_eq!(cue_candidates(PlayAudioCue::VendorBuybackChime)[0], "Ak_Play_UI_Vending_Buy");
}

#[test]
fn synthetic_pcm_clip_nan_inf_and_zero_duration_safety() {
    let dirty = PcmClip {
        sample_rate: 48_000,
        channels: 1,
        samples: vec![0.0, f32::NAN, 0.4, f32::INFINITY, -0.7, f32::NEG_INFINITY],
    };
    assert!((dirty.peak_amplitude() - 0.7).abs() < 1e-6);

    let resampled = dirty.resample(24_000);
    assert!(resampled.samples.iter().all(|s| s.is_finite()));

    let zero_rate = PcmClip {
        sample_rate: 0,
        channels: 2,
        samples: vec![0.25, -0.25],
    };
    assert_eq!(zero_rate.duration_seconds(), 0.0);
    assert!(zero_rate.resample(48_000).samples.is_empty());
    assert_eq!(make_seamless_loop_clip(&zero_rate), zero_rate);

    let mut long_dirty = vec![0.25_f32; 48_000];
    long_dirty[10] = f32::NAN;
    long_dirty[47_990] = f32::INFINITY;
    let looped = make_seamless_loop_clip(&PcmClip {
        sample_rate: 48_000,
        channels: 1,
        samples: long_dirty,
    });
    assert!(looped.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn synthetic_dialog_queue_zero_and_non_finite_duration_safety() {
    let mut q = DialogQueueState::new();
    let req = DialogLineRequest {
        line_id: 1,
        speaker: "Claptrap".into(),
        subtitle_text: "test".into(),
        portrait_hint: None,
        wem_source_id: None,
        ak_event_id: None,
        event_name: Some("Ak_Play_VO_Test_Line".into()),
        fallback_duration_sec: f32::NAN,
        is_echo: false,
        priority: 1,
        ..Default::default()
    };
    let empty = Arc::new(PcmClip {
        sample_rate: 48_000,
        channels: 1,
        samples: Vec::new(),
    });
    let _ = q.enqueue(req, Some(empty));
    let active = q.active_dialog().expect("active fallback line");
    assert!(active.total_duration_sec.is_finite() && active.total_duration_sec > 0.0);

    // Attaching a zero-sample clip returns false without corrupting timers.
    let zero_clip = Arc::new(PcmClip {
        sample_rate: 0,
        channels: 1,
        samples: vec![0.1; 100],
    });
    assert!(!q.attach_decoded_clip(1, zero_clip));
    assert!(q.active_dialog().expect("still active").remaining_sec.is_finite());

    // Advance with NaN / negative / huge finite dt never corrupts state.
    for dt in [f32::NAN, -3.0, f32::NEG_INFINITY, f32::INFINITY, 0.0, 100.0] {
        let _ = q.advance(dt);
    }
    assert!(!q.is_active());
}

#[test]
fn synthetic_spatial_attenuation_lpf_reverb_and_vehicle_edge_cases() {
    let listener = SpatialAudioListener::default();
    let nan_mix = compute_spatial_3d(&listener, [f64::NAN, 0.0, 0.0], 100.0, 1000.0, 1.0);
    assert!(!nan_mix.is_audible());
    assert_eq!(compute_spatial_gain_pan(&listener, [0.0, 100.0, 0.0], f32::NAN, 50.0, 500.0), (0.0, 0.0));
    // inner_radius > max_dist stays bounded and monotonic inside max_dist.
    let clamped_mix = compute_spatial_3d(&listener, [0.0, 100.0, 0.0], 2000.0, 500.0, 0.8);
    assert!(clamped_mix.is_audible() && (clamped_mix.attenuation - 1.0).abs() < 1e-6);

    assert_eq!(compute_distance_air_absorption_lpf_hz(f32::NAN), AIR_ABSORPTION_MAX_LPF_HZ);
    assert_eq!(compute_distance_air_absorption_lpf_hz(f32::INFINITY), AIR_ABSORPTION_MIN_LPF_HZ);
    assert_eq!(occlusion_lpf_cutoff_hz(0.0), OCCLUSION_LPF_MAX_HZ);
    assert_eq!(occlusion_lpf_cutoff_hz(1.0), OCCLUSION_LPF_MIN_HZ);
    assert_eq!(occlusion_lpf_cutoff_hz(f32::NAN), OCCLUSION_LPF_MAX_HZ);
    assert_eq!(occlusion_gain_scale(1.0), OCCLUSION_MIN_GAIN_SCALE);

    let mut rev = IndoorReverbProcessor::new(0);
    rev.set_effect_name(Some("AkEffect_Interior_LG_Cave"));
    assert_eq!(rev.preset(), AudioReverbPreset::CaveIce);
    let (l, r) = rev.process_frame(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25);
    assert!(l.is_finite() && r.is_finite());

    let veh = VehicleEngineAudioParams::from_vehicle_state(
        VehicleEngineChassis::BanditTechnical,
        f32::NAN,
        f32::INFINITY,
        true,
        f32::NEG_INFINITY,
    );
    assert!(veh.rpm_pitch_hz.is_finite() && veh.turbo_whine_gain.is_finite() && veh.skid_screech_gain.is_finite());
}

#[test]
fn synthetic_async_pending_loop_occlusion_and_music_slot_preservation() {
    let tmp = TempDirGuard::new("ow_w31_audio");
    let tone = vec![8_192i16; 256];
    let pck = build_synth_banks_pck(&[
        ("Play_Test_Amb_Loop", &tone),
        ("Play_Test_Music_Valid", &tone),
    ]);
    fs::write(tmp.0.join("Audio_Banks.pck"), &pck).expect("write synth pck");

    let mut engine = AudioEngine::new_headless(Some(&tmp.0), 48_000).with_async_decode(true);
    assert!(engine.play_looping_event_on_bus_with_switches(
        "test_occ_loop",
        "Ak_Play_Test_Amb_Loop",
        &[],
        0.5,
        AudioBus::Sfx,
    ));
    // Set occlusion BEFORE async decode completes — must persist through drain!
    assert!(engine.set_loop_occlusion("test_occ_loop", 0.75));
    let _ = engine.drain_async_decodes();
    let occ = engine
        .mixer()
        .lock()
        .expect("mixer lock")
        .loop_occlusion("test_occ_loop");
    assert_eq!(occ, Some(0.75), "pending loop occlusion must survive async decode");

    // Failed music event must NOT clobber previously active valid track metadata.
    assert!(engine.set_ambient_music_event("Ak_Play_Test_Music_Valid", 0.6));
    assert_eq!(engine.music_state().ambient_event(), Some("Ak_Play_Test_Music_Valid"));
    assert!(!engine.set_ambient_music_event("Ak_Play_NonExistent_Music", 0.9));
    assert_eq!(engine.music_state().ambient_event(), Some("Ak_Play_Test_Music_Valid"));
}

#[test]
fn synthetic_sound_volume_manager_and_gust_classifier_safety() {
    // Non-looping multi-child RanSeqCntr (like Ice_P's Ak_Play_Exp_Elemental_Explosive_MED) must
    // classify as periodic one-shot, never a continuous buzzing loop.
    let exp_meta = WwiseLayerMeta {
        action_id: 1,
        target_id: 2,
        is_ran_seq_container: true,
        is_random_playlist: false,
        is_infinite_loop: false,
        layer_sound_count: 5,
        is_looping_hint: false,
    };
    let dummy_srcs = [WwiseSourceRef {
        source_id: 1,
        bank_id: 1,
        in_bank: false,
    }];
    assert!(is_periodic_gust_layer(&dummy_srcs, Some(&exp_meta), Some(1.0)));

    let mut mgr = SoundVolumeManager::new();
    mgr.set_soundscape(MapSoundscapeExtraction {
        sound_volumes: vec![WwiseSoundVolumeZone {
            level: "Test_P".into(),
            actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_1".into(),
            name: "WwiseSoundVolume_1".into(),
            location: [0.0, 0.0, 0.0],
            midpoint_uu: [0.0, 0.0, 0.0],
            radius_uu: 1000.0,
            bounds_min: Some([-1000.0, -1000.0, -1000.0]),
            bounds_max: Some([1000.0, 1000.0, 1000.0]),
            convex_hulls: Vec::new(),
            ambient_sound_event: Some("Ak_Play_Interior_Test".into()),
            ambient_sound_event_path: None,
            reverb_effect: Some("AkEffect_Interior_MD_Room".into()),
            effect_sound_bank: None,
            auto_play: false,
            occluded_volumes: vec![SoundVolumeOcclusion {
                sound_volume_path: None,
                max_occlusion: 1.0,
                fade_distance: 100.0,
                fade_in: true,
                external_fade: false,
            }],
            suppressed_environments: Vec::new(),
        }],
        replicated_ambient_sounds: vec![ReplicatedAmbientSoundPlacement {
            level: "Test_P".into(),
            actor_path: "TheWorld.PersistentLevel.WillowReplicatedAmbientSound_0".into(),
            name: "WillowReplicatedAmbientSound_0".into(),
            location: [0.0, 0.0, 0.0],
            play_event: Some("Ak_Play_Ext_Wind_Test".into()),
            play_event_path: None,
            stop_event: None,
            enabled: true,
            max_attenuation_radius: Some(f32::NAN),
            min_duration_sec: None,
            max_duration_sec: None,
        }],
    });
    let mut engine = AudioEngine::new_headless(None, 48_000);
    // Non-finite listener eye & dt must not panic or poison state.
    let _ = mgr.update(&SpatialAudioListener { eye: [f64::NAN, 0.0, 0.0], ..Default::default() }, f32::NAN, &mut engine, f32::NAN);
    let _ = mgr.update(&SpatialAudioListener::default(), f32::INFINITY, &mut engine, -1.0);
    assert_eq!(mgr.active_reverb_effect(), Some("AkEffect_Interior_MD_Room"));
    assert!(mgr.interior_blend().is_finite());
    mgr.stop_all(&mut engine);
}

// ============================================================================
// Real-install 5-map completeness audit tests (run with --ignored)
// ============================================================================

fn bl2_root_from_env() -> Option<PathBuf> {
    for var in ["OPENWILLOW_BL2", "BL2_DIR", "BL2_PATH", "BORDERLANDS2_DIR", "OW_COOKED_DIR"] {
        if let Ok(val) = std::env::var(var) {
            let p = PathBuf::from(val);
            if p.join("Audio_Banks.pck").is_file() {
                return p.parent().and_then(Path::parent).map(Path::to_path_buf);
            }
            if let Ok(cooked) = cooked_or_join(&p)
                && cooked.join("Audio_Banks.pck").is_file()
            {
                return Some(p);
            }
        }
    }
    None
}

fn cooked_dir_from_env() -> Option<PathBuf> {
    for var in ["OPENWILLOW_BL2", "BL2_DIR", "BL2_PATH", "BORDERLANDS2_DIR", "OW_COOKED_DIR"] {
        if let Ok(val) = std::env::var(var) {
            let p = PathBuf::from(val);
            if p.join("Audio_Banks.pck").is_file() {
                return Some(p);
            }
            if let Ok(cooked) = cooked_or_join(&p)
                && cooked.join("Audio_Banks.pck").is_file()
            {
                return Some(cooked);
            }
        }
    }
    None
}

fn collect_ak_events(pkg: &Package) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for exp in &pkg.exports {
        let cls = pkg.object(exp.class).map(|o| o.name.as_str()).unwrap_or("");
        if cls.eq_ignore_ascii_case("AkEvent") {
            let leaf = exp.name.trim();
            if !leaf.is_empty() && !leaf.eq_ignore_ascii_case("Default__AkEvent") {
                out.insert(leaf.to_string());
            }
        }
    }
    for imp in &pkg.imports {
        if imp.class_name.eq_ignore_ascii_case("AkEvent") {
            let leaf = imp.name.trim();
            if !leaf.is_empty() && !leaf.eq_ignore_ascii_case("Default__AkEvent") {
                out.insert(leaf.to_string());
            }
        }
    }
    out
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_wave31_all_play_audio_cues_resolve_on_primary() {
    let root = bl2_root_from_env().expect("set OPENWILLOW_BL2 to BL2 install");
    let cooked = cooked_dir_from_env().expect("set OPENWILLOW_BL2 to BL2 install");
    let store = WwiseAudioStore::open(&cooked).expect("open WwiseAudioStore");
    let vo_catalog = WwiseVoCatalog::discover(&root, None);

    let mut total = 0usize;
    let mut primary = 0usize;
    let mut fallback = 0usize;
    let mut unresolved = 0usize;

    for &(label, cues) in CUE_GROUPS {
        let mut g_prim = 0usize;
        for &cue in cues {
            total += 1;
            let cands = cue_candidates(cue);
            let switches = cue_switches(cue);
            let mut hit = None;
            for (idx, &cand) in cands.iter().enumerate() {
                let srcs = store.resolve_event_sources_with_switches(cand, switches);
                if !srcs.is_empty() {
                    hit = Some((idx, cand));
                    break;
                }
                if cue.is_npc_voice()
                    && !vo_catalog
                        .resolve_vo_event_sources_with_delivery_tags(cand)
                        .is_empty()
                {
                    hit = Some((idx, cand));
                    break;
                }
            }
            match hit {
                Some((0, _)) => {
                    primary += 1;
                    g_prim += 1;
                }
                Some((idx, cand)) => {
                    fallback += 1;
                    println!("  FALLBACK [{label}] {cue:?}: idx={idx} {cand}");
                }
                None => {
                    unresolved += 1;
                    println!("  UNRESOLVED [{label}] {cue:?}: tried {cands:?}");
                }
            }
        }
        println!("  [{label}]: {g_prim}/{} primary", cues.len());
    }

    println!("WAVE31 PlayAudioCue TOTAL: total={total} primary={primary} fallback={fallback} unresolved={unresolved}");
    assert_eq!(unresolved, 0, "zero unresolved PlayAudioCue entries required");
    assert_eq!(fallback, 0, "all PlayAudioCue entries must resolve on primary candidate");
    assert_eq!(primary, total);
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_wave31_5map_cooked_events_sound_volumes_music_boss_vo_foley() {
    let root = bl2_root_from_env().expect("set OPENWILLOW_BL2 to BL2 install");
    let cooked = cooked_dir_from_env().expect("set OPENWILLOW_BL2 to BL2 install");
    let store = WwiseAudioStore::open(&cooked).expect("open WwiseAudioStore");
    let vo_catalog = WwiseVoCatalog::discover(&root, None);

    println!(
        "STORE: pcks={} banks={} streams={} events={} bank_events={} | VO: archives={} banks={} streams={}",
        store.pck_count(),
        store.bank_count(),
        store.stream_count(),
        store.event_count(),
        store.bank_event_count(),
        vo_catalog.archive_count(),
        vo_catalog.bank_count(),
        vo_catalog.stream_count(),
    );

    let mut total_playable_ak = 0usize;
    let mut total_unresolved_ak = 0usize;
    let mut total_vols = 0usize;
    let mut total_vol_events_ok = 0usize;
    let mut total_reps = 0usize;
    let mut total_rep_events_ok = 0usize;

    for &(map_name, pkgs) in FIVE_MAPS {
        let (amb_music, com_music) = map_music_event_candidates(map_name);
        assert!(
            amb_music.iter().any(|c| !store.resolve_event_sources(c).is_empty()),
            "{map_name} ambient music failed to resolve"
        );
        if map_name != "Menumap" {
            assert!(
                com_music.iter().any(|c| !store.resolve_event_sources(c).is_empty()),
                "{map_name} combat music failed to resolve"
            );
        }

        let mut ak_events = BTreeSet::new();
        let mut vols = 0usize;
        let mut vol_with_ev = 0usize;
        let mut vol_ok = 0usize;
        let mut reps = 0usize;
        let mut rep_with_ev = 0usize;
        let mut rep_ok = 0usize;

        for &pkg_name in pkgs {
            let pkg = Package::load(&cooked.join(pkg_name)).expect("load map package");
            ak_events.extend(collect_ak_events(&pkg));
            let ss = extract_soundscape_from_package(&pkg, pkg_name);
            vols += ss.sound_volumes.len();
            for z in &ss.sound_volumes {
                if let Some(ev) = z.ambient_sound_event.as_deref() {
                    vol_with_ev += 1;
                    if !store.resolve_event_sources(ev).is_empty() {
                        vol_ok += 1;
                    }
                }
            }
            reps += ss.replicated_ambient_sounds.len();
            for r in &ss.replicated_ambient_sounds {
                if let Some(ev) = r.play_event.as_deref() {
                    rep_with_ev += 1;
                    if !store.resolve_event_sources(ev).is_empty() {
                        rep_ok += 1;
                    }
                }
            }
        }

        let mut sfx_ok = 0usize;
        let mut vo_ok = 0usize;
        let mut stop_like = 0usize;
        let mut unres = 0usize;
        for ev in &ak_events {
            let low = ev.to_ascii_lowercase();
            if !store.resolve_event_sources(ev).is_empty() {
                sfx_ok += 1;
            } else if !vo_catalog
                .resolve_vo_event_sources_with_delivery_tags(ev)
                .is_empty()
            {
                vo_ok += 1;
            } else if low.contains("stop")
                || low.contains("pause")
                || low.contains("resume")
                || low.contains("mute")
            {
                stop_like += 1;
            } else {
                unres += 1;
            }
        }

        println!(
            "  {map_name}: ak={} (sfx_ok={sfx_ok}, vo_ok={vo_ok}, stop={stop_like}, unres={unres}) | vol={vols} ev_ok={vol_ok}/{vol_with_ev} | rep={reps} ev_ok={rep_ok}/{rep_with_ev}",
            ak_events.len()
        );
        assert_eq!(unres, 0, "{map_name} had unresolved non-stop AkEvents");
        assert_eq!(vol_ok, vol_with_ev, "{map_name} had unresolved WwiseSoundVolume event");
        assert_eq!(rep_ok, rep_with_ev, "{map_name} had unresolved WillowReplicatedAmbientSound event");

        total_playable_ak += sfx_ok + vo_ok;
        total_unresolved_ak += unres;
        total_vols += vols;
        total_vol_events_ok += vol_ok;
        total_reps += reps;
        total_rep_events_ok += rep_ok;
    }

    // Story / boss titlecards / prewarm lists / weapon matrix
    let story_events = [
        SPRINT_FOOTSTEP_EVENT,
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
        assert!(!store.resolve_event_sources(ev).is_empty(), "missing story/boss event {ev}");
    }
    assert_eq!(
        titlecard_sfx_events("knuckledragger"),
        Some((TITLECARD_SFX_KNUCKLE_DRAGGER, TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER))
    );
    for &(ev, _) in GLACIAL_EYE_RIP_VO_PREWARM_EVENTS {
        assert!(!vo_catalog.resolve_vo_event_sources_with_delivery_tags(ev).is_empty());
    }
    for (label, list) in [
        ("STARTER_WEAPON", STARTER_WEAPON_PREWARM_EVENTS),
        ("GLACIAL_EYE_RIP", GLACIAL_EYE_RIP_PREWARM_EVENTS),
        ("CONTAINER_STORY", CONTAINER_AND_STORY_PREWARM_EVENTS),
    ] {
        for &(ev, _) in list {
            assert!(!store.resolve_event_sources(ev).is_empty(), "{label} missing {ev}");
        }
    }
    for (label, list) in [
        ("CORE_PREWARM", CORE_PREWARM_CUES),
        ("EXTENDED_BG", EXTENDED_BG_PREWARM_CUES),
    ] {
        for &(cue, _) in list {
            let sw = cue_switches(cue);
            assert!(
                cue_candidates(cue)
                    .iter()
                    .any(|c| !store.resolve_event_sources_with_switches(c, sw).is_empty()),
                "{label} missing {cue:?}"
            );
        }
    }

    let families = [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ];
    let mfrs = [
        WeaponManufacturerAudio::Unknown,
        WeaponManufacturerAudio::Bandit,
        WeaponManufacturerAudio::Dahl,
        WeaponManufacturerAudio::Hyperion,
        WeaponManufacturerAudio::Jakobs,
        WeaponManufacturerAudio::Maliwan,
        WeaponManufacturerAudio::Tediore,
        WeaponManufacturerAudio::Torgue,
        WeaponManufacturerAudio::Vladof,
    ];
    for fam in families {
        assert!(weapon_dry_fire_candidates(fam).iter().any(|c| !store.resolve_event_sources(c).is_empty()));
        assert!(weapon_equip_candidates(fam).iter().any(|c| !store.resolve_event_sources(c).is_empty()));
        for mfr in mfrs {
            for is_etech in [false, true] {
                assert!(
                    !store
                        .resolve_event_sources(weapon_fire_candidates(fam, mfr, is_etech)[0])
                        .is_empty(),
                    "primary weapon fire missing for {fam:?}/{mfr:?}/etech={is_etech}"
                );
            }
            assert!(weapon_reload_candidates(fam, mfr).iter().any(|c| !store.resolve_event_sources(c).is_empty()));
            assert!(weapon_reload_clip_out_candidates(fam, mfr).iter().any(|c| !store.resolve_event_sources(c).is_empty()));
            assert!(weapon_reload_clip_in_candidates(fam, mfr).iter().any(|c| !store.resolve_event_sources(c).is_empty()));
        }
    }

    println!(
        "WAVE31 5-MAP TOTAL: playable_ak={total_playable_ak} unres_ak={total_unresolved_ak} vols={total_vols} vol_ev_ok={total_vol_events_ok} reps={total_reps} rep_ev_ok={total_rep_events_ok}"
    );
}
