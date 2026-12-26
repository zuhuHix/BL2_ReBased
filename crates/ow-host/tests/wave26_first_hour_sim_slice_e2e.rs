//! Wave 26 #4 synthetic E2E tests for Sanctuary slice, slice gate, and headless simulation
//! first-hour multi-chapter verification hardening (`sanctuary_slice/**`, `slice_gate/**`, `sim.rs`).
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9);
//! zero game files, zero verbatim prose, and zero headless `wgpu`/WARP device creation.

use std::time::Duration;

use ow_host::sanctuary_slice::{
    ActionSkillRuntime, CampaignMissionRunner, GoldenChestState, MapEncounterPack,
    MoxxiTipJarState, NpcChatterCoordinator, PlaySliceGateObserver, SanctuaryHubNpcKind,
    SanctuaryHubStationKind, SanctuaryLivingCheckItem, SanctuaryLivingCheckResult,
    SanctuaryLivingSliceCheck, SanctuaryRangeCombatState, SlotMachineState,
};
use ow_host::sim::{
    HostCommand, PlayActions, STUB_CLEAR, SimError, Simulation, Snapshot, StubWorld,
    clamp_step_dt, sanitize_dt_secs,
};
use ow_host::slice_gate::{
    ChapterReadinessEntry, DEFAULT_SLICE_STEP_BUDGET, FirstHourChapter, FirstHourSliceChecklist,
    Grading, MAX_SLICE_STEP_BUDGET, Outcome, Row, Stop, clamp_step_budget, evident, exit_code,
    grade_rows, resolve_ui_movies, synthetic_hud_swf, try_synthetic_hud_swf,
};

#[test]
fn send_and_sync_bounds_hold_for_wave26_types() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<FirstHourChapter>();
    assert_send_sync::<ChapterReadinessEntry>();
    assert_send_sync::<FirstHourSliceChecklist>();
    assert_send_sync::<SanctuaryLivingCheckItem>();
    assert_send_sync::<SanctuaryLivingCheckResult>();
    assert_send_sync::<SanctuaryLivingSliceCheck>();
    assert_send_sync::<Row>();
    assert_send_sync::<Stop>();
    assert_send_sync::<HostCommand>();
    assert_send_sync::<PlayActions>();
    assert_send_sync::<Snapshot>();
    assert_send_sync::<SimError>();
}

#[test]
fn step_budget_clamping_and_overflow_guards_work() {
    assert_eq!(clamp_step_budget(0), DEFAULT_SLICE_STEP_BUDGET);
    assert_eq!(clamp_step_budget(1), 1);
    assert_eq!(clamp_step_budget(420), 420);
    assert_eq!(clamp_step_budget(MAX_SLICE_STEP_BUDGET), MAX_SLICE_STEP_BUDGET);
    assert_eq!(clamp_step_budget(u64::MAX), MAX_SLICE_STEP_BUDGET);

    let mut checklist = FirstHourSliceChecklist::new(0);
    assert_eq!(checklist.step_budget, DEFAULT_SLICE_STEP_BUDGET);
    assert!(!checklist.all_passed());
    assert_eq!(checklist.passed_count(), 0);
    assert_eq!(checklist.total_count(), 4);

    checklist.set_chapter_result(
        FirstHourChapter::Chapter1Glacial,
        true,
        DEFAULT_SLICE_STEP_BUDGET.saturating_add(1),
        "ran over budget",
        Vec::new(),
    );
    let ch1 = checklist.chapter(FirstHourChapter::Chapter1Glacial);
    assert!(!ch1.within_budget);
    assert!(!ch1.passed);
    assert!(!checklist.all_within_budget());
    assert!(ch1.blockers.iter().any(|b| b.contains("step budget exceeded")));
}

#[test]
fn non_finite_and_zero_dt_are_safe_across_sim_and_sanctuary_slice() {
    assert_eq!(sanitize_dt_secs(f32::NAN, 0.25), 0.0);
    assert_eq!(sanitize_dt_secs(f32::INFINITY, 0.25), 0.0);
    assert_eq!(sanitize_dt_secs(f32::NEG_INFINITY, 0.25), 0.0);
    assert_eq!(sanitize_dt_secs(-1.0, 0.25), 0.0);
    assert_eq!(sanitize_dt_secs(0.0, 0.25), 0.0);
    assert_eq!(sanitize_dt_secs(0.1, f32::NAN), 0.0);
    assert_eq!(sanitize_dt_secs(0.1, -0.5), 0.0);
    assert_eq!(sanitize_dt_secs(2.0, 0.25), 0.25);

    assert_eq!(
        clamp_step_dt(Duration::from_secs(5), Duration::from_millis(50)),
        Duration::from_millis(50)
    );
    assert_eq!(
        clamp_step_dt(Duration::from_millis(16), Duration::ZERO),
        Duration::ZERO
    );

    let mut stub = StubWorld::new();
    let s0 = stub
        .step(&[HostCommand::Resized { width: 1280, height: 720 }], Duration::ZERO)
        .unwrap();
    let s1 = stub.step(&[], Duration::MAX).unwrap();
    assert_eq!(s0.step, 1);
    assert_eq!(s1.step, 2);
    assert_eq!(s0.clear, STUB_CLEAR);
    assert_eq!(s1.sim_time, Duration::MAX);

    let mut range = SanctuaryRangeCombatState::new([0.0, 0.0, 0.0]);
    range.spawn_map_encounters("Sanctuary_P", [0.0, 0.0, 0.0], 0.0, 8);
    let mut skills = ActionSkillRuntime::default();
    let mut slots = SlotMachineState::new(123);
    let mut chest = GoldenChestState::new(456);
    let mut tip_jar = MoxxiTipJarState::new();
    let mut chatter = NpcChatterCoordinator::new();

    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 0.0] {
        assert!(range.step(bad_dt, [0.0, 0.0, 0.0], true).is_empty());
        let report = skills.step(bad_dt, [0.0, 0.0, 0.0], &mut range);
        assert_eq!(report.health_regen_fraction, 0.0);
        assert!(slots.step(bad_dt).is_empty());
        assert!(chest.step(bad_dt).is_empty());
        tip_jar.step(bad_dt);
        chatter.step(bad_dt);
    }

    // Large finite dt stays strictly bounded by per-step transition caps.
    let mut cash = 10_000u32;
    let _ = slots.pull(&mut cash, 8);
    let slot_events = slots.step(f32::MAX);
    assert!(slot_events.len() <= 4);

    let mut keys = 2u32;
    let _ = chest.try_open(&mut keys, 8);
    let chest_events = chest.step(f32::MAX);
    assert!(chest_events.len() <= 4);
}

