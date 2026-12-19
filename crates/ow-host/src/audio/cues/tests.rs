use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ow_assets::wwise::{
    SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE, SWITCH_THIRD_PERSON, known_switch_name,
};
use ow_core::fmt::fmt_f;
use ow_core::units::Rotator;

use crate::anim::arms::ArmsAction;
use crate::audio::cues::{
    FOOTSTEP_STRIDE_SECONDS, PlayAudioBridge, PlayAudioCue, SANCTUARY_AMBIENCE_LOOP_TAG, WeaponAudioProfile,
    WeaponManufacturerAudio, cue_candidates, cue_default_gain, cue_switches, is_etech_weapon,
    weapon_equip_candidates, weapon_fire_candidates, weapon_reload_candidates,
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
        WorldAudioCue::InventoryOpen,
        WorldAudioCue::InventoryClose,
        WorldAudioCue::InventoryEquip,
        WorldAudioCue::InventoryDrop,
    ];
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 14);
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
            PlayAudioCue::InventoryOpen,
            PlayAudioCue::InventoryClose,
            PlayAudioCue::InventoryEquip,
            PlayAudioCue::InventoryDrop,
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

    // Verify EVERY SINGLE PlayAudioCue variant resolves with verified switches and decodes cleanly.
    eprintln!(
        "\n{:<26} | {:<42} | {:<25} | {:<32} | {:>5} | {:>10} | {:>7} | {:>6}",
        "CUE", "SELECTED AKEVENT", "BANK", "SWITCHES MATCHED", "SRCS", "RATE/CH", "DUR(ms)", "PEAK"
    );
    eprintln!("{}", "-".repeat(172));

    let fmt_switches = |trace: &ow_assets::wwise::EventResolutionTrace| -> String {
        if trace.matched_switches.is_empty() {
            return "-".to_string();
        }
        let mut parts = Vec::new();
        for ms in &trace.matched_switches {
            let sw_label = ms
                .matched_switch
                .and_then(known_switch_name)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    ms.matched_switch
                        .map(|id| format!("0x{id:08x}"))
                        .unwrap_or_else(|| "all".to_string())
                });
            if !parts.contains(&sw_label) {
                parts.push(sw_label);
            }
        }
        parts.join("+")
    };

    let mut verified_count = 0usize;
    let mut fallback_candidates_checked = 0usize;
    for &cue in PlayAudioCue::ALL {
        assert!(bridge.trigger(cue), "cue {:?} failed to trigger against real BL2 install", cue);
        let winning = bridge
            .resolved_event_name(cue)
            .expect("winning event must be cached after successful trigger");
        let switches = cue_switches(cue);
        let store = bridge.engine().store().expect("WwiseAudioStore must be open");
        for &cand in cue_candidates(cue) {
            let cand_sources = store.resolve_event_sources_with_switches(cand, switches);
            assert!(
                !cand_sources.is_empty(),
                "fallback candidate {cand} for cue {:?} resolved 0 sources in real BL2 install",
                cue
            );
            fallback_candidates_checked += 1;
        }
        let trace = store
            .resolve_event_trace_with_switches(winning, switches)
            .expect("winning event must produce trace");
        assert!(!trace.sources.is_empty(), "winning event {winning} resolved 0 sources");

        // Ensure no switch-equipped cue ever falls back to ThirdPerson!
        for ms in &trace.matched_switches {
            assert_ne!(
                ms.matched_switch,
                Some(SWITCH_THIRD_PERSON),
                "cue {:?} ({winning}) must not select ThirdPerson",
                cue
            );
        }

        let wem = store.read_wem(&trace.sources[0]).expect("read_wem");
        let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
        assert!(clip.frame_count() > 0, "decoded zero frames for {winning}");
        assert!(clip.samples.iter().all(|s| s.is_finite()), "non-finite PCM sample in {winning}");
        let peak = clip.peak_amplitude();
        assert!(peak > 0.01 && peak <= 2.5, "unexpected peak amplitude {peak} for {winning}");

        let bank_label = trace
            .bank_name
            .clone()
            .unwrap_or_else(|| format!("0x{:08x}", trace.bank_id));
        let sw_str = fmt_switches(&trace);
        eprintln!(
            "{:<26} | {:<42} | {:<25} | {:<32} | {:>5} | {:>5}Hz {}c | {:>7} | {:>6}",
            cue.label(),
            winning,
            bank_label,
            sw_str,
            trace.sources.len(),
            clip.sample_rate,
            clip.channels,
            fmt_f(clip.duration_seconds() * 1_000.0, 1),
            fmt_f(f64::from(peak), 4),
        );
        verified_count += 1;
    }
    assert_eq!(verified_count, PlayAudioCue::ALL.len());

    // Verify Footstep / Jump / Land surface filtering reduction against real Audio_Banks.pck!
    {
        let store = bridge.engine().store().expect("store");
        let fs_walk = store
            .resolve_event_trace_with_switches("Ak_Play_Fs_Walk", &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE])
            .unwrap();
        assert_eq!(fs_walk.action_layers.len(), 2);
        assert_eq!(fs_walk.action_layers[0].len(), 12, "Play_Fs_Walk Act0 must be 12 PM_Concrete steps");
        assert_eq!(fs_walk.action_layers[1].len(), 12, "Play_Fs_Walk Act1 must be 12 FP armor foley");
        assert_eq!(fs_walk.sources.len(), 24, "Play_Fs_Walk must drop from 147 mixed sources to 24");

        let fs_jump = store
            .resolve_event_trace_with_switches("Ak_Play_Fs_Jump", &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE])
            .unwrap();
        assert_eq!(fs_jump.sources.len(), 8, "Play_Fs_Jump must drop from 40 mixed sources to 8");

        let fs_land = store
            .resolve_event_trace_with_switches("Ak_Play_Fs_Land", &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE])
            .unwrap();
        assert_eq!(fs_land.sources.len(), 8, "Play_Fs_Land must drop from 43 mixed sources to 8");

        // Compare both Phaselock miss Wwise events side-by-side in Audio_Banks.pck:
        // OnLiftFailed (FizzleOut) -> Ak_Play_FX_Maya_Phaselock_False_Start vs Phaselock_Impact -> Ak_Play_FX_Player_Phaselock_Miss.
        eprintln!("\nPHASELOCK MISS EVENT COMPARISON (Audio_Banks.pck):");
        for ev in [
            "Ak_Play_FX_Maya_Phaselock_False_Start",
            "Ak_Play_FX_Player_Phaselock_Miss",
        ] {
            let trace = store
                .resolve_event_trace_with_switches(ev, &[SWITCH_FIRST_PERSON])
                .unwrap_or_else(|| panic!("{ev} must resolve in Audio_Banks.pck"));
            let wem = store.read_wem(&trace.sources[0]).expect("read_wem");
            let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
            eprintln!(
                "  {:<42} | bank={:<26} | srcs={} | {}Hz {}c | dur={} ms | peak={}",
                ev,
                trace.bank_name.as_deref().unwrap_or("-"),
                trace.sources.len(),
                clip.sample_rate,
                clip.channels,
                fmt_f(clip.duration_seconds() * 1_000.0, 1),
                fmt_f(f64::from(clip.peak_amplitude()), 4),
            );
        }
    }

    // Verify Maya's 4 rolled starter loadout slots (Fire, Reload, Equip)!
    let loadout = crate::loadout::roll_starter_loadout(
        &cooked,
        crate::loadout::DEFAULT_LOADOUT_SEED,
        crate::loadout::DEFAULT_LOADOUT_LEVEL,
        None,
    );
    assert_eq!(loadout.len(), 4);
    eprintln!(
        "\n{:<32} | {:<42} | {:<14} | {:<20} | {:>5} | {:>10} | {:>7} | {:>6}",
        "STARTER SLOT / ACTION", "SELECTED AKEVENT", "BANK", "SWITCHES", "SRCS", "RATE/CH", "DUR(ms)", "PEAK"
    );
    eprintln!("{}", "-".repeat(156));
    for (idx, slot) in loadout.slots.iter().enumerate() {
        let profile = WeaponAudioProfile {
            family: slot.weapon_type,
            manufacturer: WeaponManufacturerAudio::parse(&slot.manufacturer),
            is_etech: is_etech_weapon(&slot.display_name, slot.weapon_type.label(), &slot.rarity_name),
        };
        if idx == 0 {
            assert!(
                profile.is_etech,
                "Starter [1] {:?} ({:?}) must be detected as E-Tech",
                slot.display_name, slot.manufacturer
            );
        }
        let actions: [(&str, &[&str]); 3] = [
            ("Fire", weapon_fire_candidates(profile.family, profile.manufacturer, profile.is_etech)),
            ("Reload", weapon_reload_candidates(profile.family, profile.manufacturer)),
            ("Equip", weapon_equip_candidates(profile.family)),
        ];
        for (act_label, cands) in actions {
            let store = bridge.engine().store().expect("store");
            let winning = cands[0];
            if idx == 0 && act_label == "Fire" {
                assert_eq!(winning, "Ak_Play_Wep_Pistol_Alien_Shot");
            }
            let trace = store
                .resolve_event_trace_with_switches(winning, &[SWITCH_FIRST_PERSON])
                .unwrap_or_else(|| panic!("starter slot {idx} {act_label} ({winning}) failed to resolve"));
            for ms in &trace.matched_switches {
                assert_eq!(ms.matched_switch, Some(SWITCH_FIRST_PERSON));
            }
            let wem = store.read_wem(&trace.sources[0]).expect("read_wem");
            let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
            let peak = clip.peak_amplitude();
            assert!(peak > 0.01 && peak <= 2.5);
            let tag = format!("[{}] {} ({})", idx + 1, slot.display_name, act_label);
            let bank_label = trace.bank_name.clone().unwrap_or_default();
            eprintln!(
                "{:<32} | {:<42} | {:<14} | {:<20} | {:>5} | {:>5}Hz {}c | {:>7} | {:>6}",
                tag,
                winning,
                bank_label,
                fmt_switches(&trace),
                trace.sources.len(),
                clip.sample_rate,
                clip.channels,
                fmt_f(clip.duration_seconds() * 1_000.0, 1),
                fmt_f(f64::from(peak), 4),
            );
        }
    }

    // Exhaustively verify EVERY (family, manufacturer, is_etech) candidate across Fire, Reload, and Equip!
    let all_families = [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ];
    let all_mfgs = [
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
    let mut weapon_events_verified: BTreeSet<&'static str> = BTreeSet::new();
    {
        let store = bridge.engine().store().expect("store");
        for fam in all_families {
            for &ev in weapon_equip_candidates(fam) {
                weapon_events_verified.insert(ev);
            }
            for mfg in all_mfgs {
                for is_etech in [false, true] {
                    for &ev in weapon_fire_candidates(fam, mfg, is_etech) {
                        weapon_events_verified.insert(ev);
                    }
                }
                for &ev in weapon_reload_candidates(fam, mfg) {
                    weapon_events_verified.insert(ev);
                }
            }
        }
        for &ev in &weapon_events_verified {
            let trace = store
                .resolve_event_trace_with_switches(ev, &[SWITCH_FIRST_PERSON])
                .unwrap_or_else(|| panic!("weapon event {ev} resolved 0 sources in real BL2 install"));
            for ms in &trace.matched_switches {
                assert_ne!(ms.matched_switch, Some(SWITCH_THIRD_PERSON), "{ev} selected ThirdPerson");
            }
            let wem = store.read_wem(&trace.sources[0]).expect("read_wem");
            let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
            assert!(clip.peak_amplitude() > 0.01 && clip.samples.iter().all(|s| s.is_finite()));
        }
    }

    // Mix 100 ms of stereo 48 kHz audio from the live mixer and verify non-silent finite output.
    let mut mix_buf = vec![0.0f32; 4_800 * 2];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut mix_buf);
    let mix_peak = mix_buf.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
    assert!(mix_buf.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
    assert!(mix_peak > 0.01 && mix_peak <= 1.0, "expected non-zero mixed stereo output, got peak={mix_peak}");
    eprintln!(
        "\nVERIFIED {verified_count}/{} PlayAudioCue variants ({fallback_candidates_checked} cue candidates + {} distinct per-weapon Fire/Reload/Equip events); mixed 100 ms stereo peak={}",
        PlayAudioCue::ALL.len(),
        weapon_events_verified.len(),
        fmt_f(f64::from(mix_peak), 4),
    );
}

