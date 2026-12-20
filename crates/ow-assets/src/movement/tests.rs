//! Invented geometry only (AGENTS.md rule 9): boxes, wedges and triangles placed by hand.

use super::collide::{Brush, BrushError, CollisionWorld, SKIN, Shape};
use super::geom::V3;
use super::mover::{MoveInput, MovementParams, Mover, Physics, TickEvents};
use super::walk::{self, Segment};
use ow_core::units::Rotator;

const DT: f64 = 1.0 / 60.0;
const FLOOR_TOP: f64 = 0.0;
/// Where Maya's centre rests on a flat floor: half height and the trace skin above it.
const REST: f64 = FLOOR_TOP + 80.0 + SKIN;

fn cuboid(lo: V3, hi: V3, source: u32) -> Brush {
    let mut points = Vec::new();
    for i in 0..8 {
        points.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("a box")
}

fn floor() -> Brush {
    cuboid([-5000.0, -5000.0, FLOOR_TOP - 100.0], [5000.0, 5000.0, FLOOR_TOP], 0)
}

/// A wedge rising along +X from `x0` over `run` uu to `rise` uu, 2000 uu wide.
fn wedge(x0: f64, run: f64, rise: f64) -> Brush {
    let points = [
        [x0, -1000.0, FLOOR_TOP],
        [x0, 1000.0, FLOOR_TOP],
        [x0 + run, -1000.0, FLOOR_TOP],
        [x0 + run, 1000.0, FLOOR_TOP],
        [x0 + run, -1000.0, FLOOR_TOP + rise],
        [x0 + run, 1000.0, FLOOR_TOP + rise],
    ];
    Brush::from_hull(&points, &[], 1).expect("a wedge")
}

fn standing(world: &CollisionWorld, at: [f64; 2], yaw: i32) -> Mover {
    let mut m = Mover::spawn(MovementParams::maya(), [at[0], at[1], REST + 20.0], Rotator::new(0, yaw, 0));
    for _ in 0..120 {
        m.tick(world, &MoveInput::default(), DT);
    }
    assert_eq!(m.physics, Physics::Walking, "settled on the floor");
    m
}

fn hold(world: &CollisionWorld, m: &mut Mover, input: MoveInput, seconds: f64) {
    for _ in 0..super::geom::floor_index((seconds / DT).round(), 1_000_000) {
        m.tick(world, &input, DT);
    }
}

const FORWARD: MoveInput = MoveInput { forward: 1.0, strafe: 0.0, jump: false, yaw: 0, pitch: 0 };

fn close(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance
}

#[test]
fn a_flat_floor_holds_the_pawn_and_it_runs_at_ground_speed() {
    let world = CollisionWorld::new(vec![floor()]);
    let mut m = standing(&world, [0.0, 0.0], 0);
    assert!(close(m.location[2], REST, 1e-6), "rests at {}", m.location[2]);
    hold(&world, &mut m, FORWARD, 1.0);
    // AccelRate 2048 with friction 8 reaches 440 in about 0.2 s (section 4).
    assert!(close(m.velocity[0], 440.0, 1e-6), "speed {}", m.velocity[0]);
    assert!(m.location[0] > 380.0 && m.location[0] < 440.0, "x {}", m.location[0]);
    assert!(close(m.location[2], REST, 1e-6));
    assert_eq!(m.physics, Physics::Walking);
}

#[test]
fn releasing_the_input_brakes_to_a_stop() {
    let world = CollisionWorld::new(vec![floor()]);
    let mut m = standing(&world, [0.0, 0.0], 0);
    hold(&world, &mut m, FORWARD, 1.0);
    let x = m.location[0];
    hold(&world, &mut m, MoveInput::default(), 0.5);
    assert_eq!(m.velocity, [0.0; 3], "snapped to 0 below 10 uu/s");
    assert!(m.location[0] - x < 60.0, "braked within {} uu", m.location[0] - x);
}

#[test]
fn a_step_at_the_step_height_is_climbed_and_one_above_it_is_not() {
    for (height, climbs) in [(20.0, true), (35.0, true), (36.0, false), (60.0, false)] {
        let step = cuboid([200.0, -1000.0, FLOOR_TOP], [1000.0, 1000.0, FLOOR_TOP + height], 1);
        let world = CollisionWorld::new(vec![floor(), step]);
        let mut m = standing(&world, [0.0, 0.0], 0);
        hold(&world, &mut m, FORWARD, 1.5);
        if climbs {
            assert!(m.location[0] > 300.0, "{height}: x {}", m.location[0]);
            assert!(close(m.location[2], REST + height, 1e-6), "{height}: z {}", m.location[2]);
        } else {
            assert!(m.location[0] < 200.0 - 42.0 + 1e-6, "{height}: x {}", m.location[0]);
            assert!(close(m.location[2], REST, 1e-6), "{height}: z {}", m.location[2]);
        }
        assert_eq!(m.physics, Physics::Walking);
    }
}

#[test]
fn a_ramp_at_or_below_the_walkable_angle_is_walked_and_a_steeper_one_is_not() {
    // WalkableFloorZ 0.7: the steepest walkable slope is about 45.6 degrees. Rises over a run of 400.
    for (rise, walkable) in [(300.0, true), (400.0, true), (420.0, false), (600.0, false)] {
        let nz = 400.0 / ow_core::num::sqrt_f64(400.0 * 400.0 + rise * rise);
        assert_eq!(nz >= 0.7, walkable, "fixture {rise}");
        let world = CollisionWorld::new(vec![floor(), wedge(200.0, 400.0, rise)]);
        let mut m = standing(&world, [0.0, 0.0], 0);
        hold(&world, &mut m, FORWARD, 1.0);
        if walkable {
            assert!(m.location[2] > REST + 100.0, "{rise}: climbed to {}", m.location[2]);
            assert!(m.location[0] > 300.0, "{rise}: x {}", m.location[0]);
        } else {
            assert!(m.location[2] < REST + 35.0 + 1e-6, "{rise}: z {}", m.location[2]);
            assert!(m.location[0] < 200.0, "{rise}: x {}", m.location[0]);
        }
    }
}

#[test]
fn a_wall_is_slid_along() {
    // A wall along X at y = 150; walking at 45 degrees into it keeps the X part of the move.
    let wall = cuboid([-1000.0, 150.0, FLOOR_TOP], [3000.0, 300.0, FLOOR_TOP + 300.0], 1);
    let world = CollisionWorld::new(vec![floor(), wall]);
    let mut m = standing(&world, [0.0, 0.0], 8192);
    hold(&world, &mut m, FORWARD, 2.0);
    assert!(close(m.location[1], 150.0 - 42.0 - SKIN, 0.01), "y {}", m.location[1]);
    assert!(m.location[0] > 400.0, "slid along x to {}", m.location[0]);
    assert!(close(m.location[2], REST, 1e-6));
}

#[test]
fn a_corner_stops_the_pawn_without_jitter() {
    let wall_y = cuboid([-1000.0, 150.0, FLOOR_TOP], [300.0, 300.0, FLOOR_TOP + 300.0], 1);
    let wall_x = cuboid([150.0, -1000.0, FLOOR_TOP], [300.0, 300.0, FLOOR_TOP + 300.0], 2);
    let world = CollisionWorld::new(vec![floor(), wall_y, wall_x]);
    let mut m = standing(&world, [0.0, 0.0], 8192);
    hold(&world, &mut m, FORWARD, 2.0);
    let a = m.location;
    hold(&world, &mut m, FORWARD, 0.5);
    assert_eq!(a, m.location, "held still in the corner");
    assert!(close(a[0], 150.0 - 42.0 - SKIN, 0.01) && close(a[1], 150.0 - 42.0 - SKIN, 0.01), "{a:?}");
}

#[test]
fn a_fall_lands_and_a_jump_follows_the_recorded_arc() {
    let world = CollisionWorld::new(vec![floor()]);
    let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, REST + 1000.0], Rotator::default());
    let mut landed = None;
    for _ in 0..600 {
        if let Some(v) = m.tick(&world, &MoveInput::default(), DT).landed {
            landed = Some(v);
            break;
        }
    }
    let v = landed.expect("landed");
    // 1000 uu of fall: 1000 uu/s without the drag, about 811 with it.
    assert!(v < -800.0 && v > -820.0, "landing speed {v}");
    assert!(close(m.location[2], REST, 1e-6));

    // A standing jump: JumpZ 630, gravity -500, falling drag 0.3 per second (sections 7 and 13). Without the drag
    // the apex would be 396.9 uu and the flight 2.52 s; with it about 318 and 2.27 s (the record's host note).
    let mut apex = m.location[2];
    let mut air = 0.0;
    let mut events = m.tick(&world, &MoveInput { jump: true, ..MoveInput::default() }, DT);
    assert!(events.left_ground);
    air += DT;
    while events.landed.is_none() {
        events = m.tick(&world, &MoveInput::default(), DT);
        apex = apex.max(m.location[2]);
        air += DT;
        assert!(air < 5.0, "never landed");
    }
    let rise = apex - REST;
    assert!(rise > 310.0 && rise < 325.0, "rise {rise}");
    assert!(air > 2.2 && air < 2.35, "air {air}");
    assert_eq!(m.physics, Physics::Walking);
}

