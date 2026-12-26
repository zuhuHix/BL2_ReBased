//! Wave 23 #3 E2E tests (synthetic fixtures only, **UNVERIFIED** host behavior):
//! - First-hour door anti-crush hold-open guard (`DoorPassageHoldGuard`) & 3-phase door audio cues
//!   (`DoorAudioPhase::UnlockClick` / `HydraulicSlide` / `LatchThud`).
//! - Unified reticle focus disambiguator (`select_best_interact_target`) & Tap-`[E]` / Hold-`[E]`
//!   prompt mode (`InteractPromptMode`).
//! - Fast Travel station proximity digistruct animator (`StationVisualPhase`:
//!   `Dormant -> PoweringUp -> IdleSpin -> TeleportCharge -> FlashOut`) & New-U checkpoint pulse /
//!   first-discovery toast emitter (`NewUCheckpointPulse`).
//! - NaN / Inf / zero-dt / negative-dt safety and `Send + Sync` bounds.
//!
//! AI-assisted (Antigravity / Gemini Helium).

use ow_assets::scene::ExportKey;
use ow_host::doors::{
    Door, DoorAudioPhase, DoorAudioPhaseTracker, DoorLockState, DoorPassageHoldGuard,
    DoorPassageKind, DoorPassageOccupant, DoorPhase, classify_door_passage_kind,
};
use ow_host::fast_travel_station::{
    NewUCheckpointPulse, StationProximityAnimator, StationVisualPhase,
};
use ow_host::interact::{
    InteractArbiterConfig, InteractCandidate, InteractCandidateKind, InteractHoldHint,
    InteractPromptMode, select_best_interact_target,
};

fn synth_door(id: u32, path: &str, name: &str, tag: Option<&str>, pos: [f32; 3]) -> Door {
    let mut d = Door::synthetic_sliding(
        ExportKey {
            level: 0,
            export: id as i32,
        },
        path,
        pos,
        [0.0, 0.0, 180.0],
        0.85,
        DoorLockState::Unlocked,
        tag.map(str::to_string),
        Some(id),
    );
    d.display_name = name.to_string();
    d
}

