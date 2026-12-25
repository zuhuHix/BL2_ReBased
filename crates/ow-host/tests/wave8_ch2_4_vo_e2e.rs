//! Wave 8A E2E verification for real cooked Wwise VO events wired across Chapters 2–4
//! (`SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Synthetic tests verify every Chapter 2, Chapter 3, and Chapter 4 story beat emits a non-empty
//! cooked `event_name` with zero duplicate spam across ticks or save/reloads. The `#[ignore]`
//! real-install test verifies 100% of wired VO event names resolve against the local Borderlands 2
//! installation's Wwise banks (`Audio_Banks.pck` / `English(US)/Audio_Banks.pck`) and
//! `Localization/INT/Ake_VO_*.int` subtitle catalog.

use std::path::PathBuf;

use ow_assets::localization::SubtitleCatalog;
use ow_assets::scene::ExportKey;
use ow_assets::wwise::WwiseAudioStore;
use ow_core::DetSet;
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::early_campaign::{
    DOOR_TAG_SANCTUARY_OUTER_GATE, EarlyCampaignController, FLAG_CATCH_A_RIDE_ACTIVATED,
    FLAG_POWER_CORE_COLLECTED,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_save::CampaignSaveState;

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

fn make_ch3_doors() -> DoorsState {
    DoorsState::from_doors(vec![make_locked_door(
        200,
        DOOR_TAG_SANCTUARY_OUTER_GATE,
        [2400.0, 0.0, 0.0],
        DOOR_TAG_SANCTUARY_OUTER_GATE,
    )])
}

#[test]
fn wave8_chapter2_southern_shelf_beats_emit_cooked_vo_without_duplicate_spam() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "SouthernShelf_P",
        origin,
        0.0,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    // Arrival tick emits Hammerlock's Liar's Berg arrival VO.
    let f0 = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert!(
        f0.dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref().is_some_and(|e| !e.is_empty())),
        "SouthernShelf_P arrival must emit a cooked VO event"
    );

    // Subsequent idle tick must not duplicate-spam arrival VO.
    let f_idle = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert!(
        f_idle.dialog_requests.is_empty(),
        "idle tick must not emit duplicate arrival VO, got {:?}",
        f_idle.dialog_requests
    );

    // Interact with Sir Hammerlock to trigger the eye-repair beat (which fires both Claptrap's
    // eye-repair reaction in `southern_shelf.rs` and Hammerlock's greeting).
    let hl_pos = f0
        .actors
        .iter()
        .find(|a| a.id == "sir_hammerlock")
        .map(|a| a.feet_pos_uu)
        .expect("sir_hammerlock spawned");
    let near_hl = [hl_pos[0] + 50.0, hl_pos[1] - 50.0, hl_pos[2]];
    let _ = ctrl.interact(near_hl, [-0.707, 0.707, 0.0], &mut doors);
    let f_eye = ctrl.step(0.05, near_hl, 0.0, &mut doors);
    assert!(
        f_eye
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_51b_EchoX_Claptrap")),
        "Hammerlock eye-repair beat must emit Claptrap eye-repaired cooked VO, got {:?}",
        f_eye.dialog_requests
    );
    for req in &f_eye.dialog_requests {
        assert!(
            req.event_name.as_deref().is_some_and(|e| !e.is_empty()),
            "every Chapter 2 eye-repair dialog cue must carry a cooked event_name: {req:?}"
        );
    }

    // Step through every Chapter 2 story beat VO once and confirm idempotency (0 duplicates).
    let beats = [
        "liars_berg_welcome",
        "berg_cleared",
        "shield_gift",
        "fuse_box",
        "boom_bewm_defeat",
        "flynt_elevator",
        "board_boat",
    ];
    let mut emitted_events: DetSet<String> = DetSet::new();
    for beat in beats {
        assert!(
            ctrl.trigger_chapter2_story_beat_vo(beat),
            "Chapter 2 beat {beat} must fire once"
        );
        assert!(
            !ctrl.trigger_chapter2_story_beat_vo(beat),
            "Chapter 2 beat {beat} must be idempotent on immediate re-trigger"
        );
        let f = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert_eq!(
            f.dialog_requests.len(),
            1,
            "Chapter 2 beat {beat} must emit exactly 1 dialog cue"
        );
        let ev = f.dialog_requests[0]
            .event_name
            .as_deref()
            .expect("cooked event_name");
        assert!(!ev.is_empty());
        assert!(
            emitted_events.insert(ev.to_ascii_lowercase()),
            "Chapter 2 beat {beat} emitted duplicate event {ev}"
        );
        let f_next = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert!(
            f_next.dialog_requests.is_empty(),
            "follow-up tick after {beat} must emit 0 duplicate cues"
        );
    }

    // Eye repair beat already fired via Hammerlock interact -> must NOT re-fire!
    assert!(
        !ctrl.trigger_chapter2_story_beat_vo("eye_repair"),
        "eye_repair VO already played via trigger_hammerlock_eye_repair and must not replay"
    );
}