#[test]
fn walking_off_a_ledge_falls_and_lands_below() {
    let high = cuboid([-1000.0, -1000.0, 0.0], [100.0, 1000.0, 300.0], 0);
    let low = cuboid([-1000.0, -1000.0, -100.0], [3000.0, 1000.0, 0.0], 1);
    let world = CollisionWorld::new(vec![high, low]);
    let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 300.0 + 80.0 + SKIN + 5.0], Rotator::default());
    hold(&world, &mut m, MoveInput::default(), 1.0);
    assert!(close(m.location[2], 380.0 + SKIN, 1e-6));
    hold(&world, &mut m, FORWARD, 2.5);
    assert_eq!(m.physics, Physics::Walking);
    assert!(close(m.location[2], REST, 1e-6), "z {}", m.location[2]);
    assert!(m.location[0] > 200.0);
}

#[test]
fn triangles_hold_the_pawn_too() {
    let a = Brush::from_triangle([-2000.0, -2000.0, 0.0], [2000.0, -2000.0, 0.0], [2000.0, 2000.0, 0.0], 0).unwrap();
    let b = Brush::from_triangle([-2000.0, -2000.0, 0.0], [2000.0, 2000.0, 0.0], [-2000.0, 2000.0, 0.0], 1).unwrap();
    let world = CollisionWorld::new(vec![a, b]);
    let mut m = standing(&world, [-300.0, 200.0], 0);
    assert!(close(m.location[2], REST, 1e-6));
    // Across the shared diagonal.
    hold(&world, &mut m, FORWARD, 1.5);
    assert!(m.location[0] > 250.0);
    assert!(close(m.location[2], REST, 1e-6));
    assert!(Brush::from_triangle([0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], 0).is_err());
}

#[test]
fn the_cylinder_rests_on_its_rim_on_a_slope_and_a_capsule_lower() {
    // A slope of normal Z 0.8 (Sanctuary's stair hulls: 0.802). Under the centre, a cylinder's feet stand r tan(a)
    // = 31.5 uu above the surface (the live observation: 35-42 uu), a capsule's r (1 / cos(a) - 1) = 10.5 uu.
    let slope = wedge(-2000.0, 4000.0, 3000.0);
    for (shape, expected) in [
        (Shape::Cylinder { radius: 42.0, half_height: 80.0 }, 31.5),
        (Shape::Capsule { radius: 42.0, half_height: 80.0 }, 10.5),
    ] {
        let world = CollisionWorld::new(vec![slope.clone()]);
        let surface = FLOOR_TOP + 0.75 * 2000.0;
        let start = [0.0, 0.0, surface + 300.0];
        let hit = world.trace(&shape, start, [0.0, 0.0, surface - 300.0]);
        assert!(hit.blocked());
        assert!(close(hit.normal[2], 0.8, 1e-9));
        let feet = hit.end[2] - 80.0 - surface;
        assert!(close(feet, expected + SKIN / 0.8, 1e-6), "{shape:?}: feet {feet}");
    }
}

#[test]
fn a_hull_from_its_triangles_has_the_planes_of_a_search() {
    let points = [
        [0.0, 0.0, 0.0],
        [100.0, 0.0, 0.0],
        [0.0, 100.0, 0.0],
        [0.0, 0.0, 100.0],
    ];
    let searched = Brush::from_hull(&points, &[], 0).unwrap();
    let given = Brush::from_hull(&points, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]], 0).unwrap();
    assert_eq!(searched.planes.len(), given.planes.len());
    for p in &searched.planes {
        assert!(given.planes.iter().any(|q| close(q.d, p.d, 1e-9) && (0..3).all(|i| close(q.n[i], p.n[i], 1e-9))));
    }
    // Four faces and the three bevels the faces do not already give (+X, +Y, +Z).
    assert_eq!(searched.planes.len(), 7);
    let flat = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
    assert!(Brush::from_hull(&flat, &[], 0).is_err());
}

#[test]
fn the_same_inputs_give_the_same_path() {
    let world = CollisionWorld::new(vec![
        floor(),
        wedge(400.0, 400.0, 300.0),
        cuboid([-600.0, 150.0, FLOOR_TOP], [300.0, 300.0, FLOOR_TOP + 300.0], 2),
        cuboid([-300.0, -400.0, FLOOR_TOP], [-200.0, -300.0, FLOOR_TOP + 30.0], 3),
    ]);
    let script = [
        Segment::new("settle", 0.5, 0.0, 0.0, false, 0),
        Segment::new("forward", 2.0, 1.0, 0.0, false, 0),
        Segment::new("jump", 2.5, 1.0, 0.3, true, 120),
        Segment::new("back", 3.0, -1.0, 1.0, false, -200),
    ];
    let run = || {
        let mut m = Mover::spawn(MovementParams::maya(), [-500.0, -350.0, 200.0], Rotator::new(0, 3000, 0));
        walk::run(&world, &mut m, &script, DT, 1)
    };
    let (a, b) = (run(), run());
    assert_eq!(a, b);
    let bits = |r: &walk::WalkReport| -> Vec<u64> {
        r.samples.iter().flat_map(|s| s.location.iter().map(|v| v.to_bits())).collect()
    };
    assert_eq!(bits(&a), bits(&b));
    assert!(a.first_landing.is_some());
}

#[test]
fn the_walk_checks_catch_a_fall_and_a_stall() {
    // Nothing to land on: fell through.
    let empty = CollisionWorld::new(Vec::new());
    let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 0.0], Rotator::default());
    let r = walk::run(&empty, &mut m, &[Segment::new("drop", 6.0, 0.0, 0.0, false, 0)], DT, 60);
    assert!(r.fell_through && !r.passed());
    // A wall right ahead: a stall at a wall, named, not a fault; the run as a whole is stuck (it travels too little).
    let wall = cuboid([60.0, -1000.0, FLOOR_TOP], [200.0, 1000.0, FLOOR_TOP + 300.0], 7);
    let world = CollisionWorld::new(vec![floor(), wall]);
    let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, REST + 10.0], Rotator::default());
    let script = [Segment::new("settle", 0.5, 0.0, 0.0, false, 0), Segment::new("into the wall", 1.0, 1.0, 0.0, false, 0)];
    let r = walk::run(&world, &mut m, &script, DT, 60);
    let s = &r.segments[1];
    assert!(s.stalled && !s.stuck, "{s:?}");
    assert_eq!(s.blocker.map(|b| (b.brush, b.normal)), Some((1, [-1.0, 0.0, 0.0])));
    assert!(r.stuck && !r.fell_through && !r.passed());
    // A pawn that cannot move (AccelRate 0) on open ground stalls with nothing in the way: stuck.
    let world = CollisionWorld::new(vec![floor()]);
    let mut params = MovementParams::maya();
    params.accel_rate = 0.0;
    let mut m = Mover::spawn(params, [0.0, 0.0, REST + 10.0], Rotator::default());
    let r = walk::run(&world, &mut m, &script, DT, 60);
    assert!(r.segments[1].stuck && r.segments[1].blocker.is_none());
    // Open ground, enough travel: passes.
    let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, REST + 10.0], Rotator::default());
    let open = [Segment::new("settle", 0.5, 0.0, 0.0, false, 0), Segment::new("run", 3.0, 1.0, 0.0, false, 0)];
    assert!(walk::run(&world, &mut m, &open, DT, 60).passed());
}