#[test]
fn door_passage_hold_guard_protects_player_and_claptrap_at_first_hour_gates() {
    let liars_berg = synth_door(
        1,
        "SouthernShelf.LiarsBergGate_1",
        "Liar's Berg Gate",
        Some("liars_berg_gate"),
        [0.0, 0.0, 0.0],
    );
    let claptrap_shack = synth_door(
        2,
        "Glacial.ClaptrapShackDoor_1",
        "Claptrap's Shack Door",
        Some("claptrap_place_gate"),
        [500.0, 0.0, 0.0],
    );
    let flynt_ship = synth_door(
        3,
        "SouthernShelf.FlyntMainGate_1",
        "Flynt Ship Gate",
        Some("flynt_ship_gate"),
        [1000.0, 0.0, 0.0],
    );
    let sanctuary_main = synth_door(
        4,
        "Sanctuary.SanctuaryGate_Main",
        "Sanctuary Main Gate",
        Some("sanctuary_main_gate"),
        [2000.0, 0.0, 0.0],
    );

    assert_eq!(classify_door_passage_kind(&liars_berg), DoorPassageKind::LiarsBergGate);
    assert_eq!(
        classify_door_passage_kind(&claptrap_shack),
        DoorPassageKind::ClaptrapShackDoor
    );
    assert_eq!(classify_door_passage_kind(&flynt_ship), DoorPassageKind::FlyntShipGate);
    assert_eq!(
        classify_door_passage_kind(&sanctuary_main),
        DoorPassageKind::SanctuaryMainGate
    );

    // Guard Claptrap's shack door while Claptrap alone stands inside the doorway footprint.
    let mut guard = DoorPassageHoldGuard::for_door(&claptrap_shack).with_release_delay_sec(0.5);
    assert_eq!(guard.door_key(), claptrap_shack.key);
    assert_eq!(guard.passage_kind(), DoorPassageKind::ClaptrapShackDoor);
    assert!(guard.can_close());

    let claptrap_in = [DoorPassageOccupant::claptrap(101, [500.0, 10.0, 48.0])];
    let d1 = guard.evaluate(0.016, &claptrap_in);
    assert!(d1.hold_open);
    assert!(!d1.player_inside);
    assert!(d1.companion_inside);
    assert!(!guard.can_close());
    assert!(guard.should_reverse_closing(DoorPhase::Closing(0.6)));
    assert!(!guard.should_reverse_closing(DoorPhase::Open));

    // Player enters alongside Claptrap, then Claptrap leaves while player stays.
    let both_in = [
        DoorPassageOccupant::claptrap(101, [500.0, 10.0, 48.0]),
        DoorPassageOccupant::player(1, [520.0, 0.0, 88.0], 34.0, 88.0),
    ];
    let d_both = guard.evaluate(0.016, &both_in);
    assert!(d_both.player_inside && d_both.companion_inside && d_both.hold_open);

    let player_only = [DoorPassageOccupant::player(1, [520.0, 0.0, 88.0], 34.0, 88.0)];
    let d_player = guard.evaluate(0.016, &player_only);
    assert!(d_player.player_inside && !d_player.companion_inside && d_player.hold_open);

    // Everyone clears the doorway: grace timer holds the door open briefly, then releases cleanly.
    let d_grace = guard.evaluate(0.20, &[]);
    assert!(d_grace.hold_open);
    assert!(d_grace.release_timer_sec > 0.25 && d_grace.release_timer_sec < 0.35);

    // Step past remaining 0.30s in two safe chunks (dt clamped at 0.25s max per step).
    let d_mid = guard.evaluate(0.25, &[]);
    assert!(d_mid.hold_open);
    let d_done = guard.evaluate(0.25, &[]);
    assert!(!d_done.hold_open);
    assert_eq!(d_done.release_timer_sec, 0.0);
    assert!(guard.can_close());
    assert!(!guard.should_reverse_closing(DoorPhase::Closing(0.5)));

    // Sanctuary gate also protects a player standing just inside its padded doorway apron.
    let mut sanct_guard = DoorPassageHoldGuard::for_door(&sanctuary_main);
    let apron_player = [DoorPassageOccupant::player(1, [2090.0, 0.0, 88.0], 34.0, 88.0)];
    assert!(sanct_guard.evaluate(0.016, &apron_player).hold_open);
}

#[test]
fn door_three_phase_audio_cues_emit_in_order_without_duplicates() {
    let mut tracker = DoorAudioPhaseTracker::new();

    // Open sweep across multiple frames.
    assert_eq!(tracker.update(0.0, 0.0), Vec::<DoorAudioPhase>::new());
    assert_eq!(tracker.update(0.0, 0.03), vec![DoorAudioPhase::UnlockClick]);
    assert_eq!(tracker.active_opening(), Some(true));
    assert_eq!(tracker.update(0.03, 0.06), Vec::<DoorAudioPhase>::new());
    assert_eq!(tracker.update(0.06, 0.25), vec![DoorAudioPhase::HydraulicSlide]);
    assert_eq!(tracker.update(0.25, 0.70), Vec::<DoorAudioPhase>::new());
    assert_eq!(tracker.update(0.70, 0.95), vec![DoorAudioPhase::LatchThud]);
    assert_eq!(tracker.update(0.95, 1.0), Vec::<DoorAudioPhase>::new());

    // Labels & continuous flag check.
    assert_eq!(DoorAudioPhase::UnlockClick.label(), "unlock_click");
    assert_eq!(DoorAudioPhase::HydraulicSlide.label(), "hydraulic_slide");
    assert_eq!(DoorAudioPhase::LatchThud.label(), "latch_thud");
    assert!(!DoorAudioPhase::UnlockClick.is_continuous());
    assert!(DoorAudioPhase::HydraulicSlide.is_continuous());
    assert!(!DoorAudioPhase::LatchThud.is_continuous());

    // Reversing to close resets and emits all 3 cues cleanly.
    assert_eq!(tracker.update(1.0, 0.96), vec![DoorAudioPhase::UnlockClick]);
    assert_eq!(tracker.active_opening(), Some(false));
    assert_eq!(tracker.update(0.96, 0.50), vec![DoorAudioPhase::HydraulicSlide]);
    assert_eq!(tracker.update(0.50, 0.02), vec![DoorAudioPhase::LatchThud]);

    // Single fast-forward step emits all 3 in chronological order.
    tracker.reset();
    assert_eq!(
        tracker.update(0.0, 1.0),
        vec![
            DoorAudioPhase::UnlockClick,
            DoorAudioPhase::HydraulicSlide,
            DoorAudioPhase::LatchThud
        ]
    );

    // Pure single-transition helper agrees with thresholds.
    assert_eq!(
        DoorAudioPhase::cue_for_transition(0.0, 0.05),
        Some(DoorAudioPhase::UnlockClick)
    );
    assert_eq!(
        DoorAudioPhase::cue_for_transition(0.2, 0.5),
        Some(DoorAudioPhase::HydraulicSlide)
    );
    assert_eq!(
        DoorAudioPhase::cue_for_transition(0.85, 0.95),
        Some(DoorAudioPhase::LatchThud)
    );
}