#[test]
fn per_weapon_fire_reload_equip_and_etech_attribution_unit_tests() {
    // 1. E-Tech detection: Starter [1] "Resolute Dart" is E-Tech; "Standard Pistol" must NOT false-positive on "dart".
    assert!(is_etech_weapon("Resolute Dart", "Pistol", "Epic"));
    assert!(is_etech_weapon("Expeditious Spiker", "Pistol", "E-Tech"));
    assert!(is_etech_weapon("Sublime Plasma Caster", "SMG", "Rare"));
    assert!(is_etech_weapon("Feral Blaster", "Assault Rifle", "E-Tech"));
    assert!(is_etech_weapon("Critical Splatgun", "Shotgun", "E-Tech"));
    assert!(is_etech_weapon("Auditing Railer", "Sniper Rifle", "E-Tech"));
    assert!(is_etech_weapon("Derp PBFG", "Launcher", "E-Tech"));
    assert!(!is_etech_weapon("Standard Pistol", "Pistol", "Common"));
    assert!(!is_etech_weapon("Smooth SMG", "SMG", "Common"));
    assert!(!is_etech_weapon("Filled Scarab", "Assault Rifle", "Common"));
    assert!(!is_etech_weapon("Top-notch Octo", "Shotgun", "Rare"));

    // 2. Manufacturer parsing.
    assert_eq!(WeaponManufacturerAudio::parse("Vladof"), WeaponManufacturerAudio::Vladof);
    assert_eq!(WeaponManufacturerAudio::parse("maliwan"), WeaponManufacturerAudio::Maliwan);
    assert_eq!(WeaponManufacturerAudio::parse("Bandit"), WeaponManufacturerAudio::Bandit);
    assert_eq!(WeaponManufacturerAudio::parse("BT"), WeaponManufacturerAudio::Bandit);
    assert_eq!(WeaponManufacturerAudio::parse("Tediore"), WeaponManufacturerAudio::Tediore);
    assert_eq!(WeaponManufacturerAudio::parse("UnknownCo"), WeaponManufacturerAudio::Unknown);

    // 3. Exact per-weapon candidates for Maya's 4 starter slots + Sniper + Launcher.
    assert_eq!(
        weapon_fire_candidates(WeaponFamily::Pistol, WeaponManufacturerAudio::Vladof, true)[0],
        "Ak_Play_Wep_Pistol_Alien_Shot"
    );
    assert_eq!(
        weapon_fire_candidates(WeaponFamily::Pistol, WeaponManufacturerAudio::Vladof, false)[0],
        "Ak_Play_Wep_Pistol_Vladof_Shot"
    );
    assert_eq!(
        weapon_reload_candidates(WeaponFamily::Pistol, WeaponManufacturerAudio::Vladof)[0],
        "Ak_Play_Wep_Pistol_Vladof_Clip_In"
    );
    assert_eq!(
        weapon_fire_candidates(WeaponFamily::Smg, WeaponManufacturerAudio::Maliwan, false)[0],
        "Ak_Play_Wep_SMG_Maliwan_Shot_Short"
    );
    assert_eq!(
        weapon_fire_candidates(WeaponFamily::AssaultRifle, WeaponManufacturerAudio::Jakobs, false)[0],
        "Ak_Play_Wep_Rifle_Jakobs_Shot"
    );
    assert_eq!(
        weapon_reload_candidates(WeaponFamily::AssaultRifle, WeaponManufacturerAudio::Jakobs)[0],
        "Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_In"
    );
    assert_eq!(
        weapon_fire_candidates(WeaponFamily::Shotgun, WeaponManufacturerAudio::Tediore, false)[0],
        "Ak_Play_Wep_Shotgun_Tediore_Shot"
    );
    assert_eq!(
        weapon_reload_candidates(WeaponFamily::Shotgun, WeaponManufacturerAudio::Tediore)[0],
        "Ak_Play_Wep_Shotgun_Tediore_Reload_Throw"
    );
    assert_eq!(
        weapon_equip_candidates(WeaponFamily::Shotgun)[0],
        "Ak_Play_Obj_Pickup_Equip_Shotgun"
    );
    assert_eq!(
        weapon_fire_candidates(WeaponFamily::SniperRifle, WeaponManufacturerAudio::Jakobs, false)[0],
        "Ak_Play_wep_Sniper_Jakobs_shot"
    );
    assert_eq!(
        weapon_reload_candidates(WeaponFamily::SniperRifle, WeaponManufacturerAudio::Jakobs)[0],
        "Ak_Play_Wep_Sniper_Jakobs_Reload_Insert"
    );
    assert_eq!(
        weapon_equip_candidates(WeaponFamily::Launcher)[0],
        "Ak_Play_Obj_Pickup_Equip_RL"
    );

    // 4. Cue switches: movement cues require FirstPerson + PM_Concrete; weapon/phaselock cues require FirstPerson.
    assert_eq!(cue_switches(PlayAudioCue::Footstep), &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE]);
    assert_eq!(cue_switches(PlayAudioCue::Jump), &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE]);
    assert_eq!(cue_switches(PlayAudioCue::Land), &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE]);
    assert_eq!(cue_switches(PlayAudioCue::WeaponFirePistol), &[SWITCH_FIRST_PERSON]);
    assert_eq!(cue_switches(PlayAudioCue::PhaselockMiss), &[SWITCH_FIRST_PERSON]);
    assert_eq!(
        cue_candidates(PlayAudioCue::PhaselockMiss),
        &["Ak_Play_FX_Maya_Phaselock_False_Start", "Ak_Play_FX_Player_Phaselock_Miss"]
    );
}