#[test]
fn a_pawn_spawned_in_the_floor_is_lifted_out() {
    let world = CollisionWorld::new(vec![floor()]);
    let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 70.0], Rotator::default());
    assert_eq!(m.lift_out_of_solid(&world), Some(11.0));
    assert!(close(m.location[2], 81.0, 1e-9));
    hold(&world, &mut m, MoveInput::default(), 0.5);
    assert_eq!(m.physics, Physics::Walking);
    // Free already: not moved.
    assert_eq!(m.lift_out_of_solid(&world), Some(0.0));
    // Buried deeper than the search: left alone.
    let mut deep = Mover::spawn(MovementParams::maya(), [0.0, 0.0, -400.0], Rotator::default());
    let deep_world = CollisionWorld::new(vec![cuboid([-500.0, -500.0, -1000.0], [500.0, 500.0, 0.0], 0)]);
    assert_eq!(deep.lift_out_of_solid(&deep_world), None);
    assert_eq!(deep.location[2], -400.0);
}

/// Review r1 of PR #349, finding 1: a start under half the skin from a plane, with a short move into it.
#[test]
fn a_short_move_from_within_the_skin_is_blocked_not_passed_inside() {
    let world = CollisionWorld::new(vec![floor()]);
    let shape = MovementParams::maya().shape;
    let start = [0.0, 0.0, FLOOR_TOP + 80.01];
    let hit = world.trace(&shape, start, [0.0, 0.0, FLOOR_TOP + 79.995]);
    assert!(hit.blocked() && hit.fraction == 0.0, "{hit:?}");
    assert_eq!(hit.end, start);
    assert!(!world.trace(&shape, hit.end, hit.end).start_solid, "ended inside the floor");
    // The next horizontal move is free.
    let next = world.trace(&shape, hit.end, add3(hit.end, [100.0, 0.0, 0.0]));
    assert!(!next.blocked() && !next.start_solid, "{next:?}");
}

/// The same case against a thin wall: tiny steps toward it never take the pawn into it, so it can never pass.
#[test]
fn a_thin_wall_is_never_passed() {
    let wall = cuboid([100.0, -1000.0, FLOOR_TOP], [101.0, 1000.0, FLOOR_TOP + 300.0], 1);
    let world = CollisionWorld::new(vec![floor(), wall]);
    let shape = MovementParams::maya().shape;
    let mut at = [100.0 - 42.0 - 0.01, 0.0, REST];
    for _ in 0..100 {
        let hit = world.trace(&shape, at, add3(at, [0.004, 0.0, 0.0]));
        assert!(!hit.start_solid, "inside the wall at {at:?}");
        at = hit.end;
    }
    assert!(at[0] <= 100.0 - 42.0, "x {}", at[0]);
    let through = world.trace(&shape, at, add3(at, [300.0, 0.0, 0.0]));
    assert!(through.blocked() && through.end[0] <= 100.0 - 42.0, "{through:?}");
    // And a mover walking into it at full speed stays on its side.
    let mut m = standing(&world, [0.0, 0.0], 0);
    hold(&world, &mut m, FORWARD, 2.0);
    assert!(m.location[0] < 100.0 - 42.0 + 1e-9, "x {}", m.location[0]);
}

fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Finding 2: huge coordinates are refused by the constructors, and a hand-made brush beyond the bound does not
/// break the grid.
#[test]
fn brushes_beyond_the_world_bound_are_refused_and_do_not_break_the_grid() {
    let far = 1e22;
    let points = [[far, 0.0, 0.0], [far + 1e6, 0.0, 0.0], [far, 1e6, 0.0], [far, 0.0, 1e6]];
    assert_eq!(Brush::from_hull(&points, &[], 0), Err(BrushError::OutOfBounds));
    assert_eq!(
        Brush::from_triangle([-far, 0.0, 0.0], [far, 0.0, 0.0], [0.0, far, 0.0], 0),
        Err(BrushError::OutOfBounds)
    );
    let wild = Brush { planes: Vec::new(), lo: [-far; 3], hi: [far; 3], source: 9 };
    let world = CollisionWorld::new(vec![wild, floor()]);
    assert_eq!(world.brushes().len(), 2);
    let m = standing(&world, [0.0, 0.0], 0);
    assert!(close(m.location[2], REST, 1e-6));
    // The checked index helper.
    use super::geom::floor_index;
    assert_eq!(floor_index(f64::NAN, 10), 0);
    assert_eq!(floor_index(-3.0, 10), 0);
    assert_eq!(floor_index(3.7, 10), 3);
    assert_eq!(floor_index(1e30, 10), 10);
    assert_eq!(floor_index(f64::INFINITY, usize::MAX), i32::MAX as usize);
}

/// Finding 4: a step whose down trace finds no floor is no step.
#[test]
fn a_step_up_without_a_floor_beyond_is_refused() {
    // A floor ending at x 150, a 30 uu curb at its edge, nothing beyond.
    let ledge = cuboid([-1000.0, -1000.0, FLOOR_TOP - 100.0], [150.0, 1000.0, FLOOR_TOP], 0);
    let curb = cuboid([100.0, -1000.0, FLOOR_TOP], [110.0, 1000.0, FLOOR_TOP + 30.0], 1);
    let world = CollisionWorld::new(vec![ledge, curb]);
    let mut m = standing(&world, [100.0 - 42.0 - SKIN - 0.5, 0.0], 0);
    let before = m.location;
    let mut events = TickEvents::default();
    assert_eq!(m.step_up(&world, [300.0, 0.0, 0.0], &mut events), None);
    assert_eq!(m.location, before);
    // A short step onto the curb itself lands on it.
    let mut events = TickEvents::default();
    let climb = m.step_up(&world, [5.0, 0.0, 0.0], &mut events).expect("onto the curb");
    assert!(close(climb, 30.0, 1e-6), "climb {climb}");
}

/// Finding 7: the air start kick is worked out once per tick, from the frame's dt.
#[test]
fn the_air_start_kick_uses_the_frame() {
    let world = CollisionWorld::new(Vec::new());
    let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 10_000.0], Rotator::default());
    m.tick(&world, &FORWARD, 0.1);
    // Limit 2048 x 0.11 + (10 - 0) / 0.1 = 325.28 uu/s squared, over two 0.05 s sub-steps with the 0.3 drag:
    // v1 = 325.28 x 0.05, v2 = v1 x 0.985 + 325.28 x 0.05.
    let a = 2048.0 * 0.11 + 10.0 / 0.1;
    let v1 = a * 0.05;
    let v2 = v1 * (1.0 - 0.3 * 0.05) + a * 0.05;
    assert!(close(m.velocity[0], v2, 1e-9), "vx {} expected {v2}", m.velocity[0]);
}

#[test]
fn disabling_a_collision_source_lets_traces_and_mover_pass_through_and_reenabling_restores_it() {
    let door = cuboid([160.0, -100.0, FLOOR_TOP], [180.0, 100.0, FLOOR_TOP + 220.0], 42);
    let world = CollisionWorld::new(vec![floor(), door]);
    assert!(world.is_source_enabled(42));
    assert_eq!(world.disabled_source_count(), 0);

    let shape = Shape::Cylinder { radius: 42.0, half_height: 80.0 };
    let blocked = world.trace(&shape, [0.0, 0.0, REST], [300.0, 0.0, REST]);
    assert!(blocked.blocked(), "closed door blocks trace");

    // Disable the door source: trace and mover pass cleanly through while the floor stays solid.
    world.set_source_enabled(42, false);
    assert!(!world.is_source_enabled(42));
    assert_eq!(world.disabled_source_count(), 1);
    let open = world.trace(&shape, [0.0, 0.0, REST], [300.0, 0.0, REST]);
    assert!(!open.blocked(), "open door lets trace pass");

    let mut m = standing(&world, [0.0, 0.0], 0);
    hold(&world, &mut m, FORWARD, 1.0);
    assert!(m.location[0] > 300.0, "mover walked past disabled door to x={}", m.location[0]);
    assert!(close(m.location[2], REST, 1e-6), "floor still supports mover");

    // Re-enable the door source: trace is bit-identical to the initial blocked trace.
    world.set_source_enabled(42, true);
    assert!(world.is_source_enabled(42));
    assert_eq!(world.disabled_source_count(), 0);
    let reblocked = world.trace(&shape, [0.0, 0.0, REST], [300.0, 0.0, REST]);
    assert_eq!(reblocked, blocked);
}

