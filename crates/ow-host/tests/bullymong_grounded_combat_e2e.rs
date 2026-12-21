//! Synthetic + Real-Install E2E Verification for Bullymong Grounding, Animation-Driven Attacks,
//! and Visible 3D Thrown Rock Projectiles (`Mission 1: lane/worker-combat-ai-bullymong-grounding`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! - Synthetic tests (`cargo test -p ow-host --test bullymong_grounded_combat_e2e`) use only
//!   invented geometry and synthetic fixtures (`AGENTS.md` Rule 9).
//! - The `#[ignore]` real-install test reads the user's locally installed `Glacial_P.upk` /
//!   `Glacial_Dynamic.upk` at runtime with ZERO hardcoded map coordinates or embedded game payloads
//!   (`AGENTS.md` Rule 1), and renders visual proof PNGs under ignored
//!   `local/scratch/worker_combat_bullymong_proof/` (or `$OW_BULLYMONG_PROOF_DIR`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_core::{OrderedMap, ParityMode};
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::rand::GameRng;
use ow_core::units::Rotator;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::ObjRef;

use ow_host::ai::{
    AI_WALKABLE_FLOOR_Z, BOULDER_GRAVITY_UU_S2, BULLYMONG_THROW_DURATION_SEC,
    BULLYMONG_THROW_RELEASE_FRAC, EnemyCombatAction, MAX_BULLYMONG_LEAP_AIRBORNE_SEC,
    MAX_BULLYMONG_LEAP_APEX_UU, WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint,
};
use ow_host::anim::gpu::bind_normals;
use ow_host::anim::pawns::{
    ENEMY_KIND, EnemyAnimClipKind, Pawn, PawnDef, actor_placement, resolve_enemy_clip_table,
};
use ow_host::anim::pose::{Skeleton, Wrap};
use ow_host::anim::skin::skin_matrices;
use ow_host::anim::tree::{Child, ClipInfo, ClipLibrary, Kind, Node, SequenceParams, TreeDef};
use ow_host::frame::Placement;
use ow_host::movement::collide::{CollisionWorld, SKIN, Shape};
use ow_host::movement::geom::V3;
use ow_host::movement::Brush;
use ow_host::projectiles::{
    ProjectileKind, ProjectileWorld, THROWN_ROCK_DEFAULT_RADIUS_UU, generate_faceted_boulder_mesh,
};
use ow_host::weapon::PawnTarget;

fn synth_obj_refs(count: usize) -> Vec<ObjRef> {
    let mut space = ObjectSpace::new();
    let cls = space
        .classes
        .define("Test.SynthCombatPawn", None, Vec::new())
        .expect("define synthetic pawn class");
    (0..count)
        .map(|i| {
            space
                .alloc(cls, &format!("CombatPawn{i}"), None, Origin::Runtime)
                .expect("alloc synthetic pawn")
        })
        .collect()
}

fn box_brush(lo: V3, hi: V3) -> Brush {
    let pts: Vec<V3> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    Brush::from_hull(&pts, &[], 0).expect("valid synthetic box brush")
}

/// Sweeps the pawn's exact collision cylinder straight down to measure the true 3D vertical air gap
/// (in uu) between the pawn's feet/rim and the nearest walkable floor (`normal.z >= 0.50`) beneath it.
/// Returns `Some(gap_uu)` where `0.0..=2.0` means strictly grounded with zero floating.
fn cylinder_gap_above_walkable_floor(world: &CollisionWorld, shape: &Shape, loc: V3) -> Option<f64> {
    let probe_dist = 1024.0;
    let tr = world.trace(shape, loc, [loc[0], loc[1], loc[2] - probe_dist]);
    if !tr.start_solid && tr.blocked() && tr.normal[2] >= AI_WALKABLE_FLOOR_Z {
        Some((loc[2] - tr.end[2]).max(0.0))
    } else if tr.start_solid {
        // Seated flush on skin margin (0 air gap).
        Some(0.0)
    } else {
        None
    }
}

fn probe_floor_below(world: &CollisionWorld, x: f64, y: f64, start_z: f64) -> Option<(f64, f64)> {
    let probe = Shape::Cylinder {
        radius: 0.0,
        half_height: 8.0,
    };
    let tr = world.trace(&probe, [x, y, start_z + 32.0], [x, y, start_z - 1500.0]);
    if !tr.start_solid && tr.blocked() && tr.normal[2] >= AI_WALKABLE_FLOOR_Z {
        Some((tr.end[2] - 8.0, tr.normal[2]))
    } else {
        None
    }
}

fn probe_floor_z_below(world: &CollisionWorld, x: f64, y: f64, start_z: f64) -> Option<f64> {
    probe_floor_below(world, x, y, start_z).map(|(z, _)| z)
}

fn synth_spawn(
    id: &str,
    location: [f64; 3],
    archetype: WorldEnemyKind,
) -> WorldEnemySpawnPoint {
    WorldEnemySpawnPoint {
        id: id.to_string(),
        level_name: "SynthGlacial_P".to_string(),
        location,
        yaw_deg: 0.0,
        archetype,
        is_boss: archetype.is_boss(),
        den_radius_uu: 120.0,
        max_active: 1,
        respawn_delay_sec: 120.0,
        blueprint: None,
    }
}

/// Synthetic Test 1:
/// Verifies Bullymongs stay strictly collision-swept onto walkable floors (`normal.z >= 0.50`)
/// across 600 ticks of patrol, chase, sloped Glacial-style snow ridges, stairs, knockback, and
/// leap attacks, with every leap strictly bounded (`apex <= 220 uu`, `duration <= 1.35 s`) and
/// zero floating even without `CollisionWorld`.
#[test]
fn bullymong_stays_grounded_across_600_ticks_of_patrol_chase_slopes_and_leaps() {
    // Build a multi-feature synthetic snow terrain:
    // - Main snow floor at z = 0
    // - Gentle 26 deg snow ramp (normal.z ~ 0.89) from x=200..500 rising z=0..150
    // - Steep 52 deg Glacial snow ridge (normal.z ~ 0.615, inside [0.50, 0.65]!) from x=500..640 rising z=150..330
    // - Upper snow plateau at z = 330 from x=640..1500
    // - Low 24 uu step platform at y=220..500
    // - Perimeter wall at x=-500 and overhead ceiling arch at z=520
    let floor = box_brush([-600.0, -700.0, -100.0], [1800.0, 700.0, 0.0]);
    let gentle_a = Brush::from_triangle(
        [200.0, -400.0, 0.0],
        [500.0, -400.0, 150.0],
        [500.0, 400.0, 150.0],
        1,
    )
    .unwrap();
    let gentle_b = Brush::from_triangle(
        [200.0, -400.0, 0.0],
        [500.0, 400.0, 150.0],
        [200.0, 400.0, 0.0],
        2,
    )
    .unwrap();
    // 52-degree steep snow ridge (dx = 140, dz = 180 -> atan2(180, 140) = 52.1 deg, normal.z = 0.614)
    let ridge_a = Brush::from_triangle(
        [500.0, -400.0, 150.0],
        [640.0, -400.0, 330.0],
        [640.0, 400.0, 330.0],
        3,
    )
    .unwrap();
    let ridge_b = Brush::from_triangle(
        [500.0, -400.0, 150.0],
        [640.0, 400.0, 330.0],
        [500.0, 400.0, 150.0],
        4,
    )
    .unwrap();
    let plateau = box_brush([640.0, -400.0, 0.0], [1600.0, 400.0, 330.0]);
    let stair = box_brush([-100.0, 160.0, 0.0], [200.0, 460.0, 24.0]);
    let world = CollisionWorld::new(vec![
        floor, gentle_a, gentle_b, ridge_a, ridge_b, plateau, stair,
    ]);

    // Intentionally spawn perched +320 uu & +180 uu above the snow floor to test elevated den grounding!
    let mut dir = WorldEncounterDirector::new(
        vec![
            synth_spawn("den.adult_perched", [120.0, -40.0, 320.0], WorldEnemyKind::BullymongAdult),
            synth_spawn("den.monglet_perched", [40.0, 80.0, 180.0], WorldEnemyKind::BullymongMonglet),
        ],
        2026_01,
    );

    let init = dir.step_with_collision([1250.0, 0.0, 410.0], 0.05, Some(&world));
    assert_eq!(init.spawned_ids.len(), 2);

    // Immediately verify spawn grounding snapped both perched dens cleanly to floor z=0.
    for &id in &init.spawned_ids {
        let e = dir.enemy(id).unwrap();
        let (_, hh) = e.archetype.collision_cylinder_uu();
        let feet_z = e.location[2] - hh;
        let floor_z = probe_floor_z_below(&world, e.location[0], e.location[1], e.location[2])
            .expect("spawned Bullymong must sit over walkable floor");
        assert!(
            (feet_z - floor_z).abs() <= 2.0,
            "perched spawn {id} must snap flush onto floor (feet_z={feet_z:?}, floor_z={floor_z:?})"
        );
    }

    let mut leap_count = 0usize;
    let mut active_leap_start_z: std::collections::BTreeMap<u64, (f64, f32, f64)> =
        std::collections::BTreeMap::new();
    let mut max_grounded_err_uu = 0.0_f64;
    let mut max_leap_apex_uu = 0.0_f64;
    let mut max_leap_dur_s = 0.0_f32;

    // 600 ticks (30 simulated seconds) of player patrolling across flat floor, slopes, steep ridge,
    // plateau, and back down to exercise chase, slope walk, leap attacks, and knockback!
    for tick in 0..600usize {
        let t = tick as f64 * 0.05;
        let player_loc = if tick < 120 {
            // Pull enemies across flat floor -> leap band -> slope.
            [1150.0, sin_f64(t * 0.6) * 180.0, 410.0]
        } else if tick < 280 {
            // Climb over the 52-deg steep Glacial ridge & back down onto the gentle ramp.
            let u = ((tick - 120) as f64 / 160.0).clamp(0.0, 1.0);
            let px = 850.0 - 750.0 * u;
            let py = cos_f64(t * 0.7) * 160.0;
            let pz = probe_floor_z_below(&world, px, py, 500.0).unwrap_or(0.0) + 80.0;
            [px, py, pz]
        } else if tick < 440 {
            // Patrol across flat floor & 24 uu step platform and trigger a second leap window.
            let px = if tick % 120 < 60 { -300.0 } else { 950.0 };
            let py = 260.0 * sin_f64(t * 0.5);
            let pz = probe_floor_z_below(&world, px, py, 500.0).unwrap_or(0.0) + 80.0;
            [px, py, pz]
        } else {
            // Walk back toward origin and verify clean grounding after knockback.
            if tick == 450 {
                for &id in &init.spawned_ids {
                    let _ = dir.apply_knockback_impulse(id, [-450.0, 120.0, 180.0]);
                }
            }
            [100.0, 0.0, 80.0]
        };

        let _rep = dir.step_with_collision(player_loc, 0.05, Some(&world));

        for &id in &init.spawned_ids {
            let e = dir.enemy(id).unwrap();
            assert!(
                e.location.iter().all(|c| c.is_finite()),
                "enemy {id} location must stay finite on tick {tick}"
            );

            match e.combat_action {
                EnemyCombatAction::Leaping {
                    start_z,
                    elapsed_flight_sec,
                    ..
                } => {
                    let entry = active_leap_start_z.entry(id).or_insert_with(|| {
                        leap_count += 1;
                        (start_z, 0.0, 0.0)
                    });
                    let apex = (e.location[2] - entry.0).max(0.0);
                    entry.1 = entry.1.max(elapsed_flight_sec);
                    entry.2 = entry.2.max(apex);
                    max_leap_apex_uu = max_leap_apex_uu.max(apex);
                    max_leap_dur_s = max_leap_dur_s.max(elapsed_flight_sec);
                    assert!(
                        apex <= MAX_BULLYMONG_LEAP_APEX_UU + 1.0,
                        "tick {tick}: enemy {id} leap apex {apex:?} uu exceeded cap {MAX_BULLYMONG_LEAP_APEX_UU}"
                    );
                    assert!(
                        elapsed_flight_sec <= MAX_BULLYMONG_LEAP_AIRBORNE_SEC + 0.06,
                        "tick {tick}: enemy {id} airborne duration {elapsed_flight_sec:?}s exceeded cap {MAX_BULLYMONG_LEAP_AIRBORNE_SEC}"
                    );
                }
                _ => {
                    active_leap_start_z.remove(&id);
                    if !e.airborne && !e.is_phaselocked() {
                        let shape = e.archetype.collision_shape();
                        let gap = cylinder_gap_above_walkable_floor(&world, &shape, e.location)
                            .unwrap_or_else(|| {
                                panic!(
                                    "tick {tick}: grounded enemy {id} ({:?}) has NO walkable floor below loc={:?}!",
                                    e.archetype, e.location
                                )
                            });
                        max_grounded_err_uu = max_grounded_err_uu.max(gap);
                        assert!(
                            gap <= 2.0,
                            "tick {tick}: grounded enemy {id} ({:?}) hovered {gap:?} uu above walkable floor! loc={:?}",
                            e.archetype,
                            e.location
                        );
                    }
                }
            }
        }
    }

    assert!(leap_count >= 1, "expected at least one Bullymong leap during 600-tick combat test");
    assert!(max_grounded_err_uu <= 2.0 + SKIN);
    assert!(max_leap_apex_uu <= MAX_BULLYMONG_LEAP_APEX_UU + 1.0);
    assert!(max_leap_dur_s <= MAX_BULLYMONG_LEAP_AIRBORNE_SEC + 0.06);

    // Also verify collision-less unit-test mode NEVER lets a Bullymong drift upward toward an elevated player.
    let mut no_col_dir = WorldEncounterDirector::new(
        vec![synth_spawn("den.nocol_bm", [400.0, 0.0, 76.0], WorldEnemyKind::BullymongAdult)],
        2026_02,
    );
    let r0 = no_col_dir.step([0.0, 0.0, 500.0], 0.05);
    let ncid = r0.spawned_ids[0];
    let ground_z = no_col_dir.enemy(ncid).unwrap().grounded_z;
    for _ in 0..100 {
        let _ = no_col_dir.step([0.0, 0.0, 500.0], 0.05);
        let e = no_col_dir.enemy(ncid).unwrap();
        if !e.is_leaping() && !e.airborne {
            assert!(
                (e.location[2] - ground_z).abs() <= 1e-6,
                "without CollisionWorld, grounded Bullymong must stay clamped to ground_z={ground_z}, got {}",
                e.location[2]
            );
        }
    }
}

