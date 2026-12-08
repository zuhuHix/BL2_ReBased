use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ow_core::fmt::fmt_f;
use ow_core::units::Rotator;

use crate::anim::arms::ArmsAction;
use crate::audio::cues::{
    FOOTSTEP_STRIDE_SECONDS, PlayAudioBridge, PlayAudioCue, SANCTUARY_AMBIENCE_LOOP_TAG, cue_candidates,
    cue_default_gain,
};
use crate::audio::{WAVE_FORMAT_PCM, decode_wem_to_pcm};
use crate::doors::DoorAudioCue;
use crate::draw::DrawPlan;
use crate::loadout::WeaponFamily;
use crate::play::{PlayDrawReport, PlayDrawer};
use crate::render::{Drawer, Lighting};
use crate::sim::{
    LoadoutHudView, PhaselockHudState, ShotView, Simulation, Snapshot, StubWorld, ViewPose, WorldAudioCue,
};
use crate::vfx::PhaselockOrb;

fn blank_snapshot(step: u64) -> Snapshot {
    let mut stub = StubWorld::new();
    let mut snap = stub.step(&[], Duration::from_millis(16)).unwrap();
    snap.step = step;
    snap
}

fn make_loadout_hud(family: WeaponFamily) -> LoadoutHudView {
    LoadoutHudView {
        slot_index: 0,
        slot_count: 4,
        title: "Test Weapon".to_string(),
        manufacturer: "Maliwan".to_string(),
        weapon_type: family.label().to_string(),
        weapon_family: family,
        rarity_name: "Common".to_string(),
        rarity_color: [0.9, 0.9, 0.9],
        ammo_in_clip: Some(12),
        ammo_clip_size: Some(12),
        ammo_reserve: Some(120),
        reloading: false,
        crosshair_bloom: 0.0,
        phaselock_label: "READY".to_string(),
        phaselock: PhaselockHudState::default(),
    }
}

fn make_view(eye: [f32; 3], fly: bool) -> ViewPose {
    ViewPose { eye, rotation: Rotator::default(), fly }
}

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