#[test]
fn landed_excluded_levels_matches_sanctuary_case_insensitively() {
    use super::sanctuary::{SANCTUARY_LANDED_EXCLUDED_LEVELS, landed_excluded_levels};
    assert_eq!(SANCTUARY_LANDED_EXCLUDED_LEVELS, ["Sanctuary_Outer"]);
    assert_eq!(landed_excluded_levels("Sanctuary_P"), vec!["Sanctuary_Outer"]);
    assert_eq!(landed_excluded_levels("sanctuary_p"), vec!["Sanctuary_Outer"]);
    assert_eq!(landed_excluded_levels("Sanctuary"), vec!["Sanctuary_Outer"]);
    assert!(landed_excluded_levels("Glacial_P").is_empty());
}

#[test]
fn full_play_collision_covers_excluded_levels_per_poly_fallback_bsp_and_terrain() {
    use super::level::{self, CollisionOptions};
    use crate::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
    use crate::scene::{
        ActorPose, ComponentPose, ExportKey, HiddenFlags, Holder, LevelModels, MeshStatus, Placement, Pose, Scene,
        SceneAssets, SceneLevel, SceneMesh, TerrainActor,
    };
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder, ints, words};

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    fn i32s(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    fn u32s(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    fn bulk(stride: u32, rows: &[Vec<u8>]) -> Vec<u8> {
        let mut out = u32s(&[stride, rows.len() as u32]);
        for r in rows {
            out.extend_from_slice(r);
        }
        out
    }

    // Minimal Core.upk and Engine.upk declaring Actor + PrimitiveComponent collision flags.
    let core_bytes = {
        let mut d = Declarations::new(&["Float", "Int"]);
        let object = d.cls("Object", 0);
        d.default_object(object, "Object");
        let vector = d.struct_in(object, "Vector", 0, None);
        for f in ["Z", "Y", "X"] {
            d.prop("Float", vector, f, 0);
        }
        let rotator = d.struct_in(object, "Rotator", 0, None);
        for f in ["Roll", "Yaw", "Pitch"] {
            d.prop("Int", rotator, f, 0);
        }
        let component = d.cls("Component", object);
        d.default_object(component, "Component");
        d.build()
    };
    let engine_bytes = {
        let mut d = Declarations::new(&["Bool", "Float", "Struct"]);
        let core = d.p.add_import("Core", "Package", 0, "Core");
        let object = d.p.add_import("Core", "Class", core, "Object");
        let component = d.p.add_import("Core", "Class", core, "Component");
        let vector = d.p.add_import("Core", "ScriptStruct", object, "Vector");
        let rotator = d.p.add_import("Core", "ScriptStruct", object, "Rotator");

        let actor = d.cls("Actor", object);
        d.prop("Bool", actor, "bCollideActors", 0);
        d.prop("Bool", actor, "bBlockActors", 0);
        d.prop("Struct", actor, "Location", vector);
        d.prop("Struct", actor, "Rotation", rotator);
        d.prop("Float", actor, "DrawScale", 0);
        d.prop("Struct", actor, "DrawScale3D", vector);
        let mut actor_cdo = ints(&[0]);
        actor_cdo.extend(d.p.bool_tag("bCollideActors", true));
        actor_cdo.extend(d.p.bool_tag("bBlockActors", true));
        actor_cdo.extend(d.p.float_tag("DrawScale", 1.0));
        actor_cdo.extend(d.p.struct_tag("DrawScale3D", "Vector", &f32s(&[1.0, 1.0, 1.0])));
        actor_cdo.extend_from_slice(&d.none);
        d.p.add_export(actor, "Default__Actor", actor_cdo);

        let actor_comp = d.cls("ActorComponent", component);
        d.default_object(actor_comp, "ActorComponent");
        let prim = d.cls("PrimitiveComponent", actor_comp);
        for flag in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
            d.prop("Bool", prim, flag, 0);
        }
        let mut prim_cdo = ints(&[0]);
        for flag in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
            prim_cdo.extend(d.p.bool_tag(flag, true));
        }
        prim_cdo.extend_from_slice(&d.none);
        d.p.add_export(prim, "Default__PrimitiveComponent", prim_cdo);

        let smc = d.cls("StaticMeshComponent", prim);
        d.default_object(smc, "StaticMeshComponent");
        for (name, sup) in [
            ("StaticMeshActor", actor),
            ("InterpActor", actor),
            ("World", object),
            ("Level", object),
            ("Model", object),
            ("Terrain", actor),
            ("RB_BodySetup", object),
        ] {
            let cls = d.cls(name, sup);
            d.default_object(cls, name);
        }
        d.build()
    };

    // Synthetic persistent level FloorTest_P.upk with:
    // - StaticMeshActor_NoBody + StaticMeshComponent_NoBody (blocking, NoBody mesh)
    // - StaticMeshActor_EmptyHull + StaticMeshComponent_EmptyHull (blocking, empty RB_BodySetup)
    // - InterpActor_Sky + StaticMeshComponent_Sky (owner bCollideActors=false)
    // - Engine.Model (1 solid BSP floor quad at x=3000..3400, y=0..400, z=200)
    // - Engine.Terrain (2x2 flat patches at location=(4000,0,300), scale=(256,256,1))
    let (main_pkg_bytes, comp_nobody, comp_empty, comp_sky, empty_body_export, terrain_export) = {
        let mut p = PackageBuilder::new_empty();
        p.names(["None"]);
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let cls_world = p.add_import("Core", "Class", engine, "World");
        let cls_level = p.add_import("Core", "Class", engine, "Level");
        let cls_sma = p.add_import("Core", "Class", engine, "StaticMeshActor");
        let cls_interp = p.add_import("Core", "Class", engine, "InterpActor");
        let cls_smc = p.add_import("Core", "Class", engine, "StaticMeshComponent");
        let cls_body = p.add_import("Core", "Class", engine, "RB_BodySetup");
        let cls_model = p.add_import("Core", "Class", engine, "Model");
        let cls_terrain = p.add_import("Core", "Class", engine, "Terrain");

        let world = p.add_export(cls_world, "TheWorld", vec![0u8; 4]);
        let mut lvl_exp = Export::new(cls_level, "PersistentLevel", vec![0u8; 4]);
        lvl_exp.outer = world;
        let level = p.add_export_with(lvl_exp);

        let make_actor = |p: &mut PackageBuilder, cls: i32, name: &str, collide: bool| -> i32 {
            let mut body = vec![0u8; 26];
            body.extend(p.bool_tag("bCollideActors", collide));
            body.extend(p.bool_tag("bBlockActors", collide));
            body.extend(p.none());
            let mut exp = Export::new(cls, name, body);
            exp.outer = level;
            p.add_export_with(exp)
        };
        let make_comp = |p: &mut PackageBuilder, outer: i32, name: &str| -> i32 {
            let mut body = vec![0u8; 8];
            body.extend(p.bool_tag("CollideActors", true));
            body.extend(p.bool_tag("BlockActors", true));
            body.extend(p.bool_tag("BlockNonZeroExtent", true));
            body.extend(p.none());
            let mut exp = Export::new(cls_smc, name, body);
            exp.outer = outer;
            p.add_export_with(exp)
        };

        let a_nb = make_actor(&mut p, cls_sma, "StaticMeshActor_NoBody", true);
        let c_nb = make_comp(&mut p, a_nb, "StaticMeshComponent_NoBody");
        let a_eh = make_actor(&mut p, cls_sma, "StaticMeshActor_EmptyHull", true);
        let c_eh = make_comp(&mut p, a_eh, "StaticMeshComponent_EmptyHull");
        let a_sky = make_actor(&mut p, cls_interp, "InterpActor_Sky", false);
        let c_sky = make_comp(&mut p, a_sky, "StaticMeshComponent_Sky");

        // Empty RB_BodySetup (no AggGeom tag -> empty hulls).
        let mut empty_body = vec![0u8; 4];
        empty_body.extend(p.none());
        let body_exp = p.add_export(cls_body, "RB_BodySetup_Empty", empty_body);

        // Persistent-level root Engine.Model with 1 solid floor quad at z=200, x=3000..3400, y=0..400.
        let model_exp = p.add_export(cls_model, "Model_0", Vec::new());
        p.set_outer(model_exp, level);
        let plane = [0.0f32, 0.0, 1.0, 200.0];
        let mut m_payload = words(&[0]);
        m_payload.extend(p.none());
        m_payload.extend(vec![0u8; 28]); // root prefix
        m_payload.extend(bulk(
            12,
            &[
                f32s(&[0.0, 0.0, 1.0]),
                f32s(&[1.0, 0.0, 0.0]),
                f32s(&[0.0, -1.0, 0.0]),
            ],
        ));
        m_payload.extend(bulk(
            12,
            &[
                f32s(&[3000.0, 0.0, 200.0]),
                f32s(&[3400.0, 0.0, 200.0]),
                f32s(&[3400.0, 400.0, 200.0]),
                f32s(&[3000.0, 400.0, 200.0]),
            ],
        ));
        let mut node = f32s(&plane);
        node.extend(i32s(&[0, 0, 0, 0, 0, -1, -1, -1, -1, (4u32 << 16) as i32, -1, -1]));
        m_payload.extend(bulk(64, &[node]));
        m_payload.extend(i32s(&[model_exp]));
        let mut surf = i32s(&[0, 0, 1, 0, 1, 2, 0, 0]);
        surf.extend(f32s(&plane));
        surf.extend(i32s(&[0, 0, 0]));
        m_payload.extend(u32s(&[1]));
        m_payload.extend(surf);
        let vert_rows: Vec<Vec<u8>> = (0..4)
            .map(|i| {
                let mut v = i32s(&[i, -1]);
                v.extend(f32s(&[0.0, 0.0, 0.0, 0.0]));
                v
            })
            .collect();
        m_payload.extend(bulk(24, &vert_rows));
        p.set_payload(model_exp, m_payload);

        // Flat 2x2 Engine.Terrain at (4000, 0, 300), scale (256, 256, 1) -> x=4000..4512, y=0..512, z=300.
        let mut t_payload = vec![0u8; 26];
        t_payload.extend(p.int_tag("NumPatchesX", 2));
        t_payload.extend(p.int_tag("NumPatchesY", 2));
        t_payload.extend(p.struct_tag("Location", "Vector", &f32s(&[4000.0, 0.0, 300.0])));
        t_payload.extend(p.struct_tag("Rotation", "Rotator", &i32s(&[0, 0, 0])));
        t_payload.extend(p.float_tag("DrawScale", 1.0));
        t_payload.extend(p.struct_tag("DrawScale3D", "Vector", &f32s(&[256.0, 256.0, 1.0])));
        t_payload.extend(p.none());
        let heights = [32768u16; 9];
        t_payload.extend((heights.len() as u32).to_le_bytes());
        for h in heights {
            t_payload.extend(h.to_le_bytes());
        }
        let info = [0u8; 9];
        t_payload.extend((info.len() as u32).to_le_bytes());
        t_payload.extend(info);
        let mut t_exp = Export::new(cls_terrain, "Terrain_0", t_payload);
        t_exp.outer = level;
        let terrain_exp = p.add_export_with(t_exp);

        (p.build(), c_nb, c_eh, c_sky, body_exp, terrain_exp)
    };

    // Synthetic excluded sublevel FloorTest_Outer.upk with one blocking placement at x=5000..5400, z=400.
    let (outer_pkg_bytes, comp_outer) = {
        let mut p = PackageBuilder::new_empty();
        p.names(["None"]);
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let cls_world = p.add_import("Core", "Class", engine, "World");
        let cls_level = p.add_import("Core", "Class", engine, "Level");
        let cls_interp = p.add_import("Core", "Class", engine, "InterpActor");
        let cls_smc = p.add_import("Core", "Class", engine, "StaticMeshComponent");

        let world = p.add_export(cls_world, "TheWorld", vec![0u8; 4]);
        let mut lvl_exp = Export::new(cls_level, "PersistentLevel", vec![0u8; 4]);
        lvl_exp.outer = world;
        let level = p.add_export_with(lvl_exp);

        let mut actor_body = vec![0u8; 26];
        actor_body.extend(p.bool_tag("bCollideActors", true));
        actor_body.extend(p.bool_tag("bBlockActors", true));
        actor_body.extend(p.none());
        let mut a_exp = Export::new(cls_interp, "InterpActor_Outer", actor_body);
        a_exp.outer = level;
        let actor = p.add_export_with(a_exp);

        let mut comp_body = vec![0u8; 8];
        comp_body.extend(p.bool_tag("CollideActors", true));
        comp_body.extend(p.bool_tag("BlockActors", true));
        comp_body.extend(p.bool_tag("BlockNonZeroExtent", true));
        comp_body.extend(p.none());
        let mut c_exp = Export::new(cls_smc, "StaticMeshComponent_Outer", comp_body);
        c_exp.outer = actor;
        let comp = p.add_export_with(c_exp);
        (p.build(), comp)
    };

    let scratch = std::env::temp_dir().join(format!(
        "ow-assets-f1-full-play-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    let files: [(&str, &[u8]); 4] = [
        ("Core.upk", &core_bytes),
        ("Engine.upk", &engine_bytes),
        ("FloorTest_P.upk", &main_pkg_bytes),
        ("FloorTest_Outer.upk", &outer_pkg_bytes),
    ];
    let mut defs = DefStore::from_synthetic(
        &scratch,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("synthetic DefStore");
    let main_pkg_id = defs
        .code_mut()
        .1
        .load(&PackageName::parse("FloorTest_P").unwrap())
        .expect("load FloorTest_P");
    let outer_pkg_id = defs
        .code_mut()
        .1
        .load(&PackageName::parse("FloorTest_Outer").unwrap())
        .expect("load FloorTest_Outer");

    // Build a 400x400 flat quad mesh asset (2 triangles on Z=0).
    let make_floor_mesh = |body_setup: i32| -> SceneMesh {
        let mut lod = MeshLod::default();
        for pos in [
            [0.0, 0.0, 0.0],
            [400.0, 0.0, 0.0],
            [400.0, 400.0, 0.0],
            [0.0, 400.0, 0.0],
        ] {
            let mut v = MeshVertex::default();
            v.position = pos;
            v.normal = [0.0, 0.0, 1.0];
            lod.vertices.push(v);
        }
        lod.indices = vec![0, 1, 2, 0, 2, 3];
        let mut sec = MeshSection::default();
        sec.face_count = 2;
        sec.max_vertex = 3;
        lod.sections.push(sec);
        let mut asset = MeshAsset::default();
        asset.body_setup = body_setup;
        asset.lods.push(lod);
        SceneMesh {
            holder: Some(Holder {
                package: main_pkg_id,
                file: "FloorTest_P".into(),
                export: 1,
            }),
            status: MeshStatus::Decoded(asset),
            section_materials: vec![None],
        }
    };

    let attached_at = |loc: [f32; 3]| Pose::Attached {
        actor: ActorPose {
            location: loc,
            rotation: Rotator::default(),
            draw_scale: 1.0,
            draw_scale3d: [1.0; 3],
        },
        component: ComponentPose {
            translation: [0.0; 3],
            rotation: Rotator::default(),
            scale: 1.0,
            scale3d: [1.0; 3],
        },
    };

    let mut scene = Scene::empty("FloorTest_P", SceneAssets::new(scratch.clone()));
    scene.levels.push(SceneLevel {
        name: "FloorTest_P".into(),
        package: main_pkg_id,
    });
    scene.levels.push(SceneLevel {
        name: "FloorTest_Outer".into(),
        package: outer_pkg_id,
    });
    scene.meshes.insert("Meshes.NoBodyFloor".into(), make_floor_mesh(0));
    scene
        .meshes
        .insert("Meshes.EmptyHullFloor".into(), make_floor_mesh(empty_body_export));

    let k_nobody = ExportKey { level: 0, export: comp_nobody };
    let k_empty = ExportKey { level: 0, export: comp_empty };
    let k_sky = ExportKey { level: 0, export: comp_sky };
    let k_outer = ExportKey { level: 1, export: comp_outer };

    scene.placements.insert(
        k_nobody,
        Placement {
            path: "TheWorld.PersistentLevel.StaticMeshActor_NoBody.StaticMeshComponent_NoBody".into(),
            owner_class: "Engine.StaticMeshActor".into(),
            mesh: "Meshes.NoBodyFloor".into(),
            pose: attached_at([0.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    scene.placements.insert(
        k_empty,
        Placement {
            path: "TheWorld.PersistentLevel.StaticMeshActor_EmptyHull.StaticMeshComponent_EmptyHull".into(),
            owner_class: "Engine.StaticMeshActor".into(),
            mesh: "Meshes.EmptyHullFloor".into(),
            pose: attached_at([1000.0, 0.0, 100.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    scene.placements.insert(
        k_sky,
        Placement {
            path: "TheWorld.PersistentLevel.InterpActor_Sky.StaticMeshComponent_Sky".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Meshes.NoBodyFloor".into(),
            pose: attached_at([2000.0, 0.0, 150.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    scene.placements.insert(
        k_outer,
        Placement {
            path: "TheWorld.PersistentLevel.InterpActor_Outer.StaticMeshComponent_Outer".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Meshes.NoBodyFloor".into(),
            pose: attached_at([5000.0, 0.0, 400.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    scene.models.insert(0, LevelModels { models: 1, components: 0 });
    scene.terrains.insert(
        ExportKey { level: 0, export: terrain_export },
        TerrainActor {
            path: "TheWorld.PersistentLevel.Terrain_0".into(),
            pose: ActorPose {
                location: [4000.0, 0.0, 300.0],
                rotation: Rotator::default(),
                draw_scale: 1.0,
                draw_scale3d: [256.0, 256.0, 1.0],
            },
            components: 0,
        },
    );

    let mut space = ObjectSpace::new();

    // 1. Default walk build: no per-poly, no BSP, no terrain -> 0 brushes, matches walk_default() bit-identically.
    let walk_col = level::build(&scene, &mut defs, &mut space);
    let walk_opt = level::build_with_options(&scene, &mut defs, &mut space, &CollisionOptions::walk_default());
    assert_eq!(walk_col, walk_opt);
    assert_eq!(walk_col.world.brushes().len(), 0);
    assert_eq!(walk_col.census.mesh_without_body, 3);
    assert_eq!(walk_col.census.body_empty, 1);

    // 2. Full play build excluding FloorTest_Outer (case-insensitive).
    let full = level::build_with_options(
        &scene,
        &mut defs,
        &mut space,
        &CollisionOptions::full_play(vec!["floortest_outer".into()]),
    );
    assert_eq!(full.census.skipped_excluded_level, 1);
    assert_eq!(full.census.placed_per_poly, 2, "NoBody + EmptyHull placed, Sky skipped by owner flags");
    assert_eq!(full.census.per_poly_brushes, 4, "2 triangles each for NoBody + EmptyHull");
    assert_eq!(full.census.bsp_models, 1);
    assert_eq!(full.census.bsp_brushes, 2, "1 quad = 2 BSP triangles");
    assert_eq!(full.census.terrain_meshes, 1);
    assert_eq!(full.census.terrain_brushes, 8, "2x2 terrain = 4 quads = 8 triangles");
    assert_eq!(full.world.brushes().len(), 14);
    assert_eq!(full.census.brushes_by_level.get("FloorTest_Outer").copied().unwrap_or(0), 0);

    // Check placement_sources mapping & non-overlapping extra BSP/terrain sources.
    assert_eq!(full.placement_source(&k_nobody), Some(0));
    assert_eq!(full.placement_source(&k_empty), Some(1));
    assert_eq!(full.placement_source(&k_sky), None);
    assert_eq!(full.placement_source(&k_outer), None);
    assert_eq!(full.extra_source_labels.len(), 2);
    assert!(full.extra_source_labels.keys().all(|&s| s >= scene.placements.len() as u32));
    let labels = full.source_labels(&scene);
    assert!(labels[0].contains("StaticMeshComponent_NoBody"));
    assert!(labels[1].contains("StaticMeshComponent_EmptyHull"));
    assert!(labels.iter().any(|l| l.starts_with("BSP FloorTest_P:")));
    assert!(labels.iter().any(|l| l.starts_with("Terrain FloorTest_P:")));

    // Helper: drop Maya from `z_start` and verify she lands solidly at `expected_z` (or keeps falling if None).
    let drop_at = |x: f64, y: f64, z_start: f64| -> Mover {
        let mut m = Mover::spawn(MovementParams::maya(), [x, y, z_start], Rotator::default());
        for _ in 0..180 {
            m.tick(&full.world, &MoveInput::default(), DT);
        }
        m
    };

    // Lands solidly on NoBody per-poly floor (z = 0 -> rests at 80 + SKIN).
    let m_nobody = drop_at(200.0, 200.0, 200.0);
    assert_eq!(m_nobody.physics, Physics::Walking);
    assert!(close(m_nobody.location[2], 80.0 + SKIN, 1e-4), "NoBody z={}", m_nobody.location[2]);

    // Lands solidly on empty-hull RB_BodySetup per-poly floor (z = 100 -> rests at 180 + SKIN).
    let m_empty = drop_at(1200.0, 200.0, 300.0);
    assert_eq!(m_empty.physics, Physics::Walking);
    assert!(close(m_empty.location[2], 180.0 + SKIN, 1e-4), "EmptyHull z={}", m_empty.location[2]);

    // Falls straight through Sky InterpActor whose owner has bCollideActors=false.
    let m_sky = drop_at(2200.0, 200.0, 350.0);
    assert_eq!(m_sky.physics, Physics::Falling);
    assert!(m_sky.location[2] < 0.0, "Sky should not block: z={}", m_sky.location[2]);

    // Lands solidly on BSP quad floor (z = 200 -> rests at 280 + SKIN).
    let m_bsp = drop_at(3200.0, 200.0, 400.0);
    assert_eq!(m_bsp.physics, Physics::Walking);
    assert!(close(m_bsp.location[2], 280.0 + SKIN, 1e-4), "BSP z={}", m_bsp.location[2]);

    // Lands solidly on Terrain floor (z = 300 -> rests at 380 + SKIN).
    let m_terrain = drop_at(4256.0, 256.0, 500.0);
    assert_eq!(m_terrain.physics, Physics::Walking);
    assert!(close(m_terrain.location[2], 380.0 + SKIN, 1e-4), "Terrain z={}", m_terrain.location[2]);

    // Falls straight through excluded level FloorTest_Outer.
    let m_outer = drop_at(5200.0, 200.0, 600.0);
    assert_eq!(m_outer.physics, Physics::Falling);
    assert!(m_outer.location[2] < 0.0, "Excluded outer level should not block: z={}", m_outer.location[2]);

    // Decorative static mesh with `FStaticMeshElement.EnableCollision == false` emits zero per-poly brushes.
    let mut filtered_scene = scene.clone();
    if let Some(m) = filtered_scene.meshes.get_mut("Meshes.NoBodyFloor")
        && let MeshStatus::Decoded(asset) = &mut m.status
    {
        asset.lods[0].sections[0].enable_collision = false;
    }
    let filtered = level::build_with_options(
        &filtered_scene,
        &mut defs,
        &mut space,
        &CollisionOptions::full_play(vec!["floortest_outer".into()]),
    );
    assert_eq!(filtered.placement_source(&k_nobody), None);
    assert_eq!(filtered.placement_source(&k_empty), Some(1));
    assert_eq!(filtered.census.per_poly_brushes, 2, "only EmptyHullFloor (enable_collision=true) emits 2 tris");

    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
#[ignore]
fn sanctuary_landed_full_play_collision_and_floor_drops() {
    use std::path::Path;
    use std::time::Instant;
    use super::level::{self, CollisionOptions};
    use super::sanctuary;

    let cooked = Path::new(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole");

    // 1. Verify `--walk` baseline remains 100% bit-identical (`fd6551c9598c8ec7`).
    let walk_run = sanctuary::run(cooked).expect("sanctuary --walk run");
    assert!(walk_run.passed, "baseline --walk must pass:\n{}", walk_run.text);
    assert!(
        walk_run.text.contains("digest fd6551c9598c8ec7"),
        "baseline --walk digest changed!\n{}",
        walk_run.text
    );

    // 2. Load Sanctuary for full play (excludes Sanctuary_Outer, includes per-poly + BSP + terrain).
    let t_load = Instant::now();
    let loaded = sanctuary::load_for_play_at(cooked, sanctuary::MAP, None).expect("load_for_play_at");
    let total_load_s = ow_core::fmt::fmt_f(t_load.elapsed().as_secs_f64(), 2);
    println!("=== FULL PLAY LOAD ({total_load_s} s total) ===");
    print!("{}", loaded.text);

    // Verify all 29 Sanctuary_Outer placements were excluded and 0 brushes belong to Sanctuary_Outer.
    let outer_placements: Vec<String> = loaded
        .scene
        .placements
        .iter()
        .filter(|(k, _)| loaded.scene.levels[k.level as usize].name.eq_ignore_ascii_case("Sanctuary_Outer"))
        .map(|(_, p)| format!("{} ({})", p.path, p.mesh))
        .collect();
    println!("=== EXCLUDED Sanctuary_Outer PLACEMENTS ({}) ===", outer_placements.len());
    for line in &outer_placements {
        println!("  {line}");
    }
    assert_eq!(outer_placements.len(), 29, "expected 29 Sanctuary_Outer placements in scene");
    assert_eq!(loaded.collision.census.skipped_excluded_level, 29);
    assert_eq!(
        loaded.collision.census.brushes_by_level.get("Sanctuary_Outer").copied().unwrap_or(0),
        0,
        "Sanctuary_Outer must contribute 0 collision brushes"
    );
    assert!(loaded.collision.census.placed_per_poly > 0, "expected per-poly fallback placements");
    assert!(loaded.collision.census.per_poly_brushes > 0, "expected per-poly triangle brushes");
    assert!(loaded.collision.census.bsp_brushes > 0, "expected BSP triangle brushes");
    assert!(loaded.collision.census.terrain_brushes > 0, "expected terrain triangle brushes");

    // Verify placement_sources and extra_source_labels do not overlap.
    let max_placement_source = loaded.collision.placement_sources.values().copied().max().unwrap_or(0);
    let min_extra_source = loaded.collision.extra_source_labels.keys().copied().min().unwrap_or(u32::MAX);
    assert!(
        min_extra_source > max_placement_source,
        "extra sources ({min_extra_source}) must not overlap placement sources (max {max_placement_source})"
    );
    let labels = loaded.collision.source_labels(&loaded.scene);
    for (&src, expected_label) in loaded.collision.extra_source_labels.iter() {
        assert_eq!(labels.get(src as usize).map(String::as_str), Some(expected_label.as_str()));
    }

    // 3. Measure isolated build_with_options timing and scripted walk timing.
    let mut defs = loaded.defs;
    let mut space = loaded.space;
    let t_build = Instant::now();
    let rebuilt = level::build_with_options(
        &loaded.scene,
        &mut defs,
        &mut space,
        &CollisionOptions::full_play(sanctuary::landed_excluded_levels(sanctuary::MAP)),
    );
    let build_s = ow_core::fmt::fmt_f(t_build.elapsed().as_secs_f64(), 3);
    println!(
        "isolated build_with_options: {build_s} s, total brushes={}",
        rebuilt.world.brushes().len()
    );

    let mut spawn_out = String::new();
    let mut walk_mover = sanctuary::spawn(&loaded.scene, &rebuilt.world, &mut spawn_out).expect("spawn");
    print!("{spawn_out}");
    let t_walk = Instant::now();
    let walk_report = sanctuary::scripted_walk(&rebuilt.world, &mut walk_mover);
    let walk_s = ow_core::fmt::fmt_f(t_walk.elapsed().as_secs_f64(), 3);
    println!(
        "full-play scripted walk ({} ticks): {walk_s} s, passed={}, fell_through={}, stuck={}, lowest_z={}",
        walk_report.ticks,
        walk_report.passed(),
        walk_report.fell_through,
        walk_report.stuck,
        ow_core::fmt::fmt_f(walk_report.lowest_z, 2)
    );
    assert!(walk_report.passed(), "full-play scripted walk should pass");

    // 4. Drop Maya at key Sanctuary coordinates across town (spawn, plaza, terrain roads, Roland's HQ / Archives,
    // Dr. Zed's, Moxxi's, Pierce Station, Scooter's stairs).
    let probes: &[(&str, [f64; 3], f64, f64)] = &[
        ("Spawn (player start)", [655.6, -6348.9, 2860.0], 2700.0, 2900.0),
        ("Main street / south plaza", [8424.0, -1500.0, 3850.0], 3550.0, 3800.0),
        ("Central plinth ring (west)", [8000.0, 632.0, 3950.0], 3650.0, 3850.0),
        ("Central plaza north", [8424.0, 1500.0, 3950.0], 3550.0, 3800.0),
        ("Central plaza terrain (east)", [9600.0, 632.0, 3850.0], 3600.0, 3800.0),
        ("Roland's HQ / Archives upper", [12480.0, 857.3, 4456.0], 4300.0, 4400.0),
        ("Roland's HQ / Archives center", [12600.0, 650.0, 4456.0], 4300.0, 4370.0),
        ("Dr. Zed's clinic interior", [8600.0, -4500.0, 3850.0], 3600.0, 3800.0),
        ("Moxxi's interior", [4000.0, 5200.0, 3800.0], 3550.0, 3750.0),
        ("Pierce Station / north plaza", [8900.0, 3100.0, 3900.0], 3650.0, 3850.0),
        ("Moxxi's exterior / north street", [7500.0, 4800.0, 3850.0], 3500.0, 3800.0),
        ("Scooter's stairs", [6200.0, -2800.0, 3600.0], 2800.0, 3550.0),
    ];

    println!("\n=== FLOOR DROP PROBES ===");
    let mut failures = Vec::new();
    for &(label, start, min_z, max_z) in probes {
        let mut m = Mover::spawn(MovementParams::maya(), start, Rotator::default());
        let lifted = m.lift_out_of_solid(&rebuilt.world);
        for _ in 0..240 {
            m.tick(&rebuilt.world, &MoveInput::default(), DT);
        }
        let down = rebuilt.world.trace(
            &m.params.shape,
            m.location,
            [m.location[0], m.location[1], m.location[2] - 20.0],
        );
        let hit_label = down
            .brush
            .and_then(|bi| rebuilt.world.brushes().get(bi as usize))
            .and_then(|b| labels.get(b.source as usize))
            .map(String::as_str)
            .unwrap_or("<none>");
        let z_txt = ow_core::fmt::fmt_f(m.location[2], 2);
        println!(
            "  {label:32} start=({},{},{}) lift={lifted:?} -> z={z_txt} physics={:?} on={hit_label}",
            ow_core::fmt::fmt_f(start[0], 1),
            ow_core::fmt::fmt_f(start[1], 1),
            ow_core::fmt::fmt_f(start[2], 1),
            m.physics
        );
        if m.physics != Physics::Walking || m.location[2] < min_z || m.location[2] > max_z {
            failures.push(format!(
                "{label}: z={z_txt} physics={:?} on={hit_label} (expected [{min_z}, {max_z}])",
                m.physics
            ));
        }
    }
    assert!(failures.is_empty(), "floor drop probe failures:\n{}", failures.join("\n"));
}

#[test]
fn sloped_terrain_triangle_seam_does_not_snag_upward_step_up() {
    // Two adjacent sloped terrain triangles forming a shallow valley/ridge seam (analogous to
    // Glacial_P Terrain_2 right outside Claptrap's Place). Previously `Brush::from_triangle` tilted
    // the shared-edge plane perpendicular to the sloped face normal (giving `m.z < 0`), causing an
    // upward `+Z` step_up trace to snag at `fraction = 0`.
    let b0 = Brush::from_triangle(
        [0.0, -256.0, 12.0],
        [256.0, -256.0, 0.0],
        [256.0, 256.0, 10.0],
        1,
    )
    .unwrap();
    let b1 = Brush::from_triangle(
        [0.0, -256.0, 12.0],
        [256.0, 256.0, 10.0],
        [0.0, 256.0, 24.0],
        1,
    )
    .unwrap();
    let b2 = Brush::from_triangle(
        [-256.0, -256.0, 4.0],
        [0.0, -256.0, 12.0],
        [0.0, 256.0, 24.0],
        1,
    )
    .unwrap();
    let b3 = Brush::from_triangle(
        [-256.0, -256.0, 4.0],
        [0.0, 256.0, 24.0],
        [-256.0, 256.0, 8.0],
        1,
    )
    .unwrap();
    let world = CollisionWorld::new(vec![b0, b1, b2, b3]);
    let mut mover = Mover::spawn(MovementParams::maya(), [180.0, 0.0, 110.0], Rotator { pitch: 0, yaw: 32768, roll: 0 });
    for _ in 0..30 {
        mover.tick(&world, &MoveInput::default(), 1.0 / 60.0);
    }
    assert_eq!(mover.physics, Physics::Walking);
    let mut input = MoveInput::default();
    input.forward = 1.0;
    for _ in 0..90 {
        mover.tick(&world, &input, 1.0 / 60.0);
    }
    assert!(
        mover.location[0] < -100.0,
        "pawn must cross sloped terrain triangle seam smoothly, stalled at x={}",
        mover.location[0]
    );
}

#[test]
fn thin_per_poly_carpet_lip_steps_up_smoothly_without_stalling() {
    // Flat floor plus a thin 3 uu elevated per-poly rug/carpet strip with a STEEP non-walkable
    // bevel edge (`rise = 3.0, run = 2.0 => n.z = 0.555 < 0.70`), approached from rest right
    // against the bevel so `step_up`'s `STEP_BEVEL_PROBE_UU` branch is exercised directly.
    let floor_a = Brush::from_triangle([-400.0, -200.0, 0.0], [400.0, -200.0, 0.0], [400.0, 200.0, 0.0], 1).unwrap();
    let floor_b = Brush::from_triangle([-400.0, -200.0, 0.0], [400.0, 200.0, 0.0], [-400.0, 200.0, 0.0], 1).unwrap();
    let rug_lip = Brush::from_triangle([0.0, -100.0, 0.0], [-2.0, -100.0, 3.0], [-2.0, 100.0, 3.0], 2).unwrap();
    let rug_lip2 = Brush::from_triangle([0.0, -100.0, 0.0], [-2.0, 100.0, 3.0], [0.0, 100.0, 0.0], 2).unwrap();
    let rug_top = Brush::from_triangle([-2.0, -100.0, 3.0], [-300.0, -100.0, 3.0], [-300.0, 100.0, 3.0], 2).unwrap();
    let rug_top2 = Brush::from_triangle([-2.0, -100.0, 3.0], [-300.0, 100.0, 3.0], [-2.0, 100.0, 3.0], 2).unwrap();
    let world = CollisionWorld::new(vec![
        floor_a.clone(),
        floor_b.clone(),
        rug_lip,
        rug_lip2,
        rug_top,
        rug_top2,
    ]);

    // Start from rest right against the bevel (Maya radius = 38 uu, so center at x = 39 uu).
    let mut mover = Mover::spawn(MovementParams::maya(), [39.0, 0.0, 100.0], Rotator { pitch: 0, yaw: 32768, roll: 0 });
    for _ in 0..30 {
        mover.tick(&world, &MoveInput::default(), 1.0 / 60.0);
    }
    let mut input = MoveInput::default();
    input.forward = 1.0;
    for _ in 0..90 {
        mover.tick(&world, &input, 1.0 / 60.0);
    }
    assert!(
        mover.location[0] < -120.0,
        "pawn must step smoothly from rest over steep thin carpet bevel lip, stalled at x={}",
        mover.location[0]
    );

    // Negative check: a tall steep non-walkable ramp (rise = 80 uu > max_step_height, run = 50 uu,
    // n.z = 0.530 < 0.70) starting from rest right against it must STILL be strictly refused.
    let steep_a = Brush::from_triangle([0.0, -100.0, 0.0], [-50.0, -100.0, 80.0], [-50.0, 100.0, 80.0], 3).unwrap();
    let steep_b = Brush::from_triangle([0.0, -100.0, 0.0], [-50.0, 100.0, 80.0], [0.0, 100.0, 0.0], 3).unwrap();
    let steep_world = CollisionWorld::new(vec![floor_a, floor_b, steep_a, steep_b]);
    let mut blocked = Mover::spawn(MovementParams::maya(), [39.0, 0.0, 100.0], Rotator { pitch: 0, yaw: 32768, roll: 0 });
    for _ in 0..30 {
        blocked.tick(&steep_world, &MoveInput::default(), 1.0 / 60.0);
    }
    for _ in 0..60 {
        blocked.tick(&steep_world, &input, 1.0 / 60.0);
    }
    assert!(
        blocked.location[0] > 20.0,
        "tall steep non-walkable ramp from rest must stay refused, got x={}",
        blocked.location[0]
    );
}

/// Regression: a tilted floor board/ramp (`Prop_Panels.HullPanel` tilted ~4.4 deg) has a thin front
/// leading edge whose outward normal points slightly downward (`n.z ≈ -0.077`). Walking straight
/// into that overhanging lip must step cleanly onto the board without jumping, while a tall
/// overhanging wall (> max_step_height) remains blocked.
#[test]
fn tilted_floor_board_with_overhanging_front_lip_steps_up_smoothly() {
    let floor = cuboid([-400.0, -200.0, -20.0], [400.0, 200.0, 0.0], 0);
    // Synthetic tilted floor board (4.4 deg upward slope along +X, 4 uu thick) whose front face
    // leans slightly toward -X with downward normal n ≈ [-0.997, 0.0, -0.077].
    let tilt = (4.4_f64).to_radians();
    let (s, c) = (ow_core::num::sin_f64(tilt), ow_core::num::cos_f64(tilt));
    let board_pt = |lx: f64, ly: f64, lz: f64| -> [f64; 3] {
        [60.0 + lx * c - lz * s, ly, 0.0 + lx * s + lz * c]
    };
    let pts = [
        board_pt(0.0, -100.0, 0.0),
        board_pt(160.0, -100.0, 0.0),
        board_pt(160.0, 100.0, 0.0),
        board_pt(0.0, 100.0, 0.0),
        board_pt(0.0, -100.0, 4.2),
        board_pt(160.0, -100.0, 4.2),
        board_pt(160.0, 100.0, 4.2),
        board_pt(0.0, 100.0, 4.2),
    ];
    let tris = [
        [0, 2, 1], [0, 3, 2], // bottom
        [4, 5, 6], [4, 6, 7], // top
        [0, 1, 5], [0, 5, 4], // -Y
        [3, 7, 6], [3, 6, 2], // +Y
        [0, 4, 7], [0, 7, 3], // front overhanging lip (-X, slightly -Z)
        [1, 2, 6], [1, 6, 5], // back (+X)
    ];
    let board = Brush::from_hull(&pts, &tris, 1).expect("tilted board hull");
    let world = CollisionWorld::new(vec![floor, board]);

    let mut mover = standing(&world, [0.0, 0.0], 0);
    let mut input = MoveInput::default();
    input.forward = 1.0;
    for _ in 0..60 {
        mover.tick(&world, &input, 1.0 / 60.0);
    }
    assert!(
        mover.location[0] > 180.0,
        "pawn must walk smoothly over tilted floor board's overhanging front lip without jumping, stalled at x={}",
        mover.location[0]
    );
}