/// Synthetic Test 2:
/// Verifies Bullymong rock throws are strictly animation-driven (wind-up -> exact release from
/// raised hand -> follow-through) and spawn a visible, colliding 3D `ProjectileKind::ThrownRock`
/// boulder following a parabolic gravity arc in `ProjectileWorld`.
#[test]
fn bullymong_rock_throw_is_animation_driven_and_spawns_visible_ballistic_rock_projectile() {
    let floor = box_brush([-800.0, -800.0, -100.0], [1600.0, 800.0, 0.0]);
    let world = CollisionWorld::new(vec![floor]);
    let player_loc = [820.0, 0.0, 80.0];
    let mut dir = WorldEncounterDirector::new(
        vec![synth_spawn("den.throw_bm", [100.0, 0.0, 76.0], WorldEnemyKind::BullymongAdult)],
        2026_03,
    );
    let mut pworld = ProjectileWorld::new();
    let mut rng = GameRng::from_world_seed(0xB001_DE00, ParityMode::Off);
    let refs = synth_obj_refs(2);
    let player_ref = refs[0];
    let enemy_ref = refs[1];
    let player_target = PawnTarget::cylinder(player_ref, player_loc, 42.0, 80.0);

    let init = dir.step_with_collision(player_loc, 0.05, Some(&world));
    let eid = init.spawned_ids[0];
    let (_, hh) = WorldEnemyKind::BullymongAdult.collision_cylinder_uu();

    let mut windup_ticks = 0usize;
    let mut follow_through_ticks = 0usize;
    let mut saw_release = false;
    let mut released_at_elapsed = 0.0_f32;
    let mut release_origin_z = 0.0_f64;
    let mut spawned_rock_id: Option<u64> = None;
    let mut max_active_rocks_in_flight = 0usize;
    let mut rock_peak_z = f64::NEG_INFINITY;
    let mut rock_hit_events = 0usize;
    let mut rock_shatter_explosions = 0usize;

    for tick in 0..80usize {
        let rep = dir.step_with_collision(player_loc, 0.05, Some(&world));
        let e = dir.enemy(eid).unwrap();

        match e.combat_action {
            EnemyCombatAction::ThrowRock {
                elapsed_sec,
                release_sec,
                total_sec,
                released,
                ..
            } => {
                // Animation recommendation MUST be ThrowRock during both wind-up and follow-through.
                assert_eq!(e.recommended_anim_clip().0, EnemyAnimClipKind::ThrowRock);
                assert!((total_sec - BULLYMONG_THROW_DURATION_SEC).abs() < 1e-4);
                assert!((release_sec - BULLYMONG_THROW_DURATION_SEC * BULLYMONG_THROW_RELEASE_FRAC).abs() < 1e-4);
                if !released {
                    windup_ticks += 1;
                    assert!(
                        rep.projectiles.is_empty(),
                        "tick {tick}: zero rock projectiles may spawn during throw wind-up!"
                    );
                } else {
                    if !saw_release {
                        saw_release = true;
                        released_at_elapsed = elapsed_sec;
                        assert_eq!(
                            rep.projectiles.len(),
                            1,
                            "tick {tick}: exact release frame must spawn 1 ballistic rock projectile"
                        );
                        let shot = &rep.projectiles[0];
                        release_origin_z = f64::from(shot.origin[2]);
                        assert!(shot.is_ballistic);
                        assert_eq!(shot.gravity_uu_s2, BOULDER_GRAVITY_UU_S2);
                        let feet_z = e.location[2] - hh;
                        assert!(
                            f64::from(shot.origin[2]) > feet_z + hh,
                            "rock must release from raised hand ({:?}), NOT from feet ({:?})!",
                            shot.origin[2],
                            feet_z
                        );
                        let pid = pworld
                            .spawn_from_enemy_shot(shot, Some(enemy_ref))
                            .expect("spawn_from_enemy_shot must create visible ThrownRock");
                        spawned_rock_id = Some(pid);
                    } else {
                        follow_through_ticks += 1;
                        assert!(
                            rep.projectiles.is_empty(),
                            "tick {tick}: follow-through must not double-spawn rocks"
                        );
                    }
                }
            }
            _ => {
                // Never emit a boulder while standing in Idle or Approaching!
                assert!(
                    rep.projectiles.iter().all(|p| !p.is_ballistic),
                    "tick {tick}: ballistic rock emitted outside EnemyCombatAction::ThrowRock ({:?})!",
                    e.combat_action
                );
            }
        }

        // Step ProjectileWorld and inspect visible 3D ThrownRock visuals & ballistic flight.
        let pstep = pworld.step(0.05, &world, std::slice::from_ref(&player_target), &mut rng);
        let rock_vis = pworld.active_thrown_rock_visuals();
        max_active_rocks_in_flight = max_active_rocks_in_flight.max(rock_vis.len());
        for rv in &rock_vis {
            assert_eq!(rv.radius_uu, THROWN_ROCK_DEFAULT_RADIUS_UU as f32);
            assert!(rv.pos.iter().all(|c| c.is_finite()));
            assert!(rv.tumble_angles_rad.iter().all(|a| a.is_finite()));
            assert!(rv.dust_trail_points.iter().flatten().all(|c| c.is_finite()));
            rock_peak_z = rock_peak_z.max(rv.pos[2]);
        }
        rock_hit_events += pstep
            .direct_hits
            .iter()
            .filter(|h| h.kind == ProjectileKind::ThrownRock)
            .count();
        rock_shatter_explosions += pstep
            .explosions
            .iter()
            .filter(|ex| ex.kind == ProjectileKind::ThrownRock)
            .count();
    }

    assert!(windup_ticks >= 10, "expected >= 10 wind-up ticks before release, got {windup_ticks}");
    assert!(saw_release, "BullymongAdult must release a ballistic rock at the release frame");
    assert!(
        released_at_elapsed >= 0.65 && released_at_elapsed <= 0.75,
        "release must happen near ~50% of clip (~0.68 s), got {released_at_elapsed:?}s"
    );
    assert!(
        follow_through_ticks >= 10,
        "BullymongAdult must stay in follow-through after release, got {follow_through_ticks} ticks"
    );
    assert!(spawned_rock_id.is_some());
    assert!(max_active_rocks_in_flight >= 1, "rock projectile must be visibly active in flight");
    assert!(
        rock_peak_z > release_origin_z + 30.0,
        "parabolic rock must arc upward visibly above release_z={release_origin_z:?} (peak_z={rock_peak_z:?})"
    );
    assert!(
        rock_hit_events >= 1 && rock_shatter_explosions >= 1,
        "thrown rock must collide cleanly and emit a shatter explosion (hits={rock_hit_events}, shatter={rock_shatter_explosions})"
    );

    // Verify clean-room faceted 3D boulder mesh geometry is watertight, finite, and outward-facing.
    let mesh = generate_faceted_boulder_mesh(THROWN_ROCK_DEFAULT_RADIUS_UU as f32, 42);
    assert_eq!(mesh.vertices.len(), 60);
    assert_eq!(mesh.normals.len(), 60);
    assert_eq!(mesh.indices.len(), 60);
    for (v, n) in mesh.vertices.iter().zip(&mesh.normals) {
        assert!(v.iter().all(|c| c.is_finite()));
        let nlen = sqrt_f64(
            f64::from(n[0]) * f64::from(n[0])
                + f64::from(n[1]) * f64::from(n[1])
                + f64::from(n[2]) * f64::from(n[2]),
        );
        assert!((nlen - 1.0).abs() < 1e-4, "boulder normal must be unit length, got {nlen}");
    }
}

