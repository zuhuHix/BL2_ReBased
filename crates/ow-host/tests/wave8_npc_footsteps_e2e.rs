//! Synthetic unit and E2E tests for Wave 8A spatialized NPC / enemy / Claptrap footsteps.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Host stride, distance-cull, and voice-cap constants verified here are clean-room host stand-ins
//! (`UNVERIFIED` against the running game).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::movement::{CollisionWorld, MovementParams, Mover};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_core::units::Rotator;
use ow_host::audio::cues::{
    NPC_FOOTSTEP_CLAPTRAP_GAIN_SCALE, NPC_FOOTSTEP_CLAPTRAP_STRIDE_UU,
    NPC_FOOTSTEP_HEAVY_GAIN_SCALE, NPC_FOOTSTEP_HEAVY_STRIDE_UU,
    NPC_FOOTSTEP_HUMANOID_GAIN_SCALE, NPC_FOOTSTEP_HUMANOID_STRIDE_UU,
    NPC_FOOTSTEP_MAX_DISTANCE_UU, NPC_FOOTSTEP_MAX_PER_SEC, NPC_FOOTSTEP_MAX_PER_TICK,
    NPC_FOOTSTEP_SMALL_STRIDE_UU, NpcFootstepTracker, PlayAudioBridge, PlayAudioCue,
    npc_footstep_gain_scale, npc_footstep_stride_uu,
};
use ow_host::audio::{FootstepSurface, SpatialAudioListener, classify_footstep_surface};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::{Simulation, Snapshot};
use ow_host::story_actors::StoryActorDrawInstance;

fn make_actor(
    id: &str,
    archetype: StoryActorArchetype,
    pos: [f32; 3],
    role: StoryAnimRole,
    visible: bool,
) -> StoryActorDrawInstance {
    let mut inst = StoryActorDrawInstance::new(id, archetype, pos, 0.0);
    inst.anim_role = role;
    inst.visible = visible;
    inst
}