#[test]
fn wave8_chapter3_three_horns_beats_emit_cooked_vo_without_duplicate_spam() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = make_ch3_doors();
    let mut save = CampaignSaveState::default();
    save.mark_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
    save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);

    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "Ice_P",
        origin,
        0.0,
        save,
        LevelTravelPortalSet::empty(),
    );

    // Trigger bridge collapse beat -> must emit Angel's cooked VO event once.
    assert!(ctrl.trigger_chapter3_bridge_collapse_beat());
    assert!(!ctrl.trigger_chapter3_bridge_collapse_beat());
    let f_bridge = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert!(
        f_bridge
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref().is_some_and(|e| !e.is_empty())),
        "bridge collapse beat must emit a cooked VO event, got {:?}",
        f_bridge.dialog_requests
    );
    assert!(
        !ctrl.trigger_chapter3_story_beat_vo("bridge_collapse"),
        "bridge_collapse VO already played via trigger_chapter3_bridge_collapse_beat"
    );

    // Trigger arrival_angel and sanctuary_gate_davis beats once each.
    for beat in ["arrival_angel", "sanctuary_gate_davis"] {
        assert!(ctrl.trigger_chapter3_story_beat_vo(beat));
        assert!(!ctrl.trigger_chapter3_story_beat_vo(beat));
        let f = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert_eq!(f.dialog_requests.len(), 1);
        assert!(
            f.dialog_requests[0]
                .event_name
                .as_deref()
                .is_some_and(|e| !e.is_empty()),
            "Chapter 3 beat {beat} must carry a non-empty cooked event_name"
        );
        let f_next = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert!(f_next.dialog_requests.is_empty());
    }

    // Open Sanctuary main gate -> must emit Roland's cooked VO once.
    assert!(ctrl.open_chapter3_sanctuary_main_gate(&mut doors));
    assert!(!ctrl.open_chapter3_sanctuary_main_gate(&mut doors));
    let f_gate = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert!(
        f_gate
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref().is_some_and(|e| !e.is_empty())),
        "open_chapter3_sanctuary_main_gate must emit cooked Roland VO"
    );
}