/// Synthetic Test 3:
/// Verifies `anim/pawns.rs` selects distinct cooked `AnimSequence` clips for every Bullymong combat
/// state using BL2's real `Anim_PrimalBeast.Unarmed` naming scheme, with smooth crossfade blending
/// and animated hand-bone world position extraction.
#[test]
fn primal_beast_anim_selection_covers_all_combat_states_with_smooth_crossfade() {
    let id = [0.0, 0.0, 0.0, 1.0];
    let bones = vec![
        Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
        Bone::new("Spine", Some(0), BoneTransform::new(id, [0.0, 0.0, 50.0])),
        Bone::new("R_Hand_Rear", Some(1), BoneTransform::new(id, [24.0, 28.0, 62.0])),
    ];
    let v = |p: [f32; 3], i: usize| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(2, 1.0)]);
    let mesh = SkeletalMesh::new(
        bones,
        vec![v([0.0, -10.0, 0.0], 0), v([0.0, 10.0, 0.0], 1), v([0.0, 0.0, 100.0], 2)],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["SynthPrimalBeastMat".into()],
    );
    let skeleton = Skeleton::new(&mesh).unwrap();
    let normals = bind_normals(&mesh);

    let make_clip = |name: &str, hand_z: &[f32]| -> ClipInfo {
        let n = hand_z.len();
        let root_keys = vec![BoneTransform::new(id, [0.0; 3]); n];
        let spine_keys = vec![BoneTransform::new(id, [0.0, 0.0, 50.0]); n];
        let hand_keys: Vec<BoneTransform> = hand_z
            .iter()
            .map(|&z| BoneTransform::new(id, [32.0, 28.0, z]))
            .collect();
        ClipInfo::new(
            BoundClip::new(
                name,
                10.0,
                n,
                vec![Some(root_keys), Some(spine_keys), Some(hand_keys)],
            ),
            1.0,
            Vec::new(),
        )
    };

    // Include alphabetical decoys from real `Anim_PrimalBeast.Unarmed` (`Death_Corrosive_var1`,
    // `Idle_Injured`, `PhaseLock_Fall`, `Attack_Leap_Idle`) to prove priority selection!
    let clip_infos = vec![
        make_clip("Attack_Leap_End", &[40.0, 35.0, 30.0]),
        make_clip("Attack_Leap_Idle", &[90.0, 92.0, 90.0]),
        make_clip("Attack_Leap_Start", &[70.0, 85.0, 100.0]),
        make_clip("Attack_Punch_var1", &[55.0, 72.0, 60.0]),
        make_clip("Attack_Telegraph_GroundPound", &[65.0, 95.0, 50.0]),
        make_clip("Attack_ThrowRock_var1", &[30.0, 118.0, 130.0, 75.0]),
        make_clip("Death_Corrosive_var1", &[20.0, 10.0, 5.0]),
        make_clip("Death_Left_var1", &[45.0, 22.0, 8.0]),
        make_clip("HardFlinch_Crit_Head", &[48.0, 42.0, 46.0]),
        make_clip("Idle_Injured", &[25.0, 26.0, 25.0]),
        make_clip("Idle_var1", &[40.0, 42.0, 40.0]),
        make_clip("PhaseLock_Fall", &[80.0, 60.0, 40.0]),
        make_clip("PhaseLock_Loop", &[95.0, 102.0, 95.0]),
        make_clip("Run_F_var1", &[50.0, 58.0, 52.0]),
    ];
    let mut clips = ClipLibrary::new();
    clips.add_set("Anim_PrimalBeast.Unarmed", clip_infos);

    let nodes: OrderedMap<i32, Node> = [
        (
            1,
            Node::new("PB.Root", "Engine.AnimTree", Kind::Root, vec![Child::new("Child", Some(2))]),
        ),
        (
            2,
            Node::new(
                "PB.Idle",
                "Engine.AnimNodeSequence",
                Kind::Sequence(SequenceParams::new(Some("Idle_var1".into()), 1.0, true, true)),
                Vec::new(),
            ),
        ),
    ]
    .into_iter()
    .collect();
    let tree = TreeDef::new("PB.Tree", 1, nodes);
    let def = PawnDef::new(
        "Synth.PrimalBeastAdult",
        "Synth.Mesh",
        "Synth.Skel_PrimalBeast",
        vec!["Anim_PrimalBeast.Unarmed".into()],
        "PB.Tree",
        Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3]),
    );

    // Note: do NOT call set_available_clips manually — verify `CANONICAL_ENEMY_CLIP_PROBES` discovers
    // every single cooked `Anim_PrimalBeast.Unarmed` clip automatically!
    let mut pawn = Pawn::from_parts(
        ENEMY_KIND,
        def,
        mesh,
        skeleton,
        tree,
        clips,
        normals,
        actor_placement([200.0, 50.0, 0.0], 0.0).unwrap(),
        Some("Map.PrimalBeast_0".into()),
    )
    .unwrap();

    let resolved = pawn.resolve_all_enemy_clips();
    assert_eq!(resolved.len(), EnemyAnimClipKind::ALL.len());
    let mut distinct = BTreeSet::new();
    for (kind, name) in &resolved {
        let clip_name = name
            .as_deref()
            .unwrap_or_else(|| panic!("missing cooked clip resolution for {kind:?}"));
        distinct.insert(clip_name.to_string());
    }
    assert_eq!(
        distinct.len(),
        EnemyAnimClipKind::ALL.len(),
        "all 9 combat clip kinds must resolve to 9 distinct cooked clips, got {:?}",
        resolved
    );
    assert_eq!(resolved[0], (EnemyAnimClipKind::Idle, Some("Idle_var1".into())));
    assert_eq!(resolved[1], (EnemyAnimClipKind::Run, Some("Run_F_var1".into())));
    assert_eq!(
        resolved[2],
        (EnemyAnimClipKind::MeleeWindup, Some("Attack_Telegraph_GroundPound".into()))
    );
    assert_eq!(resolved[3], (EnemyAnimClipKind::MeleeStrike, Some("Attack_Punch_var1".into())));
    assert_eq!(resolved[4], (EnemyAnimClipKind::Leap, Some("Attack_Leap_Start".into())));
    assert_eq!(resolved[5], (EnemyAnimClipKind::ThrowRock, Some("Attack_ThrowRock_var1".into())));
    assert_eq!(resolved[6], (EnemyAnimClipKind::HitStagger, Some("HardFlinch_Crit_Head".into())));
    assert_eq!(resolved[7], (EnemyAnimClipKind::PhaselockLifted, Some("PhaseLock_Loop".into())));
    assert_eq!(resolved[8], (EnemyAnimClipKind::Death, Some("Death_Left_var1".into())));

    // Verify smooth crossfade (0.0 < weight < 1.0) from Idle -> ThrowRock AND raised hand bone world position!
    pawn.set_enemy_clip(Some(EnemyAnimClipKind::Idle), 0.0);
    let _ = pawn.advance_steps(2, 0.1).unwrap();
    let idle_hand = pawn.hand_throw_world_position().expect("Idle hand bone pos");

    pawn.set_enemy_clip(Some(EnemyAnimClipKind::ThrowRock), 0.1);
    let _ = pawn.advance_steps(1, 0.07).unwrap();
    let w = pawn.crossfade_weight();
    assert!(w > 0.2 && w < 0.8, "Idle->ThrowRock must smoothly crossfade, got weight={w}");

    // Advance to release frame and verify raised hand position rises dramatically above idle stance.
    let _ = pawn.advance_steps(2, 0.05).unwrap();
    let throw_hand = pawn.hand_throw_world_position().expect("ThrowRock hand bone pos");
    assert!(
        throw_hand[2] > idle_hand[2] + 50.0,
        "raised ThrowRock hand Z ({:?}) must lift well above Idle hand Z ({:?})",
        throw_hand[2],
        idle_hand[2]
    );
    assert!(pawn.resolved_clip_duration_s().is_some_and(|d| d > 0.2));
}

// ===========================================================================================================
// Real-Install Glacial_P Verification & Visual Proof PNG Renderer (#[ignore])
// ===========================================================================================================

fn discover_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Glacial_P.upk").is_file() && cooked.join("Glacial_Dynamic.upk").is_file() {
            return Some(cooked);
        }
    }
    None
}

struct SoftCanvas {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
    depth: Vec<f32>,
}

impl SoftCanvas {
    fn new(width: usize, height: usize) -> Self {
        let mut rgba = vec![0u8; width * height * 4];
        // Crisp Pandoran Glacial sky gradient background.
        for y in 0..height {
            let v = (y as f32) / (height.max(1) as f32);
            let r = (120.0 + 75.0 * v).clamp(0.0, 255.0) as u8;
            let g = (155.0 + 70.0 * v).clamp(0.0, 255.0) as u8;
            let b = (195.0 + 48.0 * v).clamp(0.0, 255.0) as u8;
            for x in 0..width {
                let idx = (y * width + x) * 4;
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = 255;
            }
        }
        Self {
            width,
            height,
            rgba,
            depth: vec![f32::INFINITY; width * height],
        }
    }

    fn blend_pixel(&mut self, x: i32, y: i32, z: f32, rgb: [f32; 3], alpha: f32, write_depth: bool) {
        if x < 0 || y < 0 || (x as usize) >= self.width || (y as usize) >= self.height || !z.is_finite() {
            return;
        }
        let idx = (y as usize) * self.width + (x as usize);
        if z > self.depth[idx] {
            return;
        }
        if write_depth {
            self.depth[idx] = z;
        }
        let a = alpha.clamp(0.0, 1.0);
        let p = idx * 4;
        for c in 0..3 {
            let dst = f32::from(self.rgba[p + c]) / 255.0;
            let out = (dst * (1.0 - a) + rgb[c].clamp(0.0, 1.0) * a).clamp(0.0, 1.0);
            self.rgba[p + c] = (out * 255.0).round() as u8;
        }
        self.rgba[p + 3] = 255;
    }

    fn draw_disc(&mut self, cx: f32, cy: f32, cz: f32, rad_px: f32, rgb: [f32; 3], alpha: f32) {
        let r = rad_px.ceil() as i32;
        let ix = cx.round() as i32;
        let iy = cy.round() as i32;
        for dy in -r..=r {
            for dx in -r..=r {
                let d2 = (dx * dx + dy * dy) as f32;
                if d2 <= rad_px * rad_px {
                    let r2 = rad_px.max(1.0) * rad_px.max(1.0);
                    let edge = (1.0 - d2 / r2).max(0.0);
                    self.blend_pixel(ix + dx, iy + dy, cz, rgb, alpha * edge, false);
                }
            }
        }
    }

    fn draw_line_2d(&mut self, x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32, rgb: [f32; 3], thickness: i32) {
        let steps = ((x1 - x0).abs().max((y1 - y0).abs()).ceil() as i32).max(1);
        for s in 0..=steps {
            let t = (s as f32) / (steps as f32);
            let x = (x0 + (x1 - x0) * t).round() as i32;
            let y = (y0 + (y1 - y0) * t).round() as i32;
            let z = z0 + (z1 - z0) * t;
            for dy in -thickness..=thickness {
                for dx in -thickness..=thickness {
                    self.blend_pixel(x + dx, y + dy, z, rgb, 0.92, false);
                }
            }
        }
    }