/// Builds a synthetic `Audio_Banks.pck` containing one bank with multiple Wwise events -> PCM16 `.wem` clips.
fn build_synthetic_audio_banks_pck(entries: &[(&str, &[i16])]) -> Vec<u8> {
    let bank_name = "Synth_Cues_Bank";
    let bank_id = ow_assets::wwise::fnv1_32(bank_name);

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

    for (idx, &(wwise_name, pcm)) in entries.iter().enumerate() {
        let source_id = 1_000u32 + idx as u32;
        let sound_id = 10_000u32 + idx as u32;
        let action_id = 20_000u32 + idx as u32;
        let event_id = ow_assets::wwise::fnv1_32(wwise_name);

        let wav = build_pcm16_wav(48_000, 1, pcm);
        let offset = data.len() as u32;
        data.extend_from_slice(&wav);

        didx.extend_from_slice(&source_id.to_le_bytes());
        didx.extend_from_slice(&offset.to_le_bytes());
        didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());

        // Sound -> in-bank source_id
        hirc_bodies.push(ow_assets::wwise::HIRC_SOUND);
        hirc_bodies.extend_from_slice(&16u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&0u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&source_id.to_le_bytes());

        // Action (Play) -> sound_id
        hirc_bodies.push(ow_assets::wwise::HIRC_ACTION);
        hirc_bodies.extend_from_slice(&17u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&ow_assets::wwise::HIRC_ACTION_PLAY.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&[0, 0, 4]);
        hirc_bodies.extend_from_slice(&bank_id.to_le_bytes());

        // Event -> [action_id]
        hirc_bodies.push(ow_assets::wwise::HIRC_EVENT);
        hirc_bodies.extend_from_slice(&12u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&event_id.to_le_bytes());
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
fn headless_bridge_without_archives_never_panics_and_reports_clean_stats() {
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P");
    let st = bridge.stats();
    assert!(!st.has_output_device);
    assert_eq!(st.resolved_cues, 0);
    assert_eq!(st.prewarmed_clips, 0);
    assert!(!st.ambience_active);
    assert_eq!(st.total_triggered, 0);

    for &cue in PlayAudioCue::ALL {
        assert!(!bridge.trigger(cue));
        assert!(bridge.resolved_event_name(cue).is_none());
    }
    assert!(!bridge.stop_ambience());
}

#[test]
fn every_cue_has_candidates_sane_gain_and_distinct_weapon_family_mapping() {
    let mut labels = BTreeSet::new();
    for &cue in PlayAudioCue::ALL {
        assert!(labels.insert(cue.label()), "duplicate cue label {}", cue.label());
        let cands = cue_candidates(cue);
        assert!(!cands.is_empty(), "cue {:?} must have at least one candidate", cue);
        for &name in cands {
            assert!(!name.is_empty(), "empty candidate in {:?}", cue);
        }
        let gain = cue_default_gain(cue);
        assert!(gain.is_finite() && gain > 0.0 && gain <= 1.0, "bad gain {gain} for {:?}", cue);
    }

    assert_eq!(PlayAudioCue::weapon_fire(WeaponFamily::Pistol), PlayAudioCue::WeaponFirePistol);
    assert_eq!(PlayAudioCue::weapon_fire(WeaponFamily::Smg), PlayAudioCue::WeaponFireSmg);
    assert_eq!(PlayAudioCue::weapon_fire(WeaponFamily::AssaultRifle), PlayAudioCue::WeaponFireAssaultRifle);
    assert_eq!(PlayAudioCue::weapon_fire(WeaponFamily::Shotgun), PlayAudioCue::WeaponFireShotgun);
    assert_eq!(PlayAudioCue::weapon_fire(WeaponFamily::SniperRifle), PlayAudioCue::WeaponFireSniper);
    assert_eq!(PlayAudioCue::weapon_fire(WeaponFamily::Launcher), PlayAudioCue::WeaponFireLauncher);
}

#[test]
fn sync_snapshot_routes_shots_arms_doors_and_phaselock_with_edge_detection() {
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P");

    // 1. Weapon fire uses active WeaponFamily (defaulting to Pistol when loadout_hud is None).
    let mut snap = blank_snapshot(1);
    snap.shot = Some(ShotView { impact: None, age_steps: 0, this_frame: true, damage_known: false });
    snap.arms_action = Some(ArmsAction::Fire);
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::WeaponFirePistol]);

    // Stale shot (this_frame: false) does not re-fire.
    let mut stale_shot = blank_snapshot(2);
    stale_shot.shot = Some(ShotView { impact: None, age_steps: 1, this_frame: false, damage_known: false });
    assert_eq!(bridge.sync_snapshot(&stale_shot, 0.016), 0);

    // SMG shot routed cleanly via loadout_hud.weapon_family.
    let mut smg_shot = blank_snapshot(3);
    smg_shot.shot = Some(ShotView { impact: None, age_steps: 0, this_frame: true, damage_known: false });
    smg_shot.loadout_hud = Some(make_loadout_hud(WeaponFamily::Smg));
    assert_eq!(bridge.sync_snapshot(&smg_shot, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::WeaponFireSmg]);

    // 2. Reload edge detection: fires once when asserted, does NOT machine-gun while held.
    let mut reload = blank_snapshot(4);
    reload.arms_action = Some(ArmsAction::Reload);
    assert_eq!(bridge.sync_snapshot(&reload, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::WeaponReload]);

    // Held on next frame -> suppressed.
    reload.step = 5;
    assert_eq!(bridge.sync_snapshot(&reload, 0.016), 0);

    // Cleared then re-triggered -> fires again.
    assert_eq!(bridge.sync_snapshot(&blank_snapshot(6), 0.016), 0);
    reload.step = 7;
    assert_eq!(bridge.sync_snapshot(&reload, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::WeaponReload]);

    // 3. Equip edge detection + rapid slot switch.
    let mut equip = blank_snapshot(8);
    equip.arms_action = Some(ArmsAction::Equip);
    equip.active_weapon_slot = Some(1);
    assert_eq!(bridge.sync_snapshot(&equip, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::WeaponEquip]);

    // Held on same slot -> suppressed.
    equip.step = 9;
    assert_eq!(bridge.sync_snapshot(&equip, 0.016), 0);

    // Rapid switch to slot 2 on consecutive frame -> triggers!
    equip.step = 10;
    equip.active_weapon_slot = Some(2);
    assert_eq!(bridge.sync_snapshot(&equip, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::WeaponEquip]);

    // 4. Door audio cues (open & close).
    let mut door = blank_snapshot(11);
    door.door_audio_cues = vec![DoorAudioCue::Open, DoorAudioCue::Close];
    assert_eq!(bridge.sync_snapshot(&door, 0.016), 2);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::DoorOpen, PlayAudioCue::DoorClose]);

    // 5. Phaselock cast + active orb + collapse when orb disappears.
    let orb = PhaselockOrb::new([100.0, 200.0, 300.0], 55.0, 5.0).unwrap();
    let mut cast = blank_snapshot(12);
    cast.arms_action = Some(ArmsAction::PhaselockCast);
    cast.phaselock_orb = Some(orb);
    assert_eq!(bridge.sync_snapshot(&cast, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::PhaselockCast]);

    // Held while active -> no double-fire.
    cast.step = 13;
    assert_eq!(bridge.sync_snapshot(&cast, 0.016), 0);

    // Orb disappears -> PhaselockEnd fires once.
    let end_snap = blank_snapshot(14);
    assert_eq!(bridge.sync_snapshot(&end_snap, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::PhaselockEnd]);

    // Next frame still inactive -> no double-fire.
    assert_eq!(bridge.sync_snapshot(&blank_snapshot(15), 0.016), 0);
}

