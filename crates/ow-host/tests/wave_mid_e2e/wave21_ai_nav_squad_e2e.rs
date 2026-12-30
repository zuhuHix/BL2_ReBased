//! Wave 21B #2 E2E test suite: Bullymong boulder ballistic arc & mid-air shoot-down counterplay,
//! Skag pack leap-pounce coordination & den emergence, Southern Shelf vertical cover / peek-fire
//! flank planning, and Claptrap anti-stuck unstuck recovery with safe navmesh snapping.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//! Synthetic fixtures only (`AGENTS.md` rule 9). Every host tuning constant and rule exercised
//! here is an `UNVERIFIED` stand-in against running `Borderlands2.exe` (`AGENTS.md` rules 4 & 7).

use ow_assets::navmesh::{NONE, NavMesh, PLACED_ACTOR_PREFIX, TRAILING_BYTES, read_navmesh};
use ow_core::num::sqrt_f64;
use ow_host::ai::{
    BOULDER_GRAVITY_UU_S2, BOULDER_MIDAIR_SHATTER_TAG, BoulderMaterial, BoulderSpawnSpec,
    BullymongProjectileCounterplay, CoverPoint, CoverSurfaceKind, DEFAULT_BOULDER_HITBOX_RADIUS_UU,
    DEFAULT_BOULDER_SHOOTDOWN_BONUS_XP, DEFAULT_SKAG_DEN_EMERGE_SEC,
    DEFAULT_SKAG_GLOBAL_LUNGE_STAGGER_SEC, DEFAULT_SKAG_LUNGE_DURATION_SEC,
    DEFAULT_SKAG_MOUTH_CRIT_MULT, EnemyProjectileKind, EnemyProjectileShot, FlankSide,
    MAX_ACTIVE_BOULDERS, MAX_SIMULTANEOUS_SKAG_LEAPS, MAX_SKAG_PACK_SLOTS, PeekFireConfig,
    PeekFireController, PeekFirePhase, SkagDenState, SkagMouthCritWindow, SkagPackCoordinator,
    SkagTier, SquadCoverFlankPlanner, SquadRole,
};
use ow_host::nav::{
    CompanionStuckStage, CompanionUnstuckAction, CompanionUnstuckConfig, CompanionUnstuckWatchdog,
    NavAgentKind, NavMap,
};
use ow_package::package::Package;
use ow_package::testkit::PackageBuilder;

struct SyntheticNavMeshBuilder {
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u16; 3]>,
}

impl SyntheticNavMeshBuilder {
    fn new() -> Self {
        Self {
            vertices: Vec::new(),
            triangles: Vec::new(),
        }
    }

    fn vertex(&mut self, p: [f32; 3]) -> u16 {
        if let Some(idx) = self.vertices.iter().position(|q| *q == p) {
            return idx as u16;
        }
        self.vertices.push(p);
        (self.vertices.len() - 1) as u16
    }

    fn add_flat_rect(&mut self, x0: f32, x1: f32, y0: f32, y1: f32, z: f32) {
        let va = self.vertex([x0, y0, z]);
        let vb = self.vertex([x1, y0, z]);
        let vc = self.vertex([x1, y1, z]);
        let vd = self.vertex([x0, y1, z]);
        self.triangles.push([va, vb, vc]);
        self.triangles.push([vc, vd, va]);
    }

