//! Synthetic E2E tests for Wave 9A per-actor surface-matched live NPC footsteps routed through
//! [`PlayAudioBridge::sync_snapshot_with_options_and_surfaces`] with zero double-stepping.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Host stride, distance-cull, and voice-cap constants exercised here are clean-room host stand-ins
//! (`UNVERIFIED` against the running game).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::movement::{CollisionWorld, MovementParams, Mover};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::audio::FootstepSurface;
use ow_host::audio::cues::{PlayAudioBridge, PlayAudioCue};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::{Simulation, Snapshot};
use ow_host::story_actors::StoryActorDrawInstance;

fn make_actor(
    id: &str,
    archetype: StoryActorArchetype,
    pos: [f32; 3],
) -> StoryActorDrawInstance {
    let mut inst = StoryActorDrawInstance::new(id, archetype, pos, 0.0);
    inst.anim_role = StoryAnimRole::Move;
    inst.visible = true;
    inst
}

fn snapshot_with_actors(
    sim: &mut PlayWorld,
    player_surface: FootstepSurface,
    actors: Vec<StoryActorDrawInstance>,
) -> Snapshot {
    let mut snap = sim
        .step(&[], Duration::from_secs_f64(0.1))
        .expect("PlayWorld step must succeed");
    snap.footstep_surface = player_surface;
    snap.story_actors = actors;
    snap
}

fn new_play_world() -> PlayWorld {
    PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        Mover::spawn(
            MovementParams::maya(),
            [0.0, 0.0, 64.0],
            Rotator::new(0, 0, 0),
        ),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
}

#[test]
fn per_actor_surfaces_emit_distinct_metal_and_snow_cues_single_step() {
    let mut sim = new_play_world();
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");

    let mut actor_metal = make_actor(
        "bandit_catwalk",
        StoryActorArchetype::BanditPsycho,
        [160.0, -80.0, 0.0],
    );
    let mut actor_snow = make_actor(
        "hammerlock_snow",
        StoryActorArchetype::SirHammerlock,
        [160.0, 80.0, 0.0],
    );

    let mut surface_map: DetMap<String, FootstepSurface> = DetMap::new();
    surface_map.insert(actor_metal.id.clone(), FootstepSurface::Metal);
    surface_map.insert(actor_snow.id.clone(), FootstepSurface::Snow);

    // Seed positions while the player stands on Concrete.
    let seed = snapshot_with_actors(
        &mut sim,
        FootstepSurface::Concrete,
        vec![actor_metal.clone(), actor_snow.clone()],
    );
    let _ = bridge.sync_snapshot_with_options_and_surfaces(&seed, 0.1, false, |actor| {
        surface_map
            .get(&actor.id)
            .copied()
            .unwrap_or(seed.footstep_surface)
    });
    assert!(bridge.last_npc_footsteps().is_empty());

    // Advance both actors identically by 25 uu/tick (humanoid stride = 145 uu):
    // ticks 1..=5 => 125 uu (below stride), tick 6 => 150 uu (single stride crossing for both!).
    let mut metal_hits = 0usize;
    let mut snow_hits = 0usize;
    let mut concrete_hits = 0usize;
    let mut stride_crossing_tick = None;

    for tick in 1..=7 {
        actor_metal.feet_pos_uu[0] += 25.0;
        actor_snow.feet_pos_uu[0] += 25.0;
        let snap = snapshot_with_actors(
            &mut sim,
            FootstepSurface::Concrete,
            vec![actor_metal.clone(), actor_snow.clone()],
        );
        let default_surface = snap.footstep_surface;
        let _ = bridge.sync_snapshot_with_options_and_surfaces(&snap, 0.1, false, |actor| {
            surface_map
                .get(&actor.id)
                .copied()
                .unwrap_or(default_surface)
        });

        let events = bridge.last_npc_footsteps();
        if !events.is_empty() && stride_crossing_tick.is_none() {
            stride_crossing_tick = Some(tick);
            // Both actors must emit in the exact same single frame, once each (zero double-step).
            assert_eq!(
                events.len(),
                2,
                "expected exactly 1 footstep per actor on stride crossing tick {tick}, got {events:?}"
            );
        }
        for ev in events {
            match (ev.actor_id.as_str(), ev.surface, ev.cue) {
                ("bandit_catwalk", FootstepSurface::Metal, PlayAudioCue::FootstepMetal) => {
                    metal_hits += 1;
                }
                ("hammerlock_snow", FootstepSurface::Snow, PlayAudioCue::FootstepSnow) => {
                    snow_hits += 1;
                }
                (_, FootstepSurface::Concrete, PlayAudioCue::Footstep) => {
                    concrete_hits += 1;
                }
                other => panic!("unexpected footstep event: {other:?}"),
            }
        }
    }

    assert_eq!(
        stride_crossing_tick,
        Some(6),
        "single-stepped humanoid stride should cross on tick 6 (150 uu > 145 uu), not earlier (would imply double-stepping)"
    );
    assert_eq!(metal_hits, 1, "expected exactly 1 FootstepMetal event");
    assert_eq!(snow_hits, 1, "expected exactly 1 FootstepSnow event");
    assert_eq!(
        concrete_hits, 0,
        "mapped actors must not inherit player Concrete surface"
    );
}