#[test]
fn reticle_focus_disambiguator_covers_all_nine_categories_and_tap_vs_hold_prompts() {
    let eye = [0.0, 0.0, 64.0];
    let forward = [1.0, 0.0, 0.0];
    let cfg = InteractArbiterConfig::default();

    let all_nine = [
        InteractCandidate::new(1, InteractCandidateKind::LootPickup, [150.0, 0.0, 64.0])
            .with_secondary_hold(InteractHoldHint::equip_weapon()),
        InteractCandidate::new(2, InteractCandidateKind::LootContainer, [150.0, 0.0, 64.0]),
        InteractCandidate::new(3, InteractCandidateKind::Vendor, [150.0, 0.0, 64.0]),
        InteractCandidate::new(4, InteractCandidateKind::NpcTalk, [150.0, 0.0, 64.0]),
        InteractCandidate::new(5, InteractCandidateKind::DoorSwitch, [150.0, 0.0, 64.0]),
        InteractCandidate::new(6, InteractCandidateKind::CatchARide, [150.0, 0.0, 64.0]),
        InteractCandidate::new(7, InteractCandidateKind::FastTravel, [150.0, 0.0, 64.0]),
        InteractCandidate::new(8, InteractCandidateKind::BountyBoard, [150.0, 0.0, 64.0]),
        InteractCandidate::new(9, InteractCandidateKind::QuickChange, [150.0, 0.0, 64.0]),
    ];

    // Exact overlap: NpcTalk has highest category tie-break among these 9 (0.030).
    let exact = select_best_interact_target(eye, forward, &all_nine, &cfg)
        .expect("should select best candidate among 9 overlapping interactables");
    assert_eq!(exact.kind, InteractCandidateKind::NpcTalk);
    assert_eq!(exact.prompt_text, "[E] Talk");
    assert!(!exact.prompt_mode.is_hold_available());
    assert!(matches!(exact.prompt_mode, InteractPromptMode::Tap { .. }));

    // Reversed slice order yields the exact same winner and score.
    let mut rev = all_nine.clone();
    rev.reverse();
    let exact_rev = select_best_interact_target(eye, forward, &rev, &cfg)
        .expect("reversed slice should select identical winner");
    assert_eq!(exact_rev.id, exact.id);
    assert_eq!(exact_rev.score, exact.score);

    // Direct reticle aim onto LootPickup overrides NpcTalk tie-break and exposes TapOrHold prompt.
    let offset_pair = [
        InteractCandidate::new(10, InteractCandidateKind::NpcTalk, [150.0, 40.0, 64.0]),
        InteractCandidate::new(11, InteractCandidateKind::LootPickup, [150.0, 0.0, 64.0])
            .with_subject_label("Repeater")
            .with_secondary_hold(InteractHoldHint::equip_weapon()),
    ];
    let pick_loot = select_best_interact_target(eye, forward, &offset_pair, &cfg)
        .expect("directly aimed pickup should win over offset NPC");
    assert_eq!(pick_loot.id, 11);
    assert_eq!(pick_loot.kind, InteractCandidateKind::LootPickup);
    assert_eq!(pick_loot.prompt_text, "[E] Pick Up / [Hold E] Equip");
    assert_eq!(pick_loot.subject_label.as_deref(), Some("Repeater"));
    assert!(pick_loot.prompt_mode.is_hold_available());
    assert!(!pick_loot.prompt_mode.is_hold_complete());

    let mid_hold = pick_loot.prompt_mode.with_hold_elapsed(0.225);
    assert!((mid_hold.hold_progress() - 0.5).abs() < 1e-4);
    assert!(!mid_hold.is_hold_complete());

    let done_hold = pick_loot.prompt_mode.with_hold_elapsed(0.60);
    assert_eq!(done_hold.hold_progress(), 1.0);
    assert!(done_hold.is_hold_complete());

    // Closer BountyBoard wins over farther Vendor on identical aim ray.
    let dist_pair = [
        InteractCandidate::new(20, InteractCandidateKind::Vendor, [220.0, 0.0, 64.0]),
        InteractCandidate::new(21, InteractCandidateKind::BountyBoard, [120.0, 0.0, 64.0]),
    ];
    let pick_board = select_best_interact_target(eye, forward, &dist_pair, &cfg)
        .expect("closer bounty board should win");
    assert_eq!(pick_board.kind, InteractCandidateKind::BountyBoard);
    assert_eq!(pick_board.prompt_text, "[E] View Missions");

    // HoldOnly prompt formatting & progress.
    let hold_only = InteractPromptMode::hold_only("E", "Revive", 1.5, 0.75);
    assert!(hold_only.is_hold_available());
    assert!(!hold_only.is_hold_complete());
    assert!((hold_only.hold_progress() - 0.5).abs() < 1e-4);
    assert_eq!(hold_only.format_prompt(), "[Hold E] Revive");
    assert!(hold_only.with_hold_elapsed(2.0).is_hold_complete());
}