#[test]
fn sync_snapshot_routes_all_world_audio_cues_exhaustively() {
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P");
    let mut snap = blank_snapshot(1);
    snap.world_audio_cues = vec![
        WorldAudioCue::ChestOpen,
        WorldAudioCue::PickupCash,
        WorldAudioCue::PickupAmmo,
        WorldAudioCue::PickupHealth,
        WorldAudioCue::PickupWeapon,
        WorldAudioCue::VendorOpen,
        WorldAudioCue::VendorBuy,
        WorldAudioCue::VendorSell,
        WorldAudioCue::VendorDenied,
        WorldAudioCue::VendorClose,
    ];
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 10);
    assert_eq!(
        bridge.last_frame_cues(),
        &[
            PlayAudioCue::ChestOpen,
            PlayAudioCue::PickupCash,
            PlayAudioCue::PickupAmmo,
            PlayAudioCue::PickupHealth,
            PlayAudioCue::PickupWeapon,
            PlayAudioCue::VendorOpen,
            PlayAudioCue::VendorBuy,
            PlayAudioCue::VendorSell,
            PlayAudioCue::VendorDenied,
            PlayAudioCue::VendorClose,
        ]
    );

    // Subsequent frame with no world cues emits zero cues.
    assert_eq!(bridge.sync_snapshot(&blank_snapshot(2), 0.016), 0);
    assert!(bridge.last_frame_cues().is_empty());
}

fn empty_draw_plan() -> DrawPlan {
    DrawPlan {
        meshes: Vec::new(),
        slots: Vec::new(),
        lightings: Vec::new(),
        batches: Vec::new(),
        dynamic_placements: ow_core::DetMap::new(),
        stats: crate::draw::PlanStats::default(),
    }
}