    fn build_mesh(&self, radius: f32, cell_size: f32) -> NavMesh {
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;
        for v in &self.vertices {
            min_x = min_x.min(v[0]);
            max_x = max_x.max(v[0]);
            min_y = min_y.min(v[1]);
            max_y = max_y.max(v[1]);
        }
        let origin = [min_x, min_y, 0.0f32];
        let xc = (((max_x - min_x) / cell_size).ceil() as i32).max(1);
        let yc = (((max_y - min_y) / cell_size).ceil() as i32).max(1);

        let neighbours: Vec<[u16; 3]> = self
            .triangles
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut n = [NONE; 3];
                for k in 0..3 {
                    let e = [t[k], t[(k + 1) % 3]];
                    if let Some(j) = self.triangles.iter().enumerate().position(|(j, u)| {
                        j != i
                            && (0..3).any(|m| {
                                let ue = [u[m], u[(m + 1) % 3]];
                                ue == [e[1], e[0]] || ue == e
                            })
                    }) {
                        n[k] = j as u16;
                    }
                }
                n
            })
            .collect();

        let mut tail = Vec::new();
        let push_i32 = |buf: &mut Vec<u8>, v: i32| buf.extend_from_slice(&v.to_le_bytes());
        let push_f32 = |buf: &mut Vec<u8>, v: f32| buf.extend_from_slice(&v.to_le_bytes());
        let push_u16 = |buf: &mut Vec<u8>, v: u16| buf.extend_from_slice(&v.to_le_bytes());

        push_i32(&mut tail, self.vertices.len() as i32);
        for v in &self.vertices {
            for &c in v {
                push_f32(&mut tail, c);
            }
        }
        push_i32(&mut tail, self.triangles.len() as i32);
        for (tri, nb) in self.triangles.iter().zip(neighbours.iter()) {
            for &x in tri.iter().chain(nb.iter()) {
                push_u16(&mut tail, x);
            }
            push_u16(&mut tail, NONE);
        }
        push_i32(&mut tail, 0);
        push_i32(&mut tail, 1);
        push_f32(&mut tail, radius);
        push_f32(&mut tail, 220.0);
        tail.extend_from_slice(&[0; 8]);
        push_i32(&mut tail, 0);

        push_i32(&mut tail, xc);
        push_i32(&mut tail, yc);
        for c in origin {
            push_f32(&mut tail, c);
        }
        for c in [cell_size, cell_size, 0.0f32] {
            push_f32(&mut tail, c);
        }

        let mut lists = Vec::new();
        let mut indices = Vec::new();
        for cy in 0..yc {
            for cx in 0..xc {
                let x0 = origin[0] + cx as f32 * cell_size;
                let y0 = origin[1] + cy as f32 * cell_size;
                let x1 = x0 + cell_size;
                let y1 = y0 + cell_size;
                let list: Vec<u16> = self
                    .triangles
                    .iter()
                    .enumerate()
                    .filter(|(_, tri)| {
                        let xs = tri.map(|idx| self.vertices[idx as usize][0]);
                        let ys = tri.map(|idx| self.vertices[idx as usize][1]);
                        let hi_x = xs[0].max(xs[1]).max(xs[2]);
                        let lo_x = xs[0].min(xs[1]).min(xs[2]);
                        let hi_y = ys[0].max(ys[1]).max(ys[2]);
                        let lo_y = ys[0].min(ys[1]).min(ys[2]);
                        hi_x >= x0 && lo_x <= x1 && hi_y >= y0 && lo_y <= y1
                    })
                    .map(|(idx, _)| idx as u16)
                    .collect();
                if list.is_empty() {
                    indices.push(-1);
                } else {
                    indices.push(lists.len() as i32);
                    lists.push(list);
                }
            }
        }
        push_i32(&mut tail, indices.len() as i32);
        for i in indices {
            push_i32(&mut tail, i);
        }
        push_i32(&mut tail, lists.len() as i32);
        for list in lists {
            push_i32(&mut tail, list.len() as i32);
            for t in list {
                push_u16(&mut tail, t);
            }
        }
        push_i32(&mut tail, 0);
        tail.extend(std::iter::repeat_n(0u8, TRAILING_BYTES));

        let mut pb = PackageBuilder::new_empty();
        pb.names(["None"]);
        let mut payload = vec![0u8; PLACED_ACTOR_PREFIX];
        payload.extend(pb.none());
        payload.extend(tail);
        let cls = pb.add_import("Core", "Class", 0, "GBXNavMesh");
        pb.add_export(cls, "GBXNavMesh_0", payload);
        let pkg = Package::from_decoded(Default::default(), "w21_nav".into(), pb.build())
            .expect("synthetic package decodes");
        read_navmesh(&pkg, 1).expect("synthetic navmesh reads")
    }
}

fn make_boulder_shot(attacker_id: u64, origin: [f32; 3], target: [f32; 3], flight_time: f32) -> EnemyProjectileShot {
    let dx = target[0] - origin[0];
    let dy = target[1] - origin[1];
    let dz = target[2] - origin[2];
    let g = BOULDER_GRAVITY_UU_S2;
    let vx = dx / flight_time;
    let vy = dy / flight_time;
    let vz = (dz + 0.5 * g * flight_time * flight_time) / flight_time;
    let speed = sqrt_f64(f64::from(vx * vx + vy * vy + vz * vz)) as f32;
    EnemyProjectileShot {
        attacker_id,
        origin,
        direction: [vx / speed, vy / speed, vz / speed],
        speed_uu: speed,
        initial_velocity: [vx, vy, vz],
        gravity_uu_s2: g,
        flight_time_sec: flight_time,
        is_ballistic: true,
        damage: 34.0,
        element: None,
        projectile_kind: EnemyProjectileKind::ThrownBoulder,
        blast_radius_uu: 120.0,
        knockback_speed_uu_s: 260.0,
        fuse_time_sec: 0.0,
        mirv_child_count: 0,
    }
}