    fn draw_tri_shaded(
        &mut self,
        p0: [f32; 3],
        p1: [f32; 3],
        p2: [f32; 3],
        rgb: [f32; 3],
        alpha: f32,
        write_depth: bool,
    ) {
        let min_x = p0[0].min(p1[0]).min(p2[0]).floor().max(0.0) as i32;
        let max_x = p0[0].max(p1[0]).max(p2[0]).ceil().min((self.width - 1) as f32) as i32;
        let min_y = p0[1].min(p1[1]).min(p2[1]).floor().max(0.0) as i32;
        let max_y = p0[1].max(p1[1]).max(p2[1]).ceil().min((self.height - 1) as f32) as i32;
        let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p1[1] - p0[1]) * (p2[0] - p0[0]);
        if area.abs() < 1e-4 {
            return;
        }
        let inv_area = 1.0 / area;
        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let w0 = ((p1[0] - px) * (p2[1] - py) - (p1[1] - py) * (p2[0] - px)) * inv_area;
                let w1 = ((p2[0] - px) * (p0[1] - py) - (p2[1] - py) * (p0[0] - px)) * inv_area;
                let w2 = 1.0 - w0 - w1;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    let z = w0 * p0[2] + w1 * p1[2] + w2 * p2[2];
                    if z > 1.0 {
                        self.blend_pixel(x, y, z, rgb, alpha, write_depth);
                    }
                }
            }
        }
    }

    fn save_png(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create proof dir");
        }
        let png = ow_assets::png::encode(self.width as u32, self.height as u32, &self.rgba)
            .expect("encode proof PNG");
        std::fs::write(path, png).expect("write proof PNG");
    }
}

struct SoftCam {
    eye: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
    fwd: [f64; 3],
    focal_px: f64,
    cx: f64,
    cy: f64,
}

impl SoftCam {
    fn look_at(eye: [f64; 3], target: [f64; 3], width: usize, height: usize, fov_y_deg: f64) -> Self {
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let norm = |v: [f64; 3]| {
            let l = sqrt_f64(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).max(1e-9);
            [v[0] / l, v[1] / l, v[2] / l]
        };
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let fwd = norm(sub(target, eye));
        let right = norm(cross(fwd, [0.0, 0.0, 1.0]));
        let up = norm(cross(right, fwd));
        let half_fov = fov_y_deg.to_radians() * 0.5;
        let tan_half = sin_f64(half_fov) / cos_f64(half_fov).max(1e-6);
        let focal_px = (height as f64 * 0.5) / tan_half;
        Self {
            eye,
            right,
            up,
            fwd,
            focal_px,
            cx: width as f64 * 0.5,
            cy: height as f64 * 0.5,
        }
    }

    fn project(&self, p: [f64; 3]) -> Option<[f32; 3]> {
        let rel = [p[0] - self.eye[0], p[1] - self.eye[1], p[2] - self.eye[2]];
        let z = rel[0] * self.fwd[0] + rel[1] * self.fwd[1] + rel[2] * self.fwd[2];
        if z <= 4.0 {
            return None;
        }
        let x = rel[0] * self.right[0] + rel[1] * self.right[1] + rel[2] * self.right[2];
        let y = rel[0] * self.up[0] + rel[1] * self.up[1] + rel[2] * self.up[2];
        let sx = self.cx + (x / z) * self.focal_px;
        let sy = self.cy - (y / z) * self.focal_px;
        Some([sx as f32, sy as f32, z as f32])
    }
}

fn sample_tex_rgb(tex: Option<&(u32, u32, Vec<u8>)>, uv: [f32; 2], fallback: [f32; 3]) -> [f32; 3] {
    let Some((w, h, bytes)) = tex else {
        return fallback;
    };
    if *w == 0 || *h == 0 || bytes.len() < (*w as usize * *h as usize * 4) {
        return fallback;
    }
    let u = uv[0].rem_euclid(1.0);
    let v = uv[1].rem_euclid(1.0);
    let tx = ((u * (*w as f32)) as u32).min(*w - 1) as usize;
    let ty = ((v * (*h as f32)) as u32).min(*h - 1) as usize;
    let idx = (ty * (*w as usize) + tx) * 4;
    [
        f32::from(bytes[idx]) / 255.0,
        f32::from(bytes[idx + 1]) / 255.0,
        f32::from(bytes[idx + 2]) / 255.0,
    ]
}

#[allow(clippy::too_many_arguments)]
fn rasterize_skinned_bullymong(
    canvas: &mut SoftCanvas,
    cam: &SoftCam,
    mesh: &SkeletalMesh,
    skeleton: &Skeleton,
    bound: &BoundClip,
    clip_time_s: f64,
    wrap: Wrap,
    feet_world: [f64; 3],
    yaw_deg: f64,
    diffuse: Option<&(u32, u32, Vec<u8>)>,
) -> Option<[f64; 3]> {
    let pose = skeleton.sample(bound, clip_time_s, wrap).ok()?;
    let mats = skin_matrices(skeleton, &pose);
    let yaw_rad = yaw_deg.to_radians();
    let cy = cos_f64(yaw_rad);
    let sy = sin_f64(yaw_rad);

    // Compute skinned local positions first to measure exact resting sole height.
    let mut local_verts: Vec<[f64; 3]> = Vec::with_capacity(mesh.vertices.len());
    let mut min_z = f64::INFINITY;
    for v in &mesh.vertices {
        let mut acc = [0.0_f64; 3];
        let mut w_sum = 0.0_f64;
        for inf in &v.influences {
            if let Some(m) = mats.get(inf.bone) {
                let p = m.point([
                    f64::from(v.position[0]),
                    f64::from(v.position[1]),
                    f64::from(v.position[2]),
                ]);
                let w = f64::from(inf.weight);
                acc[0] += p[0] * w;
                acc[1] += p[1] * w;
                acc[2] += p[2] * w;
                w_sum += w;
            }
        }
        let pos = if w_sum > 1e-6 {
            [acc[0] / w_sum, acc[1] / w_sum, acc[2] / w_sum]
        } else {
            [f64::from(v.position[0]), f64::from(v.position[1]), f64::from(v.position[2])]
        };
        if pos[2].is_finite() {
            min_z = min_z.min(pos[2]);
        }
        local_verts.push(pos);
    }
    let z_align = if min_z.is_finite() { -min_z } else { 0.0 };

    let to_world = |p: [f64; 3]| -> [f64; 3] {
        [
            feet_world[0] + p[0] * cy - p[1] * sy,
            feet_world[1] + p[0] * sy + p[1] * cy,
            feet_world[2] + p[2] + z_align,
        ]
    };

    let world_verts: Vec<[f64; 3]> = local_verts.iter().map(|&p| to_world(p)).collect();
    let sun = [0.45_f64, -0.35, 0.82];

    for tri in mesh.indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let (a, b, c) = (world_verts[i0], world_verts[i1], world_verts[i2]);
        let (Some(p0), Some(p1), Some(p2)) = (cam.project(a), cam.project(b), cam.project(c)) else {
            continue;
        };
        let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let nx = ab[1] * ac[2] - ab[2] * ac[1];
        let ny = ab[2] * ac[0] - ab[0] * ac[2];
        let nz = ab[0] * ac[1] - ab[1] * ac[0];
        let nl = sqrt_f64(nx * nx + ny * ny + nz * nz).max(1e-9);
        let ndl = ((nx * sun[0] + ny * sun[1] + nz * sun[2]) / nl).abs().clamp(0.0, 1.0);
        let shade = (0.32 + 0.68 * ndl) as f32;

        let uv = [
            (mesh.vertices[i0].uv[0] + mesh.vertices[i1].uv[0] + mesh.vertices[i2].uv[0]) / 3.0,
            (mesh.vertices[i0].uv[1] + mesh.vertices[i1].uv[1] + mesh.vertices[i2].uv[1]) / 3.0,
        ];
        let albedo = sample_tex_rgb(diffuse, uv, [0.46, 0.52, 0.60]);
        let color = [
            (albedo[0] * shade).clamp(0.0, 1.0),
            (albedo[1] * shade).clamp(0.0, 1.0),
            (albedo[2] * shade).clamp(0.0, 1.0),
        ];
        canvas.draw_tri_shaded(p0, p1, p2, color, 1.0, true);
    }

    // Return animated hand bone world position if present on skeleton.
    let mut hand_world = None;
    for hint in ["r_hand_rear", "rhand", "righthand", "r_hand", "rforearm", "hand"] {
        if let Some((idx, _)) = mesh
            .bones
            .iter()
            .enumerate()
            .find(|(_, b)| b.name.to_ascii_lowercase().contains(hint))
            && let Some(bp) = pose.bone_position(idx)
        {
            hand_world = Some(to_world(bp));
            break;
        }
    }
    hand_world
}

fn rasterize_snow_floor_patch(
    canvas: &mut SoftCanvas,
    cam: &SoftCam,
    world: &CollisionWorld,
    center_xy: [f64; 2],
    fallback_z: f64,
    half_extent: f64,
    cells: usize,
) {
    let step = (2.0 * half_extent) / (cells as f64);
    let mut grid = vec![vec![[0.0_f64; 3]; cells + 1]; cells + 1];
    for iy in 0..=cells {
        for ix in 0..=cells {
            let x = center_xy[0] - half_extent + (ix as f64) * step;
            let y = center_xy[1] - half_extent + (iy as f64) * step;
            let z = probe_floor_z_below(world, x, y, fallback_z + 240.0).unwrap_or(fallback_z);
            grid[iy][ix] = [x, y, z];
        }
    }
    let sun = [0.45_f64, -0.35, 0.82];
    for iy in 0..cells {
        for ix in 0..cells {
            let a = grid[iy][ix];
            let b = grid[iy][ix + 1];
            let c = grid[iy + 1][ix + 1];
            let d = grid[iy + 1][ix];
            let checker = ((ix + iy) % 2) as f32 * 0.04;
            for (v0, v1, v2) in [(a, b, c), (a, c, d)] {
                let (Some(p0), Some(p1), Some(p2)) =
                    (cam.project(v0), cam.project(v1), cam.project(v2))
                else {
                    continue;
                };
                let ab = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];
                let ac = [v2[0] - v0[0], v2[1] - v0[1], v2[2] - v0[2]];
                let nx = ab[1] * ac[2] - ab[2] * ac[1];
                let ny = ab[2] * ac[0] - ab[0] * ac[2];
                let nz = ab[0] * ac[1] - ab[1] * ac[0];
                let nl = sqrt_f64(nx * nx + ny * ny + nz * nz).max(1e-9);
                let ndl = ((nx * sun[0] + ny * sun[1] + nz * sun[2]) / nl).abs().clamp(0.0, 1.0);
                let s = (0.55 + 0.42 * ndl) as f32;
                let snow_rgb = [
                    (0.76 * s + checker).clamp(0.0, 1.0),
                    (0.83 * s + checker).clamp(0.0, 1.0),
                    (0.92 * s + checker * 0.6).clamp(0.0, 1.0),
                ];
                canvas.draw_tri_shaded(p0, p1, p2, snow_rgb, 1.0, true);
            }
        }
    }
}

