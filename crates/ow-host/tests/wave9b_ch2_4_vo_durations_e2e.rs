//! Wave 9B #4 E2E verification for measured Wwise WEM durations across Chapters 2–4
//! (`SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Provenance: numeric fallback durations are `measured from local Audio_Banks.pck WEM headers;
//! host subtitle hold pacing UNVERIFIED`. Zero verbatim Gearbox dialogue text appears here.
//!
//! Synthetic tests verify every event in `CHAPTER2_COOKED_VO_EVENTS`, `CHAPTER3_COOKED_VO_EVENTS`,
//! and `SANCTUARY_COOKED_VO_EVENTS` resolves to a finite duration in `1.5..=25.0 s`, and that
//! Chapter 2–4 story beats apply those durations to `DialogLineRequest::fallback_duration_sec`
//! and ECHO caller portrait hold timers.
//!
//! The `#[ignore = "requires local BL2 install"]` test opens the installed `Audio_Banks.pck`
//! read-only and verifies every constant matches the actual WEM header duration within `<= 0.5 s`
//! (for single-clip / simultaneous-layer events) or within the `RanSeqCntr` `min..=max` range
//! (respecting the `1.5 s` lower floor when all container takes are shorter than `1.5 s`).

use std::path::PathBuf;

use ow_assets::scene::ExportKey;
use ow_assets::wwise::{WwiseAudioStore, parse_wem_header};
use ow_core::DetSet;
use ow_core::fmt::fmt_f;
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::early_campaign::{
    DOOR_TAG_SANCTUARY_OUTER_GATE, EarlyCampaignController, FLAG_CATCH_A_RIDE_ACTIVATED,
    FLAG_POWER_CORE_COLLECTED,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_host::vehicles::VehicleWorldManager;
use ow_save::CampaignSaveState;

const MIN_DURATION_SEC: f32 = 1.5;
const MAX_DURATION_SEC: f32 = 25.0;
const SINGLE_CLIP_TOLERANCE_SEC: f64 = 0.5;

fn make_locked_door(export: i32, path: &str, pos: [f32; 3], tag: &str) -> Door {
    Door::synthetic_sliding(
        ExportKey { level: 0, export },
        path,
        pos,
        [0.0, 0.0, 220.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Story locked".to_string(),
        },
        Some(tag.to_string()),
        None,
    )
}

fn make_ch3_doors() -> DoorsState {
    DoorsState::from_doors(vec![make_locked_door(
        200,
        DOOR_TAG_SANCTUARY_OUTER_GATE,
        [2400.0, 0.0, 0.0],
        DOOR_TAG_SANCTUARY_OUTER_GATE,
    )])
}

fn make_sanctuary_doors() -> DoorsState {
    DoorsState::from_doors(
        [
            "sanctuary_gate",
            "SanctuaryGate",
            "InterpActor_42",
            "InterpActor_43",
            "scooter_garage",
        ]
        .into_iter()
        .enumerate()
        .map(|(idx, tag)| {
            make_locked_door(
                100 + idx as i32,
                tag,
                [idx as f32 * 100.0, 0.0, 0.0],
                tag,
            )
        })
        .collect(),
    )
}

fn assert_bounded_duration(event_name: &str, dur: f32) {
    assert!(
        dur.is_finite() && (MIN_DURATION_SEC..=MAX_DURATION_SEC).contains(&dur),
        "event {event_name} duration must be finite in {MIN_DURATION_SEC}..={MAX_DURATION_SEC} s, got {dur}"
    );
}

fn assert_req_matches_lookup(context: &str, event_name: Option<&str>, fallback_dur: f32) {
    let Some(ev) = event_name else {
        panic!("{context}: dialog request missing cooked event_name");
    };
    let Some(expected) = EarlyCampaignController::cooked_vo_fallback_duration_sec(ev) else {
        panic!("{context}: cooked_vo_fallback_duration_sec returned None for {ev}");
    };
    assert_bounded_duration(ev, expected);
    assert!(
        (fallback_dur - expected).abs() <= 1e-4,
        "{context} ({ev}): expected measured fallback_duration_sec={expected}, got {fallback_dur}"
    );
}

#[test]
fn wave9b_all_ch2_4_cooked_vo_events_have_bounded_measured_durations() {
    let ch2 = EarlyCampaignController::chapter2_cooked_vo_events();
    let ch3 = EarlyCampaignController::chapter3_cooked_vo_events();
    let ch4 = EarlyCampaignController::sanctuary_cooked_vo_events();
    assert_eq!(ch2.len(), 17, "CHAPTER2_COOKED_VO_EVENTS count");
    assert_eq!(ch3.len(), 10, "CHAPTER3_COOKED_VO_EVENTS count");
    assert_eq!(ch4.len(), 17, "SANCTUARY_COOKED_VO_EVENTS count");

    let mut seen: DetSet<String> = DetSet::new();
    for (label, events) in [("Ch2", ch2), ("Ch3", ch3), ("Ch4", ch4)] {
        for &ev in events {
            assert!(
                seen.insert(ev.to_ascii_lowercase()),
                "duplicate event in {label}: {ev}"
            );
            let Some(dur) = EarlyCampaignController::cooked_vo_fallback_duration_sec(ev) else {
                panic!("{label} event {ev} missing from cooked_vo_fallback_duration_sec");
            };
            assert_bounded_duration(ev, dur);

            // Case-insensitive lookup and optional `Ak_` prefix stripping must match identically.
            let lower = ev.to_ascii_lowercase();
            let upper = ev.to_ascii_uppercase();
            assert_eq!(
                EarlyCampaignController::cooked_vo_fallback_duration_sec(&lower),
                Some(dur),
                "lowercase lookup mismatch for {ev}"
            );
            assert_eq!(
                EarlyCampaignController::cooked_vo_fallback_duration_sec(&upper),
                Some(dur),
                "uppercase lookup mismatch for {ev}"
            );
            if let Some(stripped) = ev.strip_prefix("Ak_") {
                assert_eq!(
                    EarlyCampaignController::cooked_vo_fallback_duration_sec(stripped),
                    Some(dur),
                    "Ak_-stripped lookup mismatch for {ev}"
                );
            }
        }
    }
    assert_eq!(seen.len(), 44);

    assert_eq!(
        EarlyCampaignController::cooked_vo_fallback_duration_sec(""),
        None
    );
    assert_eq!(
        EarlyCampaignController::cooked_vo_fallback_duration_sec("   "),
        None
    );
    assert_eq!(
        EarlyCampaignController::cooked_vo_fallback_duration_sec("Ak_Play_VO_Nonexistent_Event"),
        None
    );
}

fn drain_timers(
    ctrl: &mut EarlyCampaignController,
    pos: [f32; 3],
    yaw: f32,
    doors: &mut DoorsState,
    total_sec: f32,
) {
    let mut remaining = total_sec;
    while remaining > 0.0 {
        let step = remaining.min(5.0);
        let _ = ctrl.step(step, pos, yaw, doors);
        remaining -= step;
    }
}

#[test]
fn wave9b_chapter2_southern_shelf_beats_apply_measured_vo_durations() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "SouthernShelf_P",
        origin,
        0.0,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    // Clear initial arrival frame so ECHO queue is clean before testing individual Ch2 beats.
    let f0 = ctrl.step(0.05, origin, 0.0, &mut doors);
    drain_timers(&mut ctrl, origin, 0.0, &mut doors, 20.0);

    // 1. Hammerlock eye-repair beat emits Claptrap's eye-repair line with measured duration (7.2 s).
    let Some(hl_pos) = f0
        .actors
        .iter()
        .find(|a| a.id == "sir_hammerlock")
        .map(|a| a.feet_pos_uu)
    else {
        panic!("sir_hammerlock actor missing in SouthernShelf_P");
    };
    let near_hl = [hl_pos[0] + 50.0, hl_pos[1] - 50.0, hl_pos[2]];
    let _ = ctrl.interact(near_hl, [-0.707, 0.707, 0.0], &mut doors);
    let f_eye = ctrl.step(0.05, near_hl, 0.0, &mut doors);
    let Some(eye_req) = f_eye
        .dialog_requests
        .iter()
        .find(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_51b_EchoX_Claptrap"))
    else {
        panic!("Hammerlock eye-repair beat did not emit Claptrap eye-repaired VO");
    };
    assert_req_matches_lookup(
        "Ch2 eye_repair",
        eye_req.event_name.as_deref(),
        eye_req.fallback_duration_sec,
    );
    assert!(
        eye_req.fallback_duration_sec > 6.5,
        "eye-repair duration must exceed old 3.4 s placeholder, got {}",
        eye_req.fallback_duration_sec
    );

    // 2. Drain pending timers, then verify every Chapter 2 story beat VO applies its measured duration
    //    and holds ECHO caller portrait on screen beyond the old hardcoded 3.8 s cutoff.
    drain_timers(&mut ctrl, origin, 0.0, &mut doors, 20.0);
    assert!(ctrl.trigger_chapter2_story_beat_vo("liars_berg_welcome"));
    let f_welcome = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(f_welcome.dialog_requests.len(), 1);
    let welcome_dur = f_welcome.dialog_requests[0].fallback_duration_sec;
    assert_req_matches_lookup(
        "Ch2 liars_berg_welcome",
        f_welcome.dialog_requests[0].event_name.as_deref(),
        welcome_dur,
    );
    // At t = 6.0 s (well past old 3.8 s placeholder, mid 13.4 s WEM), ECHO portrait stays active!
    let f_mid = ctrl.step(6.0, origin, 0.0, &mut doors);
    assert!(
        f_mid.echo_caller.as_ref().is_some_and(|e| e.active),
        "Ch2 liars_berg_welcome ECHO portrait must still be active at t=6.0 s of {welcome_dur} s line"
    );
    // After the full 13.4 s line finishes, ECHO portrait clears cleanly.
    let f_after = ctrl.step(8.0, origin, 0.0, &mut doors);
    assert!(
        f_after.echo_caller.is_none(),
        "Ch2 liars_berg_welcome ECHO portrait must expire after {welcome_dur} s"
    );

    for beat in [
        "berg_cleared",
        "shield_gift",
        "fuse_box",
        "boom_bewm_defeat",
        "flynt_elevator",
        "board_boat",
    ] {
        assert!(
            ctrl.trigger_chapter2_story_beat_vo(beat),
            "Chapter 2 beat {beat} must fire"
        );
        let f = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert_eq!(f.dialog_requests.len(), 1);
        assert_req_matches_lookup(
            beat,
            f.dialog_requests[0].event_name.as_deref(),
            f.dialog_requests[0].fallback_duration_sec,
        );
    }
}

#[test]
fn wave9b_chapter3_three_horns_beats_apply_measured_vo_durations() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = make_ch3_doors();
    let mut vehicles = VehicleWorldManager::for_map("Ice_P", true);

    // 1. Attempting to socket before collecting Power Core emits Scooter's measured line (9.8 s).
    //    Invoke before the arrival tick so the one-shot `VO_EP3_ARRIVAL_SCOOTER` comes directly
    //    from `socket_chapter3_power_core_into_catch_a_ride` in `three_horns.rs`.
    let mut ctrl_pre = EarlyCampaignController::for_map_with_yaw(
        "Ice_P",
        origin,
        0.0,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(
        ctrl_pre.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles),
        0
    );
    let f_pre = ctrl_pre.step(0.05, origin, 0.0, &mut doors);
    let Some(scooter_req) = f_pre
        .dialog_requests
        .iter()
        .find(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep3_Pt1_08_Live_Scooter"))
    else {
        panic!("socket_chapter3_power_core_into_catch_a_ride did not emit Scooter VO");
    };
    assert_req_matches_lookup(
        "Ch3 missing power core Scooter",
        scooter_req.event_name.as_deref(),
        scooter_req.fallback_duration_sec,
    );

    // 2. With Power Core collected, test Catch-A-Ride online, bridge collapse, beat VOs, and gate open.
    let mut save = CampaignSaveState::default();
    save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "Ice_P",
        origin,
        0.0,
        save,
        LevelTravelPortalSet::empty(),
    );
    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
    drain_timers(&mut ctrl, origin, 0.0, &mut doors, 20.0);

    let _ = ctrl.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles);
    let f_car = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(f_car.dialog_requests.len(), 1);
    assert_req_matches_lookup(
        "Ch3 Catch-A-Ride online",
        f_car.dialog_requests[0].event_name.as_deref(),
        f_car.dialog_requests[0].fallback_duration_sec,
    );

    let mut save_beats = CampaignSaveState::default();
    save_beats.mark_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
    save_beats.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
    let mut ctrl_beats = EarlyCampaignController::for_map_with_yaw(
        "Ice_P",
        origin,
        0.0,
        save_beats,
        LevelTravelPortalSet::empty(),
    );
    let _ = ctrl_beats.step(0.05, origin, 0.0, &mut doors);
    drain_timers(&mut ctrl_beats, origin, 0.0, &mut doors, 20.0);

    assert!(ctrl_beats.trigger_chapter3_bridge_collapse_beat());
    let f_bridge = ctrl_beats.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(f_bridge.dialog_requests.len(), 1);
    assert_req_matches_lookup(
        "Ch3 bridge_collapse",
        f_bridge.dialog_requests[0].event_name.as_deref(),
        f_bridge.dialog_requests[0].fallback_duration_sec,
    );

    for beat in ["arrival_angel", "sanctuary_gate_davis"] {
        assert!(ctrl_beats.trigger_chapter3_story_beat_vo(beat));
        let f = ctrl_beats.step(0.05, origin, 0.0, &mut doors);
        assert_eq!(f.dialog_requests.len(), 1);
        assert_req_matches_lookup(
            beat,
            f.dialog_requests[0].event_name.as_deref(),
            f.dialog_requests[0].fallback_duration_sec,
        );
    }

    // Drain ECHO queue so Roland's gate-powered ECHO starts immediately and holds for 12.8 s.
    drain_timers(&mut ctrl_beats, origin, 0.0, &mut doors, 40.0);
    assert!(ctrl_beats.open_chapter3_sanctuary_main_gate(&mut doors));
    let f_gate = ctrl_beats.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(f_gate.dialog_requests.len(), 1);
    let roland_dur = f_gate.dialog_requests[0].fallback_duration_sec;
    assert_req_matches_lookup(
        "Ch3 sanctuary_gate_powered",
        f_gate.dialog_requests[0].event_name.as_deref(),
        roland_dur,
    );
    let f_gate_mid = ctrl_beats.step(6.0, origin, 0.0, &mut doors);
    assert_eq!(
        f_gate_mid
            .echo_caller
            .as_ref()
            .map(|e| e.caller_name.as_str()),
        Some("Roland"),
        "Roland gate-powered ECHO must remain active at t=6.0 s of {roland_dur} s line"
    );
    let f_gate_end = ctrl_beats.step(8.0, origin, 0.0, &mut doors);
    assert!(
        f_gate_end.echo_caller.is_none(),
        "Roland gate-powered ECHO must expire cleanly after {roland_dur} s"
    );
}