#[test]
fn bullymong_boulder_midair_shootdown_cancels_damage_and_awards_bonus() {
    let mut tracker = BullymongProjectileCounterplay::new();
    let origin = [0.0, 0.0, 120.0];
    let target = [900.0, 0.0, 80.0];
    let shot = make_boulder_shot(77, origin, target, 1.0);

    // Non-ballistic bullet shots must be rejected.
    let mut bullet = shot.clone();
    bullet.is_ballistic = false;
    bullet.projectile_kind = EnemyProjectileKind::StandardBullet;
    assert_eq!(tracker.spawn_from_projectile_shot(&bullet, BoulderMaterial::Ice), None);

    let id = tracker
        .spawn_from_projectile_shot(&shot, BoulderMaterial::Ice)
        .expect("ballistic boulder spawns");
    assert_eq!(tracker.active_count(), 1);

    // Advance 0.5 s in 0.25 s steps and verify parabolic arc position.
    let r1 = tracker.step(0.25, Some([900.0, 0.0, 80.0]), Some(0.0));
    let r2 = tracker.step(0.25, Some([900.0, 0.0, 80.0]), Some(0.0));
    assert!(r1.impacts.is_empty() && r2.impacts.is_empty());
    let b_pos = tracker.get(id).expect("still in flight").position;
    let expected_z =
        f64::from(origin[2]) + f64::from(shot.initial_velocity[2]) * 0.5
            - 0.5 * f64::from(BOULDER_GRAVITY_UU_S2) * 0.25;
    assert!((b_pos[0] - 450.0).abs() < 1e-3);
    assert!((b_pos[2] - expected_z).abs() < 1e-3, "got {} vs {}", b_pos[2], expected_z);

    // A ray missing wide produces no shatter.
    let miss = tracker.try_shoot_boulder([900.0, 300.0, 120.0], [-1.0, 0.0, 0.0], 2000.0, 15.0);
    assert!(miss.is_none());
    assert_eq!(tracker.active_count(), 1);

    // A crisp shot straight into the mid-air boulder shatters it (1-shot HP default), cancels damage,
    // emits bonus XP, and frees the slot immediately.
    let dir = [b_pos[0] - 900.0, b_pos[1], b_pos[2] - 80.0];
    let shatter = tracker
        .try_shoot_boulder([900.0, 0.0, 80.0], dir, 2000.0, 1.0)
        .expect("boulder shatters mid-air");
    assert_eq!(shatter.boulder_id, id);
    assert_eq!(shatter.attacker_id, 77);
    assert_eq!(shatter.material, BoulderMaterial::Ice);
    assert_eq!(shatter.damage_cancelled, 34.0);
    assert_eq!(shatter.bonus_xp, DEFAULT_BOULDER_SHOOTDOWN_BONUS_XP);
    assert_eq!(shatter.counterplay_tag, BOULDER_MIDAIR_SHATTER_TAG);
    assert_eq!(tracker.active_count(), 0);
    assert_eq!(tracker.total_shattered(), 1);

    // Stepping past impact time must emit ZERO impact damage for the shattered boulder.
    for _ in 0..8 {
        let rep = tracker.step(0.25, Some([900.0, 0.0, 80.0]), Some(0.0));
        assert!(rep.impacts.is_empty());
    }
    assert_eq!(tracker.total_impacted(), 0);
}