fn origin_listener() -> SpatialAudioListener {
    SpatialAudioListener {
        eye: [0.0, 0.0, 64.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    }
}

fn snapshot_with_actors(
    sim: &mut PlayWorld,
    surface: FootstepSurface,
    actors: Vec<StoryActorDrawInstance>,
) -> Snapshot {
    let mut snap = sim
        .step(&[], Duration::from_secs_f64(0.1))
        .expect("PlayWorld step must succeed");
    snap.footstep_surface = surface;
    snap.story_actors = actors;
    snap
}

#[test]
fn moving_npc_and_enemy_emit_surface_matched_spatial_footsteps() {
    let listener = [0.0, 0.0, 64.0];
    let surfaces = [
        ("PM_Snow_Drift", FootstepSurface::Snow, PlayAudioCue::FootstepSnow),
        ("PM_Ice_Lake", FootstepSurface::Ice, PlayAudioCue::FootstepIce),
        ("SM_Catwalk_Metal", FootstepSurface::Metal, PlayAudioCue::FootstepMetal),
        ("SM_Liar_Wood_Plank", FootstepSurface::Wood, PlayAudioCue::FootstepWood),
        ("PM_Concrete_Plaza", FootstepSurface::Concrete, PlayAudioCue::Footstep),
        ("PM_Dirt_Trail", FootstepSurface::Dirt, PlayAudioCue::FootstepDirt),
    ];

    for (label, expected_surface, expected_cue) in surfaces {
        let mut tracker = NpcFootstepTracker::new();
        let classified = classify_footstep_surface(label);
        assert_eq!(classified, expected_surface, "surface mismatch for {label}");

        // Seed actor positions.
        let mut npc = make_actor(
            "hammerlock",
            StoryActorArchetype::SirHammerlock,
            [200.0, 0.0, 0.0],
            StoryAnimRole::Move,
            true,
        );
        let mut enemy = make_actor(
            "bandit_1",
            StoryActorArchetype::BanditPsycho,
            [250.0, 150.0, 0.0],
            StoryAnimRole::Move,
            true,
        );
        assert!(tracker.update(&[npc.clone(), enemy.clone()], listener, 0.1, |_| classified).is_empty());

        // Move both horizontally over several ticks until humanoid stride triggers (200 uu total > 145 uu).
        let mut emitted = Vec::new();
        for _ in 0..8 {
            npc.feet_pos_uu[0] += 25.0;
            enemy.feet_pos_uu[0] += 25.0;
            emitted.extend(tracker.update(&[npc.clone(), enemy.clone()], listener, 0.1, |_| classified));
        }

        assert!(
            emitted.iter().any(|e| e.actor_id == "hammerlock" && e.cue == expected_cue),
            "expected {expected_cue:?} for Hammerlock on {label}, got {emitted:?}"
        );
        assert!(
            emitted.iter().any(|e| e.actor_id == "bandit_1" && e.cue == expected_cue),
            "expected {expected_cue:?} for BanditPsycho on {label}, got {emitted:?}"
        );
        for ev in &emitted {
            assert_eq!(ev.surface, expected_surface);
            assert!(ev.distance_uu < NPC_FOOTSTEP_MAX_DISTANCE_UU);
            assert!(ev.position_uu.iter().all(|c| c.is_finite()));
        }
    }
}

#[test]
fn per_archetype_stride_and_claptrap_clean_tread() {
    assert_eq!(
        npc_footstep_stride_uu(StoryActorArchetype::SirHammerlock),
        NPC_FOOTSTEP_HUMANOID_STRIDE_UU
    );
    assert_eq!(
        npc_footstep_stride_uu(StoryActorArchetype::BullymongAdult),
        NPC_FOOTSTEP_HEAVY_STRIDE_UU
    );
    assert_eq!(
        npc_footstep_stride_uu(StoryActorArchetype::BossCaptainFlynt),
        NPC_FOOTSTEP_HEAVY_STRIDE_UU
    );
    assert_eq!(
        npc_footstep_stride_uu(StoryActorArchetype::SkagPup),
        NPC_FOOTSTEP_SMALL_STRIDE_UU
    );
    assert_eq!(
        npc_footstep_stride_uu(StoryActorArchetype::Claptrap),
        NPC_FOOTSTEP_CLAPTRAP_STRIDE_UU
    );
    assert!(npc_footstep_gain_scale(StoryActorArchetype::BullymongAdult) == NPC_FOOTSTEP_HEAVY_GAIN_SCALE);
    assert!(npc_footstep_gain_scale(StoryActorArchetype::Claptrap) == NPC_FOOTSTEP_CLAPTRAP_GAIN_SCALE);
    assert!(npc_footstep_gain_scale(StoryActorArchetype::Roland) == NPC_FOOTSTEP_HUMANOID_GAIN_SCALE);

    // Move Claptrap, Roland, and a BullymongAdult at identical speed (100 uu/s over 0.1s = 10 uu/tick).
    let mut tracker = NpcFootstepTracker::new();
    let listener = [0.0, 0.0, 64.0];
    let mut clap = make_actor("claptrap", StoryActorArchetype::Claptrap, [100.0, 0.0, 0.0], StoryAnimRole::Move, true);
    let mut roland = make_actor("roland", StoryActorArchetype::Roland, [100.0, 40.0, 0.0], StoryAnimRole::Move, true);
    let mut bm = make_actor("bm", StoryActorArchetype::BullymongAdult, [100.0, -40.0, 0.0], StoryAnimRole::Move, true);
    let _ = tracker.update(&[clap.clone(), roland.clone(), bm.clone()], listener, 0.1, |_| FootstepSurface::Snow);

    let mut first_step_tick = [None, None, None];
    for tick in 1..=25 {
        clap.feet_pos_uu[0] += 10.0;
        roland.feet_pos_uu[0] += 10.0;
        bm.feet_pos_uu[0] += 10.0;
        let evs = tracker.update(&[clap.clone(), roland.clone(), bm.clone()], listener, 0.1, |_| FootstepSurface::Snow);
        for ev in evs {
            match ev.actor_id.as_str() {
                "claptrap" if first_step_tick[0].is_none() => first_step_tick[0] = Some(tick),
                "roland" if first_step_tick[1].is_none() => first_step_tick[1] = Some(tick),
                "bm" if first_step_tick[2].is_none() => first_step_tick[2] = Some(tick),
                _ => {}
            }
        }
    }

    let (Some(clap_t), Some(roland_t), Some(bm_t)) = (first_step_tick[0], first_step_tick[1], first_step_tick[2]) else {
        panic!("expected all three actors to emit a footstep, got {first_step_tick:?}");
    };
    assert!(roland_t < clap_t, "humanoid stride should trigger before Claptrap wheel tread ({roland_t} vs {clap_t})");
    assert!(clap_t < bm_t, "Claptrap tread should trigger before heavy Bullymong stride ({clap_t} vs {bm_t})");
}

#[test]
fn stationary_dead_invisible_dummy_and_airborne_emit_zero_footsteps() {
    let mut tracker = NpcFootstepTracker::new();
    let listener = [0.0, 0.0, 64.0];
    let mut stationary = make_actor("lilith_idle", StoryActorArchetype::Lilith, [100.0, 0.0, 0.0], StoryAnimRole::Idle, true);
    let mut dead = make_actor("dead_psycho", StoryActorArchetype::BanditPsycho, [120.0, 0.0, 0.0], StoryAnimRole::Death, true);
    let mut hidden = make_actor("hidden_npc", StoryActorArchetype::Marcus, [140.0, 0.0, 0.0], StoryAnimRole::Move, false);
    let mut dummy = make_actor("range_dummy", StoryActorArchetype::TargetDummy, [160.0, 0.0, 0.0], StoryAnimRole::Move, true);
    let mut airborne = make_actor("jumping_bm", StoryActorArchetype::BullymongAdult, [180.0, 0.0, 0.0], StoryAnimRole::Move, true);

    let _ = tracker.update(
        &[stationary.clone(), dead.clone(), hidden.clone(), dummy.clone(), airborne.clone()],
        listener,
        0.1,
        |_| FootstepSurface::Metal,
    );
    // Dead, hidden, and TargetDummy actors must not remain tracked.
    assert_eq!(tracker.tracked_actor_count(), 2);

    let mut total_emitted = 0usize;
    for _ in 0..15 {
        // Stationary jitters below movement threshold.
        stationary.feet_pos_uu[0] += 0.5;
        // Dead, hidden, dummy move fast horizontally but must never emit.
        dead.feet_pos_uu[0] += 40.0;
        hidden.feet_pos_uu[0] += 40.0;
        dummy.feet_pos_uu[0] += 40.0;
        // Airborne rises faster than NPC_FOOTSTEP_MAX_ABS_VZ_UU (25 uu / 0.1s = 250 uu/s).
        airborne.feet_pos_uu[0] += 30.0;
        airborne.feet_pos_uu[2] += 25.0;

        let evs = tracker.update(
            &[stationary.clone(), dead.clone(), hidden.clone(), dummy.clone(), airborne.clone()],
            listener,
            0.1,
            |_| FootstepSurface::Metal,
        );
        total_emitted += evs.len();
    }
    assert_eq!(total_emitted, 0, "stationary, dead, hidden, dummy, and airborne actors must emit 0 footsteps");
}

#[test]
fn teleport_and_nan_inf_do_not_burst_footsteps() {
    let mut tracker = NpcFootstepTracker::new();
    let listener = [0.0, 0.0, 64.0];
    let mut npc = make_actor("roland", StoryActorArchetype::Roland, [100.0, 0.0, 0.0], StoryAnimRole::Move, true);
    assert!(tracker.update(&[npc.clone()], listener, 0.1, |_| FootstepSurface::Wood).is_empty());

    // Build partial stride right below threshold.
    for _ in 0..4 {
        npc.feet_pos_uu[0] += 30.0;
        assert!(tracker.update(&[npc.clone()], listener, 0.1, |_| FootstepSurface::Wood).is_empty());
    }
    assert!(tracker.actor_stride_accum("roland").is_some_and(|a| a > 100.0));

    // Teleport jump of 1,000 uu (> NPC_FOOTSTEP_TELEPORT_DIST_UU).
    npc.feet_pos_uu[0] += 1_000.0;
    let evs = tracker.update(&[npc.clone()], listener, 0.1, |_| FootstepSurface::Wood);
    assert!(evs.is_empty(), "teleport must emit 0 footsteps, got {evs:?}");
    assert_eq!(tracker.actor_stride_accum("roland"), Some(0.0));

    // Non-finite position and non-finite dt must be ignored safely.
    let nan_actor = make_actor("nan_actor", StoryActorArchetype::BanditPsycho, [f32::NAN, 0.0, 0.0], StoryAnimRole::Move, true);
    let inf_actor = make_actor("inf_actor", StoryActorArchetype::BanditPsycho, [f32::INFINITY, 0.0, 0.0], StoryAnimRole::Move, true);
    assert!(tracker.update(&[nan_actor, inf_actor], listener, 0.1, |_| FootstepSurface::Snow).is_empty());
    assert!(tracker.update(&[npc.clone()], listener, f32::NAN, |_| FootstepSurface::Snow).is_empty());
    assert!(tracker.update(&[npc], [f64::NAN, 0.0, 0.0], 0.1, |_| FootstepSurface::Snow).is_empty());
}

#[test]
fn distance_cull_prevents_far_actor_footsteps() {
    let mut tracker = NpcFootstepTracker::new();
    let listener = [0.0, 0.0, 64.0];
    let mut far_enemy = make_actor(
        "far_bandit",
        StoryActorArchetype::BanditMarauder,
        [NPC_FOOTSTEP_MAX_DISTANCE_UU + 250.0, 0.0, 0.0],
        StoryAnimRole::Move,
        true,
    );
    let _ = tracker.update(&[far_enemy.clone()], listener, 0.1, |_| FootstepSurface::Dirt);

    let mut total = 0usize;
    for _ in 0..20 {
        far_enemy.feet_pos_uu[0] += 40.0;
        total += tracker.update(&[far_enemy.clone()], listener, 0.1, |_| FootstepSurface::Dirt).len();
    }
    assert_eq!(total, 0, "actors beyond NPC_FOOTSTEP_MAX_DISTANCE_UU must emit 0 footsteps");
}

#[test]
fn large_pack_respects_per_tick_and_per_second_voice_caps() {
    let mut tracker = NpcFootstepTracker::new();
    let listener = [0.0, 0.0, 64.0];
    let mut pack: Vec<StoryActorDrawInstance> = (0..12)
        .map(|i| {
            make_actor(
                &format!("bandit_{i:02}"),
                StoryActorArchetype::BanditPsycho,
                [120.0 + (i as f32) * 35.0, 0.0, 0.0],
                StoryAnimRole::Move,
                true,
            )
        })
        .collect();

    let _ = tracker.update(&pack, listener, 0.1, |_| FootstepSurface::Snow);

    let mut emitted_in_one_sec = 0usize;
    let mut max_per_tick = 0usize;
    // 10 ticks * 0.1 s = 1.0 s window, moving 40 uu/tick (400 uu/s).
    for _ in 0..10 {
        for actor in &mut pack {
            actor.feet_pos_uu[0] += 40.0;
        }
        let evs = tracker.update(&pack, listener, 0.1, |_| FootstepSurface::Snow);
        assert!(
            evs.len() <= NPC_FOOTSTEP_MAX_PER_TICK,
            "per-tick cap exceeded: {} > {NPC_FOOTSTEP_MAX_PER_TICK}",
            evs.len()
        );
        // Closest actors should be ordered ascending by distance.
        for pair in evs.windows(2) {
            assert!(pair[0].distance_uu <= pair[1].distance_uu);
        }
        max_per_tick = max_per_tick.max(evs.len());
        emitted_in_one_sec += evs.len();
    }

    assert!(max_per_tick > 0, "expected pack footsteps to fire");
    assert!(
        emitted_in_one_sec <= NPC_FOOTSTEP_MAX_PER_SEC,
        "per-second cap exceeded: {emitted_in_one_sec} > {NPC_FOOTSTEP_MAX_PER_SEC}"
    );
}

#[test]
fn despawn_pruning_and_map_reset_clear_stride_state() {
    let mut tracker = NpcFootstepTracker::new();
    let listener = [0.0, 0.0, 64.0];
    let a = make_actor("npc_a", StoryActorArchetype::SirHammerlock, [100.0, 0.0, 0.0], StoryAnimRole::Move, true);
    let b = make_actor("npc_b", StoryActorArchetype::BanditPsycho, [200.0, 0.0, 0.0], StoryAnimRole::Move, true);

    let _ = tracker.update(&[a.clone(), b], listener, 0.1, |_| FootstepSurface::Wood);
    assert_eq!(tracker.tracked_actor_count(), 2);

    // Despawn npc_b: tracker must prune immediately.
    let _ = tracker.update(&[a], listener, 0.1, |_| FootstepSurface::Wood);
    assert_eq!(tracker.tracked_actor_count(), 1);
    assert!(tracker.actor_stride_accum("npc_b").is_none());

    // Map reset clears remaining tracked state.
    tracker.clear();
    assert_eq!(tracker.tracked_actor_count(), 0);
    assert!(tracker.actor_stride_accum("npc_a").is_none());
}

#[test]
fn play_audio_bridge_sync_snapshot_routes_story_actors_and_never_spams_claptrap_servo() {
    let mut sim = PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 64.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    );
    // Verify PlayWorld::classify_surface_at falls back cleanly on empty world / non-finite input.
    let expected_default = sim.compute_footstep_surface();
    assert_eq!(sim.classify_surface_at([0.0, 0.0, 0.0]), expected_default);
    assert_eq!(sim.classify_surface_at([f64::NAN, 0.0, 0.0]), expected_default);

    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");
    let mut clap = make_actor(
        "claptrap_glacial",
        StoryActorArchetype::Claptrap,
        [120.0, 0.0, 0.0],
        StoryAnimRole::Move,
        true,
    );

    let seed = snapshot_with_actors(&mut sim, FootstepSurface::Snow, vec![clap.clone()]);
    let _ = bridge.sync_snapshot(&seed, 0.1);
    assert_eq!(bridge.npc_footsteps().tracked_actor_count(), 1);

    let mut emitted_cues = Vec::new();
    for _ in 0..8 {
        clap.feet_pos_uu[0] += 25.0;
        let snap = snapshot_with_actors(&mut sim, FootstepSurface::Snow, vec![clap.clone()]);
        let _ = bridge.sync_snapshot(&snap, 0.1);
        for ev in bridge.last_npc_footsteps() {
            emitted_cues.push(ev.cue);
        }
        if let Some(last_ev) = bridge.last_triggered_event() {
            assert!(
                !last_ev.to_ascii_lowercase().contains("claptrap_run_short"),
                "must never trigger Ak_Play_Claptrap_Run_Short_* servo spam, got {last_ev}"
            );
        }
    }
    assert!(
        emitted_cues.contains(&PlayAudioCue::FootstepSnow),
        "expected Claptrap moving on snow to emit FootstepSnow, got {emitted_cues:?}"
    );

    // Explicit reset clears bridge NPC footstep tracker cleanly.
    bridge.reset_npc_footsteps();
    assert_eq!(bridge.npc_footsteps().tracked_actor_count(), 0);
    assert!(bridge.last_npc_footsteps().is_empty());

    // Per-actor surface resolver API also works directly with PlayAudioBridge.
    let listener = origin_listener();
    let mut wood_npc = make_actor("roland_wood", StoryActorArchetype::Roland, [100.0, 0.0, 0.0], StoryAnimRole::Move, true);
    let _ = bridge.update_npc_footsteps_with_surface(&[wood_npc.clone()], &listener, 0.1, |_| FootstepSurface::Wood);
    let mut wood_hit = false;
    for _ in 0..8 {
        wood_npc.feet_pos_uu[0] += 25.0;
        let _ = bridge.update_npc_footsteps_with_surface(&[wood_npc.clone()], &listener, 0.1, |_| FootstepSurface::Wood);
        if bridge.last_npc_footsteps().iter().any(|e| e.cue == PlayAudioCue::FootstepWood) {
            wood_hit = true;
        }
    }
    assert!(wood_hit, "expected FootstepWood from per-actor surface resolver");
}