#[test]
fn sync_snapshot_routes_per_weapon_fire_reload_and_equip_on_synthetic_pck() {
    let dir = std::env::temp_dir().join(format!("ow-host-audio-per-weapon-synth-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let pck = build_synthetic_audio_banks_pck(&[
        ("Play_Wep_Pistol_Alien_Shot", &[22_000, -22_000, 22_000, -22_000]),
        ("Play_Wep_Pistol_Vladof_Clip_In", &[18_000, -18_000, 18_000, -18_000]),
        ("Play_Obj_Pickup_Equip_Pistol", &[15_000, -15_000, 15_000, -15_000]),
        ("Play_Wep_Shotgun_Tediore_Shot", &[26_000, -26_000, 26_000, -26_000]),
        ("Play_Wep_Shotgun_Tediore_Reload_Throw", &[19_000, -19_000, 19_000, -19_000]),
        ("Play_Obj_Pickup_Equip_Shotgun", &[16_000, -16_000, 16_000, -16_000]),
        ("Play_FX_Maya_Phaselock_False_Start", &[20_000, -20_000, 20_000, -20_000]),
    ]);
    fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

    let mut bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Sanctuary_P");

    // Slot 0: Starter [1] Vladof E-Tech "Resolute Dart" Pistol
    let mut dart_hud = make_loadout_hud(WeaponFamily::Pistol);
    dart_hud.title = "Resolute Dart".to_string();
    dart_hud.manufacturer = "Vladof".to_string();

    let mut snap = blank_snapshot(1);
    snap.loadout_hud = Some(dart_hud.clone());
    snap.shot = Some(ShotView { impact: None, age_steps: 0, this_frame: true, damage_known: false });
    assert_eq!(bridge.sync_snapshot(&snap, 0.016), 1);
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Pistol_Alien_Shot"));

    // Reload Starter [1] -> Vladof Pistol Clip_In
    let mut reload_snap = blank_snapshot(2);
    reload_snap.loadout_hud = Some(dart_hud);
    reload_snap.arms_action = Some(ArmsAction::Reload);
    assert_eq!(bridge.sync_snapshot(&reload_snap, 0.016), 1);
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Pistol_Vladof_Clip_In"));

    // Switch to Slot 3: Tediore Shotgun -> Equip_Shotgun, Fire Tediore Shotgun, Reload Tediore Throw
    let mut sg_hud = make_loadout_hud(WeaponFamily::Shotgun);
    sg_hud.slot_index = 3;
    sg_hud.title = "Top-notch Octo".to_string();
    sg_hud.manufacturer = "Tediore".to_string();

    let mut eq_snap = blank_snapshot(3);
    eq_snap.active_weapon_slot = Some(3);
    eq_snap.loadout_hud = Some(sg_hud.clone());
    eq_snap.arms_action = Some(ArmsAction::Equip);
    assert_eq!(bridge.sync_snapshot(&eq_snap, 0.016), 1);
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Obj_Pickup_Equip_Shotgun"));

    let mut sg_fire = blank_snapshot(4);
    sg_fire.loadout_hud = Some(sg_hud.clone());
    sg_fire.shot = Some(ShotView { impact: None, age_steps: 0, this_frame: true, damage_known: false });
    assert_eq!(bridge.sync_snapshot(&sg_fire, 0.016), 1);
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Shotgun_Tediore_Shot"));

    let mut sg_reload = blank_snapshot(5);
    sg_reload.loadout_hud = Some(sg_hud);
    sg_reload.arms_action = Some(ArmsAction::Reload);
    assert_eq!(bridge.sync_snapshot(&sg_reload, 0.016), 1);
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Shotgun_Tediore_Reload_Throw"));

    // Explicit PhaselockMiss cue trigger + WorldAudioCue::PhaselockMiss + ArmsAction::PhaselockMiss deduplication
    assert!(bridge.trigger(PlayAudioCue::PhaselockMiss));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_FX_Maya_Phaselock_False_Start"));

    // Both ArmsAction::PhaselockMiss AND WorldAudioCue::PhaselockMiss in the same snapshot must fire ONCE,
    // never twice and never PhaselockCast!
    let mut pl_miss = blank_snapshot(6);
    pl_miss.arms_action = Some(ArmsAction::PhaselockMiss);
    pl_miss.world_audio_cues.push(WorldAudioCue::PhaselockMiss);
    assert_eq!(bridge.sync_snapshot(&pl_miss, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::PhaselockMiss]);
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_FX_Maya_Phaselock_False_Start"));

    // Holding ArmsAction::PhaselockMiss on the following frame must NOT re-trigger audio.
    let mut pl_miss_held = blank_snapshot(7);
    pl_miss_held.arms_action = Some(ArmsAction::PhaselockMiss);
    assert_eq!(bridge.sync_snapshot(&pl_miss_held, 0.016), 0);
    assert!(bridge.last_frame_cues().is_empty());

    // After clearing back to Idle, a fresh ArmsAction::PhaselockMiss alone (GameplayWorld without loadout) fires ONCE.
    assert_eq!(bridge.sync_snapshot(&blank_snapshot(8), 0.016), 0);
    let mut pl_miss_arms_only = blank_snapshot(9);
    pl_miss_arms_only.arms_action = Some(ArmsAction::PhaselockMiss);
    assert_eq!(bridge.sync_snapshot(&pl_miss_arms_only, 0.016), 1);
    assert_eq!(bridge.last_frame_cues(), &[PlayAudioCue::PhaselockMiss]);
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_FX_Maya_Phaselock_False_Start"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wd6_ui_weapon_reload_phase_and_wood_footstep_cues_have_unique_labels_gains_and_switches() {
    use crate::audio::cues::{
        ReloadPhase, cue_switches_for_surface, surface_movement_switches, weapon_dry_fire_candidates,
        weapon_reload_bolt_rack_candidates, weapon_reload_phase_candidates,
    };
    use crate::audio::{FootstepSurface, footstep_cue_for_surface};
    use ow_assets::wwise::{SWITCH_PM_ICE, SWITCH_PM_WATER, SWITCH_PM_WOOD};

    assert_eq!(PlayAudioCue::MENU_CLICK, PlayAudioCue::MenuSelect);

    // Every label across ALL + ALL_CH2 + ALL_WD6 must be globally unique.
    let mut labels = BTreeSet::new();
    for &cue in PlayAudioCue::ALL
        .iter()
        .chain(PlayAudioCue::ALL_CH2.iter())
        .chain(PlayAudioCue::ALL_WD6.iter())
    {
        assert!(labels.insert(cue.label()), "duplicate cue label {}", cue.label());
    }

    const EXPECTED_WD6: &[PlayAudioCue] = &[
        PlayAudioCue::MenuHover,
        PlayAudioCue::MenuSelect,
        PlayAudioCue::MenuBack,
        PlayAudioCue::MenuError,
        PlayAudioCue::WeaponDryFire,
        PlayAudioCue::ReloadMagOut,
        PlayAudioCue::ReloadMagIn,
        PlayAudioCue::ReloadBoltRack,
        PlayAudioCue::FootstepWood,
        PlayAudioCue::FootstepIce,
        PlayAudioCue::FootstepWater,
    ];
    for &cue in EXPECTED_WD6 {
        assert!(PlayAudioCue::ALL_WD6.contains(&cue), "missing {cue:?} from PlayAudioCue::ALL_WD6");
        let cands = cue_candidates(cue);
        assert!(!cands.is_empty(), "{cue:?} must have non-empty candidates");
        assert!(cands.iter().all(|c| !c.is_empty()), "empty candidate in {cue:?}");
        let gain = cue_default_gain(cue);
        assert!(
            gain.is_finite() && gain > 0.0 && gain <= 1.0,
            "invalid default gain {gain:?} for {cue:?}"
        );
    }

    // Menu UI predicate + ScopeZoom cues.
    for cue in [
        PlayAudioCue::MenuHover,
        PlayAudioCue::MenuSelect,
        PlayAudioCue::MenuBack,
        PlayAudioCue::MenuError,
        PlayAudioCue::UiClick,
    ] {
        assert!(cue.is_ui_menu(), "{cue:?} should satisfy is_ui_menu()");
        assert!(!cue.is_footstep());
        assert_eq!(cue_switches(cue), &[SWITCH_FIRST_PERSON]);
    }
    for cue in [PlayAudioCue::ScopeZoomIn, PlayAudioCue::ScopeZoomOut, PlayAudioCue::WeaponDryFire] {
        assert!(!cue.is_ui_menu());
        assert!(!cue.is_footstep());
        assert_eq!(cue_switches(cue), &[SWITCH_FIRST_PERSON]);
    }

    // Surface footsteps & movement switches for Wood, Ice, and Water.
    assert!(PlayAudioCue::FootstepWood.is_footstep());
    assert!(PlayAudioCue::FootstepIce.is_footstep());
    assert!(PlayAudioCue::FootstepWater.is_footstep());
    assert_eq!(footstep_cue_for_surface(FootstepSurface::Wood), PlayAudioCue::FootstepWood);
    assert_eq!(footstep_cue_for_surface(FootstepSurface::Ice), PlayAudioCue::FootstepIce);
    assert_eq!(footstep_cue_for_surface(FootstepSurface::Water), PlayAudioCue::FootstepWater);
    assert_eq!(cue_switches(PlayAudioCue::FootstepWood), &[SWITCH_FIRST_PERSON, SWITCH_PM_WOOD]);
    assert_eq!(cue_switches(PlayAudioCue::FootstepIce), &[SWITCH_FIRST_PERSON, SWITCH_PM_ICE]);
    assert_eq!(cue_switches(PlayAudioCue::FootstepWater), &[SWITCH_FIRST_PERSON, SWITCH_PM_WATER]);
    assert_eq!(
        surface_movement_switches(FootstepSurface::Wood),
        &[SWITCH_FIRST_PERSON, SWITCH_PM_WOOD]
    );
    assert_eq!(
        cue_switches_for_surface(PlayAudioCue::Jump, FootstepSurface::Wood),
        &[SWITCH_FIRST_PERSON, SWITCH_PM_WOOD]
    );
    assert_eq!(
        cue_switches_for_surface(PlayAudioCue::Land, FootstepSurface::Water),
        &[SWITCH_FIRST_PERSON, SWITCH_PM_WATER]
    );

    // Per-family dry-fire and per-(family, manufacturer, phase) reload selectors must all be non-empty.
    let all_families = [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ];
    let all_mfgs = [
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
    let all_phases = [ReloadPhase::MagOut, ReloadPhase::MagIn, ReloadPhase::BoltRack];

    assert_eq!(ReloadPhase::MagOut.cue(), PlayAudioCue::ReloadMagOut);
    assert_eq!(ReloadPhase::MagIn.cue(), PlayAudioCue::ReloadMagIn);
    assert_eq!(ReloadPhase::BoltRack.cue(), PlayAudioCue::ReloadBoltRack);
    assert_eq!(ReloadPhase::MagOut.label(), "mag_out");
    assert_eq!(ReloadPhase::MagIn.label(), "mag_in");
    assert_eq!(ReloadPhase::BoltRack.label(), "bolt_rack");

    for fam in all_families {
        let dry = weapon_dry_fire_candidates(fam);
        assert!(!dry.is_empty(), "missing dry-fire candidates for {fam:?}");
        for mfg in all_mfgs {
            assert!(!weapon_reload_bolt_rack_candidates(fam, mfg).is_empty());
            for phase in all_phases {
                let cands = weapon_reload_phase_candidates(fam, mfg, phase);
                assert!(
                    !cands.is_empty(),
                    "missing reload phase {phase:?} candidates for {fam:?}/{mfg:?}"
                );
            }
        }
    }
}

#[test]
fn wd6_classify_footstep_surface_covers_all_surfaces_and_avoids_false_positives() {
    use crate::audio::{FootstepSurface, classify_footstep_surface, try_classify_footstep_surface};

    // Wood walkways, bridges, decks, planks, docks (Sanctuary & Liar's Berg).
    for name in [
        "PM_Wood",
        "PhysMat_Wood",
        "MI_Sanctuary_Wood_Bridge_01",
        "SM_LiarsBerg_WoodWalkway_02",
        "Boardwalk_Planks_03",
        "Timber_Dock_Pier",
        "Wooden_Porch_Floor",
        "SM_Glacial_WoodBridge_01",
        "SM_Painting_Wood_Floor",
    ] {
        assert_eq!(
            classify_footstep_surface(name),
            FootstepSurface::Wood,
            "expected Wood for {name:?}"
        );
    }

    // Snow & Ice (distinct, with Frozen_Lake / IceLake -> Ice and Glacial_Snow -> Snow).
    for name in ["PM_Snow", "PhysMat_Snow", "SM_Glacial_SnowDrift_01", "Tundra_Snow_Path", "Glacial_Floor_01"] {
        assert_eq!(
            classify_footstep_surface(name),
            FootstepSurface::Snow,
            "expected Snow for {name:?}"
        );
    }
    for name in ["PM_Ice", "PhysMat_Ice", "MI_Glacial_IceLake", "SM_Frozen_Lake_01", "Icy_Cliff_Path"] {
        assert_eq!(
            classify_footstep_surface(name),
            FootstepSurface::Ice,
            "expected Ice for {name:?}"
        );
    }

    // Metal, Concrete, Dirt, Water.
    for name in [
        "PM_Metal_Solid",
        "SM_Hyperion_Catwalk_01",
        "MI_Metal_Grate",
        "Steel_Plate_Ramp",
        "SM_Service_MetalFloor",
    ] {
        assert_eq!(
            classify_footstep_surface(name),
            FootstepSurface::Metal,
            "expected Metal for {name:?}"
        );
    }
    for name in [
        "PM_Concrete",
        "MI_Sanctuary_Concrete_Plaza",
        "Asphalt_Road_01",
        "Stone_Cobble_02",
        "M_Office_Concrete",
    ] {
        assert_eq!(
            classify_footstep_surface(name),
            FootstepSurface::Concrete,
            "expected Concrete for {name:?}"
        );
    }
    for name in [
        "PM_Dirt",
        "Terrain_Dirt_Path",
        "MI_Grass_Mud_01",
        "Gravel_Trail_03",
        "SM_Template_Dirt",
    ] {
        assert_eq!(
            classify_footstep_surface(name),
            FootstepSurface::Dirt,
            "expected Dirt for {name:?}"
        );
    }
    for name in [
        "PM_Water",
        "PhysMat_Water",
        "M_Water_Puddle_01",
        "Ocean_Water_Plane",
        "River_Stream_02",
        "Sludge_Pool_01",
    ] {
        assert_eq!(
            classify_footstep_surface(name),
            FootstepSurface::Water,
            "expected Water for {name:?}"
        );
    }

    // Unrecognized / empty names: try_classify returns None, classify defaults cleanly to Concrete.
    assert_eq!(try_classify_footstep_surface(""), None);
    assert_eq!(try_classify_footstep_surface("SM_Generic_Prop_01"), None);
    assert_eq!(classify_footstep_surface(""), FootstepSurface::Concrete);
    assert_eq!(classify_footstep_surface("SM_Generic_Prop_01"), FootstepSurface::Concrete);
}

#[test]
fn wd6_synthetic_pck_triggers_menu_scope_dry_fire_reload_phases_and_dynamic_wood_footsteps() {
    use crate::audio::FootstepSurface;
    use crate::audio::cues::ReloadPhase;
    use ow_assets::wwise::{
        HIRC_ACTION, HIRC_ACTION_PLAY, HIRC_EVENT, HIRC_SOUND, HIRC_SWITCH_CNTR,
        SWITCH_GROUP_GROUND_TEXTURES, SWITCH_PM_WOOD, fnv1_32,
    };

    // 1. Headless without archives: all new UX/weapon triggers degrade silently without panicking.
    let mut no_bank = PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P");
    for &cue in PlayAudioCue::ALL_WD6 {
        assert!(!no_bank.trigger_cue(cue));
    }
    assert!(!no_bank.trigger_scope_zoom(true));
    assert!(!no_bank.trigger_scope_zoom(false));
    assert!(!no_bank.trigger_weapon_dry_fire(WeaponFamily::Pistol));
    assert!(!no_bank.trigger_weapon_reload_phase(WeaponAudioProfile::default(), ReloadPhase::BoltRack));

    // 2. Synthetic bank with UI, Scope, DryFire, ReloadPhase, and a Ground_Textures SwitchCntr for Wood vs Concrete.
    let dir = std::env::temp_dir().join(format!("ow-host-wd6-cues-synth-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let bank_id = fnv1_32("Synth_WD6_Cues_Bank");
    let flat_entries: &[(&str, &[i16])] = &[
        ("Play_UI_Generic_InGame_Movement", &[10_000, -10_000]),
        ("Play_UI_Generic_InGame_Select", &[14_000, -14_000]),
        ("Play_UI_Generic_Back", &[12_000, -12_000]),
        ("Play_Obj_Button_Fail", &[16_000, -16_000]),
        ("Play_Wep_Scope_Zoom_In", &[13_000, -13_000]),
        ("Play_Wep_Scope_Zoom_Out", &[11_000, -11_000]),
        ("Play_Wep_Pistol_Dry_Fire", &[18_000, -18_000]),
        ("Play_Wep_Sniper_Jakobs_Reload_Bolt_Back", &[15_000, -15_000]),
        ("Play_Wep_Sniper_Jakobs_Reload_Insert", &[17_000, -17_000]),
        ("Play_Wep_Sniper_Jakobs_Reload_Bolt_Forward", &[19_000, -19_000]),
    ];

    let mut didx = Vec::new();
    let mut data = Vec::new();
    let mut hirc_bodies = Vec::new();
    let mut hirc_count = 0u32;

    for (idx, &(ev_name, pcm)) in flat_entries.iter().enumerate() {
        let source_id = 4_000u32 + idx as u32;
        let sound_id = 40_000u32 + idx as u32;
        let action_id = 50_000u32 + idx as u32;
        let wav = build_pcm16_wav(48_000, 1, pcm);
        let offset = data.len() as u32;
        data.extend_from_slice(&wav);
        didx.extend_from_slice(&source_id.to_le_bytes());
        didx.extend_from_slice(&offset.to_le_bytes());
        didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());

        hirc_bodies.push(HIRC_SOUND);
        hirc_bodies.extend_from_slice(&16u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&0u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&source_id.to_le_bytes());

        hirc_bodies.push(HIRC_ACTION);
        hirc_bodies.extend_from_slice(&17u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&[0, 0, 4]);
        hirc_bodies.extend_from_slice(&bank_id.to_le_bytes());

        hirc_bodies.push(HIRC_EVENT);
        hirc_bodies.extend_from_slice(&12u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&fnv1_32(ev_name).to_le_bytes());
        hirc_bodies.extend_from_slice(&1u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
        hirc_count += 3;
    }

    // Add Ground_Textures SwitchCntr for Play_Fs_Walk: PM_Wood (+0.6) vs PM_Concrete (-0.6).
    let wav_wood = build_pcm16_wav(48_000, 1, &[19_660, 19_660]);
    let wav_concrete = build_pcm16_wav(48_000, 1, &[-19_660, -19_660]);
    for (sid, w) in [(6_001u32, &wav_wood), (6_002u32, &wav_concrete)] {
        let off = data.len() as u32;
        data.extend_from_slice(w);
        didx.extend_from_slice(&sid.to_le_bytes());
        didx.extend_from_slice(&off.to_le_bytes());
        didx.extend_from_slice(&(w.len() as u32).to_le_bytes());
    }
    for (id, src) in [(60_001u32, 6_001u32), (60_002u32, 6_002u32)] {
        hirc_bodies.push(HIRC_SOUND);
        hirc_bodies.extend_from_slice(&16u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&id.to_le_bytes());
        hirc_bodies.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&0u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&src.to_le_bytes());
        hirc_count += 1;
    }
    let mut sw_body = Vec::new();
    sw_body.extend_from_slice(&60_050u32.to_le_bytes());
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
    sw_body.extend_from_slice(&60_001u32.to_le_bytes());
    sw_body.extend_from_slice(&60_002u32.to_le_bytes());
    sw_body.extend_from_slice(&2u32.to_le_bytes());
    sw_body.extend_from_slice(&SWITCH_PM_WOOD.to_le_bytes());
    sw_body.extend_from_slice(&1u32.to_le_bytes());
    sw_body.extend_from_slice(&60_001u32.to_le_bytes());
    sw_body.extend_from_slice(&SWITCH_PM_CONCRETE.to_le_bytes());
    sw_body.extend_from_slice(&1u32.to_le_bytes());
    sw_body.extend_from_slice(&60_002u32.to_le_bytes());
    sw_body.extend_from_slice(&2u32.to_le_bytes());
    for cid in [60_001u32, 60_002u32] {
        sw_body.extend_from_slice(&cid.to_le_bytes());
        sw_body.extend_from_slice(&[0, 0]);
        sw_body.extend_from_slice(&1u32.to_le_bytes());
        sw_body.extend_from_slice(&0u32.to_le_bytes());
        sw_body.extend_from_slice(&0u32.to_le_bytes());
    }
    hirc_bodies.push(HIRC_SWITCH_CNTR);
    hirc_bodies.extend_from_slice(&(sw_body.len() as u32).to_le_bytes());
    hirc_bodies.extend_from_slice(&sw_body);
    hirc_count += 1;

    hirc_bodies.push(HIRC_ACTION);
    hirc_bodies.extend_from_slice(&17u32.to_le_bytes());
    hirc_bodies.extend_from_slice(&60_060u32.to_le_bytes());
    hirc_bodies.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
    hirc_bodies.extend_from_slice(&60_050u32.to_le_bytes());
    hirc_bodies.extend_from_slice(&[0, 0, 4]);
    hirc_bodies.extend_from_slice(&bank_id.to_le_bytes());
    hirc_count += 1;

    hirc_bodies.push(HIRC_EVENT);
    hirc_bodies.extend_from_slice(&12u32.to_le_bytes());
    hirc_bodies.extend_from_slice(&fnv1_32("Play_Fs_Walk").to_le_bytes());
    hirc_bodies.extend_from_slice(&1u32.to_le_bytes());
    hirc_bodies.extend_from_slice(&60_060u32.to_le_bytes());
    hirc_count += 1;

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

    let mut bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Sanctuary_P");

    // Menu UI cues resolve cleanly to their primary Wwise UI events.
    assert!(bridge.trigger_cue(PlayAudioCue::MenuHover));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_UI_Generic_InGame_Movement"));
    assert!(bridge.trigger_cue(PlayAudioCue::MenuSelect));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_UI_Generic_InGame_Select"));
    assert!(bridge.trigger_cue(PlayAudioCue::MenuBack));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_UI_Generic_Back"));
    assert!(bridge.trigger_cue(PlayAudioCue::MenuError));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Obj_Button_Fail"));

    // Scope zoom & weapon dry-fire (both direct family match and fallback).
    assert!(bridge.trigger_scope_zoom(true));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Scope_Zoom_In"));
    assert!(bridge.trigger_scope_zoom(false));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Scope_Zoom_Out"));
    assert!(bridge.trigger_weapon_dry_fire(WeaponFamily::Pistol));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Pistol_Dry_Fire"));
    assert!(bridge.trigger_weapon_dry_fire(WeaponFamily::Shotgun));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Obj_Button_Fail"));

    // Per-family reload phase selectors (MagOut -> MagIn -> BoltRack).
    let jakobs_sniper = WeaponAudioProfile {
        family: WeaponFamily::SniperRifle,
        manufacturer: WeaponManufacturerAudio::Jakobs,
        is_etech: false,
    };
    assert!(bridge.trigger_weapon_reload_phase(jakobs_sniper, ReloadPhase::MagOut));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Back"));
    assert!(bridge.trigger_weapon_reload_phase(jakobs_sniper, ReloadPhase::MagIn));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Sniper_Jakobs_Reload_Insert"));
    assert!(bridge.trigger_weapon_reload_phase(jakobs_sniper, ReloadPhase::BoltRack));
    assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Forward"));

    // Drain previous voices before verifying Wood vs Concrete SwitchCntr PCM polarity!
    bridge.engine().mixer().lock().unwrap().stop_all();

    // Dynamic footstep surface switch: Sanctuary Concrete -> Wood walkway -> Concrete fallback.
    assert_eq!(bridge.footstep_surface(), FootstepSurface::Concrete);
    assert_eq!(
        bridge.set_footstep_surface_from_material("SM_Sanctuary_WoodWalkway_01"),
        FootstepSurface::Wood
    );
    assert_eq!(bridge.footstep_surface(), FootstepSurface::Wood);

    // Walk across the wooden walkway and confirm FootstepWood plays the +PM_Wood branch (+PCM).
    let mut snap = blank_snapshot(1);
    snap.view = Some(make_view([0.0, 0.0, 100.0], false));
    assert_eq!(bridge.sync_snapshot(&snap, 0.05), 0);
    let mut x = 0.0f32;
    let mut saw_wood_step = false;
    for step in 2..=12u64 {
        x += 12.0;
        snap.step = step;
        snap.view = Some(make_view([x, 0.0, 100.0], false));
        bridge.sync_snapshot(&snap, 0.05);
        if bridge.last_frame_cues().contains(&PlayAudioCue::FootstepWood) {
            saw_wood_step = true;
            break;
        }
    }
    assert!(saw_wood_step, "walking on Wood surface must emit PlayAudioCue::FootstepWood");
    let mut wood_buf = [0.0f32; 4];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut wood_buf);
    assert!(
        wood_buf[0] > 0.05,
        "Wood footstep must select +PM_Wood SwitchCntr branch, got {:?}",
        wood_buf[0]
    );

    // Stepping off onto an unrecognized prop material falls back cleanly to Sanctuary's Concrete default.
    assert_eq!(
        bridge.set_footstep_surface_from_material("SM_Unlabeled_Mesh_01"),
        FootstepSurface::Concrete
    );
    assert!(bridge.trigger_cue(PlayAudioCue::Footstep));
    let mut conc_buf = [0.0f32; 4];
    bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut conc_buf);
    assert!(
        conc_buf[0] < -0.05,
        "Concrete footstep must select -PM_Concrete SwitchCntr branch, got {:?}",
        conc_buf[0]
    );

    // Explicit reset helper also restores map default on Glacial_P (Snow).
    let mut glacial = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");
    assert_eq!(glacial.footstep_surface(), FootstepSurface::Snow);
    glacial.set_footstep_surface(FootstepSurface::Wood);
    assert_eq!(glacial.footstep_surface(), FootstepSurface::Wood);
    glacial.reset_footstep_surface_to_map_default();
    assert_eq!(glacial.footstep_surface(), FootstepSurface::Snow);

    let _ = fs::remove_dir_all(&dir);
}