#[test]
fn bullymong_boulder_impact_multi_hp_and_active_cap() {
    let mut tracker = BullymongProjectileCounterplay::new();
    let id_unshot = tracker
        .spawn_from_projectile_shot(
            &make_boulder_shot(11, [0.0, 0.0, 120.0], [900.0, 0.0, 80.0], 1.0),
            BoulderMaterial::Rubble,
        )
        .expect("spawn unshot boulder");
    let mut impacts = Vec::new();
    for _ in 0..6 {
        let rep = tracker.step(0.2, Some([900.0, 0.0, 80.0]), Some(0.0));
        impacts.extend(rep.impacts);
    }
    assert_eq!(impacts.len(), 1);
    assert_eq!(impacts[0].boulder_id, id_unshot);
    assert!(impacts[0].direct_target_hit);
    assert!((impacts[0].damage - 34.0).abs() < 1e-4);
    assert_eq!(tracker.total_impacted(), 1);

    // Multi-HP boulder chips on first shot, shatters on second.
    let tougher = tracker
        .spawn_boulder(BoulderSpawnSpec {
            attacker_id: 22,
            material: BoulderMaterial::Rubble,
            start_pos: [300.0, 0.0, 150.0],
            initial_velocity: [0.0, 0.0, 0.0],
            gravity_uu_s2: 100.0,
            flight_time_sec: 2.0,
            hitbox_radius_uu: DEFAULT_BOULDER_HITBOX_RADIUS_UU,
            hp: 5.0,
            impact_damage: 40.0,
            blast_radius_uu: 120.0,
        })
        .expect("tougher boulder spawns");
    assert!(tracker.damage_boulder(tougher, 2.0).is_none());
    assert!((tracker.get(tougher).expect("still alive").hp - 3.0).abs() < 1e-4);
    let shattered = tracker
        .damage_boulder(tougher, 4.0)
        .expect("second hit shatters");
    assert_eq!(shattered.damage_cancelled, 40.0);

    // Enforce hard active cap MAX_ACTIVE_BOULDERS.
    for i in 0..MAX_ACTIVE_BOULDERS {
        let res = tracker.spawn_boulder(BoulderSpawnSpec {
            attacker_id: i as u64,
            material: BoulderMaterial::Ice,
            start_pos: [0.0, 0.0, 200.0],
            initial_velocity: [0.0, 0.0, 0.0],
            gravity_uu_s2: 100.0,
            flight_time_sec: 2.0,
            hitbox_radius_uu: 30.0,
            hp: 1.0,
            impact_damage: 10.0,
            blast_radius_uu: 80.0,
        });
        assert!(res.is_some());
    }
    let overflow = tracker.spawn_boulder(BoulderSpawnSpec {
        attacker_id: 999,
        material: BoulderMaterial::Ice,
        start_pos: [0.0, 0.0, 200.0],
        initial_velocity: [0.0, 0.0, 0.0],
        gravity_uu_s2: 100.0,
        flight_time_sec: 2.0,
        hitbox_radius_uu: 30.0,
        hp: 1.0,
        impact_damage: 10.0,
        blast_radius_uu: 80.0,
    });
    assert!(overflow.is_none());
    assert_eq!(tracker.active_count(), MAX_ACTIVE_BOULDERS);
    assert_eq!(tracker.total_rejected_cap(), 1);
}