#[test]
fn wave9b_chapter4_sanctuary_arrival_and_npc_beats_apply_measured_vo_durations() {
    let (spawn, yaw) = EarlyCampaignController::sanctuary_arrival_spawn();
    let mut doors = make_sanctuary_doors();
    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "Sanctuary_P",
        spawn,
        yaw,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    // Trigger `Welcome` before stepping so `VO_SANCTUARY_FIRST_ARRIVAL` fires from `sanctuary.rs`.
    let _ = ctrl.advance_sanctuary_arrival_trigger("Welcome", &mut doors);
    let f_welcome_first = ctrl.step(0.05, spawn, yaw, &mut doors);
    assert!(
        f_welcome_first.dialog_requests.len() >= 2,
        "Welcome trigger must emit first-arrival Angel + Hammerlock greetings"
    );
    for req in &f_welcome_first.dialog_requests {
        assert_req_matches_lookup(
            "Sanctuary Welcome",
            req.event_name.as_deref(),
            req.fallback_duration_sec,
        );
    }

    // Fresh controller stepping through the full arrival trigger chain + all 11 NPC intro VOs.
    let mut doors2 = make_sanctuary_doors();
    let mut ctrl2 = EarlyCampaignController::for_map_with_yaw(
        "Sanctuary_P",
        spawn,
        yaw,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    let _ = ctrl2.step(0.05, spawn, yaw, &mut doors2);
    drain_timers(&mut ctrl2, spawn, yaw, &mut doors2, 20.0);

    for trigger in [
        "WillowTrigger_12",
        "DavisMoonshots",
        "Opengate",
        "Welcome",
        "Jack",
        "Overhere",
        "CrimsonRaidersHQ",
    ] {
        let _ = ctrl2.advance_sanctuary_arrival_trigger(trigger, &mut doors2);
        let f = ctrl2.step(0.05, spawn, yaw, &mut doors2);
        assert!(
            !f.dialog_requests.is_empty(),
            "Sanctuary trigger {trigger} must emit at least one VO cue"
        );
        for req in &f.dialog_requests {
            assert_req_matches_lookup(
                trigger,
                req.event_name.as_deref(),
                req.fallback_duration_sec,
            );
        }
    }

    // Drain all prior arrival ECHO banners (`11.3 + 7.2 + 18.1 = 36.6 s` plus non-ECHO tails),
    // then verify Roland's HQ ECHO (`18.1 s`) stays on screen past 10 s and expires after 18.1 s.
    drain_timers(&mut ctrl2, spawn, yaw, &mut doors2, 120.0);
    assert!(ctrl2.trigger_sanctuary_npc_intro_vo("roland"));
    let f_roland = ctrl2.step(0.05, spawn, yaw, &mut doors2);
    assert_eq!(f_roland.dialog_requests.len(), 1);
    let roland_hq_dur = f_roland.dialog_requests[0].fallback_duration_sec;
    assert_req_matches_lookup(
        "Sanctuary NPC roland",
        f_roland.dialog_requests[0].event_name.as_deref(),
        roland_hq_dur,
    );
    let f_roland_mid = ctrl2.step(10.0, spawn, yaw, &mut doors2);
    assert_eq!(
        f_roland_mid
            .echo_caller
            .as_ref()
            .map(|e| e.caller_name.as_str()),
        Some("Roland"),
        "Roland HQ ECHO must stay active at t=10.0 s of {roland_hq_dur} s line"
    );
    let f_roland_end = ctrl2.step(9.0, spawn, yaw, &mut doors2);
    assert!(
        f_roland_end.echo_caller.is_none(),
        "Roland HQ ECHO must expire after {roland_hq_dur} s"
    );

    for npc in [
        "lt_davis",
        "scooter",
        "dr_zed",
        "tannis",
        "marcus",
        "moxxi",
        "crazy_earl",
        "lilith",
        "sir_hammerlock",
        "claptrap",
    ] {
        assert!(
            ctrl2.trigger_sanctuary_npc_intro_vo(npc),
            "Sanctuary NPC {npc} intro VO must fire"
        );
        let f = ctrl2.step(0.05, spawn, yaw, &mut doors2);
        assert_eq!(f.dialog_requests.len(), 1);
        assert_req_matches_lookup(
            npc,
            f.dialog_requests[0].event_name.as_deref(),
            f.dialog_requests[0].fallback_duration_sec,
        );
    }
}

fn locate_bl2_cooked() -> PathBuf {
    for key in ["OPENWILLOW_BL2", "OW_GAME_DIR", "OW_BL2_ROOT", "BL2_GAME_DIR"] {
        if let Some(val) = std::env::var_os(key) {
            let p = PathBuf::from(val);
            if let Ok(cooked) = ow_core::install::cooked_or_join(&p)
                && cooked.is_dir()
            {
                return cooked;
            }
        }
    }
    for cand in [
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
        r"E:\SteamLibrary\steamapps\common\Borderlands 2",
    ] {
        let p = PathBuf::from(cand);
        if let Ok(cooked) = ow_core::install::cooked_or_join(&p)
            && cooked.is_dir()
        {
            return cooked;
        }
    }
    panic!("Borderlands 2 CookedPCConsole not found (set OPENWILLOW_BL2)");
}

fn wem_header_duration_sec(wem: &[u8]) -> f64 {
    let hdr = match parse_wem_header(wem) {
        Ok(h) => h,
        Err(e) => panic!("parse_wem_header failed: {e}"),
    };
    if let Some(samples) = hdr.vorbis_samples
        && hdr.sample_rate > 0
    {
        f64::from(samples) / f64::from(hdr.sample_rate)
    } else if hdr.sample_rate > 0 && hdr.channels > 0 && hdr.bits_per_sample > 0 {
        let bytes_per_sec = f64::from(hdr.sample_rate)
            * f64::from(hdr.channels)
            * f64::from(hdr.bits_per_sample / 8);
        f64::from(hdr.data_size) / bytes_per_sec
    } else {
        panic!("WEM header missing usable sample_rate/length: {hdr:?}");
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_ch2_4_vo_durations_match_local_audio_banks_pck() {
    let cooked = locate_bl2_cooked();
    let store = match WwiseAudioStore::open(&cooked) {
        Ok(s) => s,
        Err(e) => panic!("WwiseAudioStore::open failed: {e}"),
    };

    let chapters: [(&str, &[&str]); 3] = [
        (
            "Chapter 2 (SouthernShelf_P)",
            EarlyCampaignController::chapter2_cooked_vo_events(),
        ),
        (
            "Chapter 3 (Ice_P)",
            EarlyCampaignController::chapter3_cooked_vo_events(),
        ),
        (
            "Chapter 4 (Sanctuary_P)",
            EarlyCampaignController::sanctuary_cooked_vo_events(),
        ),
    ];

    let mut total_checked = 0usize;
    let mut single_or_layered_checked = 0usize;
    let mut ranseq_checked = 0usize;
    let mut max_single_abs_err = 0.0_f64;

    for (label, events) in chapters {
        eprintln!("=== {label} ({} events) ===", events.len());
        for &ev in events {
            let Some(configured_f32) = EarlyCampaignController::cooked_vo_fallback_duration_sec(ev)
            else {
                panic!("{label}: cooked_vo_fallback_duration_sec returned None for {ev}");
            };
            assert_bounded_duration(ev, configured_f32);
            let configured = f64::from(configured_f32);

            let layers = store.resolve_event_action_layers(ev);
            let metas = store.resolve_event_layer_metas(ev);
            assert!(
                !layers.is_empty(),
                "{label}: {ev} resolved 0 action layers in local Audio_Banks.pck"
            );

            let is_ranseq = metas.iter().any(|m| m.is_ran_seq_container)
                && layers.iter().any(|layer| layer.len() > 1);

            let mut all_durs: Vec<f64> = Vec::new();
            for layer in &layers {
                for src in layer {
                    let wem = match store.read_wem(src) {
                        Ok(bytes) => bytes,
                        Err(e) => panic!("{label}: read_wem({ev}, {src:?}) failed: {e}"),
                    };
                    let dur = wem_header_duration_sec(&wem);
                    assert!(
                        dur.is_finite() && dur > 0.0,
                        "{label}: invalid WEM duration {dur} for {ev}"
                    );
                    all_durs.push(dur);
                }
            }
            assert!(!all_durs.is_empty(), "{label}: {ev} produced 0 WEM clips");
            all_durs.sort_by(|a, b| a.total_cmp(b));
            let min_dur = all_durs[0];
            let max_dur = all_durs[all_durs.len() - 1];

            if is_ranseq {
                ranseq_checked += 1;
                if max_dur >= f64::from(MIN_DURATION_SEC) {
                    assert!(
                        (min_dur..=max_dur).contains(&configured),
                        "{label} RanSeqCntr {ev}: configured={}s outside measured [{}s, {}s]",
                        fmt_f(configured, 3),
                        fmt_f(min_dur, 3),
                        fmt_f(max_dur, 3)
                    );
                } else {
                    // All container takes are shorter than the 1.5 s lower bound -> floor at 1.5 s
                    // within <= 0.5 s tolerance of the longest take.
                    let err = (configured - max_dur).abs();
                    assert!(
                        (configured - f64::from(MIN_DURATION_SEC)).abs() <= 1e-4
                            && err <= SINGLE_CLIP_TOLERANCE_SEC,
                        "{label} short RanSeqCntr {ev}: configured={}s vs max={}s (err={}s)",
                        fmt_f(configured, 3),
                        fmt_f(max_dur, 3),
                        fmt_f(err, 3)
                    );
                }
                eprintln!(
                    "  [RanSeqCntr] {ev:<44} | cfg={}s | range=[{}s..{}s] (n={})",
                    fmt_f(configured, 1),
                    fmt_f(min_dur, 3),
                    fmt_f(max_dur, 3),
                    all_durs.len()
                );
            } else {
                single_or_layered_checked += 1;
                // Simultaneous action layers play together; the longest layer defines the voice
                // line duration.
                let expected_ref = max_dur;
                let err = (configured - expected_ref).abs();
                if err > max_single_abs_err {
                    max_single_abs_err = err;
                }
                assert!(
                    err <= SINGLE_CLIP_TOLERANCE_SEC,
                    "{label} {ev}: configured={}s differs from measured WEM {}s by {}s (> {}s)",
                    fmt_f(configured, 3),
                    fmt_f(expected_ref, 3),
                    fmt_f(err, 3),
                    fmt_f(SINGLE_CLIP_TOLERANCE_SEC, 3)
                );
                eprintln!(
                    "  [Clip/Layer] {ev:<44} | cfg={}s | wem={}s | err={}s (layers={})",
                    fmt_f(configured, 1),
                    fmt_f(expected_ref, 3),
                    fmt_f(err, 3),
                    layers.len()
                );
            }
            total_checked += 1;
        }
    }

    assert_eq!(total_checked, 44);
    eprintln!(
        "VERIFIED: {total_checked}/44 Ch2-4 VO constants match local Audio_Banks.pck \
         (single_or_layered={single_or_layered_checked}, ranseq={ranseq_checked}, \
         max_single_abs_err={}s <= {}s)",
        fmt_f(max_single_abs_err, 3),
        fmt_f(SINGLE_CLIP_TOLERANCE_SEC, 1)
    );
}