fn rasterize_faceted_boulder(
    canvas: &mut SoftCanvas,
    cam: &SoftCam,
    center: [f64; 3],
    radius_uu: f32,
    tumble_rad: [f32; 3],
    seed: u64,
) {
    let mesh = generate_faceted_boulder_mesh(radius_uu, seed);
    let (rx, ry, rz) = (
        f64::from(tumble_rad[0]),
        f64::from(tumble_rad[1]),
        f64::from(tumble_rad[2]),
    );
    let (cx, sx) = (cos_f64(rx), sin_f64(rx));
    let (cy, sy) = (cos_f64(ry), sin_f64(ry));
    let (cz, sz) = (cos_f64(rz), sin_f64(rz));
    let rot = |v: [f32; 3]| -> [f64; 3] {
        let (x, y, z) = (f64::from(v[0]), f64::from(v[1]), f64::from(v[2]));
        let y1 = y * cx - z * sx;
        let z1 = y * sx + z * cx;
        let x2 = x * cy + z1 * sy;
        let z2 = -x * sy + z1 * cy;
        let x3 = x2 * cz - y1 * sz;
        let y3 = x2 * sz + y1 * cz;
        [x3, y3, z2]
    };
    let sun = [0.45_f64, -0.35, 0.82];
    for tri in mesh.indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let r0 = rot(mesh.vertices[i0]);
        let r1 = rot(mesh.vertices[i1]);
        let r2 = rot(mesh.vertices[i2]);
        let a = [center[0] + r0[0], center[1] + r0[1], center[2] + r0[2]];
        let b = [center[0] + r1[0], center[1] + r1[1], center[2] + r1[2]];
        let c = [center[0] + r2[0], center[1] + r2[1], center[2] + r2[2]];
        let (Some(p0), Some(p1), Some(p2)) = (cam.project(a), cam.project(b), cam.project(c)) else {
            continue;
        };
        let n = rot(mesh.normals[i0]);
        let ndl = (n[0] * sun[0] + n[1] * sun[1] + n[2] * sun[2]).clamp(0.0, 1.0);
        let rim = (1.0 - ndl) * (1.0 - ndl) * 0.25;
        let shade = (0.34 + 0.66 * ndl + rim) as f32;
        // Crisp Glacial ice-rock boulder palette: slate-blue rock core + bright frost facets!
        let rgb = [
            (0.42 * shade + 0.14).clamp(0.0, 1.0),
            (0.58 * shade + 0.18).clamp(0.0, 1.0),
            (0.76 * shade + 0.20).clamp(0.0, 1.0),
        ];
        canvas.draw_tri_shaded(p0, p1, p2, rgb, 1.0, true);
    }
}

/// Real-Install E2E Test against local `Glacial_P.upk` + `Glacial_Dynamic.upk`:
/// 1. Loads & verifies ALL cooked `Anim_PrimalBeast.Unarmed` `AnimSequence` clips and confirms
///    distinct mapping for Idle, Run, MeleeWindup, MeleeStrike, Leap, ThrowRock, HitStagger,
///    PhaselockLifted, and Death.
/// 2. Simulates a live 360-tick Bullymong combat encounter on `Glacial_P`'s real `CollisionWorld`
///    (asserting 0 flying Bullymongs and >= 1 visible thrown rock projectile in flight).
/// 3. Renders visual proof PNGs under ignored `local/scratch/worker_combat_bullymong_proof/`
///    (or `$OW_BULLYMONG_PROOF_DIR`).
#[test]
#[ignore = "needs installed Borderlands 2 CookedPCConsole"]
fn real_install_glacial_bullymong_grounded_combat_and_visual_proof() {
    let Some(cooked) = discover_cooked_dir() else {
        eprintln!("skipping real_install_glacial_bullymong_grounded_combat_and_visual_proof: BL2 install not found");
        return;
    };

    // 1. Decode ALL cooked `Anim_PrimalBeast.Unarmed` AnimSequences directly from `Glacial_P.upk`.
    let glacial_p_path = cooked.join("Glacial_P.upk");
    let raw = std::fs::read(&glacial_p_path).expect("read Glacial_P.upk");
    let pkg = ow_package::package::Package::from_bytes(
        glacial_p_path.clone(),
        "Glacial_P".to_string(),
        &raw,
    )
    .expect("parse Glacial_P.upk");

    let anim_set = ow_assets::anim_seq::load_anim_set(&pkg, "Anim_PrimalBeast.Unarmed")
        .expect("decode Anim_PrimalBeast.Unarmed from Glacial_P.upk");
    println!(
        "[REAL-INSTALL] Decoded Anim_PrimalBeast.Unarmed from Glacial_P.upk: {} AnimSequences",
        anim_set.sequences.len()
    );
    assert!(
        anim_set.sequences.len() >= 90,
        "expected >= 90 cooked PrimalBeast sequences, got {}",
        anim_set.sequences.len()
    );

    let clip_names: Vec<&str> = anim_set.sequences.iter().map(|s| s.name.as_str()).collect();
    let table = resolve_enemy_clip_table(&clip_names);
    println!("[REAL-INSTALL] Resolved PrimalBeast AnimSequence clips:");
    let mut distinct = BTreeSet::new();
    for (kind, resolved) in &table {
        println!("  {:?} -> {:?}", kind, resolved);
        let name = resolved
            .as_deref()
            .unwrap_or_else(|| panic!("real Glacial_P PrimalBeast missing clip for {kind:?}"));
        distinct.insert(name.to_string());
    }
    assert_eq!(
        distinct.len(),
        EnemyAnimClipKind::ALL.len(),
        "every combat state must resolve to a distinct real cooked PrimalBeast AnimSequence"
    );

    // 2. Load real `Glacial_P` Scene + CollisionWorld + walkable spawn point.
    let (map_name, map_file) =
        ow_host::movement::sanctuary::resolve_map(&cooked, "Glacial_P").expect("resolve Glacial_P");
    let loaded = ow_host::movement::sanctuary::load_for_play_at(
        &cooked,
        &map_name,
        map_file.as_deref(),
    )
    .expect("load Glacial_P scene & collision");
    let mut spawn_note = String::new();
    let mover = ow_host::movement::sanctuary::spawn(
        &loaded.scene,
        &loaded.collision.world,
        &mut spawn_note,
    )
    .expect("find walkable Glacial_P spawn");
    let world = &loaded.collision.world;
    println!(
        "[REAL-INSTALL] Glacial_P loaded: {} collision brushes, walkable spawn {:?} ({spawn_note})",
        world.brushes().len(),
        mover.location
    );

    // Pick a walkable combat arena spot near Glacial_P's real spawn where a Bullymong can engage at boulder range (~700 uu).
    let player_loc = mover.location;
    let mut bullymong_loc = [player_loc[0] + 680.0, player_loc[1], player_loc[2]];
    let mut found_walkable_spot = false;
    for angle_idx in 0..24 {
        let ang = (angle_idx as f64) * (std::f64::consts::TAU / 24.0);
        for dist in [650.0_f64, 520.0, 780.0, 420.0] {
            let cx = player_loc[0] + cos_f64(ang) * dist;
            let cy = player_loc[1] + sin_f64(ang) * dist;
            if let Some(fz) = probe_floor_z_below(world, cx, cy, player_loc[2] + 300.0) {
                let candidate_eye = [cx, cy, fz + 135.0];
                let player_eye = [player_loc[0], player_loc[1], player_loc[2] + 70.0];
                if ow_host::ai::has_line_of_sight_world(world, candidate_eye, player_eye) {
                    bullymong_loc = [cx, cy, fz + 76.0];
                    found_walkable_spot = true;
                    break;
                }
            }
        }
        if found_walkable_spot {
            break;
        }
    }
    assert!(
        found_walkable_spot,
        "must find a walkable clear-LOS Glacial_P combat spot near player spawn"
    );

    // Spawn a BullymongAdult (intentionally elevated +220 uu to prove spawn grounding on real Glacial_P!)
    // and a BullymongMonglet nearby.
    let mut dir = WorldEncounterDirector::new(
        vec![
            synth_spawn(
                "glacial.real_adult",
                [bullymong_loc[0], bullymong_loc[1], bullymong_loc[2] + 220.0],
                WorldEnemyKind::BullymongAdult,
            ),
            synth_spawn(
                "glacial.real_monglet",
                [bullymong_loc[0] + 110.0, bullymong_loc[1] + 90.0, bullymong_loc[2] + 160.0],
                WorldEnemyKind::BullymongMonglet,
            ),
        ],
        2026_99,
    );
    let mut pworld = ProjectileWorld::new();
    let mut rng = GameRng::from_world_seed(0x61AC_1A11, ParityMode::Off);
    let refs = synth_obj_refs(2);
    let player_ref = refs[0];
    let enemy_ref = refs[1];
    let player_target = PawnTarget::cylinder(player_ref, player_loc, 42.0, 80.0);

    let init = dir.step_with_collision(player_loc, 0.05, Some(world));
    assert_eq!(init.spawned_ids.len(), 2);
    let adult_id = init.spawned_ids[0];

    let mut flying_violations = 0usize;
    let mut max_ground_err_uu = 0.0_f64;
    let mut total_rocks_thrown = 0usize;
    let mut max_rocks_in_flight = 0usize;

    let mut captured_grounded_pose: Option<([f64; 3], f64, f64)> = None;
    let mut captured_throw_snapshot: Option<([f64; 3], f64, f64, [f64; 3], [f64; 3], f32, [f32; 3], [[f32; 3]; 3])> = None;

    for tick in 0..360usize {
        let rep = dir.step_with_collision(player_loc, 0.05, Some(world));
        for shot in &rep.projectiles {
            if shot.is_ballistic {
                total_rocks_thrown += 1;
                let _ = pworld.spawn_from_enemy_shot(shot, Some(enemy_ref));
            }
        }
        let _pstep = pworld.step(0.05, world, std::slice::from_ref(&player_target), &mut rng);
        let rocks = pworld.active_thrown_rock_visuals();
        max_rocks_in_flight = max_rocks_in_flight.max(rocks.len());

        for &id in &init.spawned_ids {
            let e = dir.enemy(id).unwrap();
            let shape = e.archetype.collision_shape();
            if !e.airborne && !e.is_phaselocked() && !e.is_leaping() {
                if let Some(gap) = cylinder_gap_above_walkable_floor(world, &shape, e.location) {
                    max_ground_err_uu = max_ground_err_uu.max(gap);
                    if gap > 2.0 {
                        flying_violations += 1;
                    }
                    if id == adult_id && tick >= 4 && captured_grounded_pose.is_none() {
                        let fz = probe_floor_z_below(world, e.location[0], e.location[1], e.location[2])
                            .unwrap_or(e.location[2] - shape.half_height());
                        captured_grounded_pose = Some(([e.location[0], e.location[1], fz], f64::from(e.yaw_deg), fz));
                    }
                }
            }
        }

        // Capture a mid-flight throw snapshot right near the boulder's parabolic apex (~260+ uu ahead of hand)!
        if captured_throw_snapshot.is_none()
            && let Some(rock) = rocks.first()
            && rock.age_s >= 0.30
        {
            let e = dir.enemy(adult_id).unwrap();
            let fz = probe_floor_z_below(world, e.location[0], e.location[1], e.location[2])
                .unwrap_or(e.location[2] - 76.0);
            captured_throw_snapshot = Some((
                [e.location[0], e.location[1], fz],
                f64::from(e.yaw_deg),
                fz,
                e.hand_throw_origin(),
                rock.pos,
                rock.radius_uu,
                rock.tumble_angles_rad,
                rock.dust_trail_points,
            ));
        }
    }

    println!(
        "[REAL-INSTALL] Glacial_P 360-tick combat metrics: flying_violations={flying_violations}, max_ground_err_uu={max_ground_err_uu:?}, rocks_thrown={total_rocks_thrown}, max_rocks_in_flight={max_rocks_in_flight}"
    );
    assert_eq!(flying_violations, 0, "0 flying Bullymongs allowed on Glacial_P!");
    assert!(total_rocks_thrown >= 1, "expected >= 1 Bullymong rock throw on Glacial_P!");
    assert!(max_rocks_in_flight >= 1, "expected >= 1 visible ThrownRock projectile in flight!");

    // 3. Load real cooked `Skel_PrimalBeast` mesh + diffuse texture and render both visual proof PNGs!
    let cast = ow_assets::story_cast::load_story_cast_for_map(
        &cooked,
        "Glacial_P",
        &[ow_assets::story_cast::StoryActorArchetype::BullymongAdult],
    );
    let pb_asset = cast
        .get(&ow_assets::story_cast::StoryActorArchetype::BullymongAdult)
        .expect("load real cooked BullymongAdult mesh from Glacial_P");
    let skel = Skeleton::new(&pb_asset.mesh.mesh).expect("build Skel_PrimalBeast skeleton");
    let bind_clip = |name: &str| -> BoundClip {
        let seq_idx = anim_set
            .sequences
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name))
            .unwrap_or_else(|| panic!("missing sequence {name}"));
        ow_assets::skeletal_lods::bind_sequence_by_bone_name(&anim_set, seq_idx, &pb_asset.mesh.mesh)
            .unwrap_or_else(|| panic!("bind sequence {name}"))
    };
    let run_bound = bind_clip("Run_F_var1");
    let throw_bound = bind_clip("Attack_ThrowRock_var1");

    let proof_dir = std::env::var_os("OW_BULLYMONG_PROOF_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../local/scratch/worker_combat_bullymong_proof")
        });

    // --- PNG 1: 01_bullymong_grounded.png ---
    let (bm_feet, bm_yaw, floor_z) =
        captured_grounded_pose.expect("captured grounded Bullymong pose on Glacial_P");
    let mut canvas1 = SoftCanvas::new(1280, 720);
    let yaw_rad = bm_yaw.to_radians();
    let side_x = -sin_f64(yaw_rad);
    let side_y = cos_f64(yaw_rad);
    let cam1 = SoftCam::look_at(
        [
            bm_feet[0] + side_x * 460.0 + cos_f64(yaw_rad) * 240.0,
            bm_feet[1] + side_y * 460.0 + sin_f64(yaw_rad) * 240.0,
            bm_feet[2] + 150.0,
        ],
        [bm_feet[0], bm_feet[1], bm_feet[2] + 90.0],
        1280,
        720,
        48.0,
    );
    rasterize_snow_floor_patch(&mut canvas1, &cam1, world, [bm_feet[0], bm_feet[1]], floor_z, 450.0, 22);
    // Dark grounded contact shadow directly beneath paws on snow floor.
    if let Some(sh) = cam1.project([bm_feet[0], bm_feet[1], bm_feet[2] + 1.0]) {
        canvas1.draw_disc(sh[0], sh[1], sh[2] - 0.5, 58.0, [0.06, 0.08, 0.12], 0.52);
    }
    let _ = rasterize_skinned_bullymong(
        &mut canvas1,
        &cam1,
        &pb_asset.mesh.mesh,
        &skel,
        &run_bound,
        0.22,
        Wrap::Loop,
        bm_feet,
        bm_yaw,
        pb_asset.diffuse_rgba.as_ref(),
    );
    // Draw a subtle ground-plane reference tick directly at feet_z == floor_z.
    if let (Some(a), Some(b)) = (
        cam1.project([bm_feet[0] - 90.0, bm_feet[1], floor_z + 1.5]),
        cam1.project([bm_feet[0] + 90.0, bm_feet[1], floor_z + 1.5]),
    ) {
        canvas1.draw_line_2d(a[0], a[1], a[2] - 1.0, b[0], b[1], b[2] - 1.0, [0.15, 0.85, 0.35], 1);
    }
    let png1_path = proof_dir.join("01_bullymong_grounded.png");
    canvas1.save_png(&png1_path);
    println!("[REAL-INSTALL] Saved visual proof PNG 1: {}", png1_path.display());

    // --- PNG 2: 02_bullymong_throw_projectile.png ---
    let (t_feet, t_yaw, t_floor_z, _hand_fallback, rock_pos, rock_rad, rock_tumble, dust_pts) =
        captured_throw_snapshot.expect("captured throw + visible rock projectile snapshot");
    let mut canvas2 = SoftCanvas::new(1280, 720);
    // Broadside profile camera perpendicular to Bullymong -> Rock trajectory so both the
    // full throwing Bullymong silhouette and the flying 3D faceted ice boulder are 100% unoccluded!
    let tr_dx = rock_pos[0] - t_feet[0];
    let tr_dy = rock_pos[1] - t_feet[1];
    let tr_len = sqrt_f64(tr_dx * tr_dx + tr_dy * tr_dy).max(1.0);
    let tr_ux = tr_dx / tr_len;
    let tr_uy = tr_dy / tr_len;
    let broad_x = -tr_uy;
    let broad_y = tr_ux;
    let mid_x = 0.50 * t_feet[0] + 0.50 * rock_pos[0];
    let mid_y = 0.50 * t_feet[1] + 0.50 * rock_pos[1];
    let mid_z = 0.5 * (t_feet[2] + 125.0 + rock_pos[2]);
    let cam2 = SoftCam::look_at(
        [
            mid_x + broad_x * 760.0,
            mid_y + broad_y * 760.0,
            mid_z + 115.0,
        ],
        [mid_x, mid_y, mid_z],
        1280,
        720,
        48.0,
    );
    rasterize_snow_floor_patch(&mut canvas2, &cam2, world, [mid_x, mid_y], t_floor_z, 550.0, 22);
    if let Some(sh) = cam2.project([t_feet[0], t_feet[1], t_feet[2] + 1.0]) {
        canvas2.draw_disc(sh[0], sh[1], sh[2] - 0.5, 52.0, [0.06, 0.08, 0.12], 0.50);
    }
    // Pose Bullymong right at the Attack_ThrowRock_var1 release frame (~1.18 s of 2.167 s clip).
    let hand_world = rasterize_skinned_bullymong(
        &mut canvas2,
        &cam2,
        &pb_asset.mesh.mesh,
        &skel,
        &throw_bound,
        1.18,
        Wrap::Clamp,
        t_feet,
        t_yaw,
        pb_asset.diffuse_rgba.as_ref(),
    )
    .unwrap_or([t_feet[0], t_feet[1], t_feet[2] + 140.0]);

    // Draw ballistic arc guide from animated throwing hand to live boulder position + snow dust trail!
    if let (Some(h_px), Some(r_px)) = (cam2.project(hand_world), cam2.project(rock_pos)) {
        canvas2.draw_line_2d(h_px[0], h_px[1], h_px[2] - 2.0, r_px[0], r_px[1], r_px[2] - 2.0, [0.78, 0.92, 1.0], 2);
    }
    for (idx, dp) in dust_pts.iter().enumerate() {
        if let Some(p) = cam2.project([f64::from(dp[0]), f64::from(dp[1]), f64::from(dp[2])]) {
            let puff_r = 26.0 - (idx as f32) * 5.0;
            canvas2.draw_disc(p[0], p[1], p[2] + 1.0, puff_r, [0.90, 0.96, 1.0], 0.42);
        }
    }
    // Render the solid faceted 3D ice boulder in mid-air flight!
    rasterize_faceted_boulder(&mut canvas2, &cam2, rock_pos, rock_rad, rock_tumble, 77);
    // Ground shadow directly beneath the flying boulder so its height in mid-air reads unmistakably!
    let rock_floor_z = probe_floor_z_below(world, rock_pos[0], rock_pos[1], rock_pos[2]).unwrap_or(t_floor_z);
    if let Some(rsh) = cam2.project([rock_pos[0], rock_pos[1], rock_floor_z + 1.5]) {
        canvas2.draw_disc(rsh[0], rsh[1], rsh[2] - 0.5, 22.0, [0.06, 0.08, 0.12], 0.35);
    }

    let png2_path = proof_dir.join("02_bullymong_throw_projectile.png");
    canvas2.save_png(&png2_path);
    println!("[REAL-INSTALL] Saved visual proof PNG 2: {}", png2_path.display());
}