#[test]
fn skag_pack_staggered_lunges_mouth_crit_and_den_emergence() {
    let mut pack = SkagPackCoordinator::new();
    // Register 5 active adults/pups and 1 emerging pup from a den hole.
    for i in 1..=5 {
        let slot = pack
            .register_skag(i, if i == 5 { SkagTier::Alpha } else { SkagTier::Adult }, 0.0)
            .expect("slot assigned");
        assert_eq!(slot, (i - 1) as usize);
    }
    let emerg_slot = pack
        .register_skag(6, SkagTier::Pup, DEFAULT_SKAG_DEN_EMERGE_SEC)
        .expect("6th slot assigned");
    assert_eq!(emerg_slot, 5);
    assert_eq!(pack.members().len(), MAX_SKAG_PACK_SLOTS);
    // 7th Skag is cleanly rejected at the pack cap.
    assert_eq!(pack.register_skag(7, SkagTier::Pup, 0.0), None);

    // Distinct angular slot positions around target (zero stacking).
    let target = [100.0, 200.0, 0.0];
    let mut positions = Vec::new();
    for i in 1..=6 {
        positions.push(pack.slot_world_position(i, target, 0.0).expect("slot pos"));
    }
    for i in 0..positions.len() {
        for j in (i + 1)..positions.len() {
            let dx = positions[i][0] - positions[j][0];
            let dy = positions[i][1] - positions[j][1];
            let sep = sqrt_f64(dx * dx + dy * dy);
            assert!(sep > 100.0, "skags clipped together: sep={sep}");
        }
    }

    // Den emergence: pup starts invulnerable, cannot lunge, ramps progress 0.0 -> 1.0.
    assert!(pack.is_invulnerable(6));
    assert!(!pack.can_lunge(6));
    assert_eq!(pack.member(6).expect("pup").den_state, SkagDenState::Emerging {
        remaining_sec: DEFAULT_SKAG_DEN_EMERGE_SEC,
        total_sec: DEFAULT_SKAG_DEN_EMERGE_SEC,
    });
    assert!(pack.member(6).expect("pup").emergence_progress().abs() < 1e-6);
    pack.step(0.25);
    pack.step(0.25);
    let mid_prog = pack.member(6).expect("pup").emergence_progress();
    assert!(mid_prog > 0.35 && mid_prog < 0.65, "mid_prog={mid_prog}");
    assert!(pack.is_invulnerable(6));
    for _ in 0..5 {
        pack.step(0.2);
    }
    assert!(!pack.is_invulnerable(6));
    assert!((pack.member(6).expect("pup").emergence_progress() - 1.0).abs() < 1e-6);

    // Staggered lunge coordination: grant #1 -> #2 blocked by global stagger -> after stagger grant #2
    // -> #3 blocked by MAX_SIMULTANEOUS_SKAG_LEAPS (= 2)!
    let g1 = pack.request_lunge(1).expect("first skag lunges");
    assert_eq!(g1.mouth_window, SkagMouthCritWindow::OpeningRoar);
    assert!(pack.request_lunge(2).is_none(), "blocked by global stagger");
    for _ in 0..4 {
        pack.step(0.22); // advances past global stagger 0.85 s; #1 finishes lunge at 0.65 s
    }
    let _g2 = pack.request_lunge(2).expect("second skag lunges after stagger");

    // Verify simultaneous leap cap = 2 directly with shorter stagger.
    let mut tight_pack = SkagPackCoordinator::new()
        .with_global_lunge_stagger_sec(0.1)
        .with_lunge_duration_sec(1.0);
    tight_pack.register_skag(10, SkagTier::Pup, 0.0);
    tight_pack.register_skag(11, SkagTier::Pup, 0.0);
    tight_pack.register_skag(12, SkagTier::Pup, 0.0);
    assert!(tight_pack.request_lunge(10).is_some());
    tight_pack.step(0.15);
    assert!(tight_pack.request_lunge(11).is_some());
    assert_eq!(tight_pack.active_lunge_count(), MAX_SIMULTANEOUS_SKAG_LEAPS);
    tight_pack.step(0.15);
    assert!(tight_pack.request_lunge(12).is_none(), "cap prevents 3 simultaneous leaps");
    assert!(DEFAULT_SKAG_GLOBAL_LUNGE_STAGGER_SEC > 0.0 && DEFAULT_SKAG_LUNGE_DURATION_SEC > 0.0);

    // Mouth-open critical-spot window lifecycle during charge/roar.
    assert!(pack.trigger_roar(3));
    assert_eq!(pack.member(3).expect("m3").mouth_window, SkagMouthCritWindow::OpeningRoar);
    assert!(!pack.member(3).expect("m3").is_mouth_crit_open());
    pack.step(0.25);
    pack.step(0.05);
    assert_eq!(pack.member(3).expect("m3").mouth_window, SkagMouthCritWindow::WideOpen);
    assert!(pack.member(3).expect("m3").is_mouth_crit_open());
    assert!((pack.mouth_crit_multiplier(3) - DEFAULT_SKAG_MOUTH_CRIT_MULT).abs() < 1e-4);
    for _ in 0..3 {
        pack.step(0.22);
    }
    assert_eq!(pack.member(3).expect("m3").mouth_window, SkagMouthCritWindow::Closing);
    pack.step(0.25);
    assert_eq!(pack.member(3).expect("m3").mouth_window, SkagMouthCritWindow::Closed);
    assert!((pack.mouth_crit_multiplier(3) - 1.0).abs() < 1e-4);
}