#[test]
fn fast_travel_station_visual_phase_cycle_and_new_u_discovery_pulse() {
    let mut anim = StationProximityAnimator::new(800.0).with_timings(0.5, 1.0, 0.4);
    assert_eq!(anim.phase(), StationVisualPhase::Dormant);
    let dormant = anim.sample();
    assert!(dormant.is_valid());
    assert_eq!(dormant.flash_alpha, 0.0);

    // Stay outside wake radius: remains Dormant.
    let far = anim.step(0.25, 1200.0);
    assert_eq!(far.phase, StationVisualPhase::Dormant);

    // Player walks within wake radius: Dormant -> PoweringUp -> IdleSpin.
    let p1 = anim.step(0.1, 400.0);
    assert_eq!(p1.phase, StationVisualPhase::PoweringUp);
    assert!(p1.is_valid());

    let p2 = anim.step(0.25, 400.0);
    assert_eq!(p2.phase, StationVisualPhase::PoweringUp);
    assert!(p2.emissive_intensity > dormant.emissive_intensity);
    assert!(p2.spin_speed_rad_per_sec > dormant.spin_speed_rad_per_sec);
    assert!(p2.beam_intensity > dormant.beam_intensity);

    let idle = anim.step(0.30, 400.0);
    assert_eq!(idle.phase, StationVisualPhase::IdleSpin);
    assert!(idle.is_valid());

    // Begin teleport charge, verify cancel returns to IdleSpin, then run full charge -> FlashOut -> IdleSpin.
    assert!(anim.begin_teleport_charge());
    assert_eq!(anim.phase(), StationVisualPhase::TeleportCharge);
    assert!(!anim.begin_teleport_charge());
    anim.cancel_teleport_charge();
    assert_eq!(anim.phase(), StationVisualPhase::IdleSpin);

    assert!(anim.begin_teleport_charge());
    let charge_mid = anim.step(0.5, 300.0);
    assert_eq!(charge_mid.phase, StationVisualPhase::TeleportCharge);
    assert!(charge_mid.emissive_intensity > idle.emissive_intensity);
    assert!(charge_mid.beam_stretch > idle.beam_stretch);
    assert!(charge_mid.spin_speed_rad_per_sec > idle.spin_speed_rad_per_sec);

    let flash = anim.step(0.6, 300.0);
    assert_eq!(flash.phase, StationVisualPhase::FlashOut);
    assert!(flash.flash_alpha > 0.5);
    assert!(flash.is_valid());

    let settled = anim.step(0.5, 300.0);
    assert_eq!(settled.phase, StationVisualPhase::IdleSpin);
    assert_eq!(settled.flash_alpha, 0.0);

    // Leaving wake radius returns to Dormant.
    let sleep = anim.step(0.1, 2000.0);
    assert_eq!(sleep.phase, StationVisualPhase::Dormant);

    // New-U checkpoint activation pulse & strict first-discovery toast emission.
    let mut pulse = NewUCheckpointPulse::new().with_config(1.0, 200.0);
    assert!(!pulse.is_active());
    assert_eq!(pulse.ring_radius_uu(), 0.0);
    assert_eq!(pulse.emissive_pulse(), 0.0);

    let first_evt = pulse.trigger("Sanctuary.NewU_Main", "Sanctuary");
    assert!(first_evt.first_discovery);
    assert_eq!(
        first_evt.discovery_toast.as_deref(),
        Some("You Have Discovered Fast Travel Station Sanctuary")
    );
    assert!(pulse.is_discovered("sanctuary.newu_main"));
    assert_eq!(
        pulse.take_toast().as_deref(),
        Some("You Have Discovered Fast Travel Station Sanctuary")
    );
    assert_eq!(pulse.take_toast(), None);

    let emissive_start = pulse.emissive_pulse();
    assert!(pulse.step(0.5));
    assert!(pulse.is_active());
    assert!(pulse.ring_radius_uu() > 100.0 && pulse.ring_radius_uu() <= 200.0);
    assert!(pulse.emissive_pulse() < emissive_start);
    assert!(pulse.ring_alpha() > 0.0 && pulse.ring_alpha() < 1.0);
    assert!(pulse.step(0.6));
    assert!(!pulse.is_active());

    // Repeat visit triggers visual pulse but NO duplicate discovery toast.
    let repeat_evt = pulse.trigger("  SANCTUARY.NEWU_MAIN ", "Sanctuary");
    assert!(!repeat_evt.first_discovery);
    assert_eq!(repeat_evt.discovery_toast, None);
    assert!(pulse.is_active());
    assert!(pulse.emissive_pulse() < emissive_start);
}