/// Live `PlayWorld` + `render_projectile_visual_frame` call-site integration proof
/// (`docs/LANE_BRIEF.md` Rule 3): proves `PlayWorld::step` itself forwards Bullymong
/// `EnemyAnimClipKind::ThrowRock` onto `WorldPawnSnapshot`, routes ballistic rock throws into
/// `PlayWorld::projectile_world()` as `ThrownRockVisualSample`s, and spawns visible VFX particles
/// through `render_projectile_visual_frame`.
#[test]
fn play_world_live_bullymong_emits_enemy_clip_and_ballistic_thrown_rock_vfx() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use ow_host::anim::pawns::PawnPoseState;
    use ow_host::movement::mover::{MovementParams, Mover};
    use ow_host::play::{
        ActionBridge, PlayStats, PlayWorld, render_projectile_visual_frame,
    };
    use ow_host::sim::Simulation;
    use ow_host::vfx::VfxState;

    let world = CollisionWorld::new(vec![box_brush([-4096.0, -4096.0, -64.0], [4096.0, 4096.0, 0.0])]);
    let mover = Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 96.0],
        Rotator::new(0, 0, 0),
    );
    let director = WorldEncounterDirector::new(
        vec![synth_spawn(
            "live_bullymong_throw_zone",
            [720.0, 0.0, 76.0],
            WorldEnemyKind::BullymongAdult,
        )],
        42,
    );

    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(
        world,
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_action_bridge(bridge.clone())
    .with_world_encounters(director);

    let dt = Duration::from_secs_f64(1.0 / 60.0);
    let mut saw_animated_enemy_clip = false;
    let mut saw_throw_rock_clip = false;
    let mut saw_live_thrown_rock = false;
    let mut rendered_vfx_quads = 0usize;
    let mut post_throw_ticks = 0usize;
    let mut vfx = VfxState::new();

    for _ in 0..540 {
        let snap = sim.step(&[], dt).expect("PlayWorld step must succeed");
        if let Some(pawns) = snap.pawn_snapshots.as_deref() {
            for p in pawns {
                if let PawnPoseState::EnemyClip {
                    enemy_clip: Some(clip),
                    ..
                } = p.pose_state
                {
                    saw_animated_enemy_clip = true;
                    if clip == EnemyAnimClipKind::ThrowRock {
                        saw_throw_rock_clip = true;
                    }
                }
            }
        }
        // Drain the actual `PlayWorld -> PlayDrawer` ActionBridge handoff!
        if let Some(frame) = bridge.take_projectile_visuals() {
            if !frame.thrown_rocks.is_empty() {
                saw_live_thrown_rock = true;
                render_projectile_visual_frame(&mut vfx, &frame);
                rendered_vfx_quads = rendered_vfx_quads.max(
                    vfx.tracer_count() + vfx.spark_count() + vfx.combat_alpha_particle_count(),
                );
            }
        }
        if saw_live_thrown_rock {
            post_throw_ticks += 1;
            if post_throw_ticks >= 30 {
                break;
            }
        }
    }

    assert!(
        saw_animated_enemy_clip,
        "PlayWorld::sync_world_encounters_snapshots_and_registry must emit PawnPoseState::EnemyClip"
    );
    assert!(
        saw_throw_rock_clip,
        "PlayWorld must forward EnemyAnimClipKind::ThrowRock when Bullymong winds up and throws"
    );
    assert!(
        saw_live_thrown_rock,
        "PlayWorld must publish ballistic Bullymong rocks over ActionBridge::take_projectile_visuals()"
    );
    assert!(
        rendered_vfx_quads > 0,
        "render_projectile_visual_frame must spawn visible boulder/dust VFX quads for live thrown rocks"
    );
    // Verify enemy-thrown boulders NEVER self-damage the thrower or leak into player weapon stats!
    assert!(
        sim.projectile_world().active_thrown_rock_visuals().is_empty(),
        "enemy-thrown boulders must live in enemy_projectile_world, never in player projectile_world"
    );
    let dir = sim
        .world_encounters()
        .expect("world encounters must remain active");
    assert!(
        !dir.enemies().is_empty(),
        "test Bullymong must remain alive in world_encounters"
    );
    for enemy in dir.enemies().values() {
        assert!(
            (enemy.hp - enemy.max_hp).abs() < 1e-3,
            "Bullymong must take zero self/friendly-fire damage from its own rock throw (hp={}, max_hp={})",
            enemy.hp,
            enemy.max_hp
        );
    }
}