#[test]
fn southern_shelf_cover_peek_fire_and_bounded_flank_planner() {
    // 1. Peek-fire cycle: Hidden -> Peeking -> Firing -> Ducking -> Hidden.
    let mut peek = PeekFireController::new(PeekFireConfig {
        hidden_sec: 0.4,
        peeking_sec: 0.2,
        firing_sec: 0.4,
        ducking_sec: 0.2,
    });
    assert_eq!(peek.phase(), PeekFirePhase::Hidden);
    assert!(!peek.is_exposed());
    assert!(!peek.can_fire());

    peek.step(0.25);
    peek.step(0.20);
    assert_eq!(peek.phase(), PeekFirePhase::Peeking);
    assert!(peek.is_exposed());
    assert!(!peek.can_fire());

    peek.step(0.25);
    assert_eq!(peek.phase(), PeekFirePhase::Firing);
    assert!(peek.is_exposed());
    assert!(peek.can_fire());

    peek.step(0.25);
    peek.step(0.20);
    assert_eq!(peek.phase(), PeekFirePhase::Ducking);
    assert!(!peek.is_exposed());

    peek.step(0.25);
    assert_eq!(peek.phase(), PeekFirePhase::Hidden);
    assert_eq!(peek.cycles_completed(), 1);

    // force_duck interrupts an exposed phase cleanly.
    let mut exposed = PeekFireController::with_phase(PeekFirePhase::Firing, PeekFireConfig::default());
    exposed.force_duck();
    assert_eq!(exposed.phase(), PeekFirePhase::Ducking);

    // 2. Elevation-aware cover scoring & bounded flank-slot assignment.
    let mut planner = SquadCoverFlankPlanner::new()
        .with_max_flank_slots(4)
        .with_max_per_side(2);
    let target_pos = [0.0, 0.0, 0.0];
    let target_fwd = [1.0, 0.0];

    let candidates = [
        CoverPoint { id: 1, position: [650.0, 0.0, 0.0], surface: CoverSurfaceKind::LowCrate, blocks_target_los: false, cover_height_uu: 50.0 },
        CoverPoint { id: 2, position: [650.0, 40.0, 180.0], surface: CoverSurfaceKind::StairsLanding, blocks_target_los: true, cover_height_uu: 85.0 },
        CoverPoint { id: 3, position: [0.0, 620.0, 220.0], surface: CoverSurfaceKind::RoofLedge, blocks_target_los: true, cover_height_uu: 90.0 },
        CoverPoint { id: 4, position: [0.0, -620.0, 210.0], surface: CoverSurfaceKind::ShipCatwalk, blocks_target_los: true, cover_height_uu: 90.0 },
        CoverPoint { id: 5, position: [-600.0, 0.0, 160.0], surface: CoverSurfaceKind::ShipCatwalk, blocks_target_los: true, cover_height_uu: 80.0 },
        CoverPoint { id: 6, position: [40.0, 560.0, 140.0], surface: CoverSurfaceKind::StairsLanding, blocks_target_los: true, cover_height_uu: 80.0 },
        CoverPoint { id: 7, position: [40.0, 500.0, 120.0], surface: CoverSurfaceKind::LowCrate, blocks_target_los: true, cover_height_uu: 60.0 },
    ];
    for c in candidates {
        assert!(planner.add_cover_point(c));
    }

    // Elevated protected stairs landing outscores exposed low crate in front.
    let low_score = planner
        .score_cover_point(&candidates[0], [500.0, 0.0, 0.0], target_pos, target_fwd, SquadRole::MarauderRanged)
        .expect("low score");
    let stairs_score = planner
        .score_cover_point(&candidates[1], [500.0, 0.0, 0.0], target_pos, target_fwd, SquadRole::MarauderRanged)
        .expect("stairs score");
    assert!(stairs_score.total_score > low_score.total_score);

    // Assign 5 squad members: at most 4 flank slots (max 2 per side), no duplicate cover IDs!
    let mut assigned_ids = Vec::new();
    for agent_id in 1..=5 {
        let a = planner
            .assign_best_cover(agent_id, [100.0, 0.0, 100.0], target_pos, target_fwd, SquadRole::MarauderRanged)
            .expect("squad member gets valid cover");
        assert!(!assigned_ids.contains(&a.cover_id), "cover double-assigned!");
        assigned_ids.push(a.cover_id);
    }
    assert!(planner.active_flank_count() <= 4);
    assert!(planner.count_on_side(FlankSide::Left) <= 2);
    assert!(planner.count_on_side(FlankSide::Right) <= 2);
    assert!(planner.count_on_side(FlankSide::Rear) <= 2);
    // 5th agent falls back cleanly to Center cover once the 4 flank slots are full.
    assert!(planner.count_on_side(FlankSide::Center) >= 1);
}