#[test]
fn play_drawer_with_audio_routes_world_cues_and_computes_clamped_dt() {
    // Default PlayDrawer (headless / --slice-gate / unit tests) keeps audio disabled.
    let silent_report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut silent_drawer = PlayDrawer::new(
        empty_draw_plan(),
        Lighting::viewer(),
        Box::new(|_| Err(String::new())),
        None,
        None,
        None,
        Rc::clone(&silent_report),
    );
    let mut silent_snap = blank_snapshot(1);
    silent_snap.world_audio_cues.push(WorldAudioCue::ChestOpen);
    silent_drawer.snapshot(&silent_snap);
    assert!(silent_report.borrow().audio.is_none());

    // Attached PlayAudioBridge receives world cues and finite, clamped simulation deltas.
    let dir = std::env::temp_dir().join(format!("ow-host-audio-drawer-synth-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let pck = build_synthetic_audio_banks_pck(&[
        ("Play_Chest_Open_01", &[20_000, -20_000, 20_000, -20_000]),
        ("Play_Fs_Walk", &[14_000, -14_000, 14_000, -14_000]),
    ]);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Sanctuary_P");
    let mut drawer = PlayDrawer::new(
        empty_draw_plan(),
        Lighting::viewer(),
        Box::new(|_| Err(String::new())),
        None,
        None,
        None,
        Rc::clone(&report),
    )
    .with_audio(bridge);
    assert_eq!(report.borrow().audio.expect("initial audio stats").total_triggered, 0);

    // Frame 1 with non-zero initial sim_time seeds eye position cleanly (audio_dt = 0.0) and routes ChestOpen.
    let mut snap = blank_snapshot(1);
    snap.sim_time = Duration::from_secs(5);
    snap.view = Some(make_view([0.0, 0.0, 100.0], false));
    snap.world_audio_cues = vec![WorldAudioCue::ChestOpen];
    drawer.snapshot(&snap);
    assert_eq!(report.borrow().audio.unwrap().total_triggered, 1);

    // Walk forward at 200 uu/s over 10 frames x 50 ms = 0.50 s (> 0.42 s stride -> 1 Footstep).
    snap.world_audio_cues.clear();
    let mut x = 0.0f32;
    for step in 2..=11u64 {
        x += 10.0;
        snap.step = step;
        snap.sim_time += Duration::from_millis(50);
        snap.view = Some(make_view([x, 0.0, 100.0], false));
        drawer.snapshot(&snap);
    }
    assert_eq!(report.borrow().audio.unwrap().total_triggered, 2, "expected ChestOpen + 1 Footstep");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sync_snapshot_synthesizes_footstep_stride_jump_and_land_cleanly() {
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P");
    let dt = 0.05f32; // 20 Hz steps -> 9 steps = 0.45 s > 0.42 s stride

    // Frame 0 seeds eye position; no step emitted.
    let mut s = blank_snapshot(1);
    s.view = Some(make_view([0.0, 0.0, 100.0], false));
    assert_eq!(bridge.sync_snapshot(&s, dt), 0);

    // Walk at 200 uu/s along +X for 1.0 s (20 frames). Expect 2 footsteps (at 0.45 s and 0.85 s).
    let mut footsteps = 0usize;
    let mut x = 0.0f32;
    for step in 2..=21 {
        x += 10.0; // 10 uu / 0.05 s = 200 uu/s
        s.step = step;
        s.view = Some(make_view([x, 0.0, 100.0], false));
        let n = bridge.sync_snapshot(&s, dt);
        for &cue in bridge.last_frame_cues() {
            assert_eq!(cue, PlayAudioCue::Footstep);
            footsteps += 1;
        }
        assert_eq!(n, bridge.last_frame_cues().len());
    }
    assert_eq!(footsteps, 2, "expected 2 footsteps over 1.0 s at {FOOTSTEP_STRIDE_SECONDS} s stride");

    // Fly camera moving independently (including vertical offset within teleport guard) must emit zero cues,
    // and toggling fly OFF back to the pawn eye must NOT emit a false jump/land/footstep.
    for step in 22..=40 {
        x += 20.0;
        s.step = step;
        s.view = Some(make_view([x, 0.0, 82.0], true));
        assert_eq!(bridge.sync_snapshot(&s, dt), 0);
    }

    // Re-enter grounded state (+18 uu above last fly position -> would look like +360 uu/s if fly didn't reset last_eye).
    s.step = 41;
    s.view = Some(make_view([x, 0.0, 100.0], false));
    assert_eq!(bridge.sync_snapshot(&s, dt), 0, "fly->grounded snap must not emit false Jump/Land");

    s.step = 42;
    s.view = Some(make_view([x, 0.0, 112.0], false)); // +12 uu / 0.05 s = +240 uu/s -> Jump
    assert_eq!(bridge.sync_snapshot(&s, dt), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::Jump]);

    // Still rising -> no second jump sound.
    s.step = 43;
    s.view = Some(make_view([x, 0.0, 124.0], false));
    assert_eq!(bridge.sync_snapshot(&s, dt), 0);

    // Falling -> arms landing, no sound yet.
    s.step = 44;
    s.view = Some(make_view([x, 0.0, 114.0], false)); // -200 uu/s
    assert_eq!(bridge.sync_snapshot(&s, dt), 0);

    // Touchdown (vz = 0) -> triggers Land once.
    s.step = 45;
    s.view = Some(make_view([x, 0.0, 114.0], false));
    assert_eq!(bridge.sync_snapshot(&s, dt), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::Land]);

    // Standing still next frame -> no repeated Land.
    s.step = 46;
    s.view = Some(make_view([x, 0.0, 114.0], false));
    assert_eq!(bridge.sync_snapshot(&s, dt), 0);

    // Teleport spike (5000 uu in one frame) -> suppressed.
    s.step = 47;
    s.view = Some(make_view([x + 5_000.0, 0.0, 114.0], false));
    assert_eq!(bridge.sync_snapshot(&s, dt), 0);
}