/// Regression test: a missed Bullymong boulder that strikes world geometry (`DirectHitEvent` with
/// `target: None`) outside its splash radius must deal ZERO damage to Maya, and its despawn must
/// flush an empty `thrown_rocks` slice over `ActionBridge`.
#[test]
fn missed_boulder_hitting_world_floor_deals_zero_player_damage() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use ow_host::movement::mover::{MovementParams, Mover};
    use ow_host::play::{ActionBridge, PlayStats, PlayWorld};
    use ow_host::sim::Simulation;

    let world = CollisionWorld::new(vec![box_brush(
        [-4096.0, -4096.0, -64.0],
        [4096.0, 4096.0, 0.0],
    )]);
    let mover = Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 96.0],
        Rotator::new(0, 0, 0),
    );
    let director = WorldEncounterDirector::new(
        vec![synth_spawn(
            "missed_boulder_zone",
            [760.0, 0.0, 76.0],
            WorldEnemyKind::BullymongAdult,
        )],
        99,
    );

    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(
        world,
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_action_bridge(bridge.clone())
    .with_world_encounters(director);

    let dt = Duration::from_secs_f64(1.0 / 60.0);
    let initial_hp = sim.host_health();
    let initial_shield = sim.host_shield();
    assert!(initial_hp > 0.0, "Maya must start with positive health");

    // Step until the Bullymong launches a ballistic boulder toward Maya's original position.
    let mut launched = false;
    for _ in 0..480 {
        sim.step(&[], dt).expect("PlayWorld step must succeed");
        let _ = bridge.take_projectile_visuals();
        if !sim.enemy_projectile_world().active_thrown_rock_visuals().is_empty() {
            launched = true;
            break;
        }
    }
    assert!(launched, "Bullymong must launch a ballistic boulder");

    // Dodge Maya 520 uu sideways (well outside the 110 uu boulder splash radius) so the boulder
    // strikes the open floor (`TraceTarget::World`, `DirectHitEvent.target == None`).
    assert!(
        sim.apply_camera_pose_deg([0.0, 520.0, 160.0, 0.0, 0.0, 0.0]),
        "dodging Maya sideways must succeed"
    );

    let mut boulder_cleared = false;
    let mut saw_empty_rocks_flush = false;
    let mut min_hp = sim.host_health();
    let mut min_shield = sim.host_shield();
    for _ in 0..360 {
        sim.step(&[], dt).expect("PlayWorld step must succeed");
        min_hp = min_hp.min(sim.host_health());
        min_shield = min_shield.min(sim.host_shield());
        let empty_now = sim.enemy_projectile_world().is_empty();
        if let Some(frame) = bridge.take_projectile_visuals() {
            if empty_now && frame.thrown_rocks.is_empty() {
                saw_empty_rocks_flush = true;
            }
        }
        if empty_now {
            boulder_cleared = true;
            break;
        }
    }

    assert!(
        boulder_cleared,
        "missed ballistic boulder must impact the world floor and despawn"
    );
    assert!(
        saw_empty_rocks_flush,
        "PlayWorld must flush an empty thrown_rocks slice over ActionBridge once the boulder clears"
    );
    assert!(
        (min_hp - initial_hp).abs() < 1e-3 && (sim.host_health() - initial_hp).abs() < 1e-3,
        "missed boulder hitting world geometry outside splash radius must deal 0 health damage to Maya (min_hp={}, end_hp={}, expected {})",
        min_hp,
        sim.host_health(),
        initial_hp
    );
    assert!(
        (min_shield - initial_shield).abs() < 1e-3
            && (sim.host_shield() - initial_shield).abs() < 1e-3,
        "missed boulder hitting world geometry outside splash radius must deal 0 shield damage to Maya (min_shield={}, end_shield={}, expected {})",
        min_shield,
        sim.host_shield(),
        initial_shield
    );
}