#[test]
fn claptrap_anti_stuck_escalation_and_safe_navmesh_snap() {
    // Build a synthetic Glacial_P / SouthernShelf_P doorway corridor mesh with a void gap past X=600.
    let mut mb = SyntheticNavMeshBuilder::new();
    mb.add_flat_rect(0.0, 500.0, -120.0, 120.0, 100.0);
    let nav_map = NavMap::new(vec![("SouthernShelf_P".into(), mb.build_mesh(40.0, 200.0))]);

    let cfg = CompanionUnstuckConfig {
        stuck_threshold_sec: 0.4,
        min_progress_uu: 20.0,
        nudge_speed_uu_s: 150.0,
        max_nudges: 2,
        max_replans: 2,
        max_snaps: 1,
        snap_max_dist_uu: 380.0,
        snap_max_z_delta_uu: 96.0,
        agent_kind: NavAgentKind::Wheeled,
    };
    let mut wd = CompanionUnstuckWatchdog::new();
    let stuck_pos = [80.0, 0.0, 100.0];
    let ahead_waypoints = [
        [850.0, 0.0, 100.0], // off-mesh void + too far -> must be rejected
        [300.0, 0.0, 100.0], // valid walkable floor inside corridor
    ];

    // Prime anchor.
    assert_eq!(
        wd.update_with_nav_map(stuck_pos, [1.0, 0.0], true, &ahead_waypoints, &nav_map, 32.0, &cfg, 0.1),
        CompanionUnstuckAction::Clear
    );

    // Trigger LateralNudge #1 and #2 (opposite perpendicular directions along +/-Y).
    let n1 = loop_until_action(&mut wd, stuck_pos, [1.0, 0.0], &ahead_waypoints, &nav_map, &cfg);
    let n2 = loop_until_action(&mut wd, stuck_pos, [1.0, 0.0], &ahead_waypoints, &nav_map, &cfg);
    match (n1, n2) {
        (
            CompanionUnstuckAction::LateralNudge { velocity_xy: v1, attempt: 1 },
            CompanionUnstuckAction::LateralNudge { velocity_xy: v2, attempt: 2 },
        ) => {
            assert!(v1[0].abs() < 1e-6 && v2[0].abs() < 1e-6);
            assert!((v1[1] + v2[1]).abs() < 1e-6 && v1[1].abs() > 100.0);
        }
        other => panic!("expected two opposite lateral nudges, got {other:?}"),
    }
    assert_eq!(wd.stage(), CompanionStuckStage::LateralNudge);

    // Escalate to WaypointReplan #1 and #2.
    assert_eq!(
        loop_until_action(&mut wd, stuck_pos, [1.0, 0.0], &ahead_waypoints, &nav_map, &cfg),
        CompanionUnstuckAction::WaypointReplan { attempt: 1 }
    );
    assert_eq!(
        loop_until_action(&mut wd, stuck_pos, [1.0, 0.0], &ahead_waypoints, &nav_map, &cfg),
        CompanionUnstuckAction::WaypointReplan { attempt: 2 }
    );
    assert_eq!(wd.stage(), CompanionStuckStage::WaypointReplan);

    // Escalate to SafeSnapAhead onto index 1 ([300, 0, 100]), rejecting off-mesh index 0!
    let snap = loop_until_action(&mut wd, stuck_pos, [1.0, 0.0], &ahead_waypoints, &nav_map, &cfg);
    match snap {
        CompanionUnstuckAction::SafeSnapAhead {
            target_pos,
            waypoint_index,
            attempt: 1,
        } => {
            assert_eq!(waypoint_index, 1);
            assert!((target_pos[0] - 300.0).abs() < 1e-4);
            assert!((target_pos[2] - 100.0).abs() < 1e-4);
        }
        other => panic!("expected SafeSnapAhead to validated corridor, got {other:?}"),
    }
    assert_eq!(wd.stage(), CompanionStuckStage::SafeSnapAhead);

    // Reject sheer cliff drops exceeding Claptrap's Wheeled limit (64 uu) -> Exhausted, never void!
    let mut void_wd = CompanionUnstuckWatchdog::new();
    let cfg_snap_only = CompanionUnstuckConfig {
        max_nudges: 0,
        max_replans: 0,
        max_snaps: 1,
        ..cfg
    };
    let cliff_candidates = [[200.0, 0.0, 0.0]]; // 100 uu drop > 64 uu Wheeled cap
    void_wd.update_with_validator(stuck_pos, [1.0, 0.0], true, &cliff_candidates, &cfg_snap_only, 0.1, |c| Some(c));
    let mut res = CompanionUnstuckAction::Clear;
    for _ in 0..4 {
        res = void_wd.update_with_validator(stuck_pos, [1.0, 0.0], true, &cliff_candidates, &cfg_snap_only, 0.2, |c| Some(c));
        if res != CompanionUnstuckAction::Clear {
            break;
        }
    }
    assert_eq!(res, CompanionUnstuckAction::Exhausted);
    assert_eq!(void_wd.stage(), CompanionStuckStage::Exhausted);

    // Advancing past min_progress_uu resets escalation cleanly.
    let reset_act = wd.update_with_nav_map([360.0, 0.0, 100.0], [1.0, 0.0], true, &ahead_waypoints, &nav_map, 32.0, &cfg, 0.1);
    assert_eq!(reset_act, CompanionUnstuckAction::Clear);
    assert_eq!(wd.stage(), CompanionStuckStage::Monitoring);
    assert_eq!(wd.nudge_attempts(), 0);
    assert_eq!(wd.replan_attempts(), 0);
    assert_eq!(wd.snap_attempts(), 0);
}