#[test]
fn wave23_nan_inf_zero_dt_safety_and_send_sync_bounds() {
    // Door guard & audio phase tracker reject non-finite / non-positive inputs safely.
    let mut guard = DoorPassageHoldGuard::new(
        ExportKey { level: 0, export: 1 },
        DoorPassageKind::Generic,
        [f32::NAN, 0.0, 0.0],
        [f32::INFINITY, 100.0, 200.0],
    )
    .with_pad_uu(f64::NAN)
    .with_release_delay_sec(f32::NEG_INFINITY);

    let bad_occupants = [
        DoorPassageOccupant::player(1, [f64::NAN, 0.0, 0.0], 34.0, 88.0),
        DoorPassageOccupant::claptrap(2, [f64::INFINITY, 0.0, 0.0]),
        DoorPassageOccupant::player(3, [0.0, 50.0, 50.0], -5.0, 88.0),
    ];
    let d_bad = guard.evaluate(f32::NAN, &bad_occupants);
    assert!(!d_bad.hold_open);

    // Valid trigger followed by NaN/Inf/0/-dt does not corrupt release timer.
    let good = [DoorPassageOccupant::player(1, [0.0, 50.0, 50.0], 34.0, 88.0)];
    let held = guard.evaluate(0.016, &good);
    assert!(held.hold_open);
    let timer_before = held.release_timer_sec;
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0] {
        let still = guard.evaluate(bad_dt, &[]);
        assert!(still.hold_open);
        assert_eq!(still.release_timer_sec, timer_before);
    }

    let mut audio = DoorAudioPhaseTracker::new();
    assert!(audio.update(f32::NAN, 0.5).is_empty());
    assert!(audio.update(0.0, f32::INFINITY).is_empty());
    assert!(audio.update(0.5, 0.5).is_empty());
    assert_eq!(DoorAudioPhase::cue_for_transition(f32::NAN, 1.0), None);
    assert_eq!(DoorAudioPhase::cue_for_transition(0.0, f32::NEG_INFINITY), None);

    // Reticle disambiguator rejects NaN/Inf/zero-length rays and skips corrupt candidates.
    let cfg = InteractArbiterConfig::default();
    let cands = [
        InteractCandidate::new(1, InteractCandidateKind::LootPickup, [f32::NAN, 0.0, 0.0]),
        InteractCandidate::new(2, InteractCandidateKind::Vendor, [120.0, 0.0, 0.0])
            .with_max_range(f32::INFINITY),
        InteractCandidate::new(3, InteractCandidateKind::FastTravel, [120.0, 0.0, 0.0]),
    ];
    assert!(select_best_interact_target([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], &cands, &cfg).is_none());
    assert!(select_best_interact_target([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], &cands, &cfg).is_none());
    assert!(select_best_interact_target([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], &cands, &cfg).is_none());
    let valid_pick = select_best_interact_target([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], &cands, &cfg)
        .expect("valid candidate wins over corrupt siblings");
    assert_eq!(valid_pick.id, 3);

    // Hold prompt mode sanitizes NaN/Inf/negative elapsed and duration.
    let hm = InteractPromptMode::hold_only("E", "Hold", f32::NAN, f32::INFINITY);
    assert_eq!(hm.hold_progress(), 0.0);
    assert_eq!(hm.with_hold_elapsed(-1.0).hold_progress(), 0.0);

    // Station animator & New-U pulse remain finite under NaN/Inf/zero/negative inputs.
    let mut anim = StationProximityAnimator::new(f32::NAN).with_timings(f32::INFINITY, -2.0, 0.0);
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -5.0] {
        let frame = anim.step(bad_dt, f32::NAN);
        assert!(frame.is_valid());
        assert_eq!(frame.phase, StationVisualPhase::Dormant);
    }

    let mut pulse = NewUCheckpointPulse::new().with_config(f32::NAN, f32::INFINITY);
    let _ = pulse.trigger("Station_A", "Alpha");
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0] {
        assert!(!pulse.step(bad_dt));
        assert!(pulse.emissive_pulse().is_finite());
        assert!(pulse.ring_radius_uu().is_finite());
        assert!(pulse.ring_alpha().is_finite());
    }

    // Explicit Send + Sync assertions across all Wave 23 #3 public types.
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<DoorAudioPhase>();
    assert_send_sync::<DoorAudioPhaseTracker>();
    assert_send_sync::<DoorPassageKind>();
    assert_send_sync::<DoorPassageOccupant>();
    assert_send_sync::<DoorPassageHoldGuard>();
    assert_send_sync::<InteractCandidate>();
    assert_send_sync::<InteractCandidateKind>();
    assert_send_sync::<InteractPromptMode>();
    assert_send_sync::<ow_host::interact::InteractFocusSelection>();
    assert_send_sync::<StationVisualPhase>();
    assert_send_sync::<ow_host::fast_travel_station::StationVisualFrame>();
    assert_send_sync::<StationProximityAnimator>();
    assert_send_sync::<NewUCheckpointPulse>();
    assert_send_sync::<ow_host::fast_travel_station::NewUCheckpointActivationEvent>();
}