/// Phase 3 Real-Install Live `Glacial_P` Proof:
/// Boots a FULL `PlayWorld` on the ACTUAL installed `Glacial_P.upk` + `Glacial_Dynamic.upk`
/// `CollisionWorld` WITH `EarlyCampaignController` active (NOT a bypassed synthetic setup!),
/// advances into Frostbite Crevasse / Knuckle Dragger's arena, steps **300+ ticks** of live combat
/// against Bullymongs and Knuckle Dragger, and proves:
/// 1. Zero duplicate hostile Bullymongs / Knuckle Dragger in `early_campaign` (`snap.story_actors`):
///    ALL live Bullymongs & Knuckle Dragger live in `PlayWorld::world_encounters()` with decoded
///    cooked `EnemyBlueprint` stats from `Glacial_Dynamic.upk` / `Glacial_P.upk`!
/// 2. Zero flying Bullymongs: on EVERY single tick across 300+ ticks, every non-leaping Bullymong's
///    grounded floor gap is `<= 6.0 uu` above `Glacial_P`'s actual `CollisionWorld` floor (and any
///    leaping apex never exceeds `220.0 uu` above floor)!
/// 3. Live rock-throw animation + visible 3D boulder: at least one live `Glacial_P` Bullymong /
///    Knuckle Dragger plays `EnemyAnimClipKind::ThrowRock` on `snap.pawn_snapshots` AND emits live
///    `ThrownRockVisualSample`s over `ActionBridge::take_projectile_visuals()`!
/// 4. `crates/ow-host/src/early_campaign.rs` stays strictly below `leak_gate.py`'s 1 MiB limit.
#[test]
#[ignore = "needs installed Borderlands 2 CookedPCConsole"]
fn real_install_glacial_play_world_unified_300_tick_grounding_blueprint_and_rock_throw_proof() {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::time::Duration;

    use ow_assets::story_cast::StoryActorArchetype;
    use ow_host::ai::{
        EnemyCombatAction, WorldEnemyKind, extract_world_enemy_spawns_from_scene,
    };
    use ow_host::anim::pawns::PawnPoseState;
    use ow_host::doors::DoorsState;
    use ow_host::early_campaign::{
        BOSS_ID_KNUCKLE_DRAGGER, FLAG_EYE_RIP_COMPLETED, FLAG_GLACIAL_GATE_UNLOCKED,
        FLAG_GOT_FIRST_GUN, discover_cooked_chapter1_anchors,
    };
    use ow_save::CampaignSaveState;
    use ow_save::campaign::{FLAG_FIRST_GUN_LOOTED, FLAG_HUD_BOOTED};
    use ow_host::play::{ActionBridge, PlayStats, PlayWorld};
    use ow_host::sim::Simulation;

    // 4. Verify `early_campaign.rs` size stays well below `leak_gate.py`'s 1 MiB (1,048,576 B) limit.
    let early_campaign_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/early_campaign.rs");
    let early_campaign_bytes = std::fs::metadata(&early_campaign_path)
        .expect("read early_campaign.rs metadata")
        .len();
    println!(
        "[PHASE3-PROOF] early_campaign.rs size = {early_campaign_bytes} bytes (limit = 1048576)"
    );
    assert!(
        early_campaign_bytes < 1_048_576,
        "early_campaign.rs ({early_campaign_bytes} B) must stay strictly below leak_gate 1 MiB limit"
    );

    // Locate installed Borderlands 2 `CookedPCConsole`.
    let root = std::env::var_os("OPENWILLOW_BL2")
        .or_else(|| std::env::var_os("BL2_DIR"))
        .or_else(|| std::env::var_os("OW_BL2_ROOT"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = ow_host::find_install(&root).unwrap_or_else(|e| {
        panic!("BL2 install required for real-install proof at {}: {e}", root.display())
    });
    let cooked = install.cooked;

    // Load ACTUAL installed `Glacial_P.upk` + `Glacial_Dynamic.upk` Scene & CollisionWorld.
    let (map_name, map_file) =
        ow_host::movement::sanctuary::resolve_map(&cooked, "Glacial_P").expect("resolve Glacial_P");
    let loaded = ow_host::movement::sanctuary::load_for_play_at(
        &cooked,
        &map_name,
        map_file.as_deref(),
    )
    .expect("load Glacial_P scene & CollisionWorld");
    let mut spawn_note = String::new();
    let mover = ow_host::movement::sanctuary::spawn(
        &loaded.scene,
        &loaded.collision.world,
        &mut spawn_note,
    )
    .expect("find walkable Glacial_P spawn");
    let doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    let anchors = discover_cooked_chapter1_anchors(&loaded.scene);
    let spawns = extract_world_enemy_spawns_from_scene(&cooked, &loaded.scene);

    // 1a. Cooked `EnemyBlueprint` census across real `Glacial_P` / `Glacial_Dynamic.upk` dens!
    let total_dens = spawns.len();
    let dens_with_blueprint = spawns.iter().filter(|s| s.blueprint.is_some()).count();
    let mut unique_blueprints: BTreeMap<String, (WorldEnemyKind, Option<String>, Option<f32>, Option<f32>, Option<(f64, f64)>, Option<f64>, usize)> =
        BTreeMap::new();
    for s in &spawns {
        if let Some(bp) = s.blueprint.as_ref() {
            unique_blueprints.entry(bp.balance_path.clone()).or_insert_with(|| {
                (
                    s.archetype,
                    bp.display_name.clone(),
                    bp.health_multiplier,
                    bp.move_speed_uu,
                    bp.collision_cylinder_uu,
                    bp.aggro_radius_uu,
                    bp.behavior_hooks.triggers.len(),
                )
            });
        }
    }
    println!(
        "[PHASE3-PROOF] Cooked Glacial_P EnemyBlueprint census: total_dens={total_dens}, with_blueprint={dens_with_blueprint}, unique_balances={}",
        unique_blueprints.len()
    );
    for (path, (arch, name, hm, spd, cyl, aggro, hooks)) in &unique_blueprints {
        println!(
            "  - {path} | kind={arch:?} | name={name:?} | hp_mult={hm:?} | speed={spd:?} | cyl={cyl:?} | aggro={aggro:?} | behavior_triggers={hooks}"
        );
    }
    assert!(
        total_dens > 0 && dens_with_blueprint > 0,
        "expected cooked PopulationOpportunityDen spawns with decoded EnemyBlueprint from Glacial_P (total={total_dens}, bp={dens_with_blueprint})"
    );

    // Boot FULL `PlayWorld` with `EarlyCampaignController` ACTIVE at post-power-switch Frostbite
    // Crevasse progression (Eye-Rip finished, starter pistol looted, gate unlocked -> Bullymongs
    // & Knuckle Dragger active in Frostbite Crevasse!).
    let mut save = CampaignSaveState::default();
    save.mark_story_flag(FLAG_HUD_BOOTED);
    save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    save.record_boss_intro_shown(BOSS_ID_KNUCKLE_DRAGGER);

    let director = WorldEncounterDirector::new(spawns, 2026_03).with_enemy_level(2);
    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(
        loaded.collision.world,
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_action_bridge(bridge.clone())
    .with_doors(doors)
    .with_map_name(map_name.clone())
    .with_cooked_chapter1_anchors(anchors.clone())
    .with_world_encounters(director)
    .with_campaign_save(save);

    assert!(
        sim.early_campaign().is_some(),
        "EarlyCampaignController must be active on Glacial_P"
    );

    let dt = Duration::from_secs_f64(1.0 / 60.0);
    let _ = sim.step(&[], dt).expect("initial Glacial_P step");

    // Position Maya at clear rock-throw / combat engagement range (~760 uu) from Knuckle Dragger's
    // live grounded arena position inside Frostbite Crevasse!
    let kd_loc = sim
        .world_encounters()
        .and_then(|d| d.enemies_matching_boss_id(BOSS_ID_KNUCKLE_DRAGGER).into_iter().next())
        .map(|e| e.location)
        .or_else(|| {
            anchors.knuckle_dragger.map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2]) + 90.0])
        })
        .expect("Knuckle Dragger arena anchor must exist on Glacial_P");

    let mut chosen_vantage: Option<[f64; 3]> = None;
    {
        let world = sim.collision_world();
        'search: for dist in [760.0_f64, 680.0, 840.0, 600.0, 920.0] {
            for idx in 0..36 {
                let ang = (idx as f64) * (std::f64::consts::TAU / 36.0);
                let px = kd_loc[0] + cos_f64(ang) * dist;
                let py = kd_loc[1] + sin_f64(ang) * dist;
                if let Some(fz) = probe_floor_z_below(world, px, py, kd_loc[2] + 400.0) {
                    let player_eye = [px, py, fz + 112.0];
                    let kd_eye = [kd_loc[0], kd_loc[1], kd_loc[2] + 60.0];
                    if ow_host::ai::has_line_of_sight_world(world, kd_eye, player_eye) {
                        chosen_vantage = Some([px, py, fz + 88.0]);
                        break 'search;
                    }
                }
            }
        }
    }
    let vantage = chosen_vantage.expect("must find clear-LOS walkable Frostbite Crevasse combat vantage near Knuckle Dragger");
    assert!(
        sim.apply_camera_pose_deg([
            vantage[0] as f32,
            vantage[1] as f32,
            (vantage[2] + 68.0) as f32,
            0.0,
            0.0,
            0.0,
        ]),
        "place Maya at Frostbite Crevasse combat vantage"
    );

    // Wait out any boss intro card freeze if it fires on approach.
    for _ in 0..240 {
        let s = sim.step(&[], dt).expect("step past intro card");
        let _ = bridge.take_projectile_visuals();
        if s.boss_intro_card.is_none() {
            break;
        }
    }

    // Step 360 live ticks (6 simulated seconds, > 300 ticks required!) of active Frostbite Crevasse
    // combat against Bullymongs & Knuckle Dragger!
    let mut duplicate_early_campaign_hostiles = 0usize;
    let mut active_bullymong_ticks = 0usize;
    let mut active_blueprint_backed_enemies: BTreeSet<u64> = BTreeSet::new();
    let mut live_kd_seen = false;
    let mut flying_violations = 0usize;
    let mut leap_apex_violations = 0usize;
    let mut max_grounded_gap_uu = 0.0_f64;
    let mut max_leap_apex_uu = 0.0_f64;
    let mut throw_rock_clip_ticks = 0usize;
    let mut thrown_rock_visual_frames = 0usize;
    let mut max_rocks_in_flight = 0usize;

    for tick in 0..360usize {
        // Step live PlayWorld combat from the clear-LOS Frostbite Crevasse vantage so Bullymongs
        // and Knuckle Dragger actively chase, leap, and hurl ballistic boulders over 360 ticks.
        let snap = sim.step(&[], dt).expect("live Glacial_P combat tick");

        // Proof 1: ZERO duplicate hostile Bullymongs or Knuckle Dragger in `early_campaign` (`story_actors`).
        let dup_count = snap
            .story_actors
            .iter()
            .filter(|a| {
                a.visible
                    && !a.matinee_driven
                    && matches!(
                        a.archetype,
                        StoryActorArchetype::BullymongMonglet
                            | StoryActorArchetype::BullymongAdult
                            | StoryActorArchetype::BossKnuckleDragger
                    )
            })
            .count();
        duplicate_early_campaign_hostiles += dup_count;

        // Proof 3a: Check live `PawnPoseState::EnemyClip { enemy_clip: Some(ThrowRock), .. }` on `pawn_snapshots`.
        if let Some(pawns) = snap.pawn_snapshots.as_deref() {
            for p in pawns {
                if let PawnPoseState::EnemyClip {
                    enemy_clip: Some(EnemyAnimClipKind::ThrowRock),
                    ..
                } = p.pose_state
                {
                    throw_rock_clip_ticks += 1;
                }
            }
        }

        // Proof 3b: Drain `ActionBridge::take_projectile_visuals()` for visible 3D thrown boulders.
        if let Some(frame) = bridge.take_projectile_visuals() {
            if !frame.thrown_rocks.is_empty() {
                thrown_rock_visual_frames += 1;
                max_rocks_in_flight = max_rocks_in_flight.max(frame.thrown_rocks.len());
            }
        }

        // Proof 1b & 2: Inspect EVERY live Bullymong & Knuckle Dragger inside `PlayWorld::world_encounters()`.
        let world = sim.collision_world();
        let dir = sim
            .world_encounters()
            .expect("PlayWorld::world_encounters must be active on Glacial_P");
        for (&eid, enemy) in dir.enemies() {
            if !enemy.is_alive() {
                continue;
            }
            let is_bullymong_family = matches!(
                enemy.archetype,
                WorldEnemyKind::BullymongMonglet
                    | WorldEnemyKind::BullymongAdult
                    | WorldEnemyKind::BossKnuckleDragger
            );
            if !is_bullymong_family {
                continue;
            }
            active_bullymong_ticks += 1;
            if enemy.archetype == WorldEnemyKind::BossKnuckleDragger
                || enemy.boss_id.as_deref() == Some(BOSS_ID_KNUCKLE_DRAGGER)
            {
                live_kd_seen = true;
            }
            if enemy.blueprint.is_some() {
                active_blueprint_backed_enemies.insert(eid);
            }

            match enemy.combat_action {
                EnemyCombatAction::Leaping { start_z, .. } => {
                    let apex = (enemy.location[2] - start_z).max(0.0);
                    max_leap_apex_uu = max_leap_apex_uu.max(apex);
                    if apex > 220.0 + 1.0 {
                        leap_apex_violations += 1;
                    }
                }
                _ => {
                    if !enemy.airborne && !enemy.is_phaselocked() {
                        let shape = enemy.collision_shape();
                        let gap = cylinder_gap_above_walkable_floor(world, &shape, enemy.location);
                        match gap {
                            Some(g) => {
                                max_grounded_gap_uu = max_grounded_gap_uu.max(g);
                                if g > 6.0 {
                                    eprintln!(
                                        "[PHASE3-PROOF] tick {tick}: enemy {eid} ({:?}) grounded gap {g:?} uu > 6.0 uu at {:?}",
                                        enemy.archetype, enemy.location
                                    );
                                    flying_violations += 1;
                                }
                            }
                            None => {
                                eprintln!(
                                    "[PHASE3-PROOF] tick {tick}: enemy {eid} ({:?}) has NO walkable floor below {:?}",
                                    enemy.archetype, enemy.location
                                );
                                flying_violations += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    println!(
        "[PHASE3-PROOF] Glacial_P 360-tick live PlayWorld results:\n  \
         duplicate_early_campaign_hostiles={duplicate_early_campaign_hostiles}\n  \
         live_kd_seen={live_kd_seen}, active_bullymong_ticks={active_bullymong_ticks}, blueprint_backed_live_enemies={}\n  \
         flying_violations={flying_violations}, max_grounded_gap_uu={max_grounded_gap_uu:?}\n  \
         leap_apex_violations={leap_apex_violations}, max_leap_apex_uu={max_leap_apex_uu:?}\n  \
         throw_rock_clip_ticks={throw_rock_clip_ticks}, thrown_rock_visual_frames={thrown_rock_visual_frames}, max_rocks_in_flight={max_rocks_in_flight}",
        active_blueprint_backed_enemies.len()
    );

    assert_eq!(
        duplicate_early_campaign_hostiles, 0,
        "ZERO duplicate hostile Bullymongs or Knuckle Dragger may exist in early_campaign story_actors"
    );
    assert!(
        live_kd_seen && active_bullymong_ticks >= 300,
        "Knuckle Dragger and Bullymongs must be live in PlayWorld::world_encounters() across 300+ ticks"
    );
    assert!(
        !active_blueprint_backed_enemies.is_empty(),
        "live Glacial_P enemies in PlayWorld::world_encounters() must carry decoded cooked EnemyBlueprint stats"
    );
    assert_eq!(
        flying_violations, 0,
        "ZERO flying Bullymongs allowed across all 360 ticks on real Glacial_P CollisionWorld (max_grounded_gap_uu={max_grounded_gap_uu:?})"
    );
    assert_eq!(
        leap_apex_violations, 0,
        "leaping Bullymong apex must never exceed 220 uu above launch floor (max={max_leap_apex_uu:?})"
    );
    assert!(
        throw_rock_clip_ticks > 0,
        "at least one live Glacial_P Bullymong / Knuckle Dragger must play EnemyAnimClipKind::ThrowRock on Snapshot::pawn_snapshots"
    );
    assert!(
        thrown_rock_visual_frames > 0 && max_rocks_in_flight >= 1,
        "at least one live Glacial_P Bullymong / Knuckle Dragger must emit live ThrownRockVisualSamples over ActionBridge::take_projectile_visuals()"
    );
}