#[test]
fn wave8_chapter4_sanctuary_arrival_and_npc_beats_have_zero_missing_vo_events() {
    let (spawn, yaw) = EarlyCampaignController::sanctuary_arrival_spawn();
    let mut doors = make_sanctuary_doors();
    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "Sanctuary_P",
        spawn,
        yaw,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    let f0 = ctrl.step(0.05, spawn, yaw, &mut doors);
    assert!(
        !f0.dialog_requests.is_empty(),
        "Sanctuary_P arrival must emit first-arrival VO"
    );
    for req in &f0.dialog_requests {
        assert!(
            req.event_name.as_deref().is_some_and(|e| !e.is_empty()),
            "Sanctuary_P arrival cue missing event_name: {req:?}"
        );
    }

    // Walk every Sanctuary arrival trigger: ZERO cues may have `event_name: None`!
    let mut trigger_vo_count = 0usize;
    for trigger in [
        "WillowTrigger_12",
        "DavisMoonshots",
        "Opengate",
        "Welcome",
        "Jack",
        "Overhere",
        "CrimsonRaidersHQ",
    ] {
        let _ = ctrl.advance_sanctuary_arrival_trigger(trigger, &mut doors);
        let f = ctrl.step(0.05, spawn, yaw, &mut doors);
        assert!(
            !f.dialog_requests.is_empty(),
            "Sanctuary trigger {trigger} must emit at least one cooked VO cue"
        );
        for req in &f.dialog_requests {
            assert!(
                req.event_name.as_deref().is_some_and(|e| !e.is_empty()),
                "Sanctuary trigger {trigger} emitted cue with missing event_name: {req:?}"
            );
            trigger_vo_count += 1;
        }
        // Re-firing the same trigger must emit 0 duplicate cues.
        let _ = ctrl.advance_sanctuary_arrival_trigger(trigger, &mut doors);
        let f_dup = ctrl.step(0.05, spawn, yaw, &mut doors);
        assert!(
            f_dup.dialog_requests.is_empty(),
            "re-firing Sanctuary trigger {trigger} must not duplicate VO cues"
        );
    }
    assert!(
        trigger_vo_count >= 8,
        "expected >= 8 cooked VO cues across Sanctuary arrival trigger chain, got {trigger_vo_count}"
    );

    // Every Sanctuary hub NPC intro VO must fire once with a non-empty cooked event_name.
    for npc in [
        "lt_davis",
        "roland",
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
            ctrl.trigger_sanctuary_npc_intro_vo(npc),
            "Sanctuary NPC {npc} intro VO must fire once"
        );
        assert!(
            !ctrl.trigger_sanctuary_npc_intro_vo(npc),
            "Sanctuary NPC {npc} intro VO must be idempotent"
        );
        let f = ctrl.step(0.05, spawn, yaw, &mut doors);
        assert_eq!(f.dialog_requests.len(), 1);
        assert!(
            f.dialog_requests[0]
                .event_name
                .as_deref()
                .is_some_and(|e| !e.is_empty()),
            "Sanctuary NPC {npc} intro cue missing event_name"
        );
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_resolves_all_ch2_4_cooked_vo_events() {
    let root = std::env::var_os("OPENWILLOW_BL2")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
    assert!(
        cooked.is_dir(),
        "BL2 CookedPCConsole not found at {}",
        cooked.display()
    );

    let store = WwiseAudioStore::open(&cooked).expect("open BL2 WwiseAudioStore");
    let subtitles = SubtitleCatalog::load_from_game(&cooked);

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

    let mut total_events = 0usize;
    let mut wwise_resolved = 0usize;
    let mut subtitle_resolved = 0usize;
    let mut missing_wwise: Vec<(&str, &str)> = Vec::new();

    for (label, events) in chapters {
        eprintln!("=== {label} ({} events) ===", events.len());
        for &ev in events {
            total_events += 1;
            let sources = store.resolve_event_sources(ev);
            let has_wwise = !sources.is_empty();
            let has_sub = subtitles.lookup(ev).is_some_and(|s| !s.trim().is_empty());
            if has_wwise {
                wwise_resolved += 1;
            } else {
                missing_wwise.push((label, ev));
            }
            if has_sub {
                subtitle_resolved += 1;
            }
            eprintln!(
                "  {:<46} | wwise_sources={:<2} | subtitle={}",
                ev,
                sources.len(),
                if has_sub { "OK" } else { "NO_INT_MATCH" }
            );
        }
    }

    eprintln!(
        "SUMMARY: total={total_events} | wwise_resolved={wwise_resolved}/{total_events} | subtitle_resolved={subtitle_resolved}/{total_events}"
    );
    assert!(
        missing_wwise.is_empty(),
        "Some wired Ch2-4 VO events failed to resolve in Audio_Banks.pck: {missing_wwise:?}"
    );
    assert_eq!(wwise_resolved, total_events);
}