#[test]
fn synthetic_pck_triggers_produce_nonzero_mixed_stereo_pcm_and_ambience_loop() {
    let dir = std::env::temp_dir().join(format!("ow-host-audio-cues-synth-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let pck = build_synthetic_audio_banks_pck(&[
        ("Play_Wep_Pistol_Maliwan_Shot", &[24_000, -24_000, 24_000, -24_000]),
        ("Play_Door_Wood_Open", &[16_000, 16_000, -16_000, -16_000]),
        ("Play_UI_Vending_Buy", &[20_000, -20_000, 20_000, -20_000]),
        ("Play_map_Sanctuary_Wind_Soft_01_lp", &[12_000, 12_000, -12_000, -12_000]),
    ]);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let mut bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Sanctuary_P");
    let st = bridge.stats();
    assert!(!st.has_output_device);
    assert!(st.ambience_active, "Sanctuary map should auto-start ambience loop");
    assert_eq!(st.resolved_cues, 3, "prewarmed pistol + door open + ambience");
    assert_eq!(st.prewarmed_clips, 3);
    assert_eq!(
        bridge.resolved_event_name(PlayAudioCue::SanctuaryAmbience),
        Some("Ak_Play_map_Sanctuary_Wind_Soft_01_lp")
    );

    // Sanctuary ambience loop alone must produce non-zero stereo PCM.
    let mut amb_buf = [0.0f32; 8];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut amb_buf);
    let amb_peak = amb_buf.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
    assert!(amb_peak > 0.01 && amb_peak <= 1.0, "expected non-zero ambience PCM, got peak={amb_peak}");

    // Stop ambience, then verify snapshot gunshot + explicit vendor buy produce non-zero PCM.
    assert!(bridge.stop_ambience());
    assert!(!bridge.stats().ambience_active);
    assert_eq!(bridge.engine().active_voice_count(), 0);

    let mut shot_snap = blank_snapshot(1);
    shot_snap.shot = Some(ShotView { impact: None, age_steps: 0, this_frame: true, damage_known: false });
    assert_eq!(bridge.sync_snapshot(&shot_snap, 0.016), 1);
    assert!(bridge.trigger(PlayAudioCue::VendorBuy));
    assert_eq!(bridge.stats().total_triggered, 2);
    assert_eq!(bridge.resolved_event_name(PlayAudioCue::VendorBuy), Some("Ak_Play_UI_Vending_Buy"));

    let mut sfx_buf = [0.0f32; 8];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut sfx_buf);
    let sfx_peak = sfx_buf.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
    assert!(sfx_peak > 0.1 && sfx_peak <= 1.0, "expected non-zero SFX stereo PCM, got peak={sfx_peak}");
    assert!(sfx_buf.iter().all(|s| s.is_finite()));

    // Non-Sanctuary map should NOT auto-start Sanctuary ambience.
    let other_map = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Glacial_P");
    assert!(!other_map.stats().ambience_active);
    assert!(!other_map.engine().mixer().lock().unwrap().stop_loop(SANCTUARY_AMBIENCE_LOOP_TAG));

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
fn real_install_verifies_every_play_audio_cue_decodes_cleanly() {
    let cooked = real_bl2_cooked_dir();
    assert!(cooked.is_dir(), "BL2 CookedPCConsole not found at {}", cooked.display());

    let t_init = Instant::now();
    let mut bridge = PlayAudioBridge::new_headless(Some(&cooked), 48_000, "Sanctuary_P");
    let init_ms = t_init.elapsed().as_millis();
    let init_stats = bridge.stats();
    eprintln!(
        "PlayAudioBridge::new_headless(\"Sanctuary_P\") initialized in {init_ms} ms: resolved={} prewarmed={} ambience={}",
        init_stats.resolved_cues, init_stats.prewarmed_clips, init_stats.ambience_active
    );
    assert!(init_stats.ambience_active, "Sanctuary ambience loop must activate on Sanctuary_P");
    assert!(init_stats.prewarmed_clips > 0, "core cues must prewarm clips");
    assert!(init_ms < 1_500, "prewarm took {init_ms} ms, expected < 1500 ms");

    // Verify first gunshot hits prewarmed clip cache in < 1 ms.
    let t_shot = Instant::now();
    assert!(bridge.trigger(PlayAudioCue::WeaponFirePistol));
    let shot_us = t_shot.elapsed().as_micros();
    eprintln!("First prewarmed gunshot latency: {shot_us} us");
    assert!(shot_us < 1_000, "first prewarmed gunshot took {shot_us} us, expected < 1000 us");

    // Verify EVERY SINGLE PlayAudioCue variant resolves and decodes cleanly.
    eprintln!(
        "\n{:<26} | {:<42} | {:>4} | {:>9} | {:>7} | {:>6}",
        "CUE", "WINNING BL2 EVENT", "SRCS", "FMT", "DUR(s)", "PEAK"
    );
    eprintln!("{}", "-".repeat(108));

    let mut verified_count = 0usize;
    let mut fallback_candidates_checked = 0usize;
    for &cue in PlayAudioCue::ALL {
        assert!(bridge.trigger(cue), "cue {:?} failed to trigger against real BL2 install", cue);
        let winning = bridge
            .resolved_event_name(cue)
            .expect("winning event must be cached after successful trigger");
        let store = bridge.engine().store().expect("WwiseAudioStore must be open");
        for &cand in cue_candidates(cue) {
            let cand_sources = store.resolve_event_sources(cand);
            assert!(
                !cand_sources.is_empty(),
                "fallback candidate {cand} for cue {:?} resolved 0 sources in real BL2 install",
                cue
            );
            fallback_candidates_checked += 1;
        }
        let sources = store.resolve_event_sources(winning);
        assert!(!sources.is_empty(), "winning event {winning} resolved 0 sources");

        let wem = store.read_wem(&sources[0]).expect("read_wem");
        let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
        assert!(clip.frame_count() > 0, "decoded zero frames for {winning}");
        assert!(clip.samples.iter().all(|s| s.is_finite()), "non-finite PCM sample in {winning}");
        let peak = clip.peak_amplitude();
        assert!(peak > 0.01 && peak <= 2.5, "unexpected peak amplitude {peak} for {winning}");

        eprintln!(
            "{:<26} | {:<42} | {:>4} | {:>5}Hz {}c | {:>7} | {:>6}",
            cue.label(),
            winning,
            sources.len(),
            clip.sample_rate,
            clip.channels,
            fmt_f(clip.duration_seconds(), 3),
            fmt_f(f64::from(peak), 4),
        );
        verified_count += 1;
    }
    assert_eq!(verified_count, PlayAudioCue::ALL.len());

    // Mix 100 ms of stereo 48 kHz audio from the live mixer and verify non-silent finite output.
    let mut mix_buf = vec![0.0f32; 4_800 * 2];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut mix_buf);
    let mix_peak = mix_buf.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
    assert!(mix_buf.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert!(mix_peak > 0.01 && mix_peak <= 1.0, "expected non-zero mixed stereo output, got peak={mix_peak}");
    eprintln!(
        "\nVERIFIED {verified_count}/{} PlayAudioCue variants ({fallback_candidates_checked} primary+fallback candidates resolved); mixed 100 ms stereo peak={}",
        PlayAudioCue::ALL.len(),
        fmt_f(f64::from(mix_peak), 4),
    );
}