#[test]
fn unmapped_actor_falls_back_to_snapshot_footstep_surface() {
    let mut sim = new_play_world();
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");

    let mut mapped = make_actor(
        "bandit_metal",
        StoryActorArchetype::BanditPsycho,
        [150.0, -50.0, 0.0],
    );
    let mut unmapped = make_actor(
        "roland_unmapped",
        StoryActorArchetype::Roland,
        [150.0, 50.0, 0.0],
    );

    let mut surface_map: DetMap<String, FootstepSurface> = DetMap::new();
    surface_map.insert(mapped.id.clone(), FootstepSurface::Metal);

    let seed = snapshot_with_actors(
        &mut sim,
        FootstepSurface::Concrete,
        vec![mapped.clone(), unmapped.clone()],
    );
    let default_surface = seed.footstep_surface;
    let _ = bridge.sync_snapshot_with_options_and_surfaces(&seed, 0.1, false, |actor| {
        surface_map
            .get(&actor.id)
            .copied()
            .unwrap_or(default_surface)
    });

    let mut metal_hits = 0usize;
    let mut fallback_hits = 0usize;
    for _ in 1..=7 {
        mapped.feet_pos_uu[0] += 25.0;
        unmapped.feet_pos_uu[0] += 25.0;
        let snap = snapshot_with_actors(
            &mut sim,
            FootstepSurface::Concrete,
            vec![mapped.clone(), unmapped.clone()],
        );
        let default_surface = snap.footstep_surface;
        let _ = bridge.sync_snapshot_with_options_and_surfaces(&snap, 0.1, false, |actor| {
            surface_map
                .get(&actor.id)
                .copied()
                .unwrap_or(default_surface)
        });

        for ev in bridge.last_npc_footsteps() {
            match (ev.actor_id.as_str(), ev.surface, ev.cue) {
                ("bandit_metal", FootstepSurface::Metal, PlayAudioCue::FootstepMetal) => {
                    metal_hits += 1;
                }
                ("roland_unmapped", FootstepSurface::Concrete, PlayAudioCue::Footstep) => {
                    fallback_hits += 1;
                }
                other => panic!("unexpected footstep event: {other:?}"),
            }
        }
    }

    assert_eq!(metal_hits, 1);
    assert_eq!(
        fallback_hits, 1,
        "unmapped actor must fall back cleanly to snapshot Concrete footstep surface"
    );
}

#[test]
fn legacy_sync_snapshot_with_options_preserves_snapshot_surface_behavior() {
    let mut sim = new_play_world();
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");

    let mut actor_a = make_actor("npc_a", StoryActorArchetype::SirHammerlock, [140.0, -60.0, 0.0]);
    let mut actor_b = make_actor("npc_b", StoryActorArchetype::BanditPsycho, [140.0, 60.0, 0.0]);

    let seed = snapshot_with_actors(
        &mut sim,
        FootstepSurface::Wood,
        vec![actor_a.clone(), actor_b.clone()],
    );
    let _ = bridge.sync_snapshot_with_options(&seed, 0.1, false);

    let mut wood_hits = 0usize;
    for _ in 1..=7 {
        actor_a.feet_pos_uu[0] += 25.0;
        actor_b.feet_pos_uu[0] += 25.0;
        let snap = snapshot_with_actors(
            &mut sim,
            FootstepSurface::Wood,
            vec![actor_a.clone(), actor_b.clone()],
        );
        let _ = bridge.sync_snapshot_with_options(&snap, 0.1, false);
        for ev in bridge.last_npc_footsteps() {
            assert_eq!(ev.surface, FootstepSurface::Wood);
            assert_eq!(ev.cue, PlayAudioCue::FootstepWood);
            wood_hits += 1;
        }
    }

    assert_eq!(
        wood_hits, 2,
        "legacy sync_snapshot_with_options must route both actors using snap.footstep_surface"
    );
}