#[test]
fn first_hour_checklist_validates_all_four_chapters_and_sanctuary_living_slice() {
    let chapters = FirstHourChapter::ALL;
    assert_eq!(
        chapters.map(FirstHourChapter::map_key),
        ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"]
    );
    assert_eq!(chapters.map(FirstHourChapter::number), [1, 2, 3, 4]);

    let pack_glacial = MapEncounterPack::for_map("Glacial_P");
    let pack_shelf = MapEncounterPack::for_map("SouthernShelf_P");
    let pack_ice = MapEncounterPack::for_map("Ice_P");
    let pack_sanctuary = MapEncounterPack::for_map("Sanctuary_P");
    assert!(!pack_glacial.enemies.is_empty());
    assert!(!pack_shelf.enemies.is_empty());
    assert!(!pack_ice.enemies.is_empty());
    assert!(pack_sanctuary.is_sanctuary_range);

    let missions = CampaignMissionRunner::new();
    assert!(!missions.missions().is_empty());

    let observer = PlaySliceGateObserver::new();
    let incomplete_living = SanctuaryLivingSliceCheck::from_observer_and_hub(
        &observer,
        false,
        false,
        SanctuaryHubNpcKind::ALL.len(),
        0,
    );
    assert!(!incomplete_living.all_passed());
    assert_eq!(incomplete_living.passed_count(), 0);
    assert_eq!(incomplete_living.total_count(), 7);
    assert_eq!(incomplete_living.failing_items().len(), 7);

    let mut checklist = FirstHourSliceChecklist::new(500)
        .with_sanctuary_living(incomplete_living, 120);
    assert!(!checklist.all_passed());
    assert_eq!(checklist.failing_chapters().len(), 4);
    assert!(!checklist.chapter(FirstHourChapter::Chapter4Sanctuary).blockers.is_empty());

    checklist.set_chapter_result(
        FirstHourChapter::Chapter1Glacial,
        true,
        150,
        "synthetic opening pass",
        Vec::new(),
    );
    checklist.set_chapter_result(
        FirstHourChapter::Chapter2SouthernShelf,
        true,
        220,
        "synthetic shelf pass",
        Vec::new(),
    );
    checklist.set_chapter_result(
        FirstHourChapter::Chapter3ThreeHorns,
        true,
        180,
        "synthetic divide pass",
        Vec::new(),
    );
    assert!(!checklist.all_passed());
    assert_eq!(checklist.failing_chapters(), vec![FirstHourChapter::Chapter4Sanctuary]);

    let full_living = SanctuaryLivingSliceCheck {
        combat_ok: true,
        phaselock_ok: true,
        loot_ok: true,
        vendor_ok: true,
        hub_tour_ok: true,
        save_reload_ok: true,
        die_respawn_ok: true,
        hub_npcs_ready: SanctuaryHubNpcKind::ALL.len(),
        hub_stations_ready: SanctuaryHubStationKind::ALL.len(),
        notes: Vec::new(),
    };
    assert!(full_living.all_passed());
    assert_eq!(full_living.passed_count(), 7);
    assert!(full_living.summary_line().contains("UNVERIFIED"));

    checklist.set_sanctuary_living(full_living, 410);
    assert!(checklist.all_passed());
    assert_eq!(checklist.passed_count(), 4);
    assert!(checklist.failing_chapters().is_empty());

    let lines = checklist.summary_lines();
    assert_eq!(lines.len(), 5);
    assert!(lines[0].contains("UNVERIFIED"));
    assert!(lines[4].contains("Sanctuary_P"));
}

#[test]
fn slice_gate_helpers_stay_panic_free_on_oob_and_synthetic_hud() {
    assert!(!evident(999, &[], &[]));
    assert!(!evident(0, &[], &[]));

    let movie = try_synthetic_hud_swf().unwrap();
    assert!(movie.bytes.starts_with(b"FWS"));
    assert_eq!(synthetic_hud_swf().bytes, movie.bytes);

    let (movies, used_synthetic) = resolve_ui_movies(&[]).unwrap();
    assert!(used_synthetic);
    assert_eq!(movies.len(), 1);

    let rows = grade_rows(&[], Grading::Strict, |i| evident(i, &[], &[]));
    assert_eq!(rows.len(), 14);
    assert!(rows.iter().all(|r| r.result == Outcome::Error));
    assert_eq!(exit_code(&rows), 1);
}