fn loop_until_action(
    wd: &mut CompanionUnstuckWatchdog,
    pos: [f64; 3],
    dir: [f64; 2],
    ahead: &[[f64; 3]],
    nav_map: &NavMap,
    cfg: &CompanionUnstuckConfig,
) -> CompanionUnstuckAction {
    for _ in 0..6 {
        let a = wd.update_with_nav_map(pos, dir, true, ahead, nav_map, 32.0, cfg, 0.2);
        if a != CompanionUnstuckAction::Clear {
            return a;
        }
    }
    CompanionUnstuckAction::Clear
}

#[test]
fn all_wave21_systems_handle_nan_inf_and_zero_dt_safely() {
    // 1. BullymongProjectileCounterplay
    let mut boulders = BullymongProjectileCounterplay::new();
    assert_eq!(
        boulders.spawn_boulder(BoulderSpawnSpec {
            attacker_id: 1,
            material: BoulderMaterial::Ice,
            start_pos: [f64::NAN, 0.0, 0.0],
            initial_velocity: [0.0, 0.0, 0.0],
            gravity_uu_s2: 100.0,
            flight_time_sec: 1.0,
            hitbox_radius_uu: 30.0,
            hp: 1.0,
            impact_damage: 10.0,
            blast_radius_uu: 60.0,
        }),
        None
    );
    assert!(boulders.try_shoot_boulder([f64::NAN; 3], [1.0, 0.0, 0.0], 1000.0, 5.0).is_none());
    assert!(boulders.try_shoot_boulder([0.0; 3], [0.0, 0.0, 0.0], 1000.0, 5.0).is_none());
    assert!(boulders.step(0.0, Some([f64::INFINITY; 3]), Some(f64::NAN)).impacts.is_empty());
    assert!(boulders.step(-1.0, None, None).impacts.is_empty());
    assert!(boulders.step(f64::NAN, None, None).impacts.is_empty());

    // 2. SkagPackCoordinator
    let mut pack = SkagPackCoordinator::new()
        .with_global_lunge_stagger_sec(f64::NAN)
        .with_lunge_cooldown_sec(f64::INFINITY)
        .with_mouth_crit_mult(f32::NAN);
    pack.register_skag(1, SkagTier::Pup, f64::NAN);
    assert!(!pack.is_invulnerable(1));
    assert!(pack.slot_world_position(1, [f64::NAN, 0.0, 0.0], 0.0).is_none());
    pack.step(0.0);
    pack.step(-5.0);
    pack.step(f64::NAN);
    pack.step(f64::INFINITY);
    assert!(pack.mouth_crit_multiplier(1).is_finite());

    // 3. SquadCoverFlankPlanner & PeekFireController
    let mut planner = SquadCoverFlankPlanner::new();
    assert!(!planner.add_cover_point(CoverPoint {
        id: 1,
        position: [0.0, f64::INFINITY, 0.0],
        surface: CoverSurfaceKind::LowCrate,
        blocks_target_los: true,
        cover_height_uu: 50.0,
    }));
    let mut peek = PeekFireController::new(PeekFireConfig {
        hidden_sec: f64::NAN,
        peeking_sec: -1.0,
        firing_sec: f64::INFINITY,
        ducking_sec: 0.0,
    });
    assert_eq!(peek.step(0.0), PeekFirePhase::Hidden);
    assert_eq!(peek.step(-0.5), PeekFirePhase::Hidden);
    assert_eq!(peek.step(f64::NAN), PeekFirePhase::Hidden);
    assert_eq!(peek.step(f64::INFINITY), PeekFirePhase::Hidden);

    // 4. CompanionUnstuckWatchdog
    let mut wd = CompanionUnstuckWatchdog::new();
    let cfg = CompanionUnstuckConfig {
        stuck_threshold_sec: f64::NAN,
        min_progress_uu: f64::INFINITY,
        nudge_speed_uu_s: -10.0,
        ..CompanionUnstuckConfig::default()
    };
    let toxic_waypoints = [[f64::NAN, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0]];
    assert_eq!(
        wd.update_with_validator([f64::NAN; 3], [f64::INFINITY, f64::NAN], true, &toxic_waypoints, &cfg, f64::NAN, |c| Some(c)),
        CompanionUnstuckAction::Clear
    );
    assert_eq!(
        wd.update_with_validator([0.0; 3], [1.0, 0.0], true, &toxic_waypoints, &cfg, 0.0, |c| Some(c)),
        CompanionUnstuckAction::Clear
    );
    assert_eq!(
        wd.update_with_validator([0.0; 3], [1.0, 0.0], true, &toxic_waypoints, &cfg, -1.0, |c| Some(c)),
        CompanionUnstuckAction::Clear
    );
    assert!(wd.stuck_elapsed_sec().is_finite());
}
