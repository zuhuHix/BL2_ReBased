//! Invented geometry only (AGENTS.md rule 9): a floor and a wall placed by hand.

use super::*;
use crate::movement::collide::Brush;
use crate::movement::mover::{MovementParams, Physics};
use crate::movement::walk::{self, SANCTUARY_SCRIPT};
use winit::keyboard::KeyCode;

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

/// A floor at z 0, a wall at x 900 and a 30 uu step at y 300..600.
fn world() -> CollisionWorld {
    CollisionWorld::new(vec![
        cuboid([-5000.0, -5000.0, -100.0], [5000.0, 5000.0, 0.0], 0),
        cuboid([900.0, -5000.0, 0.0], [1000.0, 5000.0, 400.0], 1),
        cuboid([-5000.0, 300.0, 0.0], [5000.0, 600.0, 30.0], 2),
    ])
}

fn pawn() -> Mover {
    Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 2000, 0))
}

fn script() -> Vec<Segment> {
    vec![
        Segment::new("settle", 0.5, 0.0, 0.0, false, 0),
        Segment::new("run", 1.5, 1.0, 0.0, false, 0),
        Segment::new("jump and turn", 2.0, 1.0, 0.4, true, 150),
        Segment::new("into the wall", 2.5, 1.0, -0.5, false, -300),
        Segment::new("stand", 0.5, 0.0, 0.0, false, 0),
    ]
}

const FRAME_60: Duration = Duration::from_micros(16_667);

#[test]
fn a_script_gives_the_walk_s_path_whatever_the_frame_times() {
    let reference = walk::run(&world(), &mut pawn(), &script(), step_seconds(), 1);
    let uneven = run_headless(world(), pawn(), script(), &HEADLESS_FRAMES).unwrap();
    let steady = run_headless(world(), pawn(), script(), &[FRAME_60]).unwrap();
    let tiny = run_headless(world(), pawn(), script(), &[Duration::from_millis(3)]).unwrap();
    for run in [&uneven, &steady, &tiny] {
        assert!(run.finished);
        assert_eq!(run.steps, reference.ticks);
        assert_eq!(run.digest, reference.digest);
        assert_eq!(run.end, reference.end);
        let walk_digests: Vec<_> = reference.segments.iter().map(|s| s.digest).collect();
        let play_digests: Vec<_> = run.segments.iter().map(|s| s.3).collect();
        assert_eq!(play_digests, walk_digests);
    }
    // The uneven pattern really dropped time and took several steps in some frames; the 3 ms one took at most one.
    assert!(uneven.dropped_steps > 0 && uneven.max_steps_in_frame == MAX_STEPS_PER_FRAME);
    assert_eq!(tiny.max_steps_in_frame, 1);
    assert_ne!(uneven.frames, steady.frames);
}

#[test]
fn a_long_frame_takes_at_most_the_step_limit_and_drops_the_rest() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats));
    sim.step(&[], Duration::from_secs(1)).unwrap();
    let s = stats.borrow();
    assert_eq!(s.steps, u64::from(MAX_STEPS_PER_FRAME));
    // 60 steps' worth of time: 8 taken, 52 dropped (within a rounding step).
    assert!((51..=52).contains(&s.dropped_steps), "{}", s.dropped_steps);
}

#[test]
fn the_view_is_the_eye_between_the_last_two_steps() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats));
    // Settle onto the floor, then run.
    for _ in 0..60 {
        sim.step(&[], FRAME_60).unwrap();
    }
    let run = PlayInput { forward: true, ..PlayInput::default() };
    for _ in 0..30 {
        sim.step(&[HostCommand::Play(run)], FRAME_60).unwrap();
    }
    // Half a step of time: no step is taken and the view is halfway between the last two eyes.
    let before = sim.prev_eye;
    let after = sim.mover().eye();
    let snap = sim.step(&[HostCommand::Play(run)], Duration::from_secs_f64(step_seconds() * 0.5)).unwrap();
    let view = snap.view.unwrap();
    let alpha = sim.accumulator / step_seconds();
    assert!(alpha > 0.0 && alpha < 1.0, "{alpha}");
    for i in 0..3 {
        let expected = (before[i] + (after[i] - before[i]) * alpha) as f32;
        assert_eq!(view.eye[i], expected);
    }
    assert!(after[0] > before[0], "running forward");
    assert_eq!(sim.mover().physics, Physics::Walking);
    assert!(!view.fly);
}

#[test]
fn the_player_s_input_moves_turns_and_jumps_the_pawn() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats));
    for _ in 0..60 {
        sim.step(&[], FRAME_60).unwrap();
    }
    let start = sim.mover().location;
    // A turn arrives: the view shows it at once, the pawn takes it on its next step.
    let turn = PlayInput { yaw: 4096, pitch: -1000, ..PlayInput::default() };
    let snap = sim.step(&[HostCommand::Play(turn)], Duration::ZERO).unwrap();
    assert_eq!(snap.view.unwrap().rotation, Rotator::new(-1000, 6096, 0));
    assert_eq!(sim.mover().view.yaw, 2000);
    sim.step(&[], FRAME_60).unwrap();
    assert_eq!((sim.mover().view.yaw, sim.mover().view.pitch), (6096, -1000));
    // Hold W for a second: forward along the new yaw.
    let w = PlayInput { forward: true, ..PlayInput::default() };
    for _ in 0..60 {
        sim.step(&[HostCommand::Play(w)], FRAME_60).unwrap();
    }
    let moved = [sim.mover().location[0] - start[0], sim.mover().location[1] - start[1]];
    assert!(moved[0] > 200.0 && moved[1] > 200.0, "{moved:?}");
    // Space: one press, one jump.
    let jump = PlayInput { jump: true, ..PlayInput::default() };
    sim.step(&[HostCommand::Play(jump)], FRAME_60).unwrap();
    assert_eq!(sim.mover().physics, Physics::Falling);
    assert!(sim.mover().velocity[2] > 600.0);
}

#[test]
fn f1_flies_a_camera_and_leaves_the_pawn_still() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats));
    for _ in 0..60 {
        sim.step(&[], FRAME_60).unwrap();
    }
    let toggle = PlayInput { toggle_fly: true, ..PlayInput::default() };
    let snap = sim.step(&[HostCommand::Play(toggle)], FRAME_60).unwrap();
    assert!(snap.view.unwrap().fly);
    let pawn_at = sim.mover().location;
    let w = PlayInput { forward: true, up: true, ..PlayInput::default() };
    let mut view = snap.view.unwrap();
    for _ in 0..30 {
        view = sim.step(&[HostCommand::Play(w)], FRAME_60).unwrap().view.unwrap();
    }
    assert_eq!(sim.mover().location, pawn_at, "the pawn stays");
    assert!(view.eye[2] > snap.view.unwrap().eye[2] + 100.0, "the camera rose");
    let back = sim.step(&[HostCommand::Play(toggle)], FRAME_60).unwrap();
    assert!(!back.view.unwrap().fly);
    assert_eq!(stats.borrow().fly_toggles, 2);
}

#[test]
fn the_collector_turns_pixels_into_whole_units_and_keeps_the_rest() {
    let mut c = InputCollector::new(true);
    assert!(c.wants_grab());
    // No grab yet: motion does not turn.
    c.mouse_motion(10.0, 0.0);
    assert_eq!(c.take().yaw, 0);
    c.set_look(true);
    c.mouse_motion(1.03, -0.5);
    let first = c.take();
    // 1.03 x 20 = 20.6 units of yaw: 20 now, 0.6 kept; mouse up 0.5 px is pitch up 10.
    assert_eq!((first.yaw, first.pitch), (20, 10));
    c.mouse_motion(0.03, 0.0);
    assert_eq!(c.take().yaw, 1);
    c.mouse_motion(f64::NAN, 1e30);
    let wild = c.take();
    assert_eq!((wild.yaw, wild.pitch), (0, 0), "a NaN motion is ignored whole");
    c.mouse_motion(1e30, 0.0);
    assert_eq!(c.take().yaw, ow_core::num::trunc_i32_f64(MAX_TURN_PER_FRAME), "a huge motion is clamped");
}

#[test]
fn the_collector_s_keys() {
    let mut c = InputCollector::new(true);
    c.key(KeyCode::KeyW, true, false, false);
    c.key(KeyCode::KeyD, true, false, false);
    c.key(KeyCode::Space, true, false, false);
    let a = c.take();
    assert!(a.forward && a.right && a.jump && !a.back);
    // The jump is a press: held or repeated, it does not come again.
    c.key(KeyCode::Space, true, true, false);
    let b = c.take();
    assert!(b.forward && !b.jump);
    c.key(KeyCode::F1, true, false, false);
    assert!(c.take().toggle_fly);
    c.key(KeyCode::Escape, true, false, false);
    assert!(!c.wants_grab());
    c.click();
    assert!(c.wants_grab());
    c.focus_lost();
    let lost = c.take();
    assert!(!lost.forward && !lost.right && !c.wants_grab());
    // A scripted run ignores the movement keys but still hears Escape and F1, and never wants the cursor.
    let mut s = InputCollector::new(false);
    assert!(!s.wants_grab());
    s.key(KeyCode::KeyW, true, false, false);
    s.key(KeyCode::F1, true, false, false);
    s.click();
    let t = s.take();
    assert!(!t.forward && t.toggle_fly && !s.wants_grab());
}

#[test]
fn the_field_of_view_is_the_record_s_default() {
    let v = vertical_fov_deg();
    // 2 atan(tan(35 deg) x 0.5625) = 42.996 degrees, 43.00 to two places (review r1 of PR #355 asked).
    assert!((v - 42.995_661).abs() < 1e-5, "{v}");
    let view = ViewPose { eye: [0.0; 3], rotation: Rotator::default(), fly: false };
    let m = view_projection(&view, 1280, 720).unwrap();
    let ahead = m.apply([500.0, 0.0, 0.0, 1.0]);
    assert!(ahead[3] > 0.0 && (ahead[0] / ahead[3]).abs() < 1e-6);
    assert!(view_projection(&view, 0, 720).is_none());
}

#[test]
fn the_sanctuary_script_reads_back_from_its_text() {
    let text = walk::script_text(&SANCTUARY_SCRIPT);
    assert_eq!(walk::parse_script(&text).unwrap(), SANCTUARY_SCRIPT.to_vec());
    assert!(walk::parse_script("1.0 2 0 0 0 too fast").is_err());
    assert!(walk::parse_script("1.0 1 0 yes 0 x").is_err());
    assert!(walk::parse_script("-1 1 0 0 0 x").is_err());
    assert_eq!(walk::parse_script("# a comment\n\n0.5 0 0 0 0\n").unwrap().len(), 1);
}

/// Review r1 of PR #355, finding 1: segments of no tick (at the start, the middle and the end) keep their script
/// index, so each play digest lines up with `walk::run`'s for the same segment.
#[test]
fn segments_of_no_tick_keep_their_place() {
    let script = vec![
        Segment::new("nothing first", 0.0, 0.0, 0.0, false, 0),
        Segment::new("run", 1.0, 1.0, 0.0, false, 0),
        // 0.004 s rounds to no tick at 1/60 s.
        Segment::new("a blink", 0.004, 1.0, 0.0, true, 500),
        Segment::new("jump and turn", 1.0, 1.0, 0.0, true, 200),
        Segment::new("nothing last", 0.0, 0.0, 0.0, false, 0),
    ];
    let reference = walk::run(&world(), &mut pawn(), &script, step_seconds(), 1);
    assert_eq!(walk::segment_ticks(&script[2], step_seconds()), 0);
    for frames in [&HEADLESS_FRAMES[..], &[FRAME_60][..]] {
        let run = run_headless(world(), pawn(), script.clone(), frames).unwrap();
        let indices: Vec<usize> = run.segments.iter().map(|s| s.0).collect();
        assert_eq!(indices, vec![0, 1, 2, 3, 4]);
        for ((_, name, _, digest), walked) in run.segments.iter().zip(&reference.segments) {
            assert_eq!(*name, walked.name);
            assert_eq!(*digest, walked.digest, "segment {name}");
        }
        assert_eq!(run.digest, reference.digest);
        // The text numbers each line by its script index.
        let text = stats_text(&run);
        assert!(text.contains("play segment 2 a blink:") && text.contains("play segment 4 nothing last:"), "{text}");
    }
}

/// Finding 3: a press winit makes up when the window regains focus does not walk or jump; a made-up release
/// releases.
#[test]
fn made_up_presses_on_focus_are_ignored() {
    let mut c = InputCollector::new(true);
    c.key(KeyCode::KeyW, true, false, true);
    c.key(KeyCode::Space, true, false, true);
    let a = c.take();
    assert!(!a.forward && !a.jump);
    c.key(KeyCode::KeyW, true, false, false);
    assert!(c.take().forward);
    c.key(KeyCode::KeyW, false, false, true);
    assert!(!c.take().forward);
}

/// Finding 2: the start screenshot is due at its frame, or on a finishing frame before it.
#[test]
fn the_start_shot_is_taken_even_for_a_short_script() {
    assert!(!start_shot_due(30, 29, false));
    assert!(start_shot_due(30, 30, false));
    assert!(start_shot_due(30, 3, true));
}

/// Lane H4-WEAPON: a script that fires gives the same shots (and the same path as `walk::run`, which ignores the
/// trigger) at every frame-time pattern.
#[test]
fn a_firing_script_shoots_alike_whatever_the_frame_times() {
    let firing = vec![
        Segment::new("settle", 0.5, 0.0, 0.0, false, 0),
        Segment::new("fire at the wall", 1.0, 0.0, 0.0, false, 0).firing(),
        Segment::new("walk and fire", 1.0, 1.0, 0.0, false, 100).firing(),
        Segment::new("stand", 0.5, 0.0, 0.0, false, 0),
    ];
    let gun = || crate::weapon::Gun::new(Ok(crate::weapon::WeaponStats::new(20.0, 0.1, Some(1.0), Some(3000.0))));
    let reference = walk::run(&world(), &mut pawn(), &firing, step_seconds(), 1);
    let runs: Vec<PlayStats> = [&HEADLESS_FRAMES[..], &[FRAME_60][..], &[Duration::from_millis(3)][..]]
        .into_iter()
        .map(|frames| run_headless_with(world(), pawn(), firing.clone(), frames, gun(), Vec::new()).unwrap())
        .collect();
    for run in &runs {
        assert_eq!(run.digest, reference.digest, "firing moves nothing");
        assert_eq!(run.shot_digest, runs[0].shot_digest);
        assert_eq!(run.shots.len(), runs[0].shots.len());
    }
    // 2 s of trigger at a 0.1 s interval: 20 shots, all from the trigger segments' steps (31 to 150).
    assert_eq!(runs[0].shots.len(), 20);
    assert!(runs[0].shots.iter().all(|(s, _)| (31..=150).contains(&s.step)));
    // The pawn faces yaw 2000, toward the wall at x 900: the first shot hits it.
    let first = &runs[0].shots[0].0;
    let hit = first.hit.expect("the wall");
    assert!((hit.point[0] - 900.0).abs() < 0.1, "{hit:?}");
    assert!(stats_text(&runs[0]).contains("play shot 0 step 31"));
    // The script text keeps the trigger.
    let text = walk::script_text(&firing);
    assert_eq!(walk::parse_script(&text).unwrap(), firing);
    assert!(text.lines().nth(1).unwrap().contains(" f "));
    assert_eq!(walk::parse_script("1 0 0 jf 0 both").unwrap()[0].fire, true);
    assert!(walk::parse_script("1 0 0 x 0 bad").is_err());
}

/// The player's trigger: the left button fires only while the cursor is held, and never while flying.
#[test]
fn the_left_button_fires_once_the_cursor_is_held() {
    let mut c = InputCollector::new(true);
    c.left_button(true);
    assert!(!c.take().fire, "the click that takes the cursor does not fire");
    c.set_look(true);
    c.left_button(true);
    assert!(c.take().fire);
    c.left_button(false);
    assert!(!c.take().fire);
    // L2: a click shorter than a frame still reaches the message, once.
    c.left_button(true);
    c.left_button(false);
    assert!(c.take().fire);
    assert!(!c.take().fire);
    // L1: letting go of the cursor (Escape) lets go of a held trigger.
    c.left_button(true);
    c.set_look(false);
    assert!(!c.take().fire);
    let mut scripted = InputCollector::new(false);
    scripted.set_look(true);
    scripted.left_button(true);
    assert!(!scripted.take().fire);

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let gun = crate::weapon::Gun::new(Ok(crate::weapon::WeaponStats::new(5.0, 0.5, None, None)));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats)).with_gun(gun, Vec::new(), false);
    for _ in 0..30 {
        sim.step(&[], FRAME_60).unwrap();
    }
    let fire = PlayInput { fire: true, ..PlayInput::default() };
    let snap = sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();
    let shot = snap.shot.expect("a shot");
    assert!(shot.this_frame && shot.damage_known && shot.impact.is_some());
    // Held for a second at 0.5 s: shots on the first step and 30 steps later.
    for _ in 0..59 {
        sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();
    }
    assert_eq!(stats.borrow().shots.len(), 2);
    // While flying the trigger does nothing.
    let toggle = PlayInput { toggle_fly: true, fire: true, ..PlayInput::default() };
    for _ in 0..60 {
        sim.step(&[HostCommand::Play(PlayInput { toggle_fly: false, ..toggle })], FRAME_60).unwrap();
    }
    let before = stats.borrow().shots.len();
    sim.step(&[HostCommand::Play(toggle)], FRAME_60).unwrap();
    for _ in 0..60 {
        sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();
    }
    assert_eq!(stats.borrow().shots.len(), before);
}

/// Review r1 of PR #366, L2: a trigger message that arrives on a frame too short for a step, and is let go by the next
/// message, still fires one shot on the next step.
#[test]
fn a_press_shorter_than_a_step_fires_once() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let gun = crate::weapon::Gun::new(Ok(crate::weapon::WeaponStats::new(5.0, 0.5, None, None)));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats)).with_gun(gun, Vec::new(), false);
    for _ in 0..30 {
        sim.step(&[], FRAME_60).unwrap();
    }
    let fire = PlayInput { fire: true, ..PlayInput::default() };
    // A 1 ms frame: no step runs, the trigger is latched.
    sim.step(&[HostCommand::Play(fire)], Duration::from_millis(1)).unwrap();
    assert_eq!(stats.borrow().shots.len(), 0);
    // Let go in the next message, with a whole step of time: the latched press fires once.
    sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert_eq!(stats.borrow().shots.len(), 1);
    for _ in 0..60 {
        sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    }
    assert_eq!(stats.borrow().shots.len(), 1, "the latch is used once");
}

/// An invented world (lane H-WORLD): it records every delta it is ticked by, keeps an f32 clock, walks its one pawn
/// 1 uu along X per tick, and from tick `halt_at` on answers a halt as the real link does.
struct FakeWorld {
    deltas: Rc<RefCell<Vec<f32>>>,
    frame: crate::world::WorldFrame,
    halt_at: u64,
}

impl crate::world::WorldTick for FakeWorld {
    fn tick(&mut self, dt: f32) -> crate::world::WorldFrame {
        if self.frame.halted.is_some() {
            return self.frame.clone();
        }
        self.deltas.borrow_mut().push(dt);
        let tick = self.frame.ticks + 1;
        if tick >= self.halt_at {
            self.frame.halted =
                Some(crate::world::Halt {
                    tick,
                    message: "an invented NotYet".into(),
                    not_yet: true,
                    partial_writes: true,
                });
            return self.frame.clone();
        }
        self.frame.ticks = tick;
        self.frame.time_seconds = Some(self.frame.time_seconds.unwrap_or(0.0) + dt);
        self.frame.delta_seconds = Some(dt);
        for p in &mut self.frame.pawns {
            p.location[0] += 1.0;
        }
        self.frame.clone()
    }
}

fn placed_pawn() -> crate::world::PawnActor {
    crate::world::PawnActor {
        path: "TheWorld.PersistentLevel.Pawn_0".into(),
        class: "Engine.Pawn".into(),
        archetype: None,
        location: [100.0, 0.0, 50.0],
        rotation: Rotator::new(0, 16384, 0),
    }
}

fn on_fake_world(frames: &[Duration], halt_at: u64) -> (PlayStats, Vec<f32>) {
    let deltas = Rc::new(RefCell::new(Vec::new()));
    let fake = FakeWorld {
        deltas: Rc::clone(&deltas),
        frame: crate::world::WorldFrame { pawns: vec![placed_pawn()], ..Default::default() },
        halt_at,
    };
    let gun = Gun::new(Err(crate::weapon::equipped_weapon()));
    let loaded: LoadedWorld = (Box::new(fake), vec![placed_pawn()]);
    let stats = run_headless_on(world(), pawn(), script(), frames, gun, Vec::new(), Some(loaded)).unwrap();
    let deltas = deltas.borrow().clone();
    (stats, deltas)
}

#[test]
fn the_world_is_ticked_once_per_step_by_the_step_whatever_the_frame_times() {
    let plain = run_headless(world(), pawn(), script(), &HEADLESS_FRAMES).unwrap();
    let (uneven, uneven_deltas) = on_fake_world(&HEADLESS_FRAMES, u64::MAX);
    let (steady, _) = on_fake_world(&[FRAME_60], u64::MAX);
    // One tick per step, each by the step's length, never by a frame time.
    assert_eq!(uneven_deltas.len() as u64, uneven.steps);
    assert!(uneven_deltas.iter().all(|&d| d == DEFAULT_STEP_SECONDS));
    let (u, s) = (uneven.world.as_ref().unwrap(), steady.world.as_ref().unwrap());
    assert_eq!((u.requested, u.last.ticks), (uneven.steps, uneven.steps));
    // The world's digest is a function of the script, as the path's is; the world does not change the path.
    assert_eq!(u.digest, s.digest);
    assert_eq!(u.trace, s.trace);
    assert_eq!((uneven.digest, uneven.segments.clone()), (plain.digest, plain.segments.clone()));
    assert_eq!(u.last.pawns[0].location[0], 100.0 + uneven.steps as f32);
    let text = stats_text(&uneven);
    assert!(text.contains("play world halted: no"), "{text}");
    assert!(plain.world.is_none() && !stats_text(&plain).contains("play world"));
}

#[test]
fn a_halted_world_stops_ticking_and_the_walk_goes_on() {
    let plain = run_headless(world(), pawn(), script(), &HEADLESS_FRAMES).unwrap();
    let (run, deltas) = on_fake_world(&HEADLESS_FRAMES, 10);
    assert!(run.finished);
    assert_eq!(run.digest, plain.digest);
    let w = run.world.as_ref().unwrap();
    assert_eq!(w.last.ticks, 9);
    assert_eq!(deltas.len(), 10, "the halting tick is the last one the world sees");
    assert_eq!(w.requested, run.steps);
    let text = stats_text(&run);
    assert!(text.contains("play world halted at tick 10 (NotYet, stopped after partial writes): an invented NotYet"), "{text}");
}

#[test]
fn the_snapshot_carries_the_world_s_pawns() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let fake = FakeWorld {
        deltas: Rc::new(RefCell::new(Vec::new())),
        frame: crate::world::WorldFrame { pawns: vec![placed_pawn()], ..Default::default() },
        halt_at: u64::MAX,
    };
    let mut sim = PlayWorld::new(world(), pawn(), Some(script()), Rc::clone(&stats)).with_world(Box::new(fake), vec![placed_pawn()]);
    // Before any step: the pawns as loaded.
    let first = sim.step(&[], Duration::ZERO).unwrap();
    assert_eq!(first.pawns.as_ref().unwrap()[0].location, [100.0, 0.0, 50.0]);
    let second = sim.step(&[], FRAME_60 * 2).unwrap();
    assert_eq!(second.step, 2);
    assert_eq!(second.pawns.as_ref().unwrap()[0].location, [102.0, 0.0, 50.0]);
    // Without a world, no pawns go out.
    let mut bare = PlayWorld::new(world(), pawn(), Some(script()), Rc::new(RefCell::new(PlayStats::default())));
    assert_eq!(bare.step(&[], FRAME_60).unwrap().pawns, None);
}

#[test]
fn arrow_keys_turn_camera_while_preserving_vendor_ui_presses() {
    let bridge = ActionBridge::default();
    let mut c = InputCollector::new(true).with_action_bridge(bridge.clone());
    // Without look enabled (cursor released), arrow keys do not spin the camera.
    c.key(KeyCode::ArrowRight, true, false, false);
    assert_eq!(c.take().yaw, 0);
    assert!(bridge.take().ui_tab_toggle, "initial ArrowRight press still triggers vendor tab toggle");

    // With look enabled, holding ArrowRight injects ~333 rotator units per 60 Hz tick without re-triggering ui_tab_toggle.
    c.set_look(true);
    let step1 = c.take();
    assert_eq!(step1.yaw, 333);
    assert_eq!(step1.pitch, 0);
    assert!(!bridge.take().ui_tab_toggle);

    // Auto-repeat keeps turning smoothly without re-latching UI actions, carrying fractional remainder (3 x 333.33 -> 333, 333, 334).
    c.key(KeyCode::ArrowRight, true, true, false);
    let step2 = c.take();
    assert_eq!(step2.yaw, 333);
    assert!(!bridge.take().ui_tab_toggle);
    let step3 = c.take();
    assert_eq!(step3.yaw, 334);

    // Opposing arrow keys cancel cleanly.
    c.key(KeyCode::ArrowLeft, true, false, false);
    assert_eq!(c.take().yaw, 0);
    assert!(bridge.take().ui_tab_toggle);
    c.key(KeyCode::ArrowRight, false, false, false);
    assert_eq!(c.take().yaw, -333);
    c.key(KeyCode::ArrowLeft, false, false, false);
    assert_eq!(c.take().yaw, 0);

    // ArrowUp / ArrowDown pitch up / down and still latch ui_nav on press.
    c.key(KeyCode::ArrowUp, true, false, false);
    assert_eq!(c.take().pitch, 333);
    assert_eq!(bridge.take().ui_nav, -1);
    c.key(KeyCode::ArrowUp, false, false, false);
    c.key(KeyCode::ArrowDown, true, false, false);
    assert_eq!(c.take().pitch, -333);
    assert_eq!(bridge.take().ui_nav, 1);

    // Frame-time scaling clamps long stalls at 0.1 s (2000 rotator units).
    assert_eq!(c.take_with_dt(Duration::from_secs(5)).pitch, -2000);

    // Focus loss clears held arrow keys.
    c.focus_lost();
    assert_eq!((c.take().yaw, c.take().pitch), (0, 0));

    // Scripted collector ignores arrow keys.
    let mut scripted = InputCollector::new(false);
    scripted.set_look(true);
    scripted.key(KeyCode::ArrowRight, true, false, false);
    assert_eq!(scripted.take().yaw, 0);
}

#[test]
fn right_click_drag_enables_ungrabbed_look_and_clears_on_release_or_focus_loss() {
    let mut c = InputCollector::new(true);
    c.set_look(false);
    assert!(!c.is_drag_looking());

    // Ungrabbed without RMB held: mouse motion is ignored.
    c.mouse_motion(10.0, -5.0);
    assert_eq!((c.take().yaw, c.take().pitch), (0, 0));

    // Holding RMB while ungrabbed enables drag-look without needing cursor grab.
    c.right_button(true);
    assert!(c.is_drag_looking());
    c.mouse_motion(2.0, -1.0);
    // Repeated per-frame set_look(false) (matching App::sync_grab) preserves drag-look turn.
    c.set_look(false);
    let dragged = c.take();
    assert_eq!((dragged.yaw, dragged.pitch), (40, 20));
    assert!(!dragged.fire);

    // Releasing RMB stops drag-look and clears leftover turn.
    c.mouse_motion(0.25, 0.0);
    c.right_button(false);
    assert!(!c.is_drag_looking());
    c.mouse_motion(5.0, 0.0);
    assert_eq!(c.take().yaw, 0);

    // Focus loss clears drag-look and pending turn.
    c.right_button(true);
    c.mouse_motion(3.0, 0.0);
    c.focus_lost();
    assert!(!c.is_drag_looking());
    assert_eq!(c.take().yaw, 0);

    // Taking a regular grab clears drag_look cleanly.
    c.right_button(true);
    assert!(c.is_drag_looking());
    c.set_look(true);
    assert!(!c.is_drag_looking());

    // Scripted collector ignores right-click drag.
    let mut scripted = InputCollector::new(false);
    scripted.set_look(false);
    scripted.right_button(true);
    assert!(!scripted.is_drag_looking());
    scripted.mouse_motion(10.0, 0.0);
    assert_eq!(scripted.take().yaw, 0);
}

#[test]
fn play_fov_defaults_to_90_deg_clamps_bounds_and_preserves_70_deg_viewmodel_fov() {
    assert_eq!(DEFAULT_FOV_DEG, 70.0);
    assert_eq!(PLAY_DEFAULT_FOV_DEG, 90.0);
    assert_eq!(MIN_FOV_DEG, 60.0);
    assert_eq!(MAX_FOV_DEG, 120.0);

    // 90 deg horizontal at 16:9 -> 2 atan(tan(45 deg) * 0.5625) = 58.715507... deg (~58.72 deg).
    let v90 = vertical_fov_deg_for(PLAY_DEFAULT_FOV_DEG);
    assert!((v90 - 58.715_507).abs() < 1e-4, "expected ~58.72 deg vertical for 90 deg horiz, got {v90}");
    assert!((vertical_fov_deg_for(DEFAULT_FOV_DEG) - vertical_fov_deg()).abs() < 1e-12);

    // Out-of-range finite FOVs clamp cleanly to MIN_FOV_DEG..=MAX_FOV_DEG; non-finite falls back to PLAY_DEFAULT_FOV_DEG.
    assert!((vertical_fov_deg_for(10.0) - vertical_fov_deg_for(MIN_FOV_DEG)).abs() < 1e-12);
    assert!((vertical_fov_deg_for(175.0) - vertical_fov_deg_for(MAX_FOV_DEG)).abs() < 1e-12);
    assert!((vertical_fov_deg_for(f64::NAN) - v90).abs() < 1e-12);
    assert!((vertical_fov_deg_for(f64::INFINITY) - v90).abs() < 1e-12);

    // 90 deg world projection projects an off-axis world point closer to screen center than 70 deg viewmodel projection.
    let view = ViewPose { eye: [0.0; 3], rotation: Rotator::default(), fly: false };
    let vp_70 = view_projection_near(&view, 1280, 720, NEAR).unwrap();
    let vp_90 = view_projection_fov(&view, 1280, 720, NEAR, PLAY_DEFAULT_FOV_DEG).unwrap();
    let p_70 = vp_70.apply([500.0, 200.0, 0.0, 1.0]);
    let p_90 = vp_90.apply([500.0, 200.0, 0.0, 1.0]);
    let ndc_x_70 = (p_70[0] / p_70[3]).abs();
    let ndc_x_90 = (p_90[0] / p_90[3]).abs();
    assert!(
        ndc_x_90 < ndc_x_70,
        "90 deg world FOV must be wider than 70 deg viewmodel FOV: ndc_x_90={ndc_x_90} vs ndc_x_70={ndc_x_70}"
    );
    assert!(view_projection_fov(&view, 0, 720, NEAR, 90.0).is_none());
    assert!(view_projection_fov(&view, 1280, 720, NEAR, f64::NAN).is_none());
}

fn phaselock_test_loadout() -> PlayLoadout {
    let mut ws = crate::weapon::WeaponStats::new(25.0, 0.1, Some(1.0), Some(4000.0));
    ws.clip_size = Some(12);
    ws.initial_clip = Some(12);
    ws.reload_time = Some(1.2);
    PlayLoadout::new(vec![LoadoutSlot::new(
        "Test Pistol",
        "Vladof",
        WeaponFamily::Pistol,
        "Rare",
        8,
        ws,
        crate::loadout::GestaltParts::default(),
    )])
}

fn synthetic_pawn_snapshot(path: &str, class: &str, role: PawnRole, loc: [f32; 3]) -> WorldPawnSnapshot {
    WorldPawnSnapshot::from_actor(crate::world::PawnActor {
        path: path.to_string(),
        class: class.to_string(),
        archetype: None,
        location: loc,
        rotation: Rotator::default(),
    })
    .with_role(role)
    .with_pose_state(PawnPoseState::Alive)
}

#[test]
fn play_world_phaselock_miss_fizzles_authentically_without_no_target_banner() {
    let facing_x = || Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::default());

    // 1. Empty world / thin air: F -> NoTarget (`FizzleOut`): NO orb, NO "[F] Phaselock: NO TARGET" banner,
    //    `ArmsAction::PhaselockMiss` (`Phase_Lock_Fail`), `WorldAudioCue::PhaselockMiss` emitted once, and
    //    cooldown pool starts at 13.0 s draining at 1.0 /s for 1.0 s (`ReleaseBufferTime`) before snapping to 0.0.
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), facing_x(), None, Rc::clone(&stats)).with_loadout(phaselock_test_loadout());
    let snap = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(false, false, true))], FRAME_60)
        .unwrap();
    assert!(snap.phaselock_orb.is_none(), "empty world must never spawn a fake mid-air Phaselock orb");
    assert_eq!(stats.borrow().phaselock_casts, 0);
    assert_eq!(
        snap.arms_action,
        Some(ArmsAction::PhaselockMiss),
        "Phaselock miss must trigger ArmsAction::PhaselockMiss (Phase_Lock_Fail)"
    );
    assert!(
        snap.world_audio_cues.contains(&WorldAudioCue::PhaselockMiss),
        "empty-world Phaselock miss must emit WorldAudioCue::PhaselockMiss"
    );
    assert!(
        snap.interact_prompt.is_none(),
        "real BL2 never shows a NO TARGET banner on Phaselock miss: got {:?}",
        snap.interact_prompt
    );
    let lh = snap.loadout_hud.as_ref().expect("loadout_hud");
    assert_eq!(lh.phaselock.state_name.as_deref(), Some("Fizzled"));
    assert!(!lh.phaselock.lifted && lh.phaselock.on_cooldown);
    assert_eq!(lh.phaselock.cooldown_remaining, Some(crate::loadout::PHASELOCK_COOLDOWN_SECONDS));
    assert_eq!(lh.phaselock.cooldown_max, Some(crate::loadout::PHASELOCK_COOLDOWN_SECONDS));
    assert!(!lh.phaselock_label.contains("NO TARGET"));

    // Immediate repeat F inside the 1.0 s ReleaseBufferTime fizzle window must NOT replay audio/anim or reset pool.
    let spam = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(false, false, true))], FRAME_60)
        .unwrap();
    assert!(
        !spam.world_audio_cues.contains(&WorldAudioCue::PhaselockMiss),
        "1.0 s ReleaseBufferTime fizzle window must block repeat PhaselockMiss audio"
    );
    assert_ne!(spam.arms_action, Some(ArmsAction::PhaselockMiss));
    assert!(spam.interact_prompt.is_none());
    let spam_pl = &spam.loadout_hud.as_ref().unwrap().phaselock;
    assert_eq!(spam_pl.state_name.as_deref(), Some("Fizzled"));
    assert!(spam_pl.on_cooldown);
    assert!(
        spam_pl.cooldown_remaining.is_some_and(|r| r < 13.0 && r > 12.9),
        "cooldown pool must drain at 1.0 /s during fizzle: got {:?}",
        spam_pl.cooldown_remaining
    );

    // Step to t >= 1.0 s (59 more ticks = 60 total ticks elapsed) -> pool snaps immediately back to 0.0 (READY)!
    let mut after_fizzle = spam;
    for _ in 0..59 {
        after_fizzle = sim.step(&[], FRAME_60).unwrap();
    }
    let ready_lh = after_fizzle.loadout_hud.as_ref().unwrap();
    assert_eq!(ready_lh.phaselock.state_name.as_deref(), Some("Ready"));
    assert!(!ready_lh.phaselock.on_cooldown && ready_lh.phaselock.cooldown_remaining.is_none());
    assert_eq!(ready_lh.phaselock_label, "Phaselock READY");

    // 2. Friendly NPC directly in crosshair: strictly refused (`FizzleOut`, no orb, no banner, snaps ready at 1.0 s).
    let npc = synthetic_pawn_snapshot(
        "Sanctuary_P.TheWorld.PersistentLevel.Marcus_0",
        "WillowGame.WillowPawn",
        PawnRole::Pawn,
        [500.0, 0.0, 90.0],
    );
    let stats_npc = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim_npc = PlayWorld::new(world(), facing_x(), None, Rc::clone(&stats_npc))
        .with_loadout(phaselock_test_loadout())
        .with_pawn_snapshots(vec![npc]);
    let snap_npc = sim_npc
        .step(&[HostCommand::PlayActions(PlayActions::new(false, false, true))], FRAME_60)
        .unwrap();
    assert!(snap_npc.phaselock_orb.is_none(), "friendly NPC must never be phaselocked");
    assert!(snap_npc.interact_prompt.is_none());
    assert_eq!(stats_npc.borrow().phaselock_casts, 0);
    assert_eq!(snap_npc.arms_action, Some(ArmsAction::PhaselockMiss));
    assert!(snap_npc.world_audio_cues.contains(&WorldAudioCue::PhaselockMiss));
    assert_eq!(
        snap_npc.loadout_hud.as_ref().unwrap().phaselock.state_name.as_deref(),
        Some("Fizzled")
    );
}

#[test]
fn play_world_phaselock_locks_clear_los_enemy_and_blocks_enemy_behind_solid_wall() {
    let facing_x = || Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::default());
    let enemy_loc = [600.0, 60.0, 90.0]; // slightly off-center inside BL2's magnetism cone
    let enemy = synthetic_pawn_snapshot(
        "TestMap.TheWorld.PersistentLevel.BanditRaider_0",
        "WillowGame.WillowAIPawn",
        PawnRole::Enemy,
        enemy_loc,
    );

    // 1. Clear LOS hostile enemy -> LockedEnemy, orb centered on lifted enemy, enemy lifted, cooldown armed after 5 s.
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), facing_x(), None, Rc::clone(&stats))
        .with_loadout(phaselock_test_loadout())
        .with_pawn_snapshots(vec![enemy.clone()]);
    let snap = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(false, false, true))], FRAME_60)
        .unwrap();
    let orb = snap.phaselock_orb.expect("clear-LOS hostile enemy must spawn Phaselock orb");
    assert!((orb.position[0] - enemy_loc[0]).abs() < 1e-3);
    assert!((orb.position[1] - enemy_loc[1]).abs() < 1e-3);
    assert!((orb.position[2] - (enemy_loc[2] + crate::loadout::PHASELOCK_LIFT_HEIGHT_UU)).abs() < 1e-3);
    assert_eq!(stats.borrow().phaselock_casts, 1);
    assert_eq!(snap.arms_action, Some(ArmsAction::PhaselockCast));
    assert!(!snap.world_audio_cues.contains(&WorldAudioCue::PhaselockMiss));
    let lifted_snap = snap
        .pawn_snapshots
        .as_ref()
        .unwrap()
        .first()
        .expect("enemy snapshot");
    assert!(
        lifted_snap.actor.location[2] > enemy_loc[2] + 50.0,
        "locked hostile enemy must be lifted: z={}",
        lifted_snap.actor.location[2]
    );

    // Step past 5.0 s active duration -> orb clears and 13.0 s cooldown arms.
    let mut last_snap = snap;
    for _ in 0..320 {
        last_snap = sim.step(&[], FRAME_60).unwrap();
    }
    assert!(last_snap.phaselock_orb.is_none());
    let pl_hud = &last_snap.loadout_hud.as_ref().unwrap().phaselock;
    assert!(pl_hud.on_cooldown && pl_hud.cooldown_remaining.is_some_and(|r| r > 10.0));

    // 2. Hostile enemy behind a solid wall (wall at x = 300..340 blocking player at x = 0 from enemy at x = 600) -> NoTarget.
    let walled_world = CollisionWorld::new(vec![
        cuboid([-1000.0, -1000.0, -20.0], [2000.0, 1000.0, 0.0], 0),
        cuboid([300.0, -400.0, 0.0], [340.0, 400.0, 400.0], 1),
    ]);
    let stats_blocked = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim_blocked = PlayWorld::new(walled_world, facing_x(), None, Rc::clone(&stats_blocked))
        .with_loadout(phaselock_test_loadout())
        .with_pawn_snapshots(vec![enemy]);
    let snap_blocked = sim_blocked
        .step(&[HostCommand::PlayActions(PlayActions::new(false, false, true))], FRAME_60)
        .unwrap();
    assert!(
        snap_blocked.phaselock_orb.is_none(),
        "hostile enemy behind solid wall must NOT be phaselocked"
    );
    assert!(snap_blocked.interact_prompt.is_none());
    assert_eq!(stats_blocked.borrow().phaselock_casts, 0);
    assert_eq!(snap_blocked.arms_action, Some(ArmsAction::PhaselockMiss));
    assert!(snap_blocked.world_audio_cues.contains(&WorldAudioCue::PhaselockMiss));
    let blocked_pl = &snap_blocked.loadout_hud.as_ref().unwrap().phaselock;
    assert_eq!(blocked_pl.state_name.as_deref(), Some("Fizzled"));
    assert!(blocked_pl.on_cooldown);
}

#[test]
fn play_drawer_steps_ambient_vfx_deterministically_without_touching_play_world_digest() {
    use crate::ambient_vfx::AmbientVfxState;
    use crate::draw::{DrawPlan, PlanStats};

    let empty_plan = DrawPlan {
        meshes: Vec::new(),
        slots: Vec::new(),
        lightings: Vec::new(),
        batches: Vec::new(),
        dynamic_placements: DetMap::new(),
        stats: PlanStats::default(),
    };
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new(
        empty_plan,
        Lighting::viewer(),
        Box::new(|_| Err("unused".into())),
        None,
        None,
        None,
        report,
    )
    .with_ambient_vfx(AmbientVfxState::empty());

    assert_eq!(drawer.ambient_vfx().unwrap().elapsed(), 0.0);

    let facing_x = || Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::default());
    let floor = CollisionWorld::new(vec![cuboid([-1000.0, -1000.0, -20.0], [1000.0, 1000.0, 0.0], 0)]);
    let stats_a = Rc::new(RefCell::new(PlayStats::default()));
    let mut world_a = PlayWorld::new(floor.clone(), facing_x(), None, Rc::clone(&stats_a));
    let stats_b = Rc::new(RefCell::new(PlayStats::default()));
    let mut world_b = PlayWorld::new(floor, facing_x(), None, Rc::clone(&stats_b));

    for _ in 0..6 {
        let snap_a = world_a.step(&[], FRAME_60).unwrap();
        let _snap_b = world_b.step(&[], FRAME_60).unwrap();
        drawer.snapshot(&snap_a);
    }
    assert_eq!(
        stats_a.borrow().digest,
        stats_b.borrow().digest,
        "render-side ambient VFX stepping must never perturb PlayWorld path digest"
    );
    assert!(
        (drawer.ambient_vfx().unwrap().elapsed() - 0.1).abs() < 1e-3,
        "elapsed={}",
        drawer.ambient_vfx().unwrap().elapsed()
    );

    // Large frame stall is clamped to 0.25 s cleanly, matching self.vfx_state.step.
    let mut stall_snap = world_a.step(&[], FRAME_60).unwrap();
    stall_snap.sim_time = Duration::from_secs(5);
    let before = drawer.ambient_vfx().unwrap().elapsed();
    drawer.snapshot(&stall_snap);
    assert!(
        ((drawer.ambient_vfx().unwrap().elapsed() - before) - 0.25).abs() < 1e-5,
        "stall step must clamp dt to 0.25 s"
    );
}

#[test]
fn input_collector_maps_all_inventory_keybinds_via_action_bridge() {
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());

    // KeyI opens/toggles inventory without toggling vendor tab.
    input.key(KeyCode::KeyI, true, false, false);
    let _ = input.take();
    let a = bridge.take();
    assert!(a.ui_inventory_toggle);
    assert!(!a.ui_tab_toggle);

    // Tab sets both ui_tab_toggle (Vendor Buy/Sell) and ui_inventory_toggle (Inventory toggle when vendor closed).
    input.key(KeyCode::Tab, true, false, false);
    let _ = input.take();
    let a = bridge.take();
    assert!(a.ui_inventory_toggle);
    assert!(a.ui_tab_toggle);

    // KeyA / KeyD / ArrowLeft / ArrowRight set ui_nav_x and ui_panel_switch (and ui_tab_toggle),
    // never ui_inventory_toggle. BL2 keybindings: Q/G = Drop, U/Del/Backspace = Unequip,
    // PageUp/PageDown = Sort, F = Inspect, V = Favorite, T/X = Junk, +/- = Inspect Zoom.
    input.key(KeyCode::KeyA, true, false, false);
    input.key(KeyCode::KeyC, true, false, false);
    input.key(KeyCode::KeyQ, true, false, false);
    input.key(KeyCode::PageDown, true, false, false);
    input.key(KeyCode::PageDown, true, false, false);
    input.key(KeyCode::PageUp, true, false, false);
    input.key(KeyCode::KeyU, true, false, false);
    input.key(KeyCode::KeyF, true, false, false);
    input.key(KeyCode::KeyV, true, false, false);
    input.key(KeyCode::KeyT, true, false, false);
    input.key(KeyCode::Equal, true, false, false);
    let _ = input.take();
    let a = bridge.take();
    assert!(!a.ui_inventory_toggle);
    assert_eq!(a.ui_nav_x, -1);
    assert!(a.ui_panel_switch);
    assert!(a.ui_compare);
    assert_eq!(a.ui_sort, 1, "PageDown (+2) + PageUp (-1) = +1 (Q is Drop, not Sort)");
    assert!(a.ui_drop, "Q maps to Drop");
    assert!(a.ui_unequip, "U maps to non-destructive Unequip");
    assert!(a.ui_inspect, "F maps to 3D Inspect toggle");
    assert_eq!(a.ui_zoom, 1, "+ maps to Inspect zoom in");
    assert!(a.ui_mark_fav);
    assert!(a.ui_mark_junk, "T maps to Junk mark");

    // Secondary aliases: G = Drop, Delete/Backspace = Unequip, X = Junk, Minus = Zoom out.
    input.key(KeyCode::KeyG, true, false, false);
    input.key(KeyCode::Delete, true, false, false);
    input.key(KeyCode::KeyX, true, false, false);
    input.key(KeyCode::Minus, true, false, false);
    let _ = input.take();
    let b = bridge.take();
    assert!(b.ui_drop, "G remains secondary Drop alias");
    assert!(b.ui_unequip, "Delete maps to non-destructive Unequip");
    assert!(b.ui_mark_junk, "X remains secondary Junk alias");
    assert_eq!(b.ui_zoom, -1, "- maps to Inspect zoom out");
}

#[test]
fn inventory_open_releases_cursor_grab_and_close_restores_smooth_play() {
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));

    // Normal play: cursor is grabbed.
    assert!(input.wants_grab());
    assert!(!input.wants_cursor_released());

    // Open inventory with KeyI -> PlayWorld publishes inventory_ui and releases cursor grab.
    input.key(KeyCode::KeyI, true, false, false);
    let play_in = input.take();
    let snap = sim.step(&[HostCommand::Play(play_in)], FRAME_60).unwrap();
    assert!(snap.inventory_ui.is_some());
    assert!(input.wants_cursor_released());
    assert!(!input.wants_grab(), "open inventory must release cursor grab");

    // Right-click while inventory is open must not engage camera drag-look.
    input.set_look(false);
    input.right_button(true);
    assert!(!input.is_drag_looking());

    // Press Escape to close inventory -> cursor grab smoothly restores for normal play!
    input.key(KeyCode::Escape, true, false, false);
    let play_in2 = input.take();
    let snap2 = sim.step(&[HostCommand::Play(play_in2)], FRAME_60).unwrap();
    assert!(snap2.inventory_ui.is_none());
    assert!(!input.wants_cursor_released());
    assert!(input.wants_grab(), "closing inventory via Escape must restore normal play cursor grab");
}

#[test]
fn play_script_inventory_directives_drive_inventory_and_compare_deterministically() {
    use crate::inventory::{InventoryPanelFocus, InventorySortMode};
    use crate::play::script::parse_play_script;

    let text = "\
        inventory 0.05 open\n\
        inv_down 0.05 move down\n\
        inv_up 0.05 move up\n\
        inv_right 0.05 enter backpack\n\
        inv_sort 0.05 cycle sort\n\
        inv_compare 0.05 toggle compare\n\
        inv_left 0.05 back to equipped\n\
        inv_equip 0.05 confirm action\n";
    let parsed = parse_play_script(text).expect("inventory script directives must parse");
    assert_eq!(parsed.segments.len(), 8);
    assert!(parsed.actions[0].inventory_toggle);
    assert_eq!(parsed.actions[1].inv_nav, 1);
    assert_eq!(parsed.actions[2].inv_nav, -1);
    assert_eq!(parsed.actions[3].inv_panel_dir, 1);
    assert_eq!(parsed.actions[4].inv_sort, 1);
    assert!(parsed.actions[5].inv_compare);
    assert_eq!(parsed.actions[6].inv_panel_dir, -1);
    assert!(parsed.actions[7].inv_equip);

    // Run a short scripted sequence that opens Inventory, switches to Backpack, sorts, and enables Compare.
    let compare_script = parse_play_script(
        "inventory 0.05\ninv_right 0.05\ninv_sort 0.05\ninv_compare 0.05\n",
    )
    .unwrap();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()))
        .with_play_script(compare_script);

    let mut last = sim.step(&[], FRAME_60).unwrap();
    for _ in 0..30 {
        if last.finished {
            break;
        }
        last = sim.step(&[], FRAME_60).unwrap();
    }
    assert!(last.finished);
    let inv_ui = last.inventory_ui.as_ref().expect("scripted inventory must stay open");
    assert_eq!(inv_ui.focus, InventoryPanelFocus::Backpack);
    assert_eq!(inv_ui.sort_mode, InventorySortMode::Types);
    assert!(inv_ui.compare_active);
}

#[test]
fn inventory_overlay_view_exposes_weapon_slots_only_while_open() {
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::weapon::WeaponStats;

    let mut eq_parts = GestaltParts::default();
    eq_parts.gestalt_def_path = Some("Weap_Pistol.GestaltDef_Pistol".to_string());
    eq_parts.gestalt_fragments = vec!["Body_Vladof".to_string(), "Barrel_Vladof".to_string()];
    eq_parts.skin_material_path = Some("Mat_Vladof_Epic".to_string());
    let eq_slot = LoadoutSlot::new(
        "Resolute Dart",
        "Vladof",
        WeaponFamily::Pistol,
        "Epic",
        8,
        WeaponStats::new(42.0, 0.2, Some(1.0), Some(3200.0)),
        eq_parts,
    );

    let mut bp_parts = GestaltParts::default();
    bp_parts.gestalt_def_path = Some("Weap_Launcher.GestaltDef_Launcher".to_string());
    bp_parts.gestalt_fragments = vec!["Body_Tediore".to_string()];
    let bp_slot = LoadoutSlot::new(
        "Rocket Speed Bunny",
        "Tediore",
        WeaponFamily::Launcher,
        "Legendary",
        8,
        WeaponStats::new(920.0, 0.9, Some(1.0), Some(2400.0)),
        bp_parts,
    );

    let lo = PlayLoadout::new(vec![eq_slot.clone()]);
    let mut inv = InventoryState::with_starter_items(8, vec![bp_slot.clone()]);

    // Closed inventory produces None (0.0 ms overhead while closed).
    assert!(
        inv.build_overlay_view(Some(&lo), 250, 8, 8, &[100; 6], &[200; 6])
            .is_none()
    );

    // Open inventory populates deterministic `weapon_slots` for equipped and backpack weapons.
    let _ = inv.open(Some(0));
    let view = inv
        .build_overlay_view(Some(&lo), 250, 8, 8, &[100; 6], &[200; 6])
        .expect("open inventory must build overlay view");

    let eq_card = view.equipped_weapons[0].as_ref().expect("equipped weapon slot 1");
    let resolved_eq = view
        .weapon_slot(eq_card.id)
        .expect("equipped weapon LoadoutSlot must be exposed by card id");
    assert_eq!(resolved_eq.gestalt_def_path, eq_slot.gestalt_def_path);
    assert_eq!(resolved_eq.gestalt_fragments, eq_slot.gestalt_fragments);
    assert_eq!(resolved_eq.skin_material_path, eq_slot.skin_material_path);

    let bp_card = view
        .backpack_rows
        .iter()
        .find(|c| c.is_weapon)
        .expect("backpack weapon row");
    let resolved_bp = view
        .weapon_slot(bp_card.id)
        .expect("backpack weapon LoadoutSlot must be exposed by card id");
    assert_eq!(resolved_bp.gestalt_def_path, bp_slot.gestalt_def_path);
    assert_eq!(resolved_bp.gestalt_fragments, bp_slot.gestalt_fragments);
    assert_eq!(view.weapon_slots.len(), 2);
}

#[test]
fn play_drawer_keeps_inventory_thumbs_lazy_and_scales_cell_rects_cleanly() {
    use crate::draw::DrawPlan;
    use crate::inventory_thumbs::{
        GEAR_CELL_INSET_HORIZ_FRAC, GEAR_CELL_INSET_VERT_FRAC, WEAPON_CELL_INSET_LEFT_FRAC,
        WEAPON_CELL_INSET_RIGHT_FRAC, WEAPON_CELL_INSET_VERT_FRAC, inset_cell_rect,
        scale_stage_rect,
    };
    use crate::render::Lighting;

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let empty_scene = crate::scene::Scene::empty(
        "synthetic",
        crate::scene::SceneAssets::new(PathBuf::new()),
    );
    let drawer = PlayDrawer::new(
        DrawPlan::build(&empty_scene),
        Lighting::viewer(),
        Box::new(|_| Err("no textures".into())),
        Some((1280, 720)),
        None,
        None,
        report,
    )
    .with_cooked(None);
    assert!(
        !drawer.has_inventory_thumbs(),
        "InventoryThumbLayer must stay None at construction/startup"
    );

    // 1280x720 -> 1920x1080 exact 1.5x scale.
    let scaled = scale_stage_rect([100.0, 200.0, 300.0, 280.0], (1920, 1080));
    assert!((scaled[0] - 150.0).abs() < 1e-4);
    assert!((scaled[1] - 300.0).abs() < 1e-4);
    assert!((scaled[2] - 450.0).abs() < 1e-4);
    assert!((scaled[3] - 420.0).abs() < 1e-4);

    // Inner weapon cell inset clears left rarity bar and right mark icon.
    let w_in = inset_cell_rect(
        scaled,
        WEAPON_CELL_INSET_LEFT_FRAC,
        WEAPON_CELL_INSET_RIGHT_FRAC,
        WEAPON_CELL_INSET_VERT_FRAC,
        WEAPON_CELL_INSET_VERT_FRAC,
    );
    assert!(w_in[0] > scaled[0] && w_in[2] < scaled[2] && w_in[2] > w_in[0]);
    assert!(w_in[1] > scaled[1] && w_in[3] < scaled[3] && w_in[3] > w_in[1]);

    // Inner gear cell inset stays positive and symmetric horizontally.
    let g_in = inset_cell_rect(
        [0.0, 0.0, 100.0, 100.0],
        GEAR_CELL_INSET_HORIZ_FRAC,
        GEAR_CELL_INSET_HORIZ_FRAC,
        GEAR_CELL_INSET_VERT_FRAC,
        GEAR_CELL_INSET_VERT_FRAC,
    );
    assert!(((g_in[0] - 0.0) - (100.0 - g_in[2])).abs() < 1e-4);
    assert!(g_in[2] > g_in[0] && g_in[3] > g_in[1]);
}

#[test]
fn inventory_backdrop_selection_and_lazy_maya_stage_zero_cost_when_closed() {
    use crate::render::Lighting;

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let empty_scene = crate::scene::Scene::empty(
        "synthetic",
        crate::scene::SceneAssets::new(PathBuf::new()),
    );
    let drawer = PlayDrawer::new(
        DrawPlan::build(&empty_scene),
        Lighting::viewer(),
        Box::new(|_| Err("no textures".into())),
        Some((1280, 720)),
        None,
        None,
        report,
    )
    .with_cooked(None);
    assert!(
        !drawer.has_inventory_maya(),
        "InventoryMayaStage must remain strictly uninitialized until first visible Inventory frame"
    );

    // Closed inventory -> disabled (0 cost).
    assert_eq!(
        inventory_backdrop_for_view(None),
        InventoryBackdropParams::disabled()
    );

    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let lo = phaselock_test_loadout();
    let _ = inv.open(Some(0));
    let normal_view = inv
        .build_overlay_view(Some(&lo), 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    assert_eq!(
        inventory_backdrop_for_view(Some(&normal_view)),
        InventoryBackdropParams::inventory()
    );

    inv.toggle_compare();
    let cmp_view = inv
        .build_overlay_view(Some(&lo), 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    assert_eq!(
        inventory_backdrop_for_view(Some(&cmp_view)),
        InventoryBackdropParams::compare()
    );

    inv.toggle_compare();
    assert!(inv.open_inspect(Some(&lo)));
    let insp_view = inv
        .build_overlay_view(Some(&lo), 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    assert_eq!(
        inventory_backdrop_for_view(Some(&insp_view)),
        InventoryBackdropParams::inspect()
    );
}

#[test]
fn inventory_open_blocks_weapon_firing_and_shares_zero_clone_arc_view() {
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));

    // Open inventory.
    input.key(KeyCode::KeyI, true, false, false);
    let snap1 = sim
        .step(&[HostCommand::Play(input.take())], FRAME_60)
        .unwrap();
    let arc1 = snap1.inventory_ui.as_ref().expect("inventory open").clone();
    let shots_before = stats.borrow().shots.len();

    // Hold LMB fire trigger and click while inventory is open -> ZERO shots fired!
    input.set_look(true);
    input.left_button(true);
    let mut fire_in = input.take();
    fire_in.fire = true;
    let snap2 = sim
        .step(&[HostCommand::Play(fire_in)], FRAME_60)
        .unwrap();
    assert_eq!(
        stats.borrow().shots.len(),
        shots_before,
        "weapon firing must be strictly blocked while Inventory is open"
    );

    // Consecutive idle open-inventory frames share the EXACT same Arc<InventoryOverlayView> (zero clone!).
    let arc2 = snap2.inventory_ui.as_ref().expect("still open").clone();
    assert!(
        Arc::ptr_eq(&arc1, &arc2),
        "idle Inventory frames must reuse cached Arc<InventoryOverlayView> without deep cloning"
    );

    // Release trigger and close inventory -> no stale latched shot fires on close!
    input.left_button(false);
    input.key(KeyCode::Escape, true, false, false);
    let snap3 = sim
        .step(&[HostCommand::Play(input.take())], FRAME_60)
        .unwrap();
    assert!(snap3.inventory_ui.is_none());
    assert_eq!(
        stats.borrow().shots.len(),
        shots_before,
        "trigger pressed while Inventory was open must not fire on close"
    );
}

#[test]
fn inventory_inspect_toggle_orbit_zoom_escape_priority_and_script_directives() {
    use crate::play::script::parse_play_script;
    use winit::keyboard::KeyCode;

    // 1. Interactive [F] Inspect toggle, keyboard WASD orbit, +/- zoom, and [Esc] priority!
    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));

    // Open inventory.
    input.key(KeyCode::KeyI, true, false, false);
    let s_open = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(!s_open.inventory_ui.as_ref().unwrap().inspect_open);

    // Press [F] -> opens 3D Inspect mode without casting Phaselock!
    input.key(KeyCode::KeyF, true, false, false);
    let s_insp = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let v_insp = s_insp.inventory_ui.as_ref().unwrap();
    assert!(v_insp.inspect_open, "[F] must open 3D Inspect mode while Inventory is open");
    assert_eq!(stats.borrow().phaselock_casts, 0, "[F] in Inventory must not cast Phaselock");

    // Keyboard orbit (D + W) and zoom (+) update turntable angles and zoom.
    input.key(KeyCode::KeyD, true, false, false);
    input.key(KeyCode::KeyW, true, false, false);
    input.key(KeyCode::Equal, true, false, false);
    let s_orb = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let v_orb = s_orb.inventory_ui.as_ref().unwrap();
    assert!(v_orb.inspect_yaw_deg > 0.0, "D must orbit inspect yaw");
    assert!(v_orb.inspect_pitch_deg < 0.0, "W must orbit inspect pitch");
    assert!(v_orb.inspect_zoom > 1.0, "+ must zoom inspect camera in");

    // Mouse LMB drag orbit + wheel zoom through ActionBridge also work in Inspect mode.
    bridge.push_inventory_mouse(InventoryMouseCommand::InspectOrbit {
        dyaw_tenths: 250,
        dpitch_tenths: 100,
    });
    bridge.push_inventory_mouse(InventoryMouseCommand::InspectZoom {
        delta_thousandths: -120,
    });
    let s_morb = sim.step(&[], FRAME_60).unwrap();
    let v_morb = s_morb.inventory_ui.as_ref().unwrap();
    assert!((v_morb.inspect_yaw_deg - (v_orb.inspect_yaw_deg + 25.0)).abs() < 0.2);
    assert!(v_morb.inspect_zoom < v_orb.inspect_zoom);

    // First [Esc] closes Inspect ONLY (Inventory stays open!).
    input.key(KeyCode::Escape, true, false, false);
    let s_esc1 = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let v_esc1 = s_esc1
        .inventory_ui
        .as_ref()
        .expect("first Esc in Inspect must return to Inventory, not close menu");
    assert!(!v_esc1.inspect_open);

    // Second [Esc] closes Inventory.
    input.key(KeyCode::Escape, true, false, false);
    let s_esc2 = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_esc2.inventory_ui.is_none());

    // 2. Scripted `inv_inspect`, `inv_orbit`, and `inv_unequip` directives.
    let script = parse_play_script(
        "inventory 0.05\ninv_inspect 0.05\ninv_orbit 42 -12 0.05\ninv_inspect 0.05\ninv_unequip 0.05\n",
    )
    .expect("new P5 script directives must parse");
    assert!(script.actions[1].inv_inspect);
    assert_eq!(script.actions[2].inv_orbit_yaw_deg, 42);
    assert_eq!(script.actions[2].inv_orbit_pitch_deg, -12);
    assert!(script.actions[4].inv_unequip);

    let inspect_script = parse_play_script("inventory 0.05\ninv_inspect 0.05\ninv_orbit 45 -10 0.05\n").unwrap();
    let stats2 = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim2 = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats2))
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()))
        .with_play_script(inspect_script);
    let mut last = sim2.step(&[], FRAME_60).unwrap();
    for _ in 0..30 {
        if last.finished {
            break;
        }
        last = sim2.step(&[], FRAME_60).unwrap();
    }
    let v_script = last.inventory_ui.as_ref().expect("scripted inspect open");
    assert!(v_script.inspect_open);
    assert!((v_script.inspect_yaw_deg - 45.0).abs() < 0.1);
    assert!((v_script.inspect_pitch_deg - (-10.0)).abs() < 0.1);
}

#[test]
fn inventory_mouse_hover_click_double_click_scroll_favorite_trash_and_drag_drop() {
    use crate::inventory::{InventoryPanelFocus, ItemMark};
    use crate::inventory_movie::{CellVisualSlot, InventoryVisualLayout};
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::weapon::WeaponStats;

    let make_gun = |name: &str, fam: WeaponFamily| {
        LoadoutSlot::new(
            name,
            "Vladof",
            fam,
            "Rare",
            8,
            WeaponStats::new(30.0, 0.2, Some(1.0), Some(2000.0)),
            GestaltParts::default(),
        )
    };
    let lo = PlayLoadout::new(vec![
        make_gun("Alpha Pistol", WeaponFamily::Pistol),
        make_gun("Beta SMG", WeaponFamily::Smg),
    ]);
    let bp_weapon = make_gun("Gamma Sniper", WeaponFamily::SniperRifle);

    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(lo)
        .with_inventory(InventoryState::with_starter_items(8, vec![bp_weapon]));

    let mut open_act = PlayActions::default();
    open_act.ui_inventory_toggle = true;
    let s0 = sim.step(&[HostCommand::PlayActions(open_act)], FRAME_60).unwrap();
    let v0 = s0.inventory_ui.as_ref().expect("inventory open");
    let eq0_id = v0.equipped_weapons[0].as_ref().unwrap().id;
    let bp0_id = v0.backpack_rows[0].id;

    // Build a synthetic InventoryVisualLayout with known hitboxes.
    let mut layout = InventoryVisualLayout::default();
    layout.close_button_rect = Some([1200.0, 20.0, 1250.0, 60.0]);
    layout.sort_button_rect = Some([800.0, 80.0, 900.0, 110.0]);
    layout.scroll_down_rect = Some([820.0, 620.0, 880.0, 650.0]);
    layout.backpack_clip_rect = Some([720.0, 120.0, 980.0, 610.0]);
    layout.nav_tab_rects[3] = Some([650.0, 20.0, 740.0, 60.0]);
    layout.equipped_cells[0] = Some(CellVisualSlot {
        screen_rect: [80.0, 140.0, 280.0, 210.0],
        item_id: Some(eq0_id),
        is_weapon: true,
        weapon_family: Some(WeaponFamily::Pistol),
        gear_slot: None,
        rarity_color: [0.2, 0.5, 1.0],
        selected: true,
        empty: false,
        locked: false,
        favorite_rect: Some([245.0, 145.0, 275.0, 175.0]),
        trash_rect: Some([245.0, 178.0, 275.0, 206.0]),
    });
    layout.equipped_cells[1] = Some(CellVisualSlot {
        screen_rect: [80.0, 220.0, 280.0, 290.0],
        item_id: v0.equipped_weapons[1].as_ref().map(|c| c.id),
        is_weapon: true,
        weapon_family: Some(WeaponFamily::Smg),
        gear_slot: None,
        rarity_color: [0.2, 0.5, 1.0],
        selected: false,
        empty: false,
        locked: false,
        favorite_rect: None,
        trash_rect: None,
    });
    layout.backpack_cells.push(CellVisualSlot {
        screen_rect: [740.0, 150.0, 950.0, 210.0],
        item_id: Some(bp0_id),
        is_weapon: true,
        weapon_family: Some(WeaponFamily::SniperRifle),
        gear_slot: None,
        rarity_color: [0.2, 0.5, 1.0],
        selected: false,
        empty: false,
        locked: false,
        favorite_rect: Some([915.0, 155.0, 945.0, 180.0]),
        trash_rect: Some([915.0, 182.0, 945.0, 206.0]),
    });

    // 1. Hover over backpack row emits HoverBackpackRow + hover_update.
    let mut ptr = InventoryPointerState::default();
    let t0 = Instant::now();
    let hover_out = ptr.on_cursor_moved((820.0, 180.0), Some(&layout), v0);
    assert_eq!(
        hover_out.commands,
        vec![InventoryMouseCommand::HoverBackpackRow(0)]
    );
    assert_eq!(
        hover_out.hover_update,
        Some((Some(InventoryHoverTarget::BackpackVisible(0)), None))
    );
    for c in hover_out.commands {
        bridge.push_inventory_mouse(c);
    }
    let s1 = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(s1.inventory_ui.as_ref().unwrap().focus, InventoryPanelFocus::Backpack);

    // 2. Click Favorite star on equipped weapon 0 marks it Favorite!
    let _ = ptr.on_cursor_moved((260.0, 160.0), Some(&layout), s1.inventory_ui.as_ref().unwrap());
    let fav_out = ptr.on_left_button(true, t0, Some(&layout), s1.inventory_ui.as_ref().unwrap());
    assert_eq!(fav_out.commands, vec![InventoryMouseCommand::ToggleFavorite(eq0_id)]);
    let _ = ptr.on_left_button(false, t0 + Duration::from_millis(20), Some(&layout), s1.inventory_ui.as_ref().unwrap());
    for c in fav_out.commands {
        bridge.push_inventory_mouse(c);
    }
    let s2 = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        s2.inventory_ui.as_ref().unwrap().equipped_weapons[0]
            .as_ref()
            .unwrap()
            .mark,
        ItemMark::Favorite
    );

    // 3. Double-click (<= 350ms) on equipped slot 1 activates it cleanly.
    let v2 = s2.inventory_ui.as_ref().unwrap();
    let _ = ptr.on_cursor_moved((150.0, 250.0), Some(&layout), v2);
    let _ = ptr.on_left_button(true, t0 + Duration::from_millis(40), Some(&layout), v2);
    let c1 = ptr.on_left_button(false, t0 + Duration::from_millis(60), Some(&layout), v2);
    assert_eq!(
        c1.commands,
        vec![InventoryMouseCommand::ClickEquipped {
            slot: 1,
            double_click: false
        }]
    );
    let _ = ptr.on_left_button(true, t0 + Duration::from_millis(120), Some(&layout), v2);
    let c2 = ptr.on_left_button(false, t0 + Duration::from_millis(150), Some(&layout), v2);
    assert_eq!(
        c2.commands,
        vec![InventoryMouseCommand::ClickEquipped {
            slot: 1,
            double_click: true
        }]
    );

    // 4. LMB Drag-and-drop from Backpack weapon (bp0_id) -> Equipped weapon slot 0 swaps them!
    let _ = ptr.on_cursor_moved((820.0, 180.0), Some(&layout), v2);
    let _ = ptr.on_left_button(true, t0 + Duration::from_millis(600), Some(&layout), v2);
    let _ = ptr.on_cursor_moved((150.0, 175.0), Some(&layout), v2);
    assert!(ptr.is_dragging());
    let drop_out = ptr.on_left_button(false, t0 + Duration::from_millis(700), Some(&layout), v2);
    assert_eq!(
        drop_out.commands,
        vec![InventoryMouseCommand::DragDrop {
            source: InventoryDragTarget::BackpackItem(bp0_id),
            dest: InventoryDragTarget::EquippedWeapon(0),
        }]
    );
    for c in drop_out.commands {
        bridge.push_inventory_mouse(c);
    }
    let s3 = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        s3.inventory_ui.as_ref().unwrap().equipped_weapons[0]
            .as_ref()
            .unwrap()
            .title,
        "Vladof Gamma Sniper"
    );

    // 5. RMB toggles Compare; Close X button closes Inventory.
    let rmb = ptr.on_right_button(true, s3.inventory_ui.as_ref().unwrap());
    assert_eq!(rmb.commands, vec![InventoryMouseCommand::RightClick]);
    for c in rmb.commands {
        bridge.push_inventory_mouse(c);
    }
    let s4 = sim.step(&[], FRAME_60).unwrap();
    assert!(s4.inventory_ui.as_ref().unwrap().compare_active);

    let _ = ptr.on_cursor_moved((1225.0, 40.0), Some(&layout), s4.inventory_ui.as_ref().unwrap());
    let close_out = ptr.on_left_button(true, t0 + Duration::from_millis(900), Some(&layout), s4.inventory_ui.as_ref().unwrap());
    assert_eq!(close_out.commands, vec![InventoryMouseCommand::Close]);
    for c in close_out.commands {
        bridge.push_inventory_mouse(c);
    }
    let s5 = sim.step(&[], FRAME_60).unwrap();
    assert!(s5.inventory_ui.is_none());
}

#[test]
fn inventory_bl2_2x2_spatial_nav_and_non_destructive_unequip() {
    use crate::inventory::InventoryPanelFocus;
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));

    // Open inventory (starts at Equipped weapon slot 0).
    input.key(KeyCode::KeyI, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();

    // Navigate down 4 times: 0 -> 1 -> 2 -> 3 -> 4 (Shield, top-left of 2x2 gear grid).
    for _ in 0..4 {
        input.key(KeyCode::KeyS, true, false, false);
    }
    let s_shield = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert_eq!(s_shield.inventory_ui.as_ref().unwrap().equipped_cursor, 4);

    // Press D (Right): Shield (4) -> ClassMod (6) inside 2x2 gear grid (does NOT jump to Backpack yet!).
    input.key(KeyCode::KeyD, true, false, false);
    let s_comm = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let v_comm = s_comm.inventory_ui.as_ref().unwrap();
    assert_eq!(v_comm.focus, InventoryPanelFocus::Equipped);
    assert_eq!(v_comm.equipped_cursor, 6);

    // Press D again: ClassMod (6) -> enters Backpack!
    input.key(KeyCode::KeyD, true, false, false);
    let s_bp = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert_eq!(s_bp.inventory_ui.as_ref().unwrap().focus, InventoryPanelFocus::Backpack);

    // Press A (Left): returns to Equipped!
    input.key(KeyCode::KeyA, true, false, false);
    let s_back = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert_eq!(s_back.inventory_ui.as_ref().unwrap().focus, InventoryPanelFocus::Equipped);

    // Press U (non-destructive Unequip) on an equipped gear/weapon slot -> moves item to Backpack without dropping!
    let bp_used_before = s_back.inventory_ui.as_ref().unwrap().backpack_used;
    input.key(KeyCode::KeyU, true, false, false);
    let s_uneq = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert_eq!(
        s_uneq.inventory_ui.as_ref().unwrap().backpack_used,
        bp_used_before + 1,
        "U must unequip non-destructively into Backpack"
    );
    assert!(
        s_uneq.loot_beams.is_empty(),
        "non-destructive Unequip must never drop the item on the ground"
    );
}

#[test]
fn inventory_presentation_controller_tweens_200ms_open_140ms_close_and_damps_sway() {
    use crate::inventory::InventoryState;
    use crate::postprocess::InventoryBackdropParams;

    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    inv.open(None);
    let open_view = inv
        .build_overlay_view(None, 500, 12, 8, &[0; 6], &[100; 6])
        .expect("open inventory view");
    let mut inspect_view = open_view.clone();
    inspect_view.inspect_open = true;

    let mut ctrl = InventoryPresentationController::default();
    assert_eq!(ctrl.transition_t(), 0.0);
    assert_eq!(ctrl.backdrop(None), InventoryBackdropParams::disabled());

    // Open over 12 frames at 60 Hz (= 0.20 s) with pointer at right-top edge -> reaches t=1.0 and smooth sway.
    let dt60 = 1.0 / 60.0;
    for _ in 0..6 {
        ctrl.step(dt60, Some(&open_view), Some((1280.0, 0.0)));
    }
    assert!(
        (ctrl.transition_t() - 0.5).abs() < 0.02,
        "halfway through 200 ms open tween should be ~0.5, got {}",
        ctrl.transition_t()
    );
    assert!(ctrl.sway_yaw_deg() > 0.2 && ctrl.sway_yaw_deg() <= INVENTORY_SWAY_MAX_YAW_DEG);
    assert!(ctrl.sway_pitch_deg() > 0.1 && ctrl.sway_pitch_deg() <= INVENTORY_SWAY_MAX_PITCH_DEG);

    for _ in 0..6 {
        ctrl.step(dt60, Some(&open_view), Some((1280.0, 0.0)));
    }
    assert!(
        (ctrl.transition_t() - 1.0).abs() < 1e-4,
        "after 12 frames (0.20 s) open tween must settle at 1.0, got {}",
        ctrl.transition_t()
    );
    assert_eq!(ctrl.backdrop(Some(&open_view)), InventoryBackdropParams::inventory());

    // Entering Inspect decays sway cleanly back toward 0.0.
    for _ in 0..30 {
        ctrl.step(dt60, Some(&inspect_view), Some((1280.0, 0.0)));
    }
    assert!(
        ctrl.sway_yaw_deg().abs() < 0.05 && ctrl.sway_pitch_deg().abs() < 0.05,
        "Inspect mode must decay mouse sway toward 0: ({}, {})",
        ctrl.sway_yaw_deg(),
        ctrl.sway_pitch_deg()
    );

    // Closing ramps smoothly 1.0 -> 0.0 over 140 ms (~8.4 frames at 60 Hz) while is_closing_fade is true mid-fade.
    ctrl.step(0.07, None, None); // capped at 0.05 s -> ~0.64 remaining
    assert!(ctrl.is_closing_fade(false));
    assert!(ctrl.backdrop(None).enabled);
    for _ in 0..10 {
        ctrl.step(dt60, None, None);
    }
    assert_eq!(ctrl.transition_t(), 0.0);
    assert!(!ctrl.is_closing_fade(false));
    assert_eq!(ctrl.backdrop(None), InventoryBackdropParams::disabled());
}

#[test]
fn status_menu_hotkeys_open_switch_toggle_and_bracket_cycle() {
    use crate::inventory_movie::StatusMenuTab;
    use crate::play::ui_layer::WindowedUiLayer;
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));
    let mut ui = WindowedUiLayer::new();

    let step_key = |input: &mut InputCollector, sim: &mut PlayWorld, ui: &mut WindowedUiLayer, code: KeyCode| {
        input.key(code, true, false, false);
        let snap = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
        let actions = bridge.take_status_menu_actions();
        apply_status_menu_actions(ui, &actions);
        snap
    };

    // KeyK opens StatusMenu directly on Skills (`wants_inventory_3d_overlay() == false`).
    let s1 = step_key(&mut input, &mut sim, &mut ui, KeyCode::KeyK);
    assert!(s1.inventory_ui.is_some());
    assert_eq!(sim.active_status_tab(), StatusMenuTab::Skills);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Skills);
    assert!(!ui.wants_inventory_3d_overlay());

    // KeyM while open on Skills switches to Map without closing StatusMenu.
    let s2 = step_key(&mut input, &mut sim, &mut ui, KeyCode::KeyM);
    assert!(s2.inventory_ui.is_some());
    assert_eq!(sim.active_status_tab(), StatusMenuTab::Map);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Map);
    assert!(!ui.wants_inventory_3d_overlay());

    // KeyL switches to MissionLog; KeyB switches to BadassRank.
    let s3 = step_key(&mut input, &mut sim, &mut ui, KeyCode::KeyL);
    assert!(s3.inventory_ui.is_some());
    assert_eq!(ui.active_status_tab(), StatusMenuTab::MissionLog);
    assert!(!ui.wants_inventory_3d_overlay());

    let s4 = step_key(&mut input, &mut sim, &mut ui, KeyCode::KeyB);
    assert!(s4.inventory_ui.is_some());
    assert_eq!(ui.active_status_tab(), StatusMenuTab::BadassRank);
    assert!(!ui.wants_inventory_3d_overlay());

    // Pressing KeyB again while already on BadassRank closes StatusMenu.
    let s5 = step_key(&mut input, &mut sim, &mut ui, KeyCode::KeyB);
    assert!(s5.inventory_ui.is_none());

    // Opening via KeyI / Tab from closed resets active tab back to Inventory.
    let s6 = step_key(&mut input, &mut sim, &mut ui, KeyCode::KeyI);
    assert!(s6.inventory_ui.is_some());
    assert_eq!(sim.active_status_tab(), StatusMenuTab::Inventory);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Inventory);
    assert!(ui.wants_inventory_3d_overlay());

    // `[` / `,` cycle backward and `]` / `.` cycle forward across all 5 tabs with wrap-around.
    let _ = step_key(&mut input, &mut sim, &mut ui, KeyCode::BracketLeft);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Map);
    let _ = step_key(&mut input, &mut sim, &mut ui, KeyCode::Comma);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::MissionLog);
    let _ = step_key(&mut input, &mut sim, &mut ui, KeyCode::BracketLeft);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::BadassRank);
    let _ = step_key(&mut input, &mut sim, &mut ui, KeyCode::BracketRight);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::MissionLog);
    let _ = step_key(&mut input, &mut sim, &mut ui, KeyCode::Period);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Map);
    let _ = step_key(&mut input, &mut sim, &mut ui, KeyCode::BracketRight);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Inventory);
    assert!(ui.wants_inventory_3d_overlay());

    // Pressing Tab while open closes StatusMenu (preserving existing toggle behavior).
    let s_closed = step_key(&mut input, &mut sim, &mut ui, KeyCode::Tab);
    assert!(s_closed.inventory_ui.is_none());
}

#[test]
fn status_menu_skills_tab_keyboard_nav_spend_respec_without_mutating_inventory() {
    use crate::inventory_movie::StatusMenuTab;
    use crate::play::ui_layer::WindowedUiLayer;
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));
    let mut ui = WindowedUiLayer::new();
    let mut seeded_level = None;

    // Open Inventory first and capture baseline Inventory state.
    input.key(KeyCode::KeyI, true, false, false);
    let open_snap = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    let inv_before = open_snap.inventory_ui.as_ref().unwrap().clone();

    // Switch to Skills via KeyK and seed preview skill points (level 1 < 5 -> 6 preview points).
    input.key(KeyCode::KeyK, true, false, false);
    let skills_snap = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let hud_lv1 = HudSnapshot {
        exp_level: Some(1),
        ..HudSnapshot::default()
    };
    sync_status_menu_views(
        &mut ui,
        &mut seeded_level,
        "Sanctuary",
        skills_snap.view,
        Some(&hud_lv1),
        skills_snap.inventory_ui.as_ref().unwrap(),
    );
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Skills);
    assert_eq!(ui.skill_tree().available_points(), HOST_PREVIEW_MIN_SKILL_POINTS);
    assert!(!ui.skill_tree().action_skill_unlocked());

    // Space unlocks Phaselock (selected by default).
    input.key(KeyCode::Space, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert!(ui.skill_tree().action_skill_unlocked());
    assert_eq!(ui.skill_tree().available_points(), HOST_PREVIEW_MIN_SKILL_POINTS - 1);

    // ArrowDown moves off Phaselock onto Tier 0 node 0; ArrowRight cycles Motion (0) -> Harmony (1).
    input.key(KeyCode::ArrowDown, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert!(!ui.skill_tree().is_action_skill_selected());
    assert_eq!(ui.skill_tree().selected_tree(), 0);
    assert_eq!(ui.skill_tree().cursor_index(), 0);

    input.key(KeyCode::ArrowRight, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(ui.skill_tree().selected_tree(), 1);

    // Enter spends 1 skill point on Harmony Tier 0 node 0.
    input.key(KeyCode::Enter, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(ui.skill_tree().points_in_tree(1), 1);
    assert_eq!(ui.skill_tree().available_points(), HOST_PREVIEW_MIN_SKILL_POINTS - 2);

    // Inventory-specific keys (Q drop, U unequip, C compare, F inspect, V fav, T junk, PageDown sort)
    // must NOT mutate Inventory state while on the Skills tab!
    for code in [
        KeyCode::KeyQ,
        KeyCode::KeyU,
        KeyCode::KeyC,
        KeyCode::KeyF,
        KeyCode::KeyV,
        KeyCode::KeyT,
        KeyCode::PageDown,
    ] {
        input.key(code, true, false, false);
    }
    let after_keys = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    let inv_after = after_keys.inventory_ui.as_ref().unwrap();
    assert_eq!(inv_after.focus, inv_before.focus);
    assert_eq!(inv_after.equipped_cursor, inv_before.equipped_cursor);
    assert_eq!(inv_after.backpack_used, inv_before.backpack_used);
    assert_eq!(inv_after.sort_mode, inv_before.sort_mode);
    assert!(!inv_after.compare_active);
    assert!(!inv_after.inspect_open);
    assert!(after_keys.loot_beams.is_empty());

    // KeyR refunds all allocated skill points.
    input.key(KeyCode::KeyR, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(ui.skill_tree().total_points_spent(), 0);
    assert_eq!(ui.skill_tree().available_points(), HOST_PREVIEW_MIN_SKILL_POINTS);
    assert!(!ui.skill_tree().action_skill_unlocked());

    // Escape closes StatusMenu from the Skills tab cleanly.
    input.key(KeyCode::Escape, true, false, false);
    let closed = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(closed.inventory_ui.is_none());
}

#[test]
fn status_menu_3d_overlay_gating_mouse_routing_and_idle_view_stability() {
    use crate::draw::DrawPlan;
    use crate::inventory_movie::{StatusMenuTab, status_tabs};
    use crate::play::ui_layer::WindowedUiLayer;
    use crate::postprocess::InventoryBackdropParams;
    use crate::render::{Drawer, Lighting};
    use winit::dpi::PhysicalPosition;
    use winit::event::{ElementState, MouseButton, WindowEvent};

    let bridge = ActionBridge::default();
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let empty_scene = crate::scene::Scene::empty(
        "synthetic",
        crate::scene::SceneAssets::new(PathBuf::new()),
    );
    let mut drawer = PlayDrawer::new(
        DrawPlan::build(&empty_scene),
        Lighting::viewer(),
        Box::new(|_| Err("no textures".into())),
        Some((1280, 720)),
        None,
        None,
        Rc::clone(&report),
    )
    .with_map_name("Sanctuary")
    .with_action_bridge(bridge.clone())
    .with_ui(WindowedUiLayer::new());

    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    inv.open(Some(0));
    let inv_view = inv
        .build_overlay_view_arc(None, 500, 12, 8, &[0; 6], &[100; 6], 0)
        .expect("open inventory view");
    let mut inspect_view = (*inv_view).clone();
    inspect_view.inspect_open = true;

    // Post-process backdrop: curved ECHO glass stays enabled on non-Inventory tabs without Inspect lingering.
    assert_eq!(
        inventory_backdrop_for_tab(Some(&inspect_view), true),
        InventoryBackdropParams::inspect()
    );
    assert_eq!(
        inventory_backdrop_for_tab(Some(&inspect_view), false),
        InventoryBackdropParams::inventory()
    );
    assert_eq!(
        inventory_backdrop_for_tab(None, false),
        InventoryBackdropParams::disabled()
    );

    // Feed an open Snapshot with live HudSnapshot mission + level + view pose.
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())));
    let mut snap = sim.step(&[], FRAME_60).unwrap();
    snap.inventory_ui = Some(Arc::clone(&inv_view));
    snap.hud = Some(HudSnapshot {
        exp_level: Some(1),
        mission_status: Some("Synthetic Mission: Inspect ECHO".to_string()),
        ..HudSnapshot::default()
    });
    drawer.snapshot(&snap);

    assert!(drawer.wants_inventory_3d_overlay());
    {
        let ui = drawer.ui().unwrap();
        assert_eq!(ui.status_tabs().map().map_name, "Sanctuary");
        assert_eq!(ui.status_tabs().mission_log().active_mission_title, "Synthetic Mission");
        assert_eq!(ui.status_tabs().mission_log().objectives.len(), 1);
        assert_eq!(ui.status_tabs().mission_log().objectives[0].label, "Inspect ECHO");
        assert_eq!(ui.skill_tree().available_points(), HOST_PREVIEW_MIN_SKILL_POINTS);
    }

    // 0-render idle stability: repeated identical paused snapshots must not bump StatusMenu revisions.
    let rev_before = drawer.ui().unwrap().status_tabs().combined_revision();
    for _ in 0..5 {
        drawer.snapshot(&snap);
    }
    assert_eq!(
        drawer.ui().unwrap().status_tabs().combined_revision(),
        rev_before,
        "identical paused StatusMenu snapshots must never churn status_tabs or skills revisions"
    );

    // Mouse click on top-bar `Skills` tab consumes click, flips `wants_inventory_3d_overlay()` to false,
    // and notifies PlayWorld via `InventoryMouseCommand::SelectStatusTab(Skills)` without Inventory cell commands.
    let skills_rect = status_tabs::default_nav_tab_rect(StatusMenuTab::Skills);
    let sx = 0.5 * (skills_rect[0] + skills_rect[2]);
    let sy = 0.5 * (skills_rect[1] + skills_rect[3]);
    #[allow(deprecated)]
    let move_ev = WindowEvent::CursorMoved {
        device_id: winit::event::DeviceId::dummy(),
        position: PhysicalPosition::new(f64::from(sx), f64::from(sy)),
    };
    #[allow(deprecated)]
    let click_ev = WindowEvent::MouseInput {
        device_id: winit::event::DeviceId::dummy(),
        state: ElementState::Pressed,
        button: MouseButton::Left,
    };
    drawer.window_event(&move_ev);
    let _ = bridge.take_inventory_mouse();
    drawer.window_event(&click_ev);
    assert_eq!(drawer.ui().unwrap().active_status_tab(), StatusMenuTab::Skills);
    assert!(!drawer.wants_inventory_3d_overlay());
    assert_eq!(
        bridge.take_inventory_mouse(),
        vec![InventoryMouseCommand::SelectStatusTab(StatusMenuTab::Skills)]
    );

    // Moving cursor on Skills tab skips Inventory cell hit-testing/hover completely.
    #[allow(deprecated)]
    let inv_area_move = WindowEvent::CursorMoved {
        device_id: winit::event::DeviceId::dummy(),
        position: PhysicalPosition::new(220.0, 320.0),
    };
    drawer.window_event(&inv_area_move);
    assert!(
        bridge.take_inventory_mouse().is_empty(),
        "non-Inventory tab cursor movement must never emit Inventory cell hover commands"
    );

    // Clicking Phaselock plate on Skills tab unlocks Phaselock and consumes click cleanly.
    let action_rect = status_tabs::action_skill_movie_rect();
    let ax = 0.5 * (action_rect[0] + action_rect[2]);
    let ay = 0.5 * (action_rect[1] + action_rect[3]);
    #[allow(deprecated)]
    let move_action = WindowEvent::CursorMoved {
        device_id: winit::event::DeviceId::dummy(),
        position: PhysicalPosition::new(f64::from(ax), f64::from(ay)),
    };
    drawer.window_event(&move_action);
    drawer.window_event(&click_ev);
    assert!(drawer.ui().unwrap().skill_tree().action_skill_unlocked());
    assert!(bridge.take_inventory_mouse().is_empty());

    // Checking `wants_inventory_3d_overlay()` across all 5 tabs.
    for tab in StatusMenuTab::ALL {
        let _ = drawer.ui_mut().unwrap().set_status_tab(tab);
        assert_eq!(drawer.wants_inventory_3d_overlay(), tab == StatusMenuTab::Inventory);
    }
}

#[test]
fn play_script_status_tab_and_skills_directives_parse_and_step() {
    use crate::inventory_movie::StatusMenuTab;
    use crate::play::script::parse_play_script;
    use crate::play::ui_layer::WindowedUiLayer;

    let script_text = "\
        status_tab mission 0.05 open mission\n\
        status_tab map 0.05 open map\n\
        status_tab inventory 0.05 open inventory\n\
        status_tab skills 0.05 open skills\n\
        skill_spend 0.05 unlock phaselock\n\
        skill_tree 2 0.05 select cataclysm\n\
        skill_cursor 0 0.05 keep cursor\n\
        skill_spend 0.05 spend cataclysm\n\
        skill_cursor 1 0.05 move cursor down\n\
        skill_respec 0.05 respec all\n\
        status_tab badass 0.05 open badass\n";
    let parsed = parse_play_script(script_text).expect("status_tab and skill_* directives must parse");
    assert_eq!(parsed.segments.len(), 11);
    assert_eq!(parsed.actions[0].status_tab, Some(StatusMenuTab::MissionLog));
    assert_eq!(parsed.actions[1].status_tab, Some(StatusMenuTab::Map));
    assert_eq!(parsed.actions[2].status_tab, Some(StatusMenuTab::Inventory));
    assert_eq!(parsed.actions[3].status_tab, Some(StatusMenuTab::Skills));
    assert!(parsed.actions[4].skill_spend);
    assert_eq!(parsed.actions[5].skill_tree, Some(2));
    assert_eq!(parsed.actions[6].skill_cursor, 0);
    assert!(parsed.actions[7].skill_spend);
    assert_eq!(parsed.actions[8].skill_cursor, 1);
    assert!(parsed.actions[9].skill_respec);
    assert_eq!(parsed.actions[10].status_tab, Some(StatusMenuTab::BadassRank));

    // Invalid script directives are rejected cleanly.
    assert!(parse_play_script("status_tab unknown").is_err());
    assert!(parse_play_script("skill_tree 3").is_err());
    assert!(parse_play_script("skill_cursor nope").is_err());

    // Step an end-to-end scripted sequence: open Skills -> unlock Phaselock -> select Cataclysm -> spend -> respec -> BadassRank.
    let run_script = parse_play_script(
        "status_tab skills 0.05\nskill_spend 0.05\nskill_tree 2 0.05\nskill_spend 0.05\n",
    )
    .unwrap();
    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()))
        .with_play_script(run_script);

    let mut ui = WindowedUiLayer::new();
    let mut seeded_level = None;
    let mut last = sim.step(&[], FRAME_60).unwrap();
    for _ in 0..40 {
        if let Some(inv_view) = last.inventory_ui.as_deref() {
            sync_status_menu_views(&mut ui, &mut seeded_level, "Sanctuary", last.view, last.hud.as_ref(), inv_view);
        }
        apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
        if last.finished {
            break;
        }
        last = sim.step(&[], FRAME_60).unwrap();
    }
    assert!(last.finished);
    assert!(last.inventory_ui.is_some());
    assert_eq!(sim.active_status_tab(), StatusMenuTab::Skills);
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Skills);
    assert!(!ui.wants_inventory_3d_overlay());
    assert!(ui.skill_tree().action_skill_unlocked());
    assert_eq!(ui.skill_tree().selected_tree(), 2);
    assert_eq!(ui.skill_tree().points_in_tree(2), 1);

    // Now run a respec + switch to BadassRank script.
    let respec_script = parse_play_script("skill_respec 0.05\nstatus_tab badass 0.05\n").unwrap();
    sim = sim.with_play_script(respec_script);
    let mut last2 = sim.step(&[], FRAME_60).unwrap();
    for _ in 0..20 {
        apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
        if last2.finished {
            break;
        }
        last2 = sim.step(&[], FRAME_60).unwrap();
    }
    assert!(last2.finished);
    assert_eq!(ui.skill_tree().total_points_spent(), 0);
    assert!(!ui.skill_tree().action_skill_unlocked());
    assert_eq!(ui.active_status_tab(), StatusMenuTab::BadassRank);
    assert!(!ui.wants_inventory_3d_overlay());
}

#[test]
fn a6_r1_regressions_skill_level_sync_inspect_clear_and_keyboard_tab_pointer_reset() {
    use crate::draw::DrawPlan;
    use crate::inventory_movie::status_tabs::StatusMenuTab;
    use crate::render::Lighting;

    // 1. `sync_status_menu_views` after spending skill points preserves spent points at the same level
    //    and grants additional earned points on level-up (8 -> 12) without resetting spent points.
    let mut ui = WindowedUiLayer::new();
    let mut seeded = None;
    let mut inv_state = InventoryState::with_starter_items(8, Vec::new());
    let _ = inv_state.open(Some(0));
    let inv_view = inv_state
        .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    let mut hud = HudSnapshot {
        exp_level: Some(8),
        ..HudSnapshot::default()
    };

    sync_status_menu_views(&mut ui, &mut seeded, "Sanctuary", None, Some(&hud), &inv_view);
    assert_eq!(ui.skill_tree().available_points(), 4, "Lv 8 earns 4 skill points (8 - 4)");

    // Spend 2 points (Phaselock + 1 Motion node).
    assert_eq!(ui.skill_tree_mut().allocate_action_skill(), Ok(1));
    assert_eq!(ui.skill_tree_mut().allocate_node(0, 0), Ok(1));
    assert_eq!(ui.skill_tree().total_points_spent(), 2);
    assert_eq!(ui.skill_tree().available_points(), 2);

    // Re-syncing at the same level (8) must NOT overwrite spent or available points.
    sync_status_menu_views(&mut ui, &mut seeded, "Sanctuary", None, Some(&hud), &inv_view);
    assert_eq!(ui.skill_tree().total_points_spent(), 2);
    assert_eq!(ui.skill_tree().available_points(), 2);

    // Leveling up to 12 (earns 8 pts total) keeps the 2 spent points and sets available to 6.
    hud.exp_level = Some(12);
    sync_status_menu_views(&mut ui, &mut seeded, "Sanctuary", None, Some(&hud), &inv_view);
    assert_eq!(ui.skill_tree().total_points_spent(), 2);
    assert_eq!(ui.skill_tree().available_points(), 6);

    // 2. Switching directly from Inventory `[F]` Inspect to Skills via `KeyK` clears `inspect_open`.
    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());

    input.key(KeyCode::KeyI, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    input.key(KeyCode::KeyF, true, false, false);
    let snap_inspect = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(
        snap_inspect.inventory_ui.as_deref().is_some_and(|v| v.inspect_open),
        "pressing F on Inventory must open Inspect"
    );

    input.key(KeyCode::KeyK, true, false, false);
    let snap_skills = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert_eq!(sim.active_status_tab(), StatusMenuTab::Skills);
    assert!(
        snap_skills.inventory_ui.as_deref().is_some_and(|v| !v.inspect_open),
        "switching directly from Inspect to Skills via KeyK must clear inspect_open"
    );

    // 3. Leaving Inventory via keyboard/script `StatusMenuAction::SetTab` in `PlayDrawer::snapshot`
    //    resets `inventory_pointer` press/drag interaction state (r1 Medium #1).
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let empty_scene = crate::scene::Scene::empty(
        "synthetic",
        crate::scene::SceneAssets::new(PathBuf::new()),
    );
    let mut drawer = PlayDrawer::new(
        DrawPlan::build(&empty_scene),
        Lighting::viewer(),
        Box::new(|_| Err("no textures".into())),
        Some((1280, 720)),
        None,
        None,
        Rc::clone(&report),
    )
    .with_action_bridge(bridge.clone())
    .with_ui(WindowedUiLayer::new());
    drawer.inventory_pointer.lmb_down = true;
    drawer.inventory_pointer.dragging = true;
    drawer.active_status_tab = StatusMenuTab::Inventory;
    bridge.push_status_menu_actions(vec![StatusMenuAction::SetTab(StatusMenuTab::Skills)]);
    drawer.snapshot(&snap_skills);
    assert_eq!(drawer.active_status_tab, StatusMenuTab::Skills);
    assert!(
        !drawer.inventory_pointer.lmb_down && !drawer.inventory_pointer.dragging,
        "keyboard/script tab switch out of Inventory must reset inventory_pointer interaction state"
    );
}

#[test]
fn skills_key_q_toggles_overview_without_dropping_inventory_and_script_directive_works() {
    use crate::inventory_movie::StatusMenuTab;
    use crate::play::script::parse_play_script;
    use crate::play::ui_layer::WindowedUiLayer;
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let mut ui = WindowedUiLayer::new();

    // Open Skills tab directly via KeyK.
    input.key(KeyCode::KeyK, true, false, false);
    let snap0 = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Skills);
    assert!(!ui.skill_tree().is_overview_mode());
    let backpack_before = snap0
        .inventory_ui
        .as_deref()
        .map(|v| v.backpack_used)
        .unwrap_or(0);
    let equipped_before = snap0
        .inventory_ui
        .as_deref()
        .map(|v| v.equipped_gear.iter().filter(|g| g.is_some()).count())
        .unwrap_or(0);

    // Pressing KeyQ while on Skills tab toggles overview mode and MUST NOT drop any Inventory item!
    input.key(KeyCode::KeyQ, true, false, false);
    let snap1 = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let actions1 = bridge.take_status_menu_actions();
    assert!(
        actions1.contains(&StatusMenuAction::SkillToggleOverview),
        "KeyQ on Skills tab must emit SkillToggleOverview, got {actions1:?}"
    );
    apply_status_menu_actions(&mut ui, &actions1);
    assert!(ui.skill_tree().is_overview_mode());
    assert_eq!(
        snap1.inventory_ui.as_deref().map(|v| v.backpack_used).unwrap_or(0),
        backpack_before,
        "KeyQ on Skills tab must not mutate Inventory backpack"
    );
    assert_eq!(
        snap1
            .inventory_ui
            .as_deref()
            .map(|v| v.equipped_gear.iter().filter(|g| g.is_some()).count())
            .unwrap_or(0),
        equipped_before,
        "KeyQ on Skills tab must not drop equipped gear"
    );

    // Second KeyQ exits overview mode cleanly.
    input.key(KeyCode::KeyQ, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert!(!ui.skill_tree().is_overview_mode());

    // `skill_overview` PlayScript directive parses and steps cleanly.
    let parsed = parse_play_script("status_tab skills 0.05\nskill_overview 0.05\n")
        .expect("skill_overview directive must parse");
    assert_eq!(parsed.segments.len(), 2);
    assert!(parsed.actions[1].skill_overview);

    let mut scripted_sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(phaselock_test_loadout())
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()))
        .with_play_script(parsed);
    let mut ui2 = WindowedUiLayer::new();
    let mut last = scripted_sim.step(&[], FRAME_60).unwrap();
    for _ in 0..20 {
        apply_status_menu_actions(&mut ui2, &bridge.take_status_menu_actions());
        if last.finished {
            break;
        }
        last = scripted_sim.step(&[], FRAME_60).unwrap();
    }
    assert!(last.finished);
    assert_eq!(ui2.active_status_tab(), StatusMenuTab::Skills);
    assert!(ui2.skill_tree().is_overview_mode());
}

#[test]
fn class_mod_bonus_sync_populates_matching_skills_without_idle_revision_churn() {
    use crate::play::ui_layer::WindowedUiLayer;

    let mut ui = WindowedUiLayer::new();
    {
        let branches = ui.skill_tree_mut().branches_mut();
        branches[0].nodes[0].id = "Synth.Suspension".to_string();
        branches[0].nodes[0].name = "Suspension".to_string();
        branches[1].nodes[0].id = "Synth.SweetRelease".to_string();
        branches[1].nodes[0].name = "Sweet Release".to_string();
        branches[2].nodes[0].id = "Synth.Helios".to_string();
        branches[2].nodes[0].name = "Helios".to_string();
    }

    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let _ = inv.open(Some(0));
    let inv_view = inv
        .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();

    let mut seeded = None;
    sync_status_menu_views(&mut ui, &mut seeded, "Sanctuary", None, None, &inv_view);
    assert_eq!(ui.skill_tree().class_mod_title(), "Chrono Binder Class Mod");
    assert_eq!(ui.skill_tree().skill_bonus("Synth.Suspension"), 2);
    assert_eq!(ui.skill_tree().skill_bonus("Synth.Helios"), 1);
    assert_eq!(ui.skill_tree().skill_bonus("Synth.SweetRelease"), 0);

    // Repeated sync with identical inventory view produces 0 revision churn.
    let rev_settled = ui.status_tabs().combined_revision();
    for _ in 0..5 {
        sync_status_menu_views(&mut ui, &mut seeded, "Sanctuary", None, None, &inv_view);
    }
    assert_eq!(
        ui.status_tabs().combined_revision(),
        rev_settled,
        "identical Class Mod sync must not bump revisions"
    );
}

#[test]
fn skills_r1_regressions_overview_blocks_edits_and_first_cursor_move_preserves_selection() {
    use crate::draw::DrawPlan;
    use crate::inventory_movie::status_tabs::{StatusMenuTab, action_skill_movie_rect};
    use crate::play::ui_layer::{StatusTabClickOutcome, WindowedUiLayer};
    use crate::render::Lighting;
    use std::sync::Arc;
    use winit::dpi::PhysicalPosition;
    use winit::event::WindowEvent;

    // 1. Medium #1: Overview mode blocks keyboard/script skill actions (`SkillSpend`,
    //    `SkillMoveCursor`, `SkillCycleTree`, `SkillSelectTree`) and fallback click allocation.
    let mut ui = WindowedUiLayer::new();
    let _ = ui.set_status_tab(StatusMenuTab::Skills);
    ui.skill_tree_mut().set_available_points(6);
    assert!(ui.skill_tree().is_action_skill_selected());
    let tree_before = ui.skill_tree().selected_tree();
    let spent_before = ui.skill_tree().total_points_spent();
    let avail_before = ui.skill_tree().available_points();

    assert!(ui.skill_tree_mut().toggle_overview());
    assert!(ui.skill_tree().is_overview_mode());

    apply_status_menu_actions(
        &mut ui,
        &[
            StatusMenuAction::SkillSpend,
            StatusMenuAction::SkillMoveCursor(1),
            StatusMenuAction::SkillCycleTree(1),
            StatusMenuAction::SkillSelectTree(2),
        ],
    );
    assert_eq!(ui.skill_tree().total_points_spent(), spent_before);
    assert_eq!(ui.skill_tree().available_points(), avail_before);
    assert_eq!(ui.skill_tree().selected_tree(), tree_before);
    assert!(ui.skill_tree().is_action_skill_selected());

    // Fallback click on the Action Skill rect must also be ignored in Overview mode.
    let action_rect = action_skill_movie_rect();
    let action_px = (action_rect[0] + action_rect[2]) * 0.5;
    let action_py = (action_rect[1] + action_rect[3]) * 0.5;
    assert_eq!(
        ui.handle_status_tab_click_outcome(action_px, action_py, (1280, 720)),
        StatusTabClickOutcome::Ignored,
        "Overview mode must ignore fallback skill-node clicks"
    );
    assert_eq!(ui.skill_tree().total_points_spent(), spent_before);

    // Exiting Overview restores keyboard spending and tree selection.
    assert!(!ui.skill_tree_mut().toggle_overview());
    apply_status_menu_actions(
        &mut ui,
        &[
            StatusMenuAction::SkillSpend,
            StatusMenuAction::SkillSelectTree(1),
        ],
    );
    assert!(ui.skill_tree().action_skill_unlocked());
    assert_eq!(ui.skill_tree().selected_tree(), 1);

    // 2. Medium #3: On a fresh Skills tab open (`last_cursor_physical_pos == None`), the
    //    initial `CursorMoved` records the cursor position without hijacking `Phaselock`
    //    selection; `Focused(false)` resets `last_cursor_physical_pos` back to `None`.
    let bridge = ActionBridge::default();
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let empty_scene = crate::scene::Scene::empty(
        "synthetic",
        crate::scene::SceneAssets::new(PathBuf::new()),
    );
    let mut ui_drawer = WindowedUiLayer::new();
    let _ = ui_drawer.set_status_tab(StatusMenuTab::Skills);
    assert!(ui_drawer.skill_tree().is_action_skill_selected());

    let mut inv_state = InventoryState::with_starter_items(8, Vec::new());
    let _ = inv_state.open(Some(0));
    let inv_view = inv_state
        .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();

    let mut drawer = PlayDrawer::new(
        DrawPlan::build(&empty_scene),
        Lighting::viewer(),
        Box::new(|_| Err("no textures".into())),
        Some((1280, 720)),
        None,
        None,
        Rc::clone(&report),
    )
    .with_action_bridge(bridge)
    .with_ui(ui_drawer);
    drawer.active_status_tab = StatusMenuTab::Skills;
    drawer.inventory_ui = Some(Arc::new(inv_view));
    assert!(drawer.last_cursor_physical_pos.is_none());

    drawer.handle_inventory_window_event(&WindowEvent::CursorMoved {
        device_id: winit::event::DeviceId::dummy(),
        position: PhysicalPosition::new(640.0, 360.0),
    });
    assert_eq!(drawer.last_cursor_physical_pos, Some((640.0, 360.0)));
    assert!(
        drawer
            .ui
            .as_ref()
            .expect("ui attached")
            .skill_tree()
            .is_action_skill_selected(),
        "initial CursorMoved on Skills tab must not hijack Phaselock selection"
    );

    drawer.handle_inventory_window_event(&WindowEvent::Focused(false));
    assert!(
        drawer.last_cursor_physical_pos.is_none(),
        "Focused(false) must clear last_cursor_physical_pos"
    );
}

fn synthetic_skill_stat(before: &str, number: &str, after: &str) -> ow_assets::skill_tree::SkillStatLine {
    ow_assets::skill_tree::SkillStatLine {
        before: before.to_string(),
        number: number.to_string(),
        after: after.to_string(),
    }
}

fn synthetic_hostile_enemy_snapshot(path: &str, location: [f32; 3]) -> WorldPawnSnapshot {
    synthetic_pawn_snapshot(path, "WillowAIPawn", PawnRole::Enemy, location)
}

fn synthetic_test_slot(damage: f64, fire_interval: f64, clip_size: i32, reload_time: f64) -> LoadoutSlot {
    let mut ws = WeaponStats::new(damage, fire_interval, Some(1.0), Some(3000.0));
    ws.clip_size = Some(clip_size);
    ws.initial_clip = Some(clip_size);
    ws.initial_total_ammo = Some(200);
    ws.reload_time = Some(reload_time);
    ws.firing_profile.speed_uu_s = 12_000.0;
    LoadoutSlot::new(
        "Test Sidearm",
        "Dahl",
        WeaponFamily::Pistol,
        "Rare",
        8,
        ws,
        crate::loadout::GestaltParts::default(),
    )
}

#[test]
fn live_maya_skills_bridge_updates_phaselock_weapon_shield_and_respec_restores_base() {
    use std::collections::BTreeMap;
    use crate::inventory_movie::status_tabs::MayaSkillTreeState;
    use crate::skill_effects::LiveMayaSkillModifiers;

    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let mut sim = PlayWorld::new(world(), mover, None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_loadout(PlayLoadout::new(vec![synthetic_test_slot(40.0, 0.25, 10, 2.0)]))
        .with_host_shield(200.0, 200.0, 4.0, 50.0);
    // Take 100 shield damage so shield is at 50% (100/200) and waiting on its 4.0 s recharge delay.
    sim.damage_host_shield(100.0);

    // Baseline check before any skills are invested.
    assert!((sim.phaselock_play().duration - PHASELOCK_DURATION_SECONDS).abs() < 1e-5);
    assert!((sim.phaselock_play().cooldown - PHASELOCK_COOLDOWN_SECONDS).abs() < 1e-5);
    assert_eq!(sim.active_gun().ammo().unwrap().clip_size, 10);
    assert!((sim.host_max_shield() - 200.0).abs() < 1e-4);
    assert!((sim.host_shield() - 100.0).abs() < 1e-4);
    assert!((sim.host_shield_recharge_delay() - 4.0).abs() < 1e-4);

    // Populate synthetic stats_by_grade on a MayaSkillTreeState (invented test values only, AGENTS.md rule 9).
    let mut tree = MayaSkillTreeState::with_points(20);
    assert_eq!(tree.allocate_action_skill(), Ok(1));
    let configure_node = |t: &mut MayaSkillTreeState,
                          branch: usize,
                          node_idx: usize,
                          id: &str,
                          rank: u8,
                          lines: Vec<ow_assets::skill_tree::SkillStatLine>| {
        let node = &mut t.branches_mut()[branch].nodes[node_idx];
        node.id = id.to_string();
        node.stats_by_grade = vec![vec![], lines.clone(), lines];
        node.rank = rank;
    };
    configure_node(
        &mut tree,
        0,
        0,
        "ward",
        1,
        vec![
            synthetic_skill_stat("Shield Capacity: ", "+25%", ""),
            synthetic_skill_stat("Shield Recharge Delay: ", "-40%", ""),
        ],
    );
    configure_node(
        &mut tree,
        0,
        1,
        "accelerate",
        1,
        vec![
            synthetic_skill_stat("Gun Damage: ", "+15%", ""),
            synthetic_skill_stat("Bullet Speed: ", "+20%", ""),
        ],
    );
    configure_node(
        &mut tree,
        0,
        2,
        "suspension",
        1,
        vec![synthetic_skill_stat("Phaselock Duration: ", "+2.0", " seconds")],
    );
    configure_node(
        &mut tree,
        0,
        3,
        "quicken",
        1,
        vec![synthetic_skill_stat("Cooldown Rate: ", "+30%", "")],
    );
    configure_node(
        &mut tree,
        2,
        0,
        "foresight",
        1,
        vec![
            synthetic_skill_stat("Magazine Size: ", "+20%", ""),
            synthetic_skill_stat("Reload Speed: ", "+25%", ""),
        ],
    );

    // Class Mod adding +1 to Ward (effective grade 2).
    let mut cm_bonuses = BTreeMap::new();
    cm_bonuses.insert("ward".to_string(), 1);
    assert!(tree.set_class_mod_context("Synthetic Test Mod", cm_bonuses));

    // Publish via ActionBridge and step PlayWorld once.
    bridge.push_skill_modifiers(LiveMayaSkillModifiers::from_skill_tree(&tree));
    sim.step(&[], FRAME_60).unwrap();

    // Verify Phaselock duration (5.0 + 2.0 = 7.0) and cooldown (13.0 / 1.3 = 10.0).
    assert!((sim.phaselock_play().duration - 7.0).abs() < 1e-4);
    assert!((sim.phaselock_play().cooldown - 10.0).abs() < 1e-4);

    // Verify weapon modifiers applied cleanly (mag 10 -> 12, damage 40 * 1.15 = 46, speed 12000 * 1.2 = 14400).
    assert_eq!(sim.active_gun().ammo().unwrap().clip_size, 12);
    assert!((sim.active_gun().effective_damage().unwrap() - 46.0).abs() < 1e-5);
    assert!((sim.active_gun().effective_firing_profile().speed_uu_s - 14_400.0).abs() < 1e-2);
    assert!((sim.active_gun().skill_modifiers().reload_speed_mult - 1.25).abs() < 1e-5);

    // Verify shield capacity scaled 200 -> 250 while preserving 50% ratio (100 -> 125) and delay
    // scaled reciprocally 4.0 / (1.0 + 0.40) = 2.8571 s (confirmed in live Borderlands2.exe).
    let expected_delay = 4.0 / 1.40;
    assert!((sim.host_max_shield() - 250.0).abs() < 1e-3);
    assert!((sim.host_shield() - 125.0).abs() < 1e-2);
    assert!((sim.host_shield_recharge_delay() - expected_delay).abs() < 1e-4);

    // Verify faster shield recharge delay works at 1x real time (damage shield -> still waiting at 2.5 s,
    // then recharging by 3.0 s for a 2.857 s delay; catches any 2x-3x double-stepping regressions).
    sim.damage_host_shield(25.0);
    let after_hit = sim.host_shield();
    for _ in 0..150 {
        sim.step(&[], FRAME_60).unwrap();
    }
    assert!(
        (sim.host_shield() - after_hit).abs() < 1e-4,
        "at 2.5 s (< 2.857 s delay), shield must NOT have started recharging yet (after_hit={after_hit}, now={})",
        sim.host_shield()
    );
    for _ in 0..30 {
        sim.step(&[], FRAME_60).unwrap();
    }
    assert!(
        sim.host_shield() > after_hit,
        "with -40% reciprocal delay (2.857 s), shield must begin recharging by 3.0 s (after_hit={after_hit}, now={})",
        sim.host_shield()
    );

    // Respec clears all ranks back to neutral and restores base Phaselock, weapon, and shield values cleanly.
    assert!(tree.refund_all() > 0);
    bridge.push_skill_modifiers(LiveMayaSkillModifiers::from_skill_tree(&tree));
    sim.step(&[], FRAME_60).unwrap();

    assert!((sim.phaselock_play().duration - PHASELOCK_DURATION_SECONDS).abs() < 1e-5);
    assert!((sim.phaselock_play().cooldown - PHASELOCK_COOLDOWN_SECONDS).abs() < 1e-5);
    assert_eq!(sim.active_gun().ammo().unwrap().clip_size, 10);
    assert!(sim.active_gun().ammo().unwrap().in_clip <= 10);
    assert!((sim.active_gun().effective_damage().unwrap() - 40.0).abs() < 1e-5);
    assert!((sim.host_max_shield() - 200.0).abs() < 1e-3);
    assert!((sim.host_shield_recharge_delay() - 4.0).abs() < 1e-4);
}

#[test]
fn wreck_activates_only_during_phaselock_and_drops_on_expiry() {
    use crate::skill_effects::LiveMayaSkillModifiers;

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let enemy = synthetic_hostile_enemy_snapshot("Test.Bandit_0", [500.0, 0.0, 82.0]);
    let mut sim = PlayWorld::new(world(), mover, None, Rc::clone(&stats))
        .with_loadout(PlayLoadout::new(vec![synthetic_test_slot(50.0, 0.2, 20, 2.0)]))
        .with_pawn_snapshots(vec![enemy]);

    // Configure Wreck (+50% fire rate, +30% gun damage during Phaselock) with a short 0.5 s Phaselock for fast test.
    sim.apply_skill_modifiers(LiveMayaSkillModifiers {
        wreck_fire_rate_bonus: 0.50,
        wreck_gun_damage_bonus: 0.30,
        phaselock_duration_add_sec: -4.5, // 5.0 - 4.5 = 0.5 s
        phaselock_unlocked: true,
        revision: 2,
        ..LiveMayaSkillModifiers::default()
    });

    // Before Phaselock: Wreck MUST NOT apply.
    assert!(!sim.phaselock_play().is_active());
    assert!((sim.active_gun().skill_modifiers().fire_rate_mult - 1.0).abs() < 1e-5);
    assert!((sim.active_gun().skill_modifiers().gun_damage_mult - 1.0).abs() < 1e-5);

    // Cast Phaselock (F) onto hostile bandit -> Wreck immediately activates!
    let mut cast = PlayActions::default();
    cast.phaselock = true;
    sim.step(&[HostCommand::PlayActions(cast)], FRAME_60).unwrap();
    assert!(sim.phaselock_play().is_active(), "Phaselock must lock the hostile enemy");
    assert!((sim.active_gun().skill_modifiers().fire_rate_mult - 1.50).abs() < 1e-5);
    assert!((sim.active_gun().skill_modifiers().gun_damage_mult - 1.30).abs() < 1e-5);
    assert!((sim.active_gun().effective_damage().unwrap() - 65.0).abs() < 1e-5);

    // Advance past 0.5 s lock duration -> Phaselock ends and Wreck drops cleanly back to 1.0x!
    for _ in 0..40 {
        sim.step(&[], FRAME_60).unwrap();
    }
    assert!(!sim.phaselock_play().is_active(), "Phaselock must finish after 0.5 s");
    assert!((sim.active_gun().skill_modifiers().fire_rate_mult - 1.0).abs() < 1e-5);
    assert!((sim.active_gun().skill_modifiers().gun_damage_mult - 1.0).abs() < 1e-5);
    assert!((sim.active_gun().effective_damage().unwrap() - 50.0).abs() < 1e-5);
}

#[test]
fn elated_sweet_release_helios_and_ruin_fire_cleanly_on_phaselock() {
    use crate::skill_effects::LiveMayaSkillModifiers;

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let enemy = synthetic_hostile_enemy_snapshot("Test.Bandit_Elemental", [500.0, 0.0, 82.0]);
    let mut sim = PlayWorld::new(world(), mover, None, Rc::clone(&stats))
        .with_loadout(PlayLoadout::new(vec![synthetic_test_slot(120.0, 0.2, 20, 2.0)]))
        .with_pawn_snapshots(vec![enemy])
        .with_host_health(100.0, 200.0);

    // Register the snapshot in target_registry on tick 1 before casting Phaselock.
    sim.step(&[], FRAME_60).unwrap();

    // Apply Elated (5%/s heal during Phaselock), Sweet Release (20% max HP burst on Phaselock kill),
    // Helios (rank 1 Fire burst), and Ruin (rank 1 Slag/Shock/Corrosive burst).
    sim.apply_skill_modifiers(LiveMayaSkillModifiers {
        phaselock_health_regen_pct: 0.05,
        phaselock_kill_heal_pct: 0.20,
        helios_rank: 1,
        ruin_rank: 1,
        phaselock_unlocked: true,
        revision: 3,
        ..LiveMayaSkillModifiers::default()
    });

    // Cast Phaselock -> triggers Helios (Fire) + Ruin (Slag/Shock/Corrosive) bursts on the locked enemy!
    let mut cast = PlayActions::default();
    cast.phaselock = true;
    sim.step(&[HostCommand::PlayActions(cast)], FRAME_60).unwrap();
    assert!(sim.phaselock_play().is_active());
    let dmg_log = sim.projectile_damage_log();
    assert!(
        dmg_log.iter().any(|e| e.element == DamageElement::Fire),
        "Helios must deal Fire lock burst damage"
    );
    assert!(
        dmg_log.iter().any(|e| e.element == DamageElement::Slag),
        "Ruin must deal Slag lock burst damage"
    );

    // Step 30 ticks (~0.5 s) while Phaselock is active -> Elated regenerates Maya's health (~5.0 HP at 1x rate,
    // NOT ~10.0 HP from double-stepping).
    let hp_after_cast = sim.host_health();
    for _ in 0..30 {
        sim.step(&[], FRAME_60).unwrap();
    }
    let gained = sim.host_health() - hp_after_cast;
    assert!(
        gained > 3.5 && gained < 6.5,
        "Elated must regenerate ~5 HP over 0.5 s at 1x tick rate, got +{gained} ({hp_after_cast} -> {})",
        sim.host_health()
    );

    // Kill the Phaselocked enemy via direct weapon fire -> Sweet Release triggers +20% max HP (+40 HP) burst heal!
    let hp_before_kill = sim.host_health();
    let mut fire = PlayInput::default();
    fire.fire = true;
    for _ in 0..10 {
        sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();
        if sim.projectile_damage_log().iter().any(|e| e.killed) {
            break;
        }
    }
    assert!(
        sim.projectile_damage_log().iter().any(|e| e.killed),
        "enemy must die under fire to test Sweet Release"
    );
    assert!(
        sim.host_health() >= (hp_before_kill + 35.0).min(200.0),
        "Sweet Release must restore ~20% max HP on Phaselocked enemy kill ({hp_before_kill} -> {})",
        sim.host_health()
    );
}

#[test]
fn play_drawer_publishes_skill_modifiers_only_when_skill_tree_revision_changes() {
    let bridge = ActionBridge::default();
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let empty_scene = crate::scene::Scene::empty(
        "synthetic",
        crate::scene::SceneAssets::new(PathBuf::new()),
    );
    let ui_drawer = WindowedUiLayer::new();
    let mut drawer = PlayDrawer::new(
        DrawPlan::build(&empty_scene),
        Lighting::viewer(),
        Box::new(|_| Err("no textures".into())),
        Some((1280, 720)),
        None,
        None,
        Rc::clone(&report),
    )
    .with_action_bridge(bridge.clone())
    .with_ui(ui_drawer);

    // First publish emits initial revision, second idle call publishes nothing (0 idle churn).
    drawer.publish_skill_modifiers_if_changed();
    let first = bridge.take_skill_modifiers().expect("initial publish expected");
    assert!(!first.phaselock_unlocked);
    drawer.publish_skill_modifiers_if_changed();
    assert!(bridge.take_skill_modifiers().is_none(), "idle revision must not republish");

    // Spending a skill point bumps revision -> next publish emits updated modifiers with phaselock_unlocked = true.
    {
        let ui = drawer.ui.as_mut().unwrap();
        ui.skill_tree_mut().set_available_points(5);
        assert_eq!(ui.skill_tree_mut().allocate_action_skill(), Ok(1));
    }
    drawer.publish_skill_modifiers_if_changed();
    let second = bridge.take_skill_modifiers().expect("revision bump must republish");
    assert!(second.phaselock_unlocked);
    assert!(second.revision > first.revision);
}

#[test]
fn sm2_r1_regressions_fleet_alive_sweet_release_once_and_shield_unequip() {
    use crate::down::DownPhase;
    use crate::inventory::GearSlotKind;
    use crate::skill_effects::LiveMayaSkillModifiers;

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let enemy = synthetic_hostile_enemy_snapshot("Test.Bandit_SingleSweet", [500.0, 0.0, 82.0]);
    let mut sim = PlayWorld::new(world(), mover, None, Rc::clone(&stats))
        .with_loadout(PlayLoadout::new(vec![synthetic_test_slot(40.0, 0.25, 10, 2.0)]))
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()))
        .with_pawn_snapshots(vec![enemy])
        .with_host_health(80.0, 200.0);

    // 1. Sync equipped starter Shield, then unequip it -> host_max_shield & host_shield drop to 0.0.
    sim.apply_skill_modifiers(LiveMayaSkillModifiers {
        move_speed_bonus: 0.30,
        phaselock_kill_heal_pct: 0.20,
        phaselock_unlocked: true,
        revision: 2,
        ..LiveMayaSkillModifiers::default()
    });
    assert!(sim.host_max_shield() > 0.0, "starter shield must populate host_max_shield");
    let base_speed = sim.standing_params.ground_speed;

    // Simulate `GameplayWorld` attached (`down_constraints_active = true`, `DownPhase::Alive`).
    sim.down_constraints_active = true;
    sim.down_constraints.phase = DownPhase::Alive;
    sim.inventory.equipped_gear[GearSlotKind::Shield.index()] = None;
    sim.sync_equipped_shield_base_stats(true);
    assert_eq!(sim.host_max_shield(), 0.0, "unequipping Shield must zero host_max_shield");
    assert_eq!(sim.host_shield(), 0.0, "unequipping Shield must zero host_shield");

    // 2. Fleet activates while `down_constraints_active && DownPhase::Alive` with no shield, and stays off while FFYL.
    assert!(
        (sim.mover.params.ground_speed - base_speed * 1.30).abs() < 1e-3,
        "Fleet must apply when Alive with GameplayWorld attached and shield depleted"
    );
    sim.down_constraints.phase = DownPhase::Downed;
    sim.mover.params.ground_speed = base_speed * 0.4;
    sim.sync_fleet_move_speed();
    assert!(
        (sim.mover.params.ground_speed - base_speed * 0.4).abs() < 1e-3,
        "Fleet must not override movement speed while downed in FFYL"
    );

    // 3. Sweet Release triggers at most once per Phaselock cast even if invoked repeatedly on the same lock.
    sim.down_constraints.phase = DownPhase::Alive;
    let mut cast = PlayActions::default();
    cast.phaselock = true;
    sim.step(&[HostCommand::PlayActions(cast)], FRAME_60).unwrap();
    assert!(sim.phaselock_play().is_active());
    let hp_before = sim.host_health();
    sim.maybe_trigger_sweet_release_heal("Test.Bandit_SingleSweet");
    let hp_after_first = sim.host_health();
    sim.maybe_trigger_sweet_release_heal("Test.Bandit_SingleSweet");
    assert!(
        (hp_after_first - (hp_before + 40.0)).abs() < 1e-3,
        "first Sweet Release trigger must heal +20% max HP"
    );
    assert!(
        (sim.host_health() - hp_after_first).abs() < 1e-4,
        "second Sweet Release call on the same Phaselock cast must not double-heal"
    );
}

#[test]
fn sm3_map_missions_and_challenges_keyboard_routing_and_input_isolation() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let mut sim = PlayWorld::new(world(), mover, None, Rc::clone(&stats))
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));

    // 1. Open directly to Map via `M` hotkey -> arrows pan, +/- zoom, Q toggles legend, Inventory untouched!
    let inv_rev_before = sim.inventory.revision;
    let mut open_map = PlayActions::default();
    open_map.ui_status_tab_hotkey = Some(StatusMenuTab::Map);
    sim.step(&[HostCommand::PlayActions(open_map)], FRAME_60).unwrap();
    assert!(sim.inventory.is_open());
    assert_eq!(sim.active_status_tab(), StatusMenuTab::Map);

    let mut map_keys = PlayActions::default();
    map_keys.ui_nav_x = 1;
    map_keys.ui_nav = -1;
    map_keys.ui_zoom = 1;
    map_keys.ui_skill_overview = true;
    map_keys.ui_drop = true; // Q also sets ui_drop; Map MUST isolate it and never drop items!
    sim.step(&[HostCommand::PlayActions(map_keys)], FRAME_60).unwrap();
    let map_actions = sim.last_status_menu_actions();
    assert!(map_actions.contains(&StatusMenuAction::MapPan { dx: 1, dy: -1 }));
    assert!(map_actions.contains(&StatusMenuAction::MapZoom(1)));
    assert!(map_actions.contains(&StatusMenuAction::MapToggleLegend));
    assert_eq!(
        sim.inventory.revision,
        inv_rev_before + 1, // only the open() bump, zero drop/nav mutation!
        "Map keys must never mutate Inventory state"
    );

    // 2. Switch to Mission Log via `L` -> Down selects next mission, Enter tracks, PageDown scrolls description.
    let mut to_missions = PlayActions::default();
    to_missions.ui_status_tab_hotkey = Some(StatusMenuTab::MissionLog);
    sim.step(&[HostCommand::PlayActions(to_missions)], FRAME_60).unwrap();
    assert_eq!(sim.active_status_tab(), StatusMenuTab::MissionLog);

    let mut ml_keys = PlayActions::default();
    ml_keys.ui_nav = 1;
    ml_keys.ui_confirm = true;
    ml_keys.ui_sort = 1; // PageDown
    sim.step(&[HostCommand::PlayActions(ml_keys)], FRAME_60).unwrap();
    let ml_actions = sim.last_status_menu_actions();
    assert!(ml_actions.contains(&StatusMenuAction::MissionMoveSelection(1)));
    assert!(ml_actions.contains(&StatusMenuAction::MissionTrackSelected));
    assert!(ml_actions.contains(&StatusMenuAction::MissionScrollDescription(
        crate::missions_movie::MISSION_DESC_SCROLL_STEP as i8
    )));

    // 3. Switch to Badass Rank via `B` -> Q toggles bonus stats, Right toggles sub-panel.
    let mut to_badass = PlayActions::default();
    to_badass.ui_status_tab_hotkey = Some(StatusMenuTab::BadassRank);
    sim.step(&[HostCommand::PlayActions(to_badass)], FRAME_60).unwrap();
    assert_eq!(sim.active_status_tab(), StatusMenuTab::BadassRank);

    let mut ch_keys = PlayActions::default();
    ch_keys.ui_skill_overview = true;
    ch_keys.ui_nav_x = 1;
    sim.step(&[HostCommand::PlayActions(ch_keys)], FRAME_60).unwrap();
    let ch_actions = sim.last_status_menu_actions();
    assert!(ch_actions.contains(&StatusMenuAction::BadassToggleBonusStats));
    assert!(ch_actions.contains(&StatusMenuAction::ChallengesTogglePanel));
}

#[test]
fn sm3_apply_status_menu_actions_sync_preservation_and_wheel_routing() {
    use crate::inventory_movie::status_tabs::ChallengesSubPanel;

    let mut ui = WindowedUiLayer::new();
    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let _ = inv.open(Some(0));
    let inv_view = inv
        .build_overlay_view(None, 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();

    // Seed multi-mission view so Mission Log selection/tracking can be exercised cleanly.
    ui.set_mission_log_view(MissionLogTabView {
        active_mission_title: "Synth One".to_string(),
        active_mission_summary: "First test mission.".to_string(),
        active_mission_level: 8,
        active_mission_reward_xp: 0,
        active_mission_reward_credits: 0,
        objectives: Vec::new(),
        tracked_missions: vec![
            MissionEntryView {
                title: "Synth One".to_string(),
                level: 8,
                completed: false,
                tracked: true,
            },
            MissionEntryView {
                title: "Synth Two".to_string(),
                level: 9,
                completed: false,
                tracked: false,
            },
        ],
        player_level: 8,
        xp_percent: 40,
    });

    // Apply Map actions & wheel zoom.
    apply_status_menu_actions(
        &mut ui,
        &[
            StatusMenuAction::SetTab(StatusMenuTab::Map),
            StatusMenuAction::MapPan { dx: 2, dy: -1 },
            StatusMenuAction::MapZoom(1),
            StatusMenuAction::MapToggleLegend,
        ],
    );
    assert_eq!(ui.active_status_tab(), StatusMenuTab::Map);
    assert_eq!(ui.status_tabs().map_pan_steps(), [2, -1]);
    assert!(ui.status_tabs().map().zoom_percent > 150.0);
    assert!(ui.status_tabs().map_legend_visible());
    let zoom_before_wheel = ui.status_tabs().map().zoom_percent;
    assert!(ui.handle_status_tab_wheel(1.0));
    assert!(ui.status_tabs().map().zoom_percent > zoom_before_wheel);

    // Apply Mission Log selection, track, scroll, and wheel.
    apply_status_menu_actions(
        &mut ui,
        &[
            StatusMenuAction::SetTab(StatusMenuTab::MissionLog),
            StatusMenuAction::MissionMoveSelection(1),
            StatusMenuAction::MissionTrackSelected,
            StatusMenuAction::MissionScrollDescription(3),
        ],
    );
    assert_eq!(ui.status_tabs().mission_selected_index(), 1);
    assert!(ui.status_tabs().mission_log().tracked_missions[1].tracked);
    assert!(!ui.status_tabs().mission_log().tracked_missions[0].tracked);
    assert_eq!(ui.status_tabs().mission_description_scroll(), (1, 3));
    assert!(ui.handle_status_tab_wheel(-1.0));
    assert_eq!(ui.status_tabs().mission_description_scroll().0, 2);

    // Apply Badass Rank [Q] toggle & panel switch.
    apply_status_menu_actions(
        &mut ui,
        &[
            StatusMenuAction::SetTab(StatusMenuTab::BadassRank),
            StatusMenuAction::BadassToggleBonusStats,
            StatusMenuAction::ChallengesTogglePanel,
        ],
    );
    assert!(!ui.status_tabs().badass_rank().bonus_stats_enabled);
    assert_eq!(ui.status_tabs().challenges_panel(), ChallengesSubPanel::Challenges);

    // On a non-Map tab (`BadassRank`), `sync_status_menu_views` with a changing player pose MUST NOT
    // churn `status_tabs` revision or trigger spurious non-Map Ruffle re-renders!
    let mut seeded = None;
    let pose = ViewPose {
        eye: [512.0, -256.0, 120.0],
        rotation: Rotator::new(0, 16384, 0),
        fly: false,
    };
    let pose_moved = ViewPose {
        eye: [768.0, 128.0, 120.0],
        rotation: Rotator::new(0, 32768, 0),
        fly: false,
    };
    let zoom_saved = ui.status_tabs().map().zoom_percent;
    sync_status_menu_views(&mut ui, &mut seeded, "Sanctuary", Some(pose), None, &inv_view);
    let rev_on_badass = ui.status_tabs().combined_revision();
    sync_status_menu_views(&mut ui, &mut seeded, "Sanctuary", Some(pose_moved), None, &inv_view);
    assert_eq!(
        ui.status_tabs().combined_revision(),
        rev_on_badass,
        "player pose changes while NOT on Map tab must produce 0 revision churn"
    );

    // Switching to `StatusMenuTab::Map` updates live player pose while preserving Map zoom, Badass [Q] toggle,
    // and multi-mission list when live HUD has no mission string — with 0 churn on repeated identical calls!
    apply_status_menu_actions(&mut ui, &[StatusMenuAction::SetTab(StatusMenuTab::Map)]);
    sync_status_menu_views(&mut ui, &mut seeded, "Sanctuary", Some(pose), None, &inv_view);
    assert!((ui.status_tabs().map().zoom_percent - zoom_saved).abs() < 1e-3);
    assert!(!ui.status_tabs().badass_rank().bonus_stats_enabled);
    assert_eq!(ui.status_tabs().mission_log().tracked_missions.len(), 2);
    assert!((ui.status_tabs().map().player_position[0] - 512.0).abs() < 0.2);

    let rev_settled = ui.status_tabs().combined_revision();
    sync_status_menu_views(&mut ui, &mut seeded, "Sanctuary", Some(pose), None, &inv_view);
    assert_eq!(
        ui.status_tabs().combined_revision(),
        rev_settled,
        "repeated sync_status_menu_views with unchanged pose on Map tab must cause 0 revision churn"
    );
}

#[test]
fn sanctuary_fire_mission_accept_range_kill_loot_turnin_end_to_end() {
    use ow_assets::mission_log::{ExtractedMissionDef, ExtractedObjectiveDef};
    use crate::play::ui_layer::bl2_hud_state_from_sim_snapshot;
    use crate::sanctuary_slice::{
        RANGE_SKIRMISHER_ID, RANGE_TARGET_DUMMY_ID, SanctuaryFireMissionStage,
        SanctuaryFireMissionState,
    };

    let def = ExtractedMissionDef {
        id: "SynthSanctuary.M_FireRange".to_string(),
        name: "Synthetic Fire Range".to_string(),
        summary: "Test synthetic range objective flow.".to_string(),
        description: "Accept from Marcus, enter range, destroy target, return.".to_string(),
        turn_in_description: Some("Return to Marcus for synthetic payout.".to_string()),
        teaser: None,
        level: 8,
        xp: 450,
        credits: 175,
        objectives: vec![
            ExtractedObjectiveDef {
                name: "GoRange".to_string(),
                progress_message: "Enter synthetic range".to_string(),
                count: 1,
                optional: false,
            },
            ExtractedObjectiveDef {
                name: "KillDummy".to_string(),
                progress_message: "Destroy range dummy".to_string(),
                count: 1,
                optional: false,
            },
        ],
    };

    // Place Marcus at +X = 180 from spawn `[0, 0, 120]` at Maya's eye height (~190) so yaw=0 aims right at him.
    let giver_loc = [180.0, 0.0, 190.0];
    // Place the firing range ahead along +X so walking forward enters the trigger sphere and aims directly at dummy.
    let range_center = [560.0, 0.0, 120.0];
    let mission = SanctuaryFireMissionState::new(Some(def), giver_loc, range_center, 180.0);

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let slot = synthetic_test_slot(80.0, 0.12, 16, 1.2);
    let loadout = PlayLoadout::new(vec![slot]);
    let mut sim = PlayWorld::new(world(), mover, None, Rc::clone(&stats))
        .with_loadout(loadout)
        .with_money(250)
        .with_sanctuary_mission(mission);

    // 1. NotStarted: aiming at Marcus yields "[E] Accept Mission"; no active HUD tracker yet; initial MissionLog view emitted once.
    let s0 = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        sim.sanctuary_mission().unwrap().stage(),
        SanctuaryFireMissionStage::NotStarted
    );
    assert_eq!(s0.interact_prompt.as_deref(), Some("[E] Accept Mission"));
    assert!(s0.mission_tracker.is_none());
    assert!(s0.mission_log_view.is_some(), "initial MissionLog view emits once on first frame");
    assert!(
        s0.mission_log_view.as_ref().unwrap().tracked_missions.is_empty(),
        "NotStarted must not populate active tracked_missions"
    );
    let s0_idle = sim.step(&[], FRAME_60).unwrap();
    assert!(
        s0_idle.mission_log_view.is_none(),
        "unchanged mission revision must emit None on idle frames (0-render cache)"
    );

    // 2. Press [E] while aiming at Marcus -> Accept: spawns dummy & skirmisher, populates MissionLogTabView & HUD tracker!
    let s_accept = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert_eq!(
        sim.sanctuary_mission().unwrap().stage(),
        SanctuaryFireMissionStage::GoToRange
    );
    assert!(
        sim.sanctuary_range()
            .combatants()
            .iter()
            .any(|c| c.id == RANGE_TARGET_DUMMY_ID && c.alive),
        "accepting Fire Mission must spawn RangeTargetDummy"
    );
    assert!(
        sim.sanctuary_range()
            .combatants()
            .iter()
            .any(|c| c.id == RANGE_SKIRMISHER_ID && c.alive),
        "accepting Fire Mission must spawn RangeSkirmisher"
    );
    let log_accept = s_accept
        .mission_log_view
        .as_ref()
        .expect("accepting must emit updated MissionLogTabView");
    assert_eq!(log_accept.active_mission_title, "Synthetic Fire Range");
    assert_eq!(log_accept.tracked_missions.len(), 1);
    let tracker_accept = s_accept
        .mission_tracker
        .as_ref()
        .expect("accepting must populate HUD mission tracker");
    assert_eq!(tracker_accept.mission, "Synthetic Fire Range");
    assert!(
        s_accept
            .status_toast
            .as_deref()
            .is_some_and(|t| t.contains("Mission Accepted")),
        "accepting must emit Mission Accepted status toast, got {:?}",
        s_accept.status_toast
    );
    // Verify Bl2HudState folding helper carries tracker and toast cleanly.
    let folded_hud = bl2_hud_state_from_sim_snapshot(&s_accept);
    assert_eq!(folded_hud.mission_tracker.as_ref(), Some(tracker_accept));
    assert_eq!(folded_hud.status_toast, s_accept.status_toast);

    // 3. Walk forward into the firing range trigger sphere -> GoToRange transitions to KillTargetWithFire.
    let mut forward_in = PlayInput::default();
    forward_in.forward = true;
    let mut reached_range = false;
    for _ in 0..120 {
        let _ = sim.step(&[HostCommand::Play(forward_in)], FRAME_60).unwrap();
        if sim.sanctuary_mission().unwrap().stage() == SanctuaryFireMissionStage::KillTargetWithFire {
            reached_range = true;
            break;
        }
    }
    assert!(reached_range, "walking into range zone must advance GoToRange -> KillTargetWithFire");
    let _ = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();

    // 4. Aim directly at RangeTargetDummy and fire Maya's weapon until killed -> ReadyToTurnIn + weapon loot drop!
    let dummy_loc = sim
        .sanctuary_range()
        .combatants()
        .iter()
        .find(|c| c.id == RANGE_TARGET_DUMMY_ID)
        .unwrap()
        .location;
    // Aim pitch slightly down toward dummy center (location.z = 120, eye.z ~ 190).
    let eye = sim.mover().eye();
    let dx = dummy_loc[0] - eye[0];
    let dy = dummy_loc[1] - eye[1];
    let dz = dummy_loc[2] - eye[2];
    let horiz = ow_core::num::sqrt_f64(dx * dx + dy * dy).max(1.0);
    let pitch_units = (ow_core::num::atan2_f64(dz, horiz) * (32768.0 / std::f64::consts::PI)).round() as i32;
    let yaw_units = (ow_core::num::atan2_f64(dy, dx) * (32768.0 / std::f64::consts::PI)).round() as i32;
    let cur_view = sim.mover().view;
    let mut aim_and_fire = PlayInput::default();
    aim_and_fire.yaw = yaw_units - cur_view.yaw;
    aim_and_fire.pitch = pitch_units - cur_view.pitch;
    aim_and_fire.fire = true;
    let _ = sim.step(&[HostCommand::Play(aim_and_fire)], FRAME_60).unwrap();

    let mut hold_fire = PlayInput::default();
    hold_fire.fire = true;
    let mut ready_snap = None;
    for _ in 0..45 {
        let snap = sim.step(&[HostCommand::Play(hold_fire)], FRAME_60).unwrap();
        if sim.sanctuary_mission().unwrap().stage() == SanctuaryFireMissionStage::ReadyToTurnIn {
            ready_snap = Some(snap);
            break;
        }
    }
    let ready_snap = ready_snap.expect("shooting RangeTargetDummy must kill it and advance to ReadyToTurnIn");
    assert!(
        sim.sanctuary_range()
            .combatants()
            .iter()
            .find(|c| c.id == RANGE_TARGET_DUMMY_ID)
            .is_some_and(|c| !c.alive),
        "RangeTargetDummy must be dead"
    );
    assert!(
        !sim.loot().pickups().is_empty(),
        "killing RangeTargetDummy must spawn a ground weapon pickup"
    );
    assert!(
        !ready_snap.loot_beams.is_empty(),
        "ground weapon drop must publish a Borderlands rarity light beam"
    );
    assert!(
        ready_snap.mission_tracker.as_ref().is_some_and(|t| t.turn_in),
        "HUD mission tracker must flip turn_in=true on ReadyToTurnIn"
    );
    assert!(
        ready_snap
            .status_toast
            .as_deref()
            .is_some_and(|t| t.contains("Objective Complete")),
        "killing range target must emit Objective Complete toast, got {:?}",
        ready_snap.status_toast
    );

    // 5. Return to Marcus (walk back to within 350 uu of giver_loc, aim at Marcus) and press [E] to Turn In!
    let mut back_in = PlayInput::default();
    back_in.back = true;
    for _ in 0..120 {
        let _ = sim.step(&[HostCommand::Play(back_in)], FRAME_60).unwrap();
        if (sim.mover().location[0] - 0.0).abs() < 40.0 {
            break;
        }
    }
    // Re-center aim straight toward Marcus at +X.
    let eye2 = sim.mover().eye();
    let dx2 = giver_loc[0] - eye2[0];
    let dy2 = giver_loc[1] - eye2[1];
    let dz2 = giver_loc[2] - eye2[2];
    let horiz2 = ow_core::num::sqrt_f64(dx2 * dx2 + dy2 * dy2).max(1.0);
    let pitch2 = (ow_core::num::atan2_f64(dz2, horiz2) * (32768.0 / std::f64::consts::PI)).round() as i32;
    let yaw2 = (ow_core::num::atan2_f64(dy2, dx2) * (32768.0 / std::f64::consts::PI)).round() as i32;
    let cur_view2 = sim.mover().view;
    let mut reaim = PlayInput::default();
    reaim.yaw = yaw2 - cur_view2.yaw;
    reaim.pitch = pitch2 - cur_view2.pitch;
    let s_pre_turnin = sim.step(&[HostCommand::Play(reaim)], FRAME_60).unwrap();
    assert_eq!(s_pre_turnin.interact_prompt.as_deref(), Some("[E] Turn In Mission"));

    let money_before = sim.player_money();
    let pickups_before_turnin = sim.loot().pickups().len();
    let s_turnin = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert_eq!(
        sim.sanctuary_mission().unwrap().stage(),
        SanctuaryFireMissionStage::Complete
    );
    assert_eq!(
        sim.player_money(),
        money_before + 175,
        "turning in Fire Mission must grant extracted reward_credits"
    );
    assert!(
        sim.loot().pickups().len() > pickups_before_turnin,
        "turning in Fire Mission must drop reward weapon pickup"
    );
    assert!(
        s_turnin
            .status_toast
            .as_deref()
            .is_some_and(|t| t.contains("Mission Complete") && t.contains("+$175")),
        "turn-in must emit reward toast, got {:?}",
        s_turnin.status_toast
    );
    assert!(
        s_turnin.mission_tracker.is_none(),
        "completed mission must clear active HUD tracker"
    );
    assert!(
        s_turnin
            .mission_log_view
            .as_ref()
            .is_some_and(|v| v.tracked_missions.len() == 1 && v.tracked_missions[0].completed),
        "MissionLogTabView must reflect completed state"
    );
}

#[test]
fn host_play_down_ffyl_second_wind_and_new_u_respawn_end_to_end() {
    use crate::down::{HostPlayDownConfig, HostPlayDownRuntime, SECOND_WIND_HEALTH_FRACTION, SECOND_WIND_SHIELD_FRACTION};
    use crate::play::ui_layer::bl2_hud_state_from_sim_snapshot;
    use crate::sanctuary_slice::{
        RANGE_SKIRMISHER_ID, SanctuaryRangeCombatState, SanctuaryRangeCombatant,
    };

    let station_loc = [-320.0, 140.0, 120.0];
    let station_rot = Rotator::new(0, 16384, 0);
    let down_cfg = HostPlayDownConfig {
        base_ffyl_duration_sec: 1.0,
        min_ffyl_duration_sec: 0.5,
        ffyl_decay_per_down_sec: 0.25,
        bleed_out_anim_sec: 0.25,
        respawn_hold_sec: 0.25,
        rerez_duration_sec: 0.25,
        second_wind_flash_sec: 0.6,
        respawn_station_location: station_loc,
        respawn_station_rotation: station_rot,
        ..HostPlayDownConfig::default()
    };

    // Place a fast-firing hostile skirmisher directly ahead along +X so Maya takes shield -> health -> FFYL damage,
    // and can shoot it while downed to trigger Second Wind!
    let mut skirmisher = SanctuaryRangeCombatant::new_hostile_skirmisher([260.0, 0.0, 120.0]);
    skirmisher.hp = 60.0;
    skirmisher.max_hp = 60.0;
    skirmisher.attack_interval_sec = 0.05;
    skirmisher.attack_cooldown_sec = 0.05;
    skirmisher.attack_damage = 80.0;
    let mut range = SanctuaryRangeCombatState::empty();
    range.spawn_combatant(skirmisher);

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let standing_speed_fraction = mover.params.speed_fraction;
    let standing_eye_h = mover.params.base_eye_height;

    let slot = synthetic_test_slot(90.0, 0.12, 12, 1.2);
    let mut sim = PlayWorld::new(world(), mover, None, Rc::clone(&stats))
        .with_loadout(PlayLoadout::new(vec![slot]))
        .with_host_health(100.0, 100.0)
        .with_host_shield(60.0, 60.0, 4.0, 20.0)
        .with_sanctuary_range(range)
        .with_host_down_runtime(HostPlayDownRuntime::new(down_cfg));

    // 1. First hostile hit (80 dmg): absorbs all 60 shield + spills 20 into health -> 0 shield, 80 health, still Alive.
    for _ in 0..4 {
        let _ = sim.step(&[], FRAME_60).unwrap();
        if sim.host_health() < 100.0 {
            break;
        }
    }
    assert!(
        sim.host_shield() <= 1e-3,
        "first 80 dmg hit must deplete 60 shield, got {}",
        sim.host_shield()
    );
    assert!(
        (sim.host_health() - 80.0).abs() < 1e-2,
        "remaining 20 dmg must spill into health (80 HP), got {}",
        sim.host_health()
    );
    assert_eq!(sim.host_down().phase(), DownPhase::Alive);

    // 2. Second hostile hit (80 dmg): drops health to 0 -> enters FFYL (DownPhase::Downed) with crawl constraints!
    let mut ffyl_snap = None;
    for _ in 0..8 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        if snap.down_phase == DownPhase::Downed {
            ffyl_snap = Some(snap);
            break;
        }
    }
    let ffyl_snap = ffyl_snap.expect("lethal hostile attack must transition Maya into FFYL");
    assert_eq!(sim.host_down().phase(), DownPhase::Downed);
    assert_eq!(sim.host_health(), 0.0);
    assert!(
        ffyl_snap.ffyl_remaining_ratio.is_some_and(|r| r > 0.0 && r <= 1.0),
        "FFYL snapshot must carry remaining ratio in (0, 1], got {:?}",
        ffyl_snap.ffyl_remaining_ratio
    );
    assert!(
        sim.mover().params.speed_fraction < standing_speed_fraction,
        "FFYL must apply lowered crawl speed_fraction"
    );
    assert!(
        sim.mover().params.base_eye_height < standing_eye_h,
        "FFYL must apply lowered eye height"
    );
    assert!(
        sim.down_constraints().allow_fire,
        "firing must stay enabled during FFYL"
    );
    assert!(
        ffyl_snap
            .status_toast
            .as_deref()
            .is_some_and(|t| t.contains("FIGHT FOR YOUR LIFE")),
        "entering FFYL must emit status toast, got {:?}",
        ffyl_snap.status_toast
    );
    let ffyl_hud = bl2_hud_state_from_sim_snapshot(&ffyl_snap);
    assert_eq!(ffyl_hud.down_phase, DownPhase::Downed);
    assert_eq!(ffyl_hud.ffyl_remaining_ratio, ffyl_snap.ffyl_remaining_ratio);
    assert!(!crate::overlay::rects_down_state_overlay(
        1280,
        720,
        ffyl_snap.down_phase,
        ffyl_snap.ffyl_remaining_ratio,
        ffyl_snap.second_wind_active,
    )
    .is_empty());

    // 3. While downed in FFYL, fire Maya's weapon at the skirmisher -> kills it and triggers SECOND WIND!
    let shots_before = stats.borrow().shots.len();
    let mut fire_in = PlayInput::default();
    fire_in.fire = true;
    let mut sw_snap = None;
    for _ in 0..20 {
        let snap = sim.step(&[HostCommand::Play(fire_in)], FRAME_60).unwrap();
        if snap.second_wind_active {
            sw_snap = Some(snap);
            break;
        }
    }
    let sw_snap = sw_snap.expect("killing range enemy during FFYL must trigger Second Wind");
    assert!(
        stats.borrow().shots.len() > shots_before,
        "weapon must actually fire while in FFYL"
    );
    assert!(
        sim.sanctuary_range()
            .combatants()
            .iter()
            .find(|c| c.id == RANGE_SKIRMISHER_ID)
            .is_some_and(|c| !c.alive),
        "skirmisher must be killed by Maya's FFYL shot"
    );
    assert_eq!(sw_snap.down_phase, DownPhase::Alive);
    assert!(sw_snap.second_wind_active);
    assert!(sw_snap.ffyl_remaining_ratio.is_none());
    assert!(
        (sim.host_health() - 100.0 * SECOND_WIND_HEALTH_FRACTION).abs() < 1e-2,
        "Second Wind must restore 25% max HP, got {}",
        sim.host_health()
    );
    // Shield starts at 90% max shield and may recharge a fraction of a tick on the same step.
    assert!(
        sim.host_shield() >= 60.0 * SECOND_WIND_SHIELD_FRACTION - 0.1,
        "Second Wind must restore 90% max shield, got {}",
        sim.host_shield()
    );
    assert!(
        (sim.mover().params.speed_fraction - standing_speed_fraction).abs() < 1e-3,
        "Second Wind must restore standing speed_fraction"
    );
    let sw_hud = bl2_hud_state_from_sim_snapshot(&sw_snap);
    assert!(sw_hud.second_wind_active);

    // 4. Second down (via hostile respawned skirmisher) -> full bleed-out -> New-U Respawn teleports Mover,
    //    restores full health & shield, and increments stats.respawns!
    let mut lethal_skirm = SanctuaryRangeCombatant::new_hostile_skirmisher([260.0, 0.0, 120.0]);
    lethal_skirm.attack_interval_sec = 0.05;
    lethal_skirm.attack_cooldown_sec = 0.05;
    lethal_skirm.attack_damage = 500.0;
    let mut range2 = SanctuaryRangeCombatState::empty();
    range2.spawn_combatant(lethal_skirm);
    let mut sim = sim.with_sanctuary_range(range2);
    let _ = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();

    let mut saw_downed_again = false;
    let mut saw_bleeding_or_respawning = false;
    let mut respawn_snap = None;
    for _ in 0..160 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        if snap.down_phase == DownPhase::Downed {
            saw_downed_again = true;
        }
        if matches!(snap.down_phase, DownPhase::BleedingOut | DownPhase::Respawning) {
            saw_bleeding_or_respawning = true;
        }
        if stats.borrow().respawns >= 1 {
            respawn_snap = Some(snap);
            break;
        }
    }
    assert!(saw_downed_again, "second lethal attack must enter FFYL again");
    assert!(saw_bleeding_or_respawning, "full FFYL expiry must pass through BleedingOut/Respawning");
    let respawn_snap = respawn_snap.expect("New-U reconstruction must complete and increment stats.respawns");
    assert_eq!(stats.borrow().respawns, 1);
    assert_eq!(sim.host_down().respawn_count(), 1);
    assert_eq!(respawn_snap.down_phase, DownPhase::Alive);
    assert!(
        (sim.mover().location[0] - station_loc[0]).abs() < 1.0
            && (sim.mover().location[1] - station_loc[1]).abs() < 1.0,
        "New-U respawn must teleport Mover to station {:?}, got {:?}",
        station_loc,
        sim.mover().location
    );
    assert!(
        (sim.host_health() - 100.0).abs() < 1e-2,
        "New-U respawn must restore full health, got {}",
        sim.host_health()
    );
    assert!(
        (sim.host_shield() - 60.0).abs() < 1e-2,
        "New-U respawn must restore full shield, got {}",
        sim.host_shield()
    );
    assert_eq!(
        respawn_snap.status_toast, None,
        "stale FFYL toast must clear upon entering ReMaterializing"
    );
    assert!(
        matches!(sim.host_down().respawn_stage(), crate::down::RespawnStage::ReMaterializing { .. }),
        "New-U handoff must enter ReMaterializing stage"
    );
    // Advance through 0.25 s ReMaterializing -> PostArrivalCostNotice emits one-shot RespawnCostNotice.
    for _ in 0..25 {
        let _ = sim.step(&[], FRAME_60).unwrap();
        if sim.last_respawn_cost_notice().is_some() {
            break;
        }
    }
    assert!(
        sim.last_respawn_cost_notice().is_some(),
        "completing ReMaterializing must emit post-arrival Reconstruction notice"
    );
}

#[test]
fn sanctuary_slice_play_script_directives_drive_mission_and_down_loop() {
    use crate::play::script::parse_play_script;
    use crate::sanctuary_slice::{SanctuaryFireMissionStage, SanctuaryFireMissionState};

    let script = parse_play_script(
        "\
mission_accept 0.05
mission_go_range 0.05
mission_kill_target 0.05
mission_turn_in 0.05
spawn_range_targets 0.05
force_down 0.05
second_wind 0.05
",
    )
    .expect("script parses");

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let mut sim = PlayWorld::new(world(), mover, None, Rc::clone(&stats))
        .with_sanctuary_mission(SanctuaryFireMissionState::from_definition(None))
        .with_play_script(script);

    let mut saw_accept = false;
    let mut saw_range = false;
    let mut saw_ready = false;
    let mut saw_complete = false;
    let mut saw_downed = false;
    let mut saw_second_wind = false;

    for _ in 0..80 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        match sim.sanctuary_mission().unwrap().stage() {
            SanctuaryFireMissionStage::GoToRange => saw_accept = true,
            SanctuaryFireMissionStage::KillTargetWithFire => saw_range = true,
            SanctuaryFireMissionStage::ReadyToTurnIn => saw_ready = true,
            SanctuaryFireMissionStage::Complete => saw_complete = true,
            SanctuaryFireMissionStage::NotStarted => {}
        }
        if snap.down_phase == DownPhase::Downed {
            saw_downed = true;
        }
        if snap.second_wind_active {
            saw_second_wind = true;
        }
        if snap.finished {
            break;
        }
    }

    assert!(saw_accept, "mission_accept directive must advance to GoToRange");
    assert!(saw_range, "mission_go_range directive must advance to KillTargetWithFire");
    assert!(saw_ready, "mission_kill_target directive must advance to ReadyToTurnIn");
    assert!(saw_complete, "mission_turn_in directive must advance to Complete");
    assert!(saw_downed, "force_down directive must enter DownPhase::Downed");
    assert!(saw_second_wind, "second_wind directive must trigger Second Wind");
    assert_eq!(sim.host_down().phase(), DownPhase::Alive);
    assert!(!sim.loot().pickups().is_empty(), "mission_kill_target must spawn loot");
}

#[test]
fn ffyl_and_second_wind_hud_state_and_overlay_gating_avoid_duplicate_banners() {
    // 1. `build_bl2_hud_state_from_snapshot` supplies explicit FFYL / Second Wind titles for
    //    Scaleform `p1.dying1.fight` and `p1.secondwind.inner.text1/2` so SWF placeholder text
    //    is never left onscreen, while leaving Alive state untouched.
    let alive = build_bl2_hud_state_from_snapshot(None, None, None, DownPhase::Alive, None, false, None, None, None);
    assert_eq!(alive.injured_title, None);
    assert_eq!(alive.second_wind_text, None);

    let downed = build_bl2_hud_state_from_snapshot(
        None,
        None,
        None,
        DownPhase::Downed,
        Some(0.75),
        false,
        Some("FIGHT FOR YOUR LIFE!"),
        None,
        None,
    );
    assert_eq!(downed.injured_title.as_deref(), Some("FIGHT FOR YOUR LIFE!"));
    assert_eq!(downed.injured_tip, None);
    assert_eq!(downed.ffyl_remaining_ratio, Some(0.75));
    assert_eq!(downed.second_wind_text, None);

    let sw = build_bl2_hud_state_from_snapshot(
        None,
        None,
        None,
        DownPhase::Alive,
        None,
        true,
        Some("Mission Complete: Synth (+17 XP)"),
        None,
        None,
    );
    assert_eq!(sw.injured_title, None);
    assert_eq!(sw.second_wind_text.as_deref(), Some("SECOND WIND!"));

    // BleedingOut and VM-driven `HudSnapshot.down_phase == Downed` (while host down_phase == Alive)
    // also supply the explicit FFYL title so `p1.dying1.fight` never shows placeholder text.
    let bleeding = build_bl2_hud_state_from_snapshot(
        None,
        None,
        None,
        DownPhase::BleedingOut,
        Some(0.0),
        false,
        Some("NEW-U RECONSTRUCTION..."),
        None,
        None,
    );
    assert_eq!(bleeding.injured_title.as_deref(), Some("FIGHT FOR YOUR LIFE!"));

    let vm_down_hud = HudSnapshot {
        down_phase: DownPhase::Downed,
        bleedout_remaining: 0.4,
        ..HudSnapshot::default()
    };
    let vm_down = build_bl2_hud_state_from_snapshot(
        Some(&vm_down_hud),
        None,
        None,
        DownPhase::Alive,
        None,
        false,
        None,
        None,
        None,
    );
    assert_eq!(vm_down.down_phase, DownPhase::Downed);
    assert_eq!(vm_down.injured_title.as_deref(), Some("FIGHT FOR YOUR LIFE!"));

    // 2. When Scaleform `bl2_hud_ready` is true during `Downed` (even with `second_wind_active`
    //    or whitespace/case variants), suppress BOTH the fallback FFYL banner and redundant toasts,
    //    while still showing distinct mission toasts and ignoring blank toasts.
    let mut r_native_ffyl = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_native_ffyl,
        1280,
        720,
        DownPhase::Downed,
        Some(0.6),
        false,
        Some("  fight for your life!  "),
        true,
    );
    assert!(
        r_native_ffyl.is_empty(),
        "native BL2 HUD owns FFYL banner and should not stack fallback bar or duplicate toast"
    );

    let mut r_native_downed_sw = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_native_downed_sw,
        1280,
        720,
        DownPhase::Downed,
        Some(0.6),
        true,
        Some("   "),
        true,
    );
    assert!(
        r_native_downed_sw.is_empty(),
        "native BL2 HUD suppresses fallback banner even when Downed + second_wind_active and ignores blank toast"
    );

    let mut r_native_ffyl_mission = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_native_ffyl_mission,
        1280,
        720,
        DownPhase::Downed,
        Some(0.6),
        false,
        Some("Firing Range Reached"),
        true,
    );
    assert!(
        r_native_ffyl_mission.is_empty(),
        "real BL2 native HUD suppresses fake host status-toast boxes (NATIVE_HUD_RING_AND_NOTIFICATIONS.md)"
    );

    // 3. When Scaleform HUD is NOT ready, fallback FFYL bar still renders (without duplicating the toast),
    //    including when Downed + second_wind_active are simultaneously true.
    let mut r_fallback_ffyl = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_fallback_ffyl,
        1280,
        720,
        DownPhase::Downed,
        Some(0.6),
        true,
        Some("  FIGHT FOR YOUR LIFE! "),
        false,
    );
    let expected_ffyl_only =
        crate::overlay::rects_down_state_overlay(1280, 720, DownPhase::Downed, Some(0.6), true);
    assert_eq!(r_fallback_ffyl.len(), expected_ffyl_only.len());

    // 4. BleedingOut & Respawning (Wave 2): BL2 displays zero fake "NEW-U RECONSTRUCTION..." toast
    //    or banner over the Death Camera / blue wormhole tunnel (`13_real_new_u_tunnel.png`), while
    //    still suppressing "FIGHT FOR YOUR LIFE!".
    let mut r_bleed_native = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_bleed_native,
        1280,
        720,
        DownPhase::BleedingOut,
        Some(0.0),
        false,
        Some("NEW-U RECONSTRUCTION..."),
        true,
    );
    assert!(
        r_bleed_native.is_empty(),
        "fake NEW-U RECONSTRUCTION... toast must stay suppressed during BleedingOut"
    );

    let mut r_bleed_native_ffyl_toast = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_bleed_native_ffyl_toast,
        1280,
        720,
        DownPhase::BleedingOut,
        Some(0.0),
        false,
        Some("FIGHT FOR YOUR LIFE!"),
        true,
    );
    assert!(r_bleed_native_ffyl_toast.is_empty());

    let mut r_bleed_fallback = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_bleed_fallback,
        1280,
        720,
        DownPhase::BleedingOut,
        Some(0.0),
        false,
        Some("  new-u reconstruction... "),
        false,
    );
    let expected_bleed_fallback =
        crate::overlay::rects_down_state_overlay(1280, 720, DownPhase::BleedingOut, Some(0.0), false);
    assert_eq!(r_bleed_fallback.len(), expected_bleed_fallback.len());

    // 5. Respawning ("NEW-U RECONSTRUCTION...") renders even with `bl2_hud_ready == true`
    //    (`p1.dying1` is `"off"`), suppressing its duplicate toast (case/whitespace-insensitive).
    let mut r_respawn = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_respawn,
        1280,
        720,
        DownPhase::Respawning,
        None,
        false,
        Some("  new-u reconstruction... "),
        true,
    );
    let expected_respawn =
        crate::overlay::rects_down_state_overlay(1280, 720, DownPhase::Respawning, None, false);
    assert_eq!(r_respawn.len(), expected_respawn.len());

    // 6. Second Wind: when `bl2_hud_ready == true`, native `p1.secondwind` owns the banner so both
    //    the fallback gold box and redundant "SECOND WIND!" toast are suppressed (including after
    //    `second_wind_active` expires while the 3.5 s toast timer is still ticking), while a distinct
    //    mission toast still renders; when `bl2_hud_ready == false`, the fallback gold banner renders.
    let mut r_sw_native_dup = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_sw_native_dup,
        1280,
        720,
        DownPhase::Alive,
        None,
        true,
        Some("Second Wind!"),
        true,
    );
    assert!(
        r_sw_native_dup.is_empty(),
        "native BL2 HUD `p1.secondwind` owns Second Wind banner without fallback box or duplicate toast"
    );

    let mut r_sw_post_flash = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_sw_post_flash,
        1280,
        720,
        DownPhase::Alive,
        None,
        false,
        Some("  Second Wind!  "),
        true,
    );
    assert!(
        r_sw_post_flash.is_empty(),
        "lingering SECOND WIND! status_toast must not pop in after second_wind_active expires"
    );

    let mut r_sw_native_mission = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_sw_native_mission,
        1280,
        720,
        DownPhase::Alive,
        None,
        true,
        Some("Mission Complete: Synth (+17 XP)"),
        true,
    );
    assert!(
        r_sw_native_mission.is_empty(),
        "native BL2 HUD suppresses host status-toast bars completely"
    );

    let mut r_fallback_mission = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_fallback_mission,
        1280,
        720,
        DownPhase::Alive,
        None,
        false,
        Some("Mission Complete: Synth (+17 XP)"),
        false,
    );
    let expected_mission_toast =
        crate::overlay::rects_status_toast(1280, 720, "Mission Complete: Synth (+17 XP)");
    assert_eq!(r_fallback_mission.len(), expected_mission_toast.len());

    let mut r_sw_fallback = Vec::new();
    append_down_and_toast_overlay_rects(
        &mut r_sw_fallback,
        1280,
        720,
        DownPhase::Alive,
        None,
        true,
        Some("SECOND WIND!"),
        false,
    );
    let expected_sw = crate::overlay::rects_down_state_overlay(1280, 720, DownPhase::Alive, None, true);
    assert_eq!(r_sw_fallback.len(), expected_sw.len());
}

#[test]
fn menu_sm1_mission_rewards_and_extracted_challenges_flow_into_status_tabs() {
    use ow_assets::challenges::{ExtractedChallengeDef, ExtractedChallengeLevel};
    use ow_assets::mission_log::ExtractedMissionDef;
    use crate::inventory_movie::status_tabs::BadassRankTabView;
    use crate::sanctuary_slice::{SanctuaryFireMissionStage, SanctuaryFireMissionState};

    let mut mission = SanctuaryFireMissionState::from_definition(Some(ExtractedMissionDef {
        id: "Synth.M_Rewards".to_string(),
        name: "Synth Rewards Check".to_string(),
        summary: "Verify mission XP and credits reach MissionLogTabView.".to_string(),
        description: "Synthetic test mission.".to_string(),
        turn_in_description: None,
        teaser: None,
        level: 8,
        xp: 540,
        credits: 215,
        objectives: Vec::new(),
    }));
    mission.force_stage(SanctuaryFireMissionStage::GoToRange);

    let log_view = mission.to_mission_log_view();
    assert_eq!(log_view.active_mission_reward_xp, 540);
    assert_eq!(log_view.active_mission_reward_credits, 215);

    let records = crate::missions_movie::mission_records_from_tab_view(&log_view);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].xp, 540);
    assert_eq!(records[0].credits, 215);

    let mut badass = BadassRankTabView::default();
    badass.with_extracted_challenges(&[
        ExtractedChallengeDef {
            object_path: "Synth.CatA.C1".to_string(),
            name: "Synth Challenge One".to_string(),
            description: "Synthetic challenge description.".to_string(),
            category: "Synth Category".to_string(),
            levels: vec![
                ExtractedChallengeLevel {
                    goal_value: 5,
                    reward_points: 1,
                },
                ExtractedChallengeLevel {
                    goal_value: 20,
                    reward_points: 5,
                },
            ],
        },
        ExtractedChallengeDef {
            object_path: "Synth.CatA.C2".to_string(),
            name: "Synth Challenge Two".to_string(),
            description: "Second synthetic challenge.".to_string(),
            category: "Synth Category".to_string(),
            levels: vec![ExtractedChallengeLevel {
                goal_value: 10,
                reward_points: 10,
            }],
        },
    ]);
    assert_eq!(badass.challenges_total, 2);
    assert_eq!(badass.challenges.len(), 2);
    assert_eq!(badass.challenges[0].max_tiers, 2);
    assert_eq!(badass.challenges[0].goal, 5);
    assert_eq!(badass.challenges[0].reward_points, 1);

    let mut ui = WindowedUiLayer::new();
    assert!(ui.set_badass_rank_view(badass));
    assert_eq!(ui.status_tabs().badass_rank().challenges_total, 2);
    assert!(ui.status_tabs_mut().move_challenge_selection(1));
    assert_eq!(ui.status_tabs().challenge_selected_index(), 1);
}

#[test]
fn wave2_ffyl_postprocess_smooth_camera_drop_give_up_death_cam_and_new_u_fee() {
    use crate::down::{HOST_PLAY_GIVE_UP_HOLD_SEC, HostPlayDownConfig, HostPlayDownRuntime, STANDING_EYE_HEIGHT, FFYL_EYE_HEIGHT};
    use crate::play::script::parse_play_script;

    // 1. Live smooth knock-down eye drop (zero single-frame snap), progressive post-process,
    //    Give Up [E] hold progress tip, Death Camera pull-back, and 7% New-U cash fee deduction.
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let down_cfg = HostPlayDownConfig {
        base_ffyl_duration_sec: 12.0,
        bleed_out_anim_sec: 1.0,
        respawn_hold_sec: 0.5,
        respawn_station_location: [500.0, 200.0, 100.0],
        respawn_station_rotation: Rotator::new(0, 8192, 0),
        ..HostPlayDownConfig::default()
    };
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_host_down_runtime(HostPlayDownRuntime::new(down_cfg));
    sim.set_player_money(1000);

    // Baseline standing snapshot has neutral post-process and standing eye height.
    let s0 = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(s0.down_phase, DownPhase::Alive);
    assert_eq!(s0.down_post_process, crate::postprocess::DownPostProcessParams::default());
    assert!((s0.down_camera.eye_height_uu - STANDING_EYE_HEIGHT).abs() < 1e-3);
    assert_eq!(s0.injured_tip, None);
    let standing_eye_z = s0.view.unwrap().eye[2];

    // Force down via script: verify smooth eye drop (no instant snap to 28 uu) and Dutch roll.
    let mut sim_down = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_host_down_runtime(HostPlayDownRuntime::new(HostPlayDownConfig {
            base_ffyl_duration_sec: 12.0,
            bleed_out_anim_sec: 1.0,
            respawn_hold_sec: 0.5,
            rerez_duration_sec: 0.25,
            respawn_station_location: [500.0, 200.0, 100.0],
            respawn_station_rotation: Rotator::new(0, 8192, 0),
            ..HostPlayDownConfig::default()
        }))
        .with_play_script(parse_play_script("force_down\nwait 0.5\ngive_up\nwait 0.5\nwait 1.6\n").unwrap());
    sim_down.set_player_money(1000);

    // Tick 1 (force_down): eye Z eases smoothly near standing height, NOT snapped directly to 28 uu.
    let s_down1 = sim_down.step(&[], FRAME_60).unwrap();
    assert_eq!(s_down1.down_phase, DownPhase::Downed);
    let eye_z_t1 = s_down1.view.unwrap().eye[2];
    assert!(
        eye_z_t1 > standing_eye_z - (STANDING_EYE_HEIGHT - FFYL_EYE_HEIGHT) as f32 + 20.0,
        "knock-down eye drop must ease smoothly without single-frame snap (standing={standing_eye_z}, t1={eye_z_t1})"
    );
    assert_eq!(s_down1.injured_tip, None);

    // Advance 0.5 s through FFYL: eye Z settles to lowered FFYL height, roll active, post-process desaturated.
    let mut snap = s_down1;
    for _ in 0..30 {
        snap = sim_down.step(&[], FRAME_60).unwrap();
    }
    assert_eq!(snap.down_phase, DownPhase::Downed);
    assert!((snap.down_camera.eye_height_uu - FFYL_EYE_HEIGHT).abs() < 0.5);
    assert!(snap.view.unwrap().rotation.roll != 0, "FFYL Dutch roll must apply to ViewPose");
    assert!(snap.down_post_process.desaturation > 0.6);
    assert!(snap.down_post_process.tunnel_vignette > 0.35);

    // Next segment runs `give_up` -> immediate `Downed -> BleedingOut`, then 0.5 s into Death Camera.
    let mut death_cam_snap = snap.clone();
    for _ in 0..31 {
        death_cam_snap = sim_down.step(&[], FRAME_60).unwrap();
    }
    assert_eq!(death_cam_snap.down_phase, DownPhase::BleedingOut);
    assert!(death_cam_snap.down_camera.pull_back_uu > 50.0);
    assert!(death_cam_snap.down_camera.pull_up_uu > 30.0);
    let death_eye = death_cam_snap.view.unwrap().eye;
    let body_z = sim_down.mover().location[2] as f32 + FFYL_EYE_HEIGHT as f32;
    assert!(
        death_eye[2] > body_z + 20.0,
        "BleedingOut death camera must elevate above downed body (death_eye_z={}, body_z={})",
        death_eye[2],
        body_z
    );
    assert!((death_cam_snap.down_post_process.desaturation - 1.0).abs() < 1e-4);

    // Advance through remaining Death Cam + New-U Tunnel + ReMaterializing -> Alive + 7% cash fee ($1000 -> $930).
    let mut final_snap = death_cam_snap;
    let mut saw_respawning = false;
    let mut saw_rerez = false;
    for _ in 0..140 {
        final_snap = sim_down.step(&[], FRAME_60).unwrap();
        if final_snap.down_phase == DownPhase::Respawning {
            saw_respawning = true;
        }
        if matches!(
            sim_down.host_down().respawn_stage(),
            crate::down::RespawnStage::ReMaterializing { .. }
        ) {
            saw_rerez = true;
        }
        if final_snap.finished {
            break;
        }
    }
    assert!(saw_respawning, "must pass through DownPhase::Respawning");
    assert!(saw_rerez, "must pass through RespawnStage::ReMaterializing");
    let notice = sim_down
        .last_respawn_cost_notice()
        .expect("post-arrival Reconstruction cost notice must fire after ReMaterializing");
    assert_eq!(notice.fee, 70, "7% New-U cash fee on $1000 must be $70");
    assert_eq!(notice.remaining_cash, 930);
    assert_eq!(final_snap.down_phase, DownPhase::Alive);
    assert_eq!(sim_down.player_money(), 930);

    // 2. Interactive [E] hold during FFYL shows `HOLD [E] TO GIVE UP` tip and triggers bleedout after hold time.
    let mut sim_hold = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())));
    let mut hold_health = 100.0;
    sim_hold.host_down.force_down(&mut hold_health);
    let hold_input = PlayInput { up: true, ..PlayInput::default() };
    let mid_steps = ((HOST_PLAY_GIVE_UP_HOLD_SEC * 0.5) / (1.0 / 60.0)).round() as usize;
    let mut mid_snap = Snapshot::default();
    for _ in 0..mid_steps {
        mid_snap = sim_hold.step(&[HostCommand::Play(hold_input)], FRAME_60).unwrap();
    }
    assert_eq!(mid_snap.down_phase, DownPhase::Downed);
    assert!(
        mid_snap
            .injured_tip
            .as_deref()
            .is_some_and(|t| t.contains("HOLD [E] TO GIVE UP") && t.contains('%')),
        "holding [E] in FFYL must emit HOLD [E] TO GIVE UP progress tip, got {:?}",
        mid_snap.injured_tip
    );
    let mut bled_snap = mid_snap;
    for _ in 0..(mid_steps + 10) {
        bled_snap = sim_hold.step(&[HostCommand::Play(hold_input)], FRAME_60).unwrap();
        if bled_snap.down_phase == DownPhase::BleedingOut {
            break;
        }
    }
    assert_eq!(bled_snap.down_phase, DownPhase::BleedingOut);
}

#[test]
fn wave2_extracted_challenges_wire_into_play_world_and_scroll_in_badass_rank_tab() {
    use ow_assets::challenges::{ExtractedChallengeDef, ExtractedChallengeLevel};
    use winit::keyboard::KeyCode;

    let defs = vec![
        ExtractedChallengeDef {
            object_path: "Synth.Cat1.ChA".to_string(),
            name: "Synth Alpha".to_string(),
            description: "Synthetic alpha goal.".to_string(),
            category: "Synth Combat".to_string(),
            levels: vec![ExtractedChallengeLevel { goal_value: 5, reward_points: 1 }],
        },
        ExtractedChallengeDef {
            object_path: "Synth.Cat1.ChB".to_string(),
            name: "Synth Beta".to_string(),
            description: "Synthetic beta goal.".to_string(),
            category: "Synth Combat".to_string(),
            levels: vec![ExtractedChallengeLevel { goal_value: 15, reward_points: 5 }],
        },
        ExtractedChallengeDef {
            object_path: "Synth.Cat2.ChC".to_string(),
            name: "Synth Gamma".to_string(),
            description: "Synthetic gamma goal.".to_string(),
            category: "Synth Loot".to_string(),
            levels: vec![ExtractedChallengeLevel { goal_value: 50, reward_points: 10 }],
        },
    ];

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_extracted_challenges(&defs);

    assert_eq!(sim.badass_rank_view().map(|v| v.challenges.len()), Some(3));

    // Frame 1 emits the extracted BadassRankTabView once; frame 2 emits None (0-churn revision guard).
    let s1 = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let emitted = s1.badass_rank_view.expect("frame 1 must emit extracted BadassRankTabView");
    assert_eq!(emitted.challenges_total, 3);
    assert_eq!(emitted.challenges.len(), 3);
    let s2 = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s2.badass_rank_view.is_none(), "unchanged BadassRankTabView must not re-emit");

    let mut ui = WindowedUiLayer::new();
    assert!(ui.set_badass_rank_view(emitted));

    // Open StatusMenu directly to BadassRank (`KeyB`), switch to Challenges panel (`ArrowRight`),
    // and scroll down (`ArrowDown` / `PageDown`) and back up (`ArrowUp`).
    input.key(KeyCode::KeyB, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(ui.active_status_tab(), StatusMenuTab::BadassRank);

    input.key(KeyCode::ArrowRight, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(
        ui.status_tabs().challenges_panel(),
        crate::inventory_movie::status_tabs::ChallengesSubPanel::Challenges
    );

    input.key(KeyCode::ArrowDown, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(ui.status_tabs().challenge_selected_index(), 1);

    input.key(KeyCode::PageDown, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(ui.status_tabs().challenge_selected_index(), 2);

    input.key(KeyCode::ArrowUp, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    apply_status_menu_actions(&mut ui, &bridge.take_status_menu_actions());
    assert_eq!(ui.status_tabs().challenge_selected_index(), 1);
}

#[test]
fn wave2_vendor_open_script_directive_and_pause_menu_escape_priority_and_actions() {
    use crate::pause_movie::PauseMenuEntry;
    use crate::play::script::parse_play_script;
    use crate::vendor_movie::{VendorClickAction, VendorMovieTab};
    use crate::vendors::{
        VendorCurrency, VendorItemKind, VendorMachine, VendorStockItem, VendorTab, VendorsState,
    };
    use winit::keyboard::KeyCode;

    // 1. Script directive parsing & execution for `vendor_open`, `vendor_tab`, and `pause`.
    let script = parse_play_script("vendor_open\nvendor_tab sell\npause\n").unwrap();
    assert!(script.actions[0].vendor_open);
    assert_eq!(script.actions[1].vendor_tab, Some(VendorMovieTab::Sell));
    assert!(script.actions[2].pause_toggle);

    let far_vendor = VendorMachine {
        id: "Synth.Vendor_0".to_string(),
        point: "Synth.Vendor_0".to_string(),
        display_name: "Synth Terminal".to_string(),
        kind: ow_mission::vendors::ShopKind::Weapons,
        location: [5000.0, 5000.0, 0.0],
        rotation: Rotator::default(),
        world_min: [4960.0, 4960.0, 0.0],
        world_max: [5040.0, 5040.0, 120.0],
        stock: vec![VendorStockItem {
            title: "Synth Medkit".to_string(),
            subtitle: "Health".to_string(),
            rarity_name: "Common".to_string(),
            rarity_color: [1.0, 1.0, 1.0],
            item_level: 5,
            monetary_value: 50,
            price: 50,
            currency: VendorCurrency::Credits,
            featured: true,
            infinite_stock: false,
            sold_out: false,
            kind: VendorItemKind::Health { heal_fraction: 0.25 },
        }],
        restock_count: 0,
    };
    let vendors = VendorsState::from_machines(vec![far_vendor.clone()], 20.0, 5, Vec::new());
    let mut scripted_sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_vendors(vendors)
        .with_play_script(parse_play_script("vendor_open\nvendor_tab sell\n").unwrap());
    let sv1 = scripted_sim.step(&[], FRAME_60).unwrap();
    let v_view1 = sv1.vendor_ui.expect("vendor_open must open nearest vendor regardless of distance");
    assert_eq!(v_view1.vendor_name, "Synth Terminal");
    assert_eq!(v_view1.tab, VendorTab::Buy);
    let sv2 = scripted_sim.step(&[], FRAME_60).unwrap();
    let v_view2 = sv2.vendor_ui.expect("vendor must stay open on vendor_tab");
    assert_eq!(v_view2.tab, VendorTab::Sell);

    // 2. Interactive [Esc] priority: Inventory -> Vendor -> Pause Menu, cursor release/re-capture,
    //    simulation pause during Pause Menu, Options note, Return to Sanctuary, Quit to Desktop.
    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let vendors2 = VendorsState::from_machines(vec![far_vendor], 20.0, 5, Vec::new());
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_vendors(vendors2)
        .with_map_name("SynthSanctuary");
    let spawn_loc = sim.mover().location;

    // Move forward briefly so ReturnToSanctuary has a measurable teleport delta.
    input.key(KeyCode::KeyW, true, false, false);
    for _ in 0..10 {
        let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    }
    input.key(KeyCode::KeyW, false, false, false);
    let walked_loc = sim.mover().location;
    assert!((walked_loc[0] - spawn_loc[0]).abs() > 1.0);

    // Open Inventory, then press Escape -> closes Inventory ONLY (does NOT open Pause Menu).
    input.key(KeyCode::KeyI, true, false, false);
    let s_inv = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_inv.inventory_ui.is_some());
    assert!(s_inv.pause_menu.is_none());
    input.key(KeyCode::Escape, true, false, false);
    let s_inv_close = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_inv_close.inventory_ui.is_none());
    assert!(s_inv_close.pause_menu.is_none());

    // Open Vendor via click API -> Escape closes Vendor ONLY (does NOT open Pause Menu).
    sim.vendors.open_index(0);
    let s_v_open = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_v_open.vendor_ui.is_some());
    sim.push_vendor_click(VendorClickAction::SelectTab(VendorMovieTab::Sell));
    let s_v_sell = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert_eq!(s_v_sell.vendor_ui.as_ref().unwrap().tab, VendorTab::Sell);
    sim.push_vendor_click(VendorClickAction::Close);
    let s_v_closed = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_v_closed.vendor_ui.is_none());
    assert!(s_v_closed.pause_menu.is_none());

    // Press Escape with no menu open -> opens Pause Menu and releases cursor grab.
    input.key(KeyCode::Escape, true, false, false);
    let s_pause = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let pm = s_pause.pause_menu.as_ref().expect("Esc in gameplay must open Pause Menu");
    assert!(pm.open);
    assert_eq!(pm.selected_entry(), Some(PauseMenuEntry::Resume));
    assert_eq!(pm.map_label, "SynthSanctuary");
    assert!(!input.wants_grab(), "open Pause Menu must release cursor grab");

    // Verify 5-entry BL2 Pause Menu defaults + fallback pause overlay rects & hit-testing work cleanly.
    assert_eq!(pm.entries, PauseMenuEntry::BL2_PAUSE_ENTRIES);
    assert_eq!(pm.player_name.as_deref(), Some("Maya"));
    assert_eq!(pm.party_count, 1);
    assert_eq!(pm.party_capacity, 4);
    let fallback_rects = crate::overlay::rects_pause_menu_overlay(1280, 720, pm);
    assert!(!fallback_rects.is_empty());
    let row0_hit = (200..360)
        .step_by(4)
        .find_map(|y| crate::overlay::hit_test_pause_menu_overlay(1280, 720, 640.0, y as f32, pm));
    assert_eq!(row0_hit, Some(0));

    // Movement stays frozen while Pause Menu is open (W navigates the menu up without moving Maya).
    let loc_before_pause_walk = sim.mover().location;
    input.key(KeyCode::KeyW, true, false, false);
    let s_pause_w = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    input.key(KeyCode::KeyW, false, false, false);
    assert_eq!(sim.mover().location, loc_before_pause_walk);
    assert_eq!(
        s_pause_w.pause_menu.as_ref().and_then(|p| p.selected_entry()),
        Some(PauseMenuEntry::QuitToDesktop)
    );

    // Navigate down three times (`QuitToDesktop -> Resume -> NetworkMode -> Options`) and confirm -> populates status_note.
    for _ in 0..2 {
        input.key(KeyCode::ArrowDown, true, false, false);
        let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    }
    input.key(KeyCode::ArrowDown, true, false, false);
    let s_opt_sel = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert_eq!(
        s_opt_sel.pause_menu.as_ref().and_then(|p| p.selected_entry()),
        Some(PauseMenuEntry::Options)
    );
    input.key(KeyCode::Enter, true, false, false);
    let s_opt_note = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(
        s_opt_note.pause_options_open && s_opt_note.pause_options_menu.is_some(),
        "Pause OPTIONS must open interactive Options submenu (Wave G2-1)"
    );

    // Press Escape once to close Options submenu, then Escape again to resume play and re-capture cursor!
    input.key(KeyCode::Escape, true, false, false);
    let s_opt_close = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(!s_opt_close.pause_options_open);
    input.key(KeyCode::Escape, true, false, false);
    let s_resume = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_resume.pause_menu.is_none());
    assert!(input.wants_grab(), "Resume must re-capture cursor grab");

    // Re-open Pause Menu and execute ReturnToSanctuary action -> teleports back to spawn cleanly.
    input.key(KeyCode::Escape, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    sim.execute_pause_action(crate::pause_movie::PauseMenuAction::ReturnToSanctuary);
    let s_return = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_return.pause_menu.is_none());
    assert!((sim.mover().location[0] - spawn_loc[0]).abs() < 1e-3);
    assert!(input.wants_grab());

    // Re-open Pause Menu and click QuitToDesktop (index 4 in 5-entry BL2 list) -> requests clean exit.
    input.key(KeyCode::Escape, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    sim.push_pause_click(4);
    let s_quit = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_quit.finished, "QuitToDesktop must set Snapshot::finished = true");
}

#[test]
fn w2_give_up_interact_held_clears_on_focus_loss_modal_open_and_phase_exit() {
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone());

    let mut hp = 100.0;
    sim.host_down.force_down(&mut hp);

    // 1. Hold [E] to advance Give Up partway, then lose focus / release look -> bridge & sim clear immediately
    //    even on ticks with no HostCommand::Play!
    input.key(KeyCode::KeyE, true, false, false);
    for _ in 0..20 {
        let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    }
    let progress_before = sim.host_down().give_up_progress();
    assert!(progress_before > 0.15, "holding [E] must advance Give Up");

    input.set_look(false);
    assert!(!bridge.is_interact_held(), "set_look(false) must clear bridged interact_held");
    let _ = sim.step(&[], FRAME_60).unwrap();
    assert!(
        sim.host_down().give_up_progress() < progress_before,
        "Give Up progress must decay on no-Play ticks after set_look(false)"
    );

    // 2. Re-hold [E] partway, then open Inventory while still holding [E] -> must NOT stay latched
    //    and partial Give Up progress must decay smoothly instead of freezing!
    input.key(KeyCode::KeyE, true, false, false);
    for _ in 0..20 {
        let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    }
    let progress_before_inv = sim.host_down().give_up_progress();
    assert!(progress_before_inv > 0.15);

    input.key(KeyCode::Tab, true, false, false);
    let s_inv = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_inv.inventory_ui.is_some());
    for _ in 0..10 {
        let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    }
    assert!(
        sim.host_down().give_up_progress() < progress_before_inv,
        "opening modal menu while holding [E] must decay Give Up progress cleanly"
    );
}

fn synthetic_fast_travel_stations() -> crate::fast_travel_station::FastTravelStationsState {
    use crate::fast_travel_station::{
        FastTravelStationsState, PlacedTravelStation, StationExitPoint, TravelStationKind,
    };
    let station = PlacedTravelStation::synthetic(
        "Synthetic.FastTravelStation_0",
        TravelStationKind::FastTravel,
        [200.0, 0.0, 40.0],
        Rotator::new(0, 32768, 0),
        vec![
            StationExitPoint {
                path: "Synthetic.ExitPoint_0".to_string(),
                location: [0.0, 0.0, 120.0],
                rotation: Rotator::new(0, 16384, 0),
                yaw_deg: 90.0,
            },
            StationExitPoint {
                path: "Synthetic.ExitPoint_1".to_string(),
                location: [80.0, 140.0, 120.0],
                rotation: Rotator::new(0, 16384, 0),
                yaw_deg: 90.0,
            },
        ],
    )
    .expect("synthetic FastTravelStation");
    FastTravelStationsState::from_stations(vec![station])
}

#[test]
fn w2_fast_travel_station_prompt_menu_sort_already_here_travel_tunnel_and_rerez_no_fee() {
    use crate::down::{HostPlayDownConfig, HostPlayDownRuntime, RespawnStage};
    use crate::fast_travel_movie::{FastTravelAction, FastTravelSortMode};
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let mut sim = PlayWorld::new(world(), mover, None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_fast_travel_stations(synthetic_fast_travel_stations())
        .with_host_down_runtime(HostPlayDownRuntime::new(HostPlayDownConfig {
            rerez_duration_sec: 0.25,
            ..HostPlayDownConfig::default()
        }));
    sim.set_player_money(1000);

    // 1. Facing FastTravelStation_0 at 200 uu shows `[E] TRAVEL`.
    let s0 = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert_eq!(s0.interact_prompt.as_deref(), Some("[E] TRAVEL"));

    // 2. Press [E] -> opens Fast Travel menu cleanly, releases cursor grab, and publishes over ActionBridge.
    input.key(KeyCode::KeyE, true, false, false);
    let s_open = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    input.key(KeyCode::KeyE, false, false, false);
    assert!(sim.fast_travel_menu().open);
    assert!(s_open.interact_prompt.is_none());
    assert!(!input.wants_grab(), "Fast Travel menu must release cursor grab");
    let bridged_ft = bridge.get_fast_travel_menu().expect("ActionBridge must carry FastTravelMenuState");
    assert_eq!(bridged_ft.locations.len(), 4);
    assert_eq!(bridged_ft.locations[0].display_name, "Claptrap's Place");
    assert_eq!(bridged_ft.locations[3].display_name, "Sanctuary");
    assert!(bridged_ft.locations[3].is_current);

    // 3. Toggle sort with [Q] and verify GameOrder <-> Alphabetical flips cleanly.
    let sort_before = sim.fast_travel_menu().sort_mode;
    input.key(KeyCode::KeyQ, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    input.key(KeyCode::KeyQ, false, false, false);
    assert_ne!(sim.fast_travel_menu().sort_mode, sort_before);
    assert_eq!(
        sim.fast_travel_menu().sort_mode,
        match sort_before {
            FastTravelSortMode::GameOrder => FastTravelSortMode::Alphabetical,
            FastTravelSortMode::Alphabetical => FastTravelSortMode::GameOrder,
        }
    );

    // 4. Selecting current location (`Sanctuary`) -> AlreadyHere sets status_note and keeps menu open.
    sim.push_fast_travel_action(FastTravelAction::AlreadyHere {
        location_index: 0,
        location_id: "Sanctuary".to_string(),
    });
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(sim.fast_travel_menu().open);
    assert_eq!(
        sim.fast_travel_menu().status_note.as_deref(),
        Some("Already at this location")
    );

    // 5. Escape closes menu and re-captures cursor grab.
    input.key(KeyCode::Escape, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    input.key(KeyCode::Escape, false, false, false);
    assert!(!sim.fast_travel_menu().open);
    assert!(input.wants_grab(), "closing Fast Travel menu must restore cursor grab");

    // 6. Re-open, select Southern Shelf, confirm Travel -> closes menu, runs blue wormhole tunnel (~1.8 s),
    //    then 3rd-person ReMaterializing at station with ZERO death fee!
    input.key(KeyCode::KeyE, true, false, false);
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    input.key(KeyCode::KeyE, false, false, false);
    assert!(sim.fast_travel_menu().open);
    sim.push_fast_travel_action(FastTravelAction::Travel {
        location_index: 1,
        location_id: "SouthernShelf".to_string(),
        outpost_name: "Southern Shelf".to_string(),
        display_name: "Southern Shelf".to_string(),
    });
    let s_tun = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(!sim.fast_travel_menu().open);
    assert!(
        s_tun.down_post_process.new_u_tunnel_alpha > 0.0,
        "voluntary Fast Travel must drive cobalt-blue wormhole tunnel post-process"
    );

    let mut saw_rerez = false;
    for _ in 0..160 {
        let _ = sim.step(&[], FRAME_60).unwrap();
        if matches!(sim.host_down().respawn_stage(), RespawnStage::ReMaterializing { .. }) {
            saw_rerez = true;
            assert!(sim.rerez_visual().is_some(), "ReMaterializing must publish 3D Maya visual pose");
        }
    }
    assert!(saw_rerez, "Fast Travel tunnel must transition into 3rd-person ReMaterializing");
    assert_eq!(sim.player_money(), 1000, "voluntary Fast Travel must NOT charge 7% death fee");
    assert!(sim.last_respawn_cost_notice().is_none());
}

#[test]
fn w2_new_u_rerez_camera_round_robin_exit_ammo_refill_and_cost_notice() {
    use crate::down::{
        HostPlayDownConfig, HostPlayDownRuntime, RespawnStage, compute_respawn_ammo_refill,
    };
    use crate::play::script::parse_play_script;

    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_fast_travel_stations(synthetic_fast_travel_stations())
        .with_host_down_runtime(HostPlayDownRuntime::new(HostPlayDownConfig {
            base_ffyl_duration_sec: 12.0,
            bleed_out_anim_sec: 0.2,
            respawn_hold_sec: 0.25,
            rerez_duration_sec: 0.35,
            respawn_station_location: [0.0, 0.0, 120.0],
            respawn_station_rotation: Rotator::new(0, 16384, 0),
            ..HostPlayDownConfig::default()
        }))
        .with_play_script(parse_play_script("force_down\ngive_up\nwait 1.2\n").unwrap());
    sim.set_player_money(1000);
    // Drain all 6 ammo pools to 0 so we can verify BL2's 32% non-rocket refill rule!
    sim.ammo_reserves = [0; 6];
    let caps = sim.ammo_caps;

    let mut saw_tunnel = false;
    let mut saw_rerez_cam = false;
    let mut saw_rerez_visual = false;
    for _ in 0..100 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        if snap.down_phase == DownPhase::Respawning {
            saw_tunnel = true;
            assert!(snap.down_post_process.new_u_tunnel_alpha > 0.0);
            assert_eq!(snap.status_toast, None, "no fake NEW-U banner/toast during tunnel");
        }
        if matches!(sim.host_down().respawn_stage(), RespawnStage::ReMaterializing { .. }) {
            if let Some(vis) = sim.rerez_visual() {
                saw_rerez_visual = true;
                if let Some(v) = snap.view {
                    let dx = v.eye[0] - vis.location[0];
                    let dy = v.eye[1] - vis.location[1];
                    if dx * dx + dy * dy > 80.0 * 80.0 {
                        saw_rerez_cam = true;
                    }
                }
            }
        }
        if snap.finished {
            break;
        }
    }
    assert!(saw_tunnel, "must pass through cobalt-blue New-U tunnel");
    assert!(saw_rerez_visual, "must emit 3D Maya ReMaterializing visual pose");
    assert!(saw_rerez_cam, "ReMaterializing must override camera to 3rd-person rotunda pose");
    // Round-robin exit starts at exit index 1 ([80, 140, 120]).
    assert!((sim.mover().location[0] - 80.0).abs() < 2.0);
    assert!((sim.mover().location[1] - 140.0).abs() < 2.0);
    // 5 non-rocket pools refilled by 32%; Launcher (index 5) excluded and stays 0!
    for i in 0..5 {
        assert_eq!(
            sim.ammo_reserves[i],
            compute_respawn_ammo_refill(0, caps[i]),
            "ammo pool {i} must refill by 32% of cap {}",
            caps[i]
        );
        assert!(sim.ammo_reserves[i] > 0);
    }
    assert_eq!(sim.ammo_reserves[5], 0, "Launcher rockets must NOT refill on respawn");
    // 7% fee deducted and notice delivered over ActionBridge.
    assert_eq!(sim.player_money(), 930);
    let notice = bridge
        .take_respawn_cost_notice()
        .expect("ActionBridge must deliver post-arrival RespawnCostNotice");
    assert_eq!(notice.fee, 70);
    assert_eq!(notice.remaining_cash, 930);
    assert!(!notice.title.is_empty());
    assert!(notice.body.contains("$70"));
}

#[test]
fn w2_vendor_movie_details_and_3d_thumb_payload_cover_weapons_ammo_health_and_gear() {
    use crate::loadout::{LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::vendors::{
        VendorCurrency, VendorItemKind, VendorMachine, VendorStockItem, VendorsState,
    };

    let mut fire_slot = synthetic_test_slot(42.0, 0.2, 16, 1.8);
    fire_slot.manufacturer = "Maliwan".to_string();
    fire_slot.card_element = Some("fire".to_string());
    fire_slot.card_status_dps = Some(18.5);
    fire_slot.card_status_chance = Some(14.2);
    fire_slot.card_text_lines = vec!["Deals bonus incendiary damage".to_string()];

    let machine = VendorMachine {
        id: "Synth.VendorMix".to_string(),
        point: "Synth.VendorMix".to_string(),
        display_name: "Synth Munitions".to_string(),
        kind: ow_mission::vendors::ShopKind::Weapons,
        location: [0.0, 0.0, 0.0],
        rotation: Rotator::default(),
        world_min: [-40.0, -40.0, 0.0],
        world_max: [40.0, 40.0, 120.0],
        stock: vec![
            VendorStockItem {
                title: "Synth Flame Pistol".to_string(),
                subtitle: "Pistol".to_string(),
                rarity_name: "Rare".to_string(),
                rarity_color: [0.1, 0.4, 1.0],
                item_level: 8,
                monetary_value: 120,
                price: 620,
                currency: VendorCurrency::Credits,
                featured: true,
                infinite_stock: false,
                sold_out: false,
                kind: VendorItemKind::Weapon {
                    slot: Box::new(fire_slot.clone()),
                },
            },
            VendorStockItem {
                title: "Pistol Ammo".to_string(),
                subtitle: "54 rounds".to_string(),
                rarity_name: "Common".to_string(),
                rarity_color: [1.0, 1.0, 1.0],
                item_level: 8,
                monetary_value: 20,
                price: 55,
                currency: VendorCurrency::Credits,
                featured: false,
                infinite_stock: true,
                sold_out: false,
                kind: VendorItemKind::Ammo {
                    family: WeaponFamily::Pistol,
                    amount: 54,
                },
            },
            VendorStockItem {
                title: "Instant Health Vial".to_string(),
                subtitle: "Health".to_string(),
                rarity_name: "Common".to_string(),
                rarity_color: [1.0, 1.0, 1.0],
                item_level: 8,
                monetary_value: 10,
                price: 35,
                currency: VendorCurrency::Credits,
                featured: false,
                infinite_stock: true,
                sold_out: false,
                kind: VendorItemKind::Health { heal_fraction: 0.25 },
            },
            VendorStockItem {
                title: "Anshin Synth Shield".to_string(),
                subtitle: "Shield".to_string(),
                rarity_name: "Uncommon".to_string(),
                rarity_color: [0.2, 0.9, 0.2],
                item_level: 8,
                monetary_value: 80,
                price: 410,
                currency: VendorCurrency::Credits,
                featured: false,
                infinite_stock: false,
                sold_out: false,
                kind: VendorItemKind::Gear {
                    category: "Shield".to_string(),
                    description: "Adaptive protective barrier".to_string(),
                },
            },
        ],
        restock_count: 0,
    };

    let mut vendors = VendorsState::from_machines(vec![machine], 20.0, 8, Vec::new());
    vendors.open_index(0);
    let equipped: LoadoutSlot = synthetic_test_slot(30.0, 0.25, 12, 2.0);
    let sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_loadout(PlayLoadout::new(vec![equipped.clone()]))
        .with_vendors(vendors)
        .with_host_health(82.0, 100.0)
        .with_host_shield(45.0, 90.0, 3.0, 15.0);
    let v_view = sim
        .vendors()
        .overlay_view_with_inventory(1000, 4, sim.loadout(), Some(sim.inventory()))
        .expect("open vendor overlay view");
    let (details, thumbs) = sim.build_vendor_movie_details(&v_view, 8);

    assert_eq!(details.player_level, 8);
    assert_eq!(details.backpack_capacity, Some(sim.inventory().capacity()));
    assert!(details.ammo_panel.is_some());
    let hs = details.health_shield.expect("health_shield snapshot");
    assert!((hs.health_current - 82.0).abs() < 1e-3);
    assert!((hs.shield_current - 45.0).abs() < 1e-3);
    assert_eq!(details.row_details.len(), 4);

    // Row 0 (Weapon + IOTD): stats + Fire elemental + 3D thumbnail flag & payload!
    let w_det = details.row_details[0].as_ref().expect("weapon detail");
    assert_eq!(w_det.manufacturer, "maliwan");
    assert_eq!(w_det.element.as_deref(), Some("fire"));
    assert_eq!(w_det.level_requirement, Some(8));
    assert!(w_det.stats.len() >= 7, "weapon detail must carry 5 base stats + fire DPS & chance");
    assert!(w_det.has_external_thumbnail);
    assert!(details.featured_detail.is_some());
    assert!(thumbs.featured.is_some());
    assert!(thumbs.rows.contains_key(&0));

    // Row 1 (Ammo): clean Ammunition subtitle + bullet + real 3D StaticMesh ammo crate thumbnail (PP4).
    let a_det = details.row_details[1].as_ref().expect("ammo detail");
    assert_eq!(a_det.consumable_subtitle.as_deref(), Some("Ammunition"));
    assert_eq!(a_det.fun_stats[0].text, "Contains 54 Pistol rounds.");
    assert!(a_det.has_external_thumbnail);
    assert!(matches!(
        thumbs.rows.get(&1),
        Some(VendorThumbItem::Gear { spec, .. }) if spec.is_static_mesh()
    ));

    // Row 2 (Health): clean Health subtitle + restore bullet + real 3D StaticMesh Health Vial thumbnail (PP4).
    let h_det = details.row_details[2].as_ref().expect("health detail");
    assert_eq!(h_det.consumable_subtitle.as_deref(), Some("Health"));
    assert_eq!(h_det.fun_stats[0].text, "Restores 25% Health.");
    assert!(h_det.has_external_thumbnail);
    assert!(matches!(
        thumbs.rows.get(&2),
        Some(VendorThumbItem::Gear { spec, .. }) if spec.is_static_mesh()
    ));

    // Row 3 (Shield Gear): Shield stats + 3D gear thumbnail!
    let g_det = details.row_details[3].as_ref().expect("shield detail");
    assert_eq!(g_det.type_icon.as_deref(), Some("Shield"));
    assert!(!g_det.stats.is_empty());
    assert!(g_det.has_external_thumbnail);
    assert!(thumbs.rows.contains_key(&3));

    // Sold-out stock row & IOTD must suppress external 3D thumbnails cleanly.
    let mut sold_machine = sim.vendors().machines()[0].clone();
    sold_machine.stock[0].sold_out = true;
    sold_machine.stock[3].sold_out = true;
    let mut sold_vendors = VendorsState::from_machines(vec![sold_machine], 20.0, 8, Vec::new());
    sold_vendors.open_index(0);
    let mut sim_sell = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_loadout(PlayLoadout::new(vec![equipped]))
        .with_vendors(sold_vendors);
    let bp_gear = crate::inventory::gear_item_from_vendor(
        9001,
        crate::inventory::GearSlotKind::Shield,
        "Backpack Synth Shield",
        "Rare",
        8,
        150,
        "Backpack barrier",
    );
    sim_sell.inventory.backpack.push(crate::inventory::BackpackItem::Gear(bp_gear));
    let buy_sold_view = sim_sell
        .vendors()
        .overlay_view_with_inventory(1000, 4, sim_sell.loadout(), Some(sim_sell.inventory()))
        .expect("buy view with sold-out rows");
    let (sold_details, sold_thumbs) = sim_sell.build_vendor_movie_details(&buy_sold_view, 8);
    assert!(!sold_details.row_details[0].as_ref().unwrap().has_external_thumbnail);
    assert!(!sold_details.row_details[3].as_ref().unwrap().has_external_thumbnail);
    assert!(sold_thumbs.featured.is_none());
    assert!(!sold_thumbs.rows.contains_key(&0));
    assert!(!sold_thumbs.rows.contains_key(&3));

    // VendorTab::Sell must match `overlay_view_with_inventory` ordering: backpack first, loadout second!
    sim_sell.vendors.toggle_tab();
    let sell_view = sim_sell
        .vendors()
        .overlay_view_with_inventory(1000, 4, sim_sell.loadout(), Some(sim_sell.inventory()))
        .expect("sell overlay view");
    assert_eq!(sell_view.tab, crate::vendors::VendorTab::Sell);
    assert_eq!(sell_view.rows.len(), 2);
    assert!(sell_view.rows[0].title.contains("Backpack Synth Shield"));
    let (sell_details, sell_thumbs) = sim_sell.build_vendor_movie_details(&sell_view, 8);
    assert_eq!(sell_details.row_details.len(), 2);
    assert_eq!(
        sell_details.row_details[0].as_ref().unwrap().type_icon.as_deref(),
        Some("Shield"),
        "Sell row 0 must align with backpack Shield before equipped loadout weapon"
    );
    assert!(
        matches!(sell_thumbs.rows.get(&0), Some(VendorThumbItem::Gear { .. })),
        "Sell row 0 3D thumbnail must be the backpack Gear item"
    );
    assert!(
        matches!(sell_thumbs.rows.get(&1), Some(VendorThumbItem::Weapon { .. })),
        "Sell row 1 3D thumbnail must be the equipped loadout Weapon"
    );
}

#[test]
fn w2_inventory_blocked_and_closed_during_respawn_cinematic() {
    use crate::down::RespawnStage;

    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())));

    // Open Inventory while Alive.
    let _ = sim
        .step(
            &[HostCommand::PlayActions(PlayActions {
                ui_inventory_toggle: true,
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .unwrap();
    assert!(sim.inventory().is_open(), "inventory must open while Alive");

    // Entering `ReMaterializing` must automatically close any open Inventory on the next tick.
    sim.host_down.force_rerez_stage();
    let _ = sim
        .step(&[HostCommand::Play(PlayInput::default())], FRAME_60)
        .unwrap();
    assert!(matches!(sim.host_down.respawn_stage(), RespawnStage::ReMaterializing { .. }));
    assert!(!sim.inventory().is_open(), "entering ReMaterializing must close inventory");

    // Trying to toggle Inventory during ReMaterializing must be blocked.
    let _ = sim
        .step(
            &[HostCommand::PlayActions(PlayActions {
                ui_inventory_toggle: true,
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .unwrap();
    assert!(
        !sim.inventory().is_open(),
        "inventory hotkey must stay blocked during respawn cinematic"
    );
}

#[test]
fn w2_pause_menu_bl2_default_five_entries_roster_and_backdrop() {
    use crate::pause_movie::PauseMenuEntry;
    use crate::postprocess::InventoryBackdropParams;
    use crate::sanctuary_slice::SanctuaryFireMissionState;
    use winit::keyboard::KeyCode;

    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let mission = SanctuaryFireMissionState::new(None, [100.0, 0.0, 0.0], [400.0, 0.0, 0.0], 200.0);
    let expected_mission = mission.mission_title().to_string();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge)
        .with_sanctuary_mission(mission);

    input.key(KeyCode::Escape, true, false, false);
    let snap = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let pm = snap.pause_menu.expect("Escape must open BL2 Pause Menu");
    assert_eq!(pm.entries, PauseMenuEntry::BL2_PAUSE_ENTRIES);
    assert_eq!(pm.active_mission.as_deref(), Some(expected_mission.as_str()));
    assert_eq!(pm.player_name.as_deref(), Some("Maya"));
    assert_eq!(pm.player_level, Some(crate::loadout::DEFAULT_LOADOUT_LEVEL));
    assert_eq!(pm.party_count, 1);
    assert_eq!(pm.party_capacity, 4);
    assert!(pm.is_host);

    let pause_bg = pause_menu_backdrop();
    assert!(
        pause_bg.enabled
            && !pause_bg.glass_enabled
            && pause_bg.blur_strength == 0.0
            && pause_bg.world_gain > 0.45
            && pause_bg.vignette_strength >= 0.30
    );
    let fe_bg = front_end_menu_backdrop();
    assert!(
        fe_bg.enabled
            && !fe_bg.glass_enabled
            && fe_bg.blur_strength == 0.0
            && fe_bg.world_gain > 0.50
            && fe_bg.vignette_strength >= 0.40
    );
    let echo_bg = InventoryBackdropParams::inventory();
    assert!(echo_bg.enabled && echo_bg.glass_enabled);
    let prof_maya = profile_maya_stage_config();
    assert!(prof_maya.screen_x > 0.85 && prof_maya.yaw_deg > 220.0);
}

#[test]
fn w2_play_script_directives_face_fast_travel_open_weapons_rerez_and_notice() {
    use crate::down::{HostPlayDownConfig, HostPlayDownRuntime, RespawnStage};
    use crate::play::script::parse_play_script;
    use crate::vendors::{VendorMachine, VendorsState};

    let parsed = parse_play_script(
        "face_fast_travel\nfast_travel_open\nvendor_open_weapons\nforce_rerez\nforce_respawn_notice\n",
    )
    .expect("Wave 2 directives must parse cleanly");
    assert!(parsed.actions[0].face_fast_travel);
    assert!(parsed.actions[1].fast_travel_open);
    assert!(parsed.actions[2].vendor_open_weapons);
    assert!(parsed.actions[3].force_rerez);
    assert!(parsed.actions[4].force_respawn_notice);

    // 1. `face_fast_travel` frames station -> `[E] TRAVEL`; `fast_travel_open` opens menu directly.
    let mut sim_ft = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_fast_travel_stations(synthetic_fast_travel_stations())
        .with_play_script(parse_play_script("face_fast_travel\nfast_travel_open\n").unwrap());
    let s1 = sim_ft.step(&[], FRAME_60).unwrap();
    assert_eq!(s1.interact_prompt.as_deref(), Some("[E] TRAVEL"));
    let _ = sim_ft.step(&[], FRAME_60).unwrap();
    assert!(sim_ft.fast_travel_menu().open);

    // 2. `vendor_open_weapons` prefers ShopKind::Weapons even when an Items machine is closer!
    let make_machine = |id: &str, name: &str, kind: ow_mission::vendors::ShopKind, loc: [f32; 3]| VendorMachine {
        id: id.to_string(),
        point: id.to_string(),
        display_name: name.to_string(),
        kind,
        location: loc,
        rotation: Rotator::default(),
        world_min: [loc[0] - 40.0, loc[1] - 40.0, loc[2]],
        world_max: [loc[0] + 40.0, loc[1] + 40.0, loc[2] + 120.0],
        stock: Vec::new(),
        restock_count: 0,
    };
    let ammo_near = make_machine("Synth.AmmoNear", "Ammo Dump", ow_mission::vendors::ShopKind::Items, [50.0, 0.0, 0.0]);
    let weapons_far = make_machine("Synth.WeaponsFar", "Marcus Munitions", ow_mission::vendors::ShopKind::Weapons, [1500.0, 0.0, 0.0]);
    let mut sim_w = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_vendors(VendorsState::from_machines(vec![ammo_near, weapons_far], 20.0, 8, Vec::new()))
        .with_play_script(parse_play_script("vendor_open_weapons\n").unwrap());
    let sw = sim_w.step(&[], FRAME_60).unwrap();
    assert_eq!(
        sw.vendor_ui.as_ref().map(|v| v.vendor_name.as_str()),
        Some("Marcus Munitions")
    );

    // 3. `force_rerez` jumps directly into ReMaterializing (~0.45 progress) with 3rd-person camera & Maya visual.
    let mut sim_rr = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_fast_travel_stations(synthetic_fast_travel_stations())
        .with_play_script(parse_play_script("force_rerez\n").unwrap());
    let _ = sim_rr.step(&[], FRAME_60).unwrap();
    assert!(matches!(
        sim_rr.host_down().respawn_stage(),
        RespawnStage::ReMaterializing { progress, .. } if (0.35..=0.65).contains(&progress)
    ));
    assert!(sim_rr.rerez_visual().is_some());

    // 4. `force_respawn_notice` jumps directly to post-respawn 1st-person with Reconstruction notice & 7% fee!
    let bridge = ActionBridge::default();
    let mut sim_rn = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_fast_travel_stations(synthetic_fast_travel_stations())
        .with_host_down_runtime(HostPlayDownRuntime::new(HostPlayDownConfig::default()))
        .with_play_script(parse_play_script("force_respawn_notice\n").unwrap());
    sim_rn.set_player_money(500);
    let _ = sim_rn.step(&[], FRAME_60).unwrap();
    let notice = bridge
        .take_respawn_cost_notice()
        .expect("force_respawn_notice must emit RespawnCostNotice");
    assert_eq!(notice.fee, 35);
    assert_eq!(notice.remaining_cash, 465);
    assert_eq!(sim_rn.player_money(), 465);
}

#[test]
fn q4_vendor_rolled_gear_and_buy_back_movie_details_and_3d_thumbs() {
    use crate::inventory::{BackpackItem, GearSlotKind, GearStatRow, ItemMark, gear_item_from_vendor};
    use crate::vendor_movie::{VendorClickAction, VendorMovieTab};
    use crate::vendors::{
        VendorCurrency, VendorItemKind, VendorMachine, VendorPage, VendorStockItem, VendorsState,
    };

    let mut rolled_shield = gear_item_from_vendor(
        77_001,
        GearSlotKind::Shield,
        "Synthetic Pangolin Barrier",
        "Rare",
        8,
        240,
        "Synthetic reinforced capacitor.",
    );
    rolled_shield.manufacturer = "Pangolin".to_string();
    rolled_shield.rarity_color = [0.16, 0.56, 1.0];
    rolled_shield.stats = vec![
        GearStatRow::new("capacity", "Capacity", 420.0, "420", 0, Some(true)),
        GearStatRow::new("recharge_rate", "Recharge Rate", 65.0, "65", 0, Some(true)),
        GearStatRow::new("recharge_delay", "Recharge Delay", 3.10, "3.10", 2, Some(false)),
    ];
    rolled_shield.fun_stats_markup =
        Some("• <font color=\"#44DDFF\">High-capacity synthetic shield.</font>".to_string());
    rolled_shield.visual.skeletal_mesh_path = Some("Synth_Shields.Mesh.SynthBarrier".to_string());

    let machine = VendorMachine {
        id: "Synth.HealthVendor_0".to_string(),
        point: "Synth.HealthVendor_0".to_string(),
        display_name: "Synth Meds".to_string(),
        kind: ow_mission::vendors::ShopKind::Health,
        location: [100.0, 0.0, 0.0],
        rotation: Rotator::default(),
        world_min: [60.0, -40.0, 0.0],
        world_max: [140.0, 40.0, 128.0],
        stock: vec![VendorStockItem {
            title: rolled_shield.title.clone(),
            subtitle: "LV 8 PANGOLIN SHIELD".to_string(),
            rarity_name: rolled_shield.rarity_name.clone(),
            rarity_color: rolled_shield.rarity_color,
            item_level: 8,
            monetary_value: rolled_shield.monetary_value,
            price: 1252,
            currency: VendorCurrency::Credits,
            featured: true,
            infinite_stock: false,
            sold_out: false,
            kind: VendorItemKind::Gear {
                category: "SHIELD".to_string(),
                description: "Synthetic shield".to_string(),
            },
        }],
        restock_count: 0,
    };

    let mut vendors = VendorsState::from_machines(vec![machine], 20.0, 8, Vec::new());
    assert!(vendors.set_rolled_gear(0, 0, rolled_shield.clone()));
    vendors.open_index(0);

    let equipped = synthetic_test_slot(35.0, 0.25, 12, 2.0);
    let mut bp_weapon = synthetic_test_slot(42.0, 0.30, 8, 1.8);
    bp_weapon.display_name = "Synth Sell Pistol".to_string();
    bp_weapon.monetary_value = 180;
    let mut bp_gear = rolled_shield.clone();
    bp_gear.id = 88_002;
    bp_gear.title = "Synth Sell Mod".to_string();
    bp_gear.slot = GearSlotKind::GrenadeMod;
    bp_gear.monetary_value = 150;

    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_loadout(PlayLoadout::new(vec![equipped]))
        .with_vendors(vendors);
    sim.set_player_money(500);
    sim.inventory.backpack.push(BackpackItem::Gear(bp_gear.clone()));
    sim.inventory.backpack.push(BackpackItem::Weapon {
        id: 88_003,
        slot: Box::new(bp_weapon.clone()),
        mark: ItemMark::None,
    });

    // 1. Buy tab: rolled gear sidecar drives card stats, manufacturer, fun_stats_markup, and 3D thumb.
    let buy_view = sim
        .vendors()
        .overlay_view_with_inventory(sim.player_money(), 0, sim.loadout(), Some(sim.inventory()))
        .expect("buy overlay view");
    let (buy_details, buy_thumbs) = sim.build_vendor_movie_details(&buy_view, 8);
    assert_eq!(buy_thumbs.tab_override, None);
    let row0 = buy_details.row_details[0].as_ref().expect("rolled shield detail");
    assert_eq!(row0.manufacturer, "pangolin");
    assert_eq!(row0.stats[0].display, "420");
    assert_eq!(row0.fun_stats_markup, rolled_shield.fun_stats_markup);
    assert!(row0.has_external_thumbnail);
    assert!(matches!(
        buy_thumbs.rows.get(&0),
        Some(VendorThumbItem::Gear { item_id: 77_001, kind: GearSlotKind::Shield, .. })
    ));
    assert!(matches!(
        buy_thumbs.featured,
        Some(VendorThumbItem::Gear { item_id: 77_001, kind: GearSlotKind::Shield, .. })
    ));

    // 1b. Sold-out rolled gear suppresses 3D thumbnail & has_external_thumbnail cleanly.
    let mut sold_machine = sim.vendors().machines()[0].clone();
    sold_machine.stock[0].sold_out = true;
    let mut sold_vendors = VendorsState::from_machines(vec![sold_machine], 20.0, 8, Vec::new());
    assert!(sold_vendors.set_rolled_gear(0, 0, rolled_shield.clone()));
    sold_vendors.open_index(0);
    let sim_sold = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_vendors(sold_vendors);
    let sold_view = sim_sold
        .vendors()
        .overlay_view_with_inventory(500, 0, None, Some(sim_sold.inventory()))
        .expect("sold buy overlay view");
    let (sold_details, sold_thumbs) = sim_sold.build_vendor_movie_details(&sold_view, 8);
    assert!(!sold_details.row_details[0].as_ref().unwrap().has_external_thumbnail);
    assert!(sold_thumbs.rows.is_empty());
    assert!(sold_thumbs.featured.is_none());

    // 2. Switch to Sell via mouse click, sell both backpack items (Gear then Weapon).
    sim.push_vendor_click(VendorClickAction::SelectTab(VendorMovieTab::Sell));
    let _ = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(sim.vendors().page(), VendorPage::Sell);

    for _ in 0..2 {
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_confirm: true,
                    ..PlayActions::default()
                })],
                FRAME_60,
            )
            .unwrap();
    }
    assert_eq!(sim.inventory().used(), 0, "both backpack items must be sold");
    assert_eq!(sim.vendors().buy_back_entries().len(), 2);

    // 3. Switch to BuyBack via mouse click -> exact tab_override, cards, and 3D thumbs!
    sim.push_vendor_click(VendorClickAction::SelectTab(VendorMovieTab::BuyBack));
    let snap_bb = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(sim.vendors().page(), VendorPage::BuyBack);
    assert!(sim.vendors().is_buy_back_tab());
    let bb_view = snap_bb.vendor_ui.expect("buy back view");
    assert_eq!(bb_view.rows.len(), 2);
    let (bb_details, bb_thumbs) = sim.build_vendor_movie_details(&bb_view, 8);
    assert_eq!(bb_thumbs.tab_override, Some(VendorMovieTab::BuyBack));
    assert_eq!(bb_details.row_details.len(), 2);
    // Buy Back ring is newest-first: row 0 = sold Weapon, row 1 = sold Gear.
    assert!(matches!(bb_thumbs.rows.get(&0), Some(VendorThumbItem::Weapon { .. })));
    assert!(matches!(
        bb_thumbs.rows.get(&1),
        Some(VendorThumbItem::Gear { item_id: 88_002, kind: GearSlotKind::GrenadeMod, .. })
    ));

    // 4. Confirming Buy Back restores the sold weapon (into an open loadout slot) and then the sold gear
    //    (into Maya's backpack), deducting exact monetary value with no shop markup.
    let money_before_bb = sim.player_money();
    assert_eq!(sim.loadout().unwrap().len(), 1);
    let _ = sim
        .step(
            &[HostCommand::PlayActions(PlayActions {
                ui_confirm: true,
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .unwrap();
    assert_eq!(
        sim.loadout().unwrap().len(),
        2,
        "bought-back weapon must restore into Maya's open loadout slot"
    );
    assert_eq!(sim.vendors().buy_back_entries().len(), 1);
    assert_eq!(
        sim.player_money(),
        money_before_bb - bp_weapon.monetary_value as u32,
        "buying back must deduct exact monetary value without shop markup"
    );

    let money_before_gear_bb = sim.player_money();
    let _ = sim
        .step(
            &[HostCommand::PlayActions(PlayActions {
                ui_confirm: true,
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .unwrap();
    assert_eq!(sim.inventory().used(), 1, "bought-back gear must return to backpack");
    assert!(sim.vendors().buy_back_entries().is_empty());
    assert_eq!(
        sim.player_money(),
        money_before_gear_bb - bp_gear.monetary_value as u32
    );

    // 4b. SelectFeatured click while on BuyBack or Sell must be ignored (no tab jump or accidental purchase).
    let wallet_guard = sim.player_money();
    bridge.push_vendor_click(VendorClickAction::SelectFeatured);
    let _ = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert_eq!(sim.vendors().page(), VendorPage::BuyBack);
    assert_eq!(sim.player_money(), wallet_guard);
    assert!(!sim.vendors().machines()[0].stock[0].sold_out);

    sim.vendors.set_page(VendorPage::Sell);
    bridge.push_vendor_click(VendorClickAction::SelectFeatured);
    let _ = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert_eq!(sim.vendors().page(), VendorPage::Sell);
    assert_eq!(sim.player_money(), wallet_guard);
    assert!(!sim.vendors().machines()[0].stock[0].sold_out);
    sim.vendors.set_page(VendorPage::BuyBack);

    // 5. Keyboard Tab cycles cleanly: BuyBack -> Buy -> Sell -> BuyBack.
    let _ = sim
        .step(
            &[HostCommand::PlayActions(PlayActions {
                ui_tab_toggle: true,
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .unwrap();
    assert_eq!(sim.vendors().page(), VendorPage::Buy);
}

#[test]
fn q4_fast_warp_respawn_and_fast_travel_tunnel_timing_and_pause_options_toggle() {
    use crate::down::{HostPlayDownConfig, HostPlayDownRuntime, RespawnSpeedMode, RespawnStage};
    use crate::fast_travel_movie::FastTravelAction;
    use crate::pause_movie::PauseMenuEntry;
    use winit::keyboard::KeyCode;

    // 1. PlayWorld::new defaults to ClassicBl2 for backwards compatibility with existing tests.
    let default_sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())));
    assert_eq!(default_sim.respawn_speed_mode(), RespawnSpeedMode::ClassicBl2);

    // 2. Voluntary Fast Travel completes in ~0.55 s under FastWarp with 2.2x visual tunnel speed.
    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_fast_travel_stations(synthetic_fast_travel_stations())
        .with_host_down_runtime(HostPlayDownRuntime::new(HostPlayDownConfig::bl2_live_timings()))
        .with_respawn_speed_mode(RespawnSpeedMode::FastWarp);
    assert_eq!(sim.respawn_speed_mode(), RespawnSpeedMode::FastWarp);

    sim.open_fast_travel_menu();
    bridge.push_fast_travel_action(FastTravelAction::Travel {
        location_index: 1,
        location_id: "SynthDest".to_string(),
        outpost_name: "SynthDest".to_string(),
        display_name: "Synth Dest".to_string(),
    });
    let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(sim.fast_travel_tunnel_sec.is_some());

    // Step ~0.25 s (15 ticks) -> mid-tunnel with active alpha and 2.2x scaled tunnel time.
    let mut mid_snap = None;
    for _ in 0..15 {
        mid_snap = Some(sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap());
    }
    let mid = mid_snap.unwrap();
    assert!(mid.down_post_process.new_u_tunnel_alpha > 0.5);
    assert!(
        mid.down_post_process.new_u_tunnel_time > 0.50,
        "FastWarp tunnel visual time should scale by 2.2x (got {})",
        mid.down_post_process.new_u_tunnel_time
    );

    // Step another 0.35 s (21 ticks, total ~0.60 s) -> tunnel finished and entered ReMaterializing!
    for _ in 0..21 {
        let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    }
    assert!(
        sim.fast_travel_tunnel_sec.is_none(),
        "FastWarp voluntary Fast Travel tunnel must finish in ~0.55 s"
    );
    assert!(matches!(
        sim.host_down().respawn_stage(),
        RespawnStage::ReMaterializing { .. }
    ));

    // Finish Re-Rez (~0.90 s) so Maya returns to Alive cleanly.
    for _ in 0..60 {
        let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    }
    assert_eq!(sim.host_down().phase(), DownPhase::Alive);

    // 3. Full death respawn (death cam + cobalt tunnel + 3rd-person Re-Rez) completes in < 2.6 s!
    let mut sim_die = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_fast_travel_stations(synthetic_fast_travel_stations())
        .with_host_down_runtime(HostPlayDownRuntime::new(HostPlayDownConfig::bl2_live_timings()))
        .with_respawn_speed_mode(RespawnSpeedMode::FastWarp);
    let _ = sim_die.host_down.force_down(&mut sim_die.host_health);
    let _ = sim_die.host_down.update_give_up(true, HOST_PLAY_GIVE_UP_HOLD_SEC);
    assert_eq!(sim_die.host_down().phase(), DownPhase::BleedingOut);

    let mut returned_control_step = None;
    let mut saw_rerez = false;
    for step_idx in 1..=156 {
        let _ = sim_die.step(&[], FRAME_60).unwrap();
        if matches!(sim_die.host_down().respawn_stage(), RespawnStage::ReMaterializing { .. }) {
            saw_rerez = true;
        }
        if saw_rerez
            && sim_die.host_down().phase() == DownPhase::Alive
            && !sim_die.is_in_respawn_cinematic()
        {
            returned_control_step = Some(step_idx);
            break;
        }
    }
    assert!(saw_rerez, "FastWarp death respawn must still play 3rd-person ReMaterializing");
    let control_step = returned_control_step.expect("FastWarp full respawn must finish in < 2.6 s");
    let elapsed_sec = control_step as f32 / 60.0;
    assert!(
        (2.2..=2.6).contains(&elapsed_sec),
        "FastWarp full death respawn should finish around 2.4 s (got {} s)",
        ow_core::fmt::fmt_f(f64::from(elapsed_sec), 2)
    );

    // 4. Pause Menu Options toggles FastWarp <-> ClassicBl2 live without closing menu or altering entries!
    input.key(KeyCode::Escape, true, false, false);
    let s_pause = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    let pm = s_pause.pause_menu.expect("Escape opens Pause Menu");
    assert_eq!(pm.entries, PauseMenuEntry::BL2_PAUSE_ENTRIES);
    assert!(pm.fast_warp_respawn, "PauseMenuState must mirror active FastWarp mode");

    // Navigate Resume -> NetworkMode -> Options (2 downs) and press Enter -> opens Pause Options
    // submenu cleanly instead of silently toggling RespawnSpeedMode (Wave G2-1).
    for _ in 0..2 {
        input.key(KeyCode::ArrowDown, true, false, false);
        let _ = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    }
    input.key(KeyCode::Enter, true, false, false);
    let s_opts = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(s_opts.pause_options_open, "Pause OPTIONS must open interactive Options submenu");
    assert!(s_opts.pause_options_menu.is_some());
    assert_eq!(sim.respawn_speed_mode(), RespawnSpeedMode::FastWarp);
    let pm_opts = s_opts.pause_menu.expect("Options open must keep Pause Menu state");
    assert_eq!(pm_opts.entries, PauseMenuEntry::BL2_PAUSE_ENTRIES);
    // Close Options submenu cleanly via Escape; RespawnSpeedMode remains intact.
    input.key(KeyCode::Escape, true, false, false);
    let s_closed = sim.step(&[HostCommand::Play(input.take())], FRAME_60).unwrap();
    assert!(!s_closed.pause_options_open);
    assert_eq!(sim.respawn_speed_mode(), RespawnSpeedMode::FastWarp);
    // Avoid unused assertions below: close early check cleanly.
    let s_fast = s_closed;
    let pm_fast = s_fast.pause_menu.expect("Pause Menu stays open after closing Options submenu");
    assert!(pm_fast.fast_warp_respawn);
}

#[test]
fn q4_play_script_vendor_open_health_and_buyback_tab_parse() {
    use crate::play::script::parse_play_script;
    use crate::vendor_movie::VendorMovieTab;
    use crate::vendors::{VendorMachine, VendorPage, VendorsState};

    let parsed = parse_play_script(
        "vendor_open_health\nvendor_tab buyback\nvendor_tab buy\n0.05 0 0 0,vendor_open_health 0\n",
    )
    .expect("vendor_open_health and vendor_tab buyback must parse cleanly");
    assert!(parsed.actions[0].vendor_open_health);
    assert_eq!(parsed.actions[1].vendor_tab, Some(VendorMovieTab::BuyBack));
    assert_eq!(parsed.actions[2].vendor_tab, Some(VendorMovieTab::Buy));
    assert!(parsed.actions[3].vendor_open_health);

    let make_machine = |id: &str, name: &str, kind: ow_mission::vendors::ShopKind, loc: [f32; 3]| VendorMachine {
        id: id.to_string(),
        point: id.to_string(),
        display_name: name.to_string(),
        kind,
        location: loc,
        rotation: Rotator::default(),
        world_min: [loc[0] - 40.0, loc[1] - 40.0, loc[2]],
        world_max: [loc[0] + 40.0, loc[1] + 40.0, loc[2] + 120.0],
        stock: Vec::new(),
        restock_count: 0,
    };
    let weapons_near = make_machine(
        "Synth.WeaponsNear",
        "Marcus Munitions",
        ow_mission::vendors::ShopKind::Weapons,
        [50.0, 0.0, 0.0],
    );
    let health_far = make_machine(
        "Synth.HealthFar",
        "Dr. Zed's Meds",
        ow_mission::vendors::ShopKind::Health,
        [1400.0, 0.0, 0.0],
    );

    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_vendors(VendorsState::from_machines(
            vec![weapons_near, health_far],
            20.0,
            8,
            Vec::new(),
        ))
        .with_play_script(parse_play_script("vendor_open_health\nvendor_tab buyback\n").unwrap());

    let s1 = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        s1.vendor_ui.as_ref().map(|v| v.vendor_name.as_str()),
        Some("Dr. Zed's Meds")
    );
    assert_eq!(sim.vendors().page(), VendorPage::Buy);

    let _ = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(sim.vendors().page(), VendorPage::BuyBack);
    assert!(sim.vendors().is_buy_back_tab());

    // Also verify `face_fast_travel` stands ~240 uu in front with gentle upward pitch (+5..7 deg).
    let mut sim_ft = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_fast_travel_stations(synthetic_fast_travel_stations())
        .with_play_script(parse_play_script("face_fast_travel\n").unwrap());
    let s_ft = sim_ft.step(&[], FRAME_60).unwrap();
    assert_eq!(s_ft.interact_prompt.as_deref(), Some("[E] TRAVEL"));
    let dx = sim_ft.mover().location[0] - 200.0;
    let dy = sim_ft.mover().location[1];
    let dist = ow_core::num::sqrt_f64(dx * dx + dy * dy);
    assert!(
        (235.0..=245.0).contains(&dist),
        "face_fast_travel should stand ~240 uu from station (got {} uu)",
        ow_core::fmt::fmt_f(dist, 1)
    );
    let pitch_deg = f64::from(sim_ft.mover().view.pitch) * 360.0 / 65536.0;
    assert!(
        (5.0..=7.5).contains(&pitch_deg),
        "face_fast_travel should pitch gently upward (+5..7 deg, got {} deg)",
        ow_core::fmt::fmt_f(pitch_deg, 2)
    );
}

#[test]
fn pp4_native_hud_prompt_forwarding_and_face_vendor_script_action() {
    use crate::play::script::parse_play_script;
    use crate::play::ui_layer::bl2_hud_state_from_sim_snapshot;
    use crate::vendors::{VendorMachine, VendorsState};

    // 1. `face_fast_travel` produces `[E] TRAVEL` -> Scaleform `p1.tools` frame `"computer"`.
    let mut sim_ft = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_fast_travel_stations(synthetic_fast_travel_stations())
        .with_play_script(parse_play_script("face_fast_travel\n").unwrap());
    let snap_ft = sim_ft.step(&[], FRAME_60).unwrap();
    assert_eq!(snap_ft.interact_prompt.as_deref(), Some("[E] TRAVEL"));
    let hud_ft = bl2_hud_state_from_sim_snapshot(&snap_ft);
    assert_eq!(
        hud_ft
            .use_prompt
            .as_ref()
            .map(|u| (u.frame.as_str(), u.text.as_str())),
        Some(("computer", "[E] TRAVEL"))
    );

    // 2. `face_vendor` places Maya facing the Weapons machine -> `[E] SHOP` -> Scaleform `"shop"`.
    let vendor_machine = VendorMachine {
        id: "Synth.WeaponsPrompt".to_string(),
        point: "VendingMachine_0".to_string(),
        kind: ow_mission::vendors::ShopKind::Weapons,
        display_name: "Marcus Munitions".to_string(),
        location: [300.0, 0.0, 0.0],
        rotation: Rotator::default(),
        world_min: [265.0, -35.0, 0.0],
        world_max: [335.0, 35.0, 120.0],
        stock: Vec::new(),
        restock_count: 0,
    };
    let mut sim_v = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_vendors(VendorsState::from_machines(vec![vendor_machine], 20.0, 8, Vec::new()))
        .with_play_script(parse_play_script("face_vendor\n").unwrap());
    let snap_v = sim_v.step(&[], FRAME_60).unwrap();
    assert_eq!(snap_v.interact_prompt.as_deref(), Some("[E] SHOP"));
    let hud_v = bl2_hud_state_from_sim_snapshot(&snap_v);
    assert_eq!(
        hud_v
            .use_prompt
            .as_ref()
            .map(|u| (u.frame.as_str(), u.text.as_str())),
        Some(("shop", "[E] SHOP"))
    );

    // 3. When `interact_prompt` is `None` (e.g., overlay open / downed / fly mode), BOTH
    //    `build_bl2_hud_state_from_snapshot` (called directly by PlayDrawer) AND
    //    `bl2_hud_state_from_sim_snapshot` clear `use_prompt` cleanly even if `hud.target_prompt` is stale.
    let mut cleared = snap_v.clone();
    cleared.interact_prompt = None;
    let mut stale_hud = HudSnapshot::default();
    stale_hud.target_prompt = Some("[E] STALE".to_string());
    let direct_cleared = build_bl2_hud_state_from_snapshot(
        Some(&stale_hud),
        None,
        None,
        DownPhase::Downed,
        Some(0.5),
        false,
        None,
        None,
        None,
    );
    assert_eq!(direct_cleared.use_prompt, None);
    cleared.hud = Some(stale_hud);
    let hud_cleared = bl2_hud_state_from_sim_snapshot(&cleared);
    assert_eq!(hud_cleared.use_prompt, None);
}

#[test]
fn pp4_cross_family_weapon_and_gear_compare_arrows_and_3d_pickup_thumbs() {
    use crate::inventory::{GearItem, GearSlotKind, GearStatRow};
    use crate::loadout::PlayLoadout;
    use crate::vendor_movie::VendorCompareArrow;
    use crate::vendors::{VendorCurrency, VendorItemKind, VendorMachine, VendorStockItem, VendorsState};

    // 1. Equipped Pistol vs vendor Sniper Rifle (different weapon families!) MUST emit compare arrows.
    let mut equipped_pistol = synthetic_test_slot(30.0, 0.2, 10, 1.5);
    equipped_pistol.weapon_type = WeaponFamily::Pistol;
    equipped_pistol.card_accuracy = Some(85.0);

    let mut vendor_sniper = synthetic_test_slot(140.0, 0.8, 6, 3.2);
    vendor_sniper.weapon_type = WeaponFamily::SniperRifle;
    vendor_sniper.card_accuracy = Some(96.0);

    let weap_detail = build_vendor_weapon_card_detail(&vendor_sniper, Some(&equipped_pistol), true);
    assert_eq!(weap_detail.stats[0].compare, VendorCompareArrow::Better); // Damage
    assert_eq!(weap_detail.stats[1].compare, VendorCompareArrow::Better); // Accuracy
    assert_eq!(weap_detail.stats[2].compare, VendorCompareArrow::Worse); // Fire Rate
    assert_eq!(weap_detail.stats[3].compare, VendorCompareArrow::Worse); // Reload Speed
    assert_eq!(weap_detail.stats[4].compare, VendorCompareArrow::Worse); // Magazine Size

    // 2. Vendor Shield vs Maya's equipped Shield MUST emit compare arrows (Capacity Better, Delay Worse).
    let eq_shield = GearItem::new(
        100,
        GearSlotKind::Shield,
        "Equipped Shield",
        "Pangolin",
        "Common",
        8,
        50,
        vec![
            GearStatRow::new("capacity", "Capacity", 120.0, "120", 0, Some(true)),
            GearStatRow::new("recharge_rate", "Recharge Rate", 20.0, "20", 0, Some(true)),
            GearStatRow::new("recharge_delay", "Recharge Delay", 2.0, "2.0", 1, Some(false)),
        ],
        None,
    );
    let cand_shield = GearItem::new(
        101,
        GearSlotKind::Shield,
        "Vendor Shield",
        "Anshin",
        "Rare",
        8,
        240,
        vec![
            GearStatRow::new("capacity", "Capacity", 210.0, "210", 0, Some(true)),
            GearStatRow::new("recharge_rate", "Recharge Rate", 20.0, "20", 0, Some(true)),
            GearStatRow::new("recharge_delay", "Recharge Delay", 3.5, "3.5", 1, Some(false)),
        ],
        None,
    );
    let gear_detail = build_vendor_gear_card_detail(&cand_shield, Some(&eq_shield), true);
    assert_eq!(gear_detail.stats[0].compare, VendorCompareArrow::Better); // Capacity
    assert_eq!(gear_detail.stats[1].compare, VendorCompareArrow::Equal); // Recharge Rate
    assert_eq!(gear_detail.stats[2].compare, VendorCompareArrow::Worse); // Recharge Delay

    // 3. Ammo Box, Grenade Pickup, Health Vial emit real 3D StaticMesh thumbs;
    //    sold_out suppresses both has_external_thumbnail and VendorThumbItem cleanly.
    let stock_rows = vec![
        VendorStockItem {
            title: "Pistol Ammo".into(),
            subtitle: "AMMO".into(),
            rarity_name: "Common".into(),
            rarity_color: [0.9, 0.9, 0.9],
            item_level: 1,
            monetary_value: 20,
            price: 20,
            currency: VendorCurrency::Credits,
            featured: false,
            infinite_stock: true,
            sold_out: false,
            kind: VendorItemKind::Ammo {
                family: WeaponFamily::Pistol,
                amount: 36,
            },
        },
        VendorStockItem {
            title: "Grenades".into(),
            subtitle: "GRENADES".into(),
            rarity_name: "Common".into(),
            rarity_color: [0.9, 0.9, 0.9],
            item_level: 1,
            monetary_value: 35,
            price: 35,
            currency: VendorCurrency::Credits,
            featured: false,
            infinite_stock: true,
            sold_out: false,
            kind: VendorItemKind::Ammo {
                family: WeaponFamily::Launcher,
                amount: 3,
            },
        },
        VendorStockItem {
            title: "Health Now!".into(),
            subtitle: "HEALTH".into(),
            rarity_name: "Common".into(),
            rarity_color: [0.9, 0.9, 0.9],
            item_level: 1,
            monetary_value: 30,
            price: 30,
            currency: VendorCurrency::Credits,
            featured: false,
            infinite_stock: true,
            sold_out: false,
            kind: VendorItemKind::Health { heal_fraction: 1.0 },
        },
        VendorStockItem {
            title: "Sold Out Health".into(),
            subtitle: "HEALTH".into(),
            rarity_name: "Common".into(),
            rarity_color: [0.9, 0.9, 0.9],
            item_level: 1,
            monetary_value: 30,
            price: 30,
            currency: VendorCurrency::Credits,
            featured: false,
            infinite_stock: false,
            sold_out: true,
            kind: VendorItemKind::Health { heal_fraction: 0.5 },
        },
    ];
    let machine = VendorMachine {
        id: "Synth.AmmoHealth".into(),
        point: "VendingMachine_Ammo".into(),
        kind: ow_mission::vendors::ShopKind::Items,
        display_name: "Ammo Dump".into(),
        location: [200.0, 0.0, 0.0],
        rotation: Rotator::default(),
        world_min: [170.0, -30.0, 0.0],
        world_max: [230.0, 30.0, 110.0],
        stock: stock_rows,
        restock_count: 0,
    };
    let mut vendors = VendorsState::from_machines(vec![machine], 20.0, 8, Vec::new());
    vendors.open_index(0);
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_loadout(PlayLoadout::new(vec![equipped_pistol]))
        .with_vendors(vendors);
    sim.inventory.equipped_gear[GearSlotKind::Shield.index()] = Some(eq_shield);

    let view = sim
        .vendors()
        .overlay_view_with_inventory(500, 0, sim.loadout(), Some(sim.inventory()))
        .expect("open vendor view");
    let (details, thumbs) = sim.build_vendor_movie_details(&view, 8);

    // Row 0 (Pistol Ammo), Row 1 (Grenades), Row 2 (Health Now!) -> 3D StaticMesh thumbs enabled.
    for (idx, expected_mesh) in [
        (0usize, crate::gear_visuals::AMMO_PICKUP_PISTOL_MESH),
        (1usize, crate::gear_visuals::AMMO_PICKUP_GRENADE_MESH),
        (2usize, crate::gear_visuals::HEALTH_VIAL_MESH),
    ] {
        let det = details.row_details[idx].as_ref().expect("row detail");
        assert!(det.has_external_thumbnail, "row {idx} must enable 3D pickup thumbnail");
        match thumbs.rows.get(&idx) {
            Some(VendorThumbItem::Gear { spec, .. }) => {
                assert!(spec.is_static_mesh(), "row {idx} spec must be StaticMesh");
                assert_eq!(spec.skeletal_mesh_path.as_deref(), Some(expected_mesh));
            }
            other => panic!("row {idx} expected VendorThumbItem::Gear, got {other:?}"),
        }
    }
    // Row 3 (sold_out Health) -> suppressed cleanly.
    let sold_det = details.row_details[3].as_ref().expect("sold-out row detail");
    assert!(!sold_det.has_external_thumbnail);
    assert!(!thumbs.rows.contains_key(&3));
}

#[test]
fn wab_elemental_headshot_emits_floating_crit_enemy_bars_audio_and_vfx_hint() {
    use crate::audio::cues::PlayAudioCue;
    use crate::loadout::PlayLoadout;
    use crate::sanctuary_slice::{
        RANGE_SKIRMISHER_ID, SanctuaryRangeCombatState, SanctuaryRangeCombatant,
    };
    use crate::vfx::VfxElement;

    // Place a shielded Fire-weak skirmisher directly ahead along +X.
    // Maya spawns at z = 120 -> eye z = 190.
    // Skirmisher capsule center at z = 125 with half_height = 82 -> top_z = 207, headshot band = 166..=207.
    // Firing level along +X at eye z = 190 strikes the top 25% headshot band cleanly!
    let mut range = SanctuaryRangeCombatState::empty();
    let skirmisher = SanctuaryRangeCombatant::new_hostile_skirmisher([280.0, 0.0, 125.0])
        .with_shield(80.0)
        .with_level(9);
    range.spawn_combatant(skirmisher);

    let mut slot = synthetic_test_slot(30.0, 0.20, 12, 1.4);
    slot.card_element = Some("Fire".to_string());
    slot.card_status_dps = Some(24.0);
    slot.card_status_chance = Some(100.0); // 100% burn proc on hit
    let loadout = PlayLoadout::new(vec![slot]);

    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0));
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), mover, None, Rc::clone(&stats))
        .with_loadout(loadout)
        .with_sanctuary_range(range);

    // Sync snapshots on step 1, then fire a headshot on step 2.
    let _ = sim.step(&[], FRAME_60).unwrap();
    let fire = PlayInput {
        fire: true,
        ..PlayInput::default()
    };
    let snap = sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();

    assert_eq!(
        snap.vfx_element_hint,
        Some(VfxElement::Fire),
        "Fire weapon must publish VfxElement::Fire hint on Snapshot"
    );
    assert!(
        snap.extra_audio_cues.contains(&PlayAudioCue::CritHit),
        "headshot on range combatant must emit PlayAudioCue::CritHit, got {:?}",
        snap.extra_audio_cues
    );
    assert!(
        snap.floating_damage
            .iter()
            .any(|ev| ev.is_critical && ev.amount > 0.0),
        "headshot must emit FloatingDamageView with is_critical == true, got {:?}",
        snap.floating_damage
    );
    let bar = snap
        .enemy_health_bars
        .iter()
        .find(|b| b.display_name.contains("Skirmisher"))
        .expect("alive skirmisher must publish OverheadEnemyBarView");
    assert!(bar.has_shield, "shielded skirmisher bar must expose has_shield=true");
    assert!(
        bar.shield_frac < 1.0,
        "headshot damage must deplete skirmisher shield, got shield_frac={}",
        bar.shield_frac
    );
    assert!(bar.burning, "100% Fire status chance must ignite burning badge");
    assert_eq!(bar.level, 9);
    assert!(
        sim.sanctuary_range()
            .combatants()
            .iter()
            .any(|c| c.id == RANGE_SKIRMISHER_ID && c.is_staggered()),
        "headshot must trigger hit-react stagger on skirmisher"
    );
}

#[test]
fn wab_host_save_export_owsv_codec_and_import_round_trip() {
    use crate::loadout::PlayLoadout;
    use crate::sanctuary_slice::{
        SANCTUARY_FIRE_MISSION_PATH, SanctuaryFireMissionStage, SanctuaryFireMissionState,
    };
    use ow_save::model::{SaveMissionStatus, decode_host_session};

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let loadout = PlayLoadout::new(vec![
        synthetic_test_slot(25.0, 0.2, 12, 1.2),
        synthetic_test_slot(45.0, 0.3, 8, 1.6),
    ]);
    let mut mission = SanctuaryFireMissionState::from_definition(None);
    mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
    mission.set_player_progression(14, 40);

    let mut src = PlayWorld::new(world(), pawn(), None, Rc::clone(&stats))
        .with_loadout(loadout.clone())
        .with_money(4_321)
        .with_eridium(27)
        .with_map_name("Sanctuary_P")
        .with_sanctuary_mission(mission);
    src.player_level = 14;
    src.player_experience = 12_450;
    src.ammo_reserves[0] = 77;
    src.apply_ammo_reserve_to_loadout(WeaponFamily::Pistol);
    src.ammo_reserves[1] = 145;
    src.apply_ammo_reserve_to_loadout(WeaponFamily::Smg);
    src.inventory.capacity = 24;
    // Switch active weapon to slot 2 (index 1).
    let mut slot2 = PlayActions::default();
    slot2.slot_select = Some(2);
    let _ = src.step(&[HostCommand::PlayActions(slot2)], FRAME_60).unwrap();

    let exported = src.export_host_save(3, "Sanctuary_P");
    assert_eq!(exported.save_slot_id, 3);
    assert_eq!(exported.character.level, 14);
    assert_eq!(exported.character.experience, 12_450);
    assert_eq!(exported.wallet.money, 4_321);
    assert_eq!(exported.wallet.eridium, 27);
    assert_eq!(exported.world.backpack_capacity, 24);
    assert_eq!(exported.world.active_weapon_slot, 1);
    assert!(
        exported
            .missions
            .iter()
            .any(|m| m.mission_path == SANCTUARY_FIRE_MISSION_PATH && m.status == SaveMissionStatus::Active)
    );

    let encoded = exported
        .encode_host_session()
        .expect("exported PlayWorld save must validate and encode cleanly");
    let decoded = decode_host_session(&encoded)
        .expect("encoded OWSV v1 session must decode cleanly");
    assert_eq!(decoded, exported);

    // Import into a fresh PlayWorld and verify every persisted field round-trips.
    let dst_stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut dst = PlayWorld::new(world(), pawn(), None, dst_stats)
        .with_loadout(loadout)
        .with_money(0)
        .with_eridium(0)
        .with_sanctuary_mission(SanctuaryFireMissionState::from_definition(None));
    dst.import_host_save(&decoded);

    assert_eq!(dst.player_money(), 4_321);
    assert_eq!(dst.player_eridium(), 27);
    assert_eq!(dst.player_level(), 14);
    assert_eq!(dst.player_experience(), 12_450);
    assert_eq!(dst.ammo_reserve_for(WeaponFamily::Pistol), 77);
    assert_eq!(dst.ammo_reserve_for(WeaponFamily::Smg), 145);
    assert_eq!(dst.inventory().capacity(), 24);
    assert_eq!(dst.loadout().unwrap().active_index(), 1);
    assert_eq!(
        dst.sanctuary_mission().unwrap().stage(),
        SanctuaryFireMissionStage::KillTargetWithFire
    );
    assert!(
        dst.visited_teleporters()
            .iter()
            .any(|t| t.eq_ignore_ascii_case("Sanctuary_P"))
    );
}

#[test]
fn wab_front_end_script_directive_keyboard_navigation_and_quit() {
    use crate::pause_movie::{FrontEndPage, VaultHunterClass};
    use crate::play::script::parse_play_script;

    // 1. `front_end_open` script directive opens the Front-End menu and publishes FrontEndMenuState on Snapshot.
    let parsed = parse_play_script("front_end_open 0.05 open_title\nwait 0.05 hold_title\n")
        .expect("front_end_open script must parse");
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut scripted_sim =
        PlayWorld::new(world(), pawn(), None, stats).with_play_script(parsed);
    let snap = scripted_sim.step(&[], FRAME_60).unwrap();
    let fe = snap
        .front_end_menu
        .as_ref()
        .expect("front_end_open must publish FrontEndMenuState on Snapshot");
    assert!(fe.open);
    assert_eq!(fe.page, FrontEndPage::Main);
    // Without a saved session, Continue (0) is disabled so selection lands on New Game (1).
    assert_eq!(fe.selected_index, 1);

    // 2. Interactive keyboard navigation across the authentic 10-entry Main Menu:
    //    SelectCharacter (5) -> pick Siren -> Back -> Options (6) -> Back -> NewGame (1) -> live play.
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_front_end_open(true, false, 1, None);
    let s0 = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(s0.front_end_menu.as_ref().unwrap().selected_index, 1); // New Game

    // Move Down 4 steps from New Game (1) to Select Character (5) and press Enter.
    let mut down = PlayActions::default();
    down.ui_nav = 4;
    let _ = sim.step(&[HostCommand::PlayActions(down)], FRAME_60).unwrap();
    let mut confirm = PlayActions::default();
    confirm.ui_confirm = true;
    let s_char = sim.step(&[HostCommand::PlayActions(confirm)], FRAME_60).unwrap();
    assert_eq!(
        s_char.front_end_menu.as_ref().unwrap().page,
        FrontEndPage::SelectCharacter
    );

    // Confirm Siren (index 0) and press Escape to go back to Main on Select Character (5).
    let s_sel = sim.step(&[HostCommand::PlayActions(confirm)], FRAME_60).unwrap();
    assert_eq!(
        s_sel.front_end_menu.as_ref().unwrap().selected_class,
        VaultHunterClass::Siren
    );
    let mut cancel = PlayActions::default();
    cancel.ui_cancel = true;
    let s_back = sim.step(&[HostCommand::PlayActions(cancel)], FRAME_60).unwrap();
    assert_eq!(s_back.front_end_menu.as_ref().unwrap().page, FrontEndPage::Main);
    assert_eq!(s_back.front_end_menu.as_ref().unwrap().selected_index, 5);

    // Navigate down 1 step to Options (6), open it, and verify Escape returns to Main on Options (6).
    let mut down1 = PlayActions::default();
    down1.ui_nav = 1;
    let _ = sim.step(&[HostCommand::PlayActions(down1)], FRAME_60).unwrap();
    let s_opt = sim.step(&[HostCommand::PlayActions(confirm)], FRAME_60).unwrap();
    assert_eq!(s_opt.front_end_menu.as_ref().unwrap().page, FrontEndPage::Options);
    let s_back_opt = sim.step(&[HostCommand::PlayActions(cancel)], FRAME_60).unwrap();
    assert_eq!(s_back_opt.front_end_menu.as_ref().unwrap().page, FrontEndPage::Main);
    assert_eq!(s_back_opt.front_end_menu.as_ref().unwrap().selected_index, 6);

    // Move back up 5 steps to New Game (1) and press Enter -> directly emits StartNewGame!
    let mut up5 = PlayActions::default();
    up5.ui_nav = -5;
    let _ = sim.step(&[HostCommand::PlayActions(up5)], FRAME_60).unwrap();
    let s_play = sim.step(&[HostCommand::PlayActions(confirm)], FRAME_60).unwrap();
    assert!(
        s_play.front_end_menu.is_none(),
        "StartNewGame must close Front-End menu cleanly into live play"
    );
    assert!(!s_play.finished);

    // 3. Re-open Front-End, wrap Up from New Game (1) past disabled Continue (0) to Quit (9),
    //    and confirm -> sets Snapshot::finished = true.
    let mut quit_sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_front_end_open(true, false, 1, None);
    let mut to_quit = PlayActions::default();
    to_quit.ui_nav = -1; // 1 (NewGame) -> wraps past disabled 0 (Continue) -> 9 (Quit)
    let _ = quit_sim.step(&[HostCommand::PlayActions(to_quit)], FRAME_60).unwrap();
    let s_quit = quit_sim.step(&[HostCommand::PlayActions(confirm)], FRAME_60).unwrap();
    assert!(s_quit.finished, "Quit from Front-End must set finished=true");
    assert!(s_quit.front_end_menu.is_none());
}

#[test]
fn wab_dialog_subtitle_emits_on_fire_mission_accept_and_decays() {
    use crate::audio::cues::PlayAudioCue;
    use crate::play::script::parse_play_script;
    use crate::sanctuary_slice::SanctuaryFireMissionState;

    let parsed = parse_play_script("mission_accept 0.05\nwait 12.5\n").unwrap();
    let mission = SanctuaryFireMissionState::from_definition(None);
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_sanctuary_mission(mission)
        .with_play_script(parsed);

    let s_accept = sim.step(&[], FRAME_60).unwrap();
    assert!(
        s_accept.extra_audio_cues.contains(&PlayAudioCue::MissionAccept),
        "mission_accept must emit PlayAudioCue::MissionAccept"
    );
    let sub = s_accept
        .dialog_subtitle
        .as_ref()
        .expect("accepting Fire Mission must emit a DialogSubtitleView");
    assert_eq!(sub.speaker, "Marcus");
    assert!(!sub.line.trim().is_empty());
    assert!(
        sub.remaining_sec >= 2.0 && sub.remaining_sec <= 12.0,
        "data-driven subtitle duration must be within [2.0, 12.0]s, got {}",
        sub.remaining_sec
    );

    // Step past data-driven duration -> subtitle decays and clears cleanly.
    let mut last_snap = s_accept;
    for _ in 0..800 {
        last_snap = sim.step(&[], FRAME_60).unwrap();
        if last_snap.dialog_subtitle.is_none() {
            break;
        }
    }
    assert!(
        last_snap.dialog_subtitle.is_none(),
        "DialogSubtitleView must decay to None after its data-driven duration"
    );
}

#[test]
fn wab_cross_map_fast_travel_propagates_transition_request_and_carryover_save() {
    use crate::audio::cues::PlayAudioCue;
    use crate::down::RespawnSpeedMode;
    use crate::fast_travel_station::discover_installed_travel_destinations;

    // Create a clean synthetic temp cooked directory containing Sanctuary_P.upk and SouthernShelf_P.upk.
    let unique = format!(
        "ow_wab_ft_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    );
    let tmp_cooked = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&tmp_cooked).expect("create synthetic cooked dir");
    std::fs::write(tmp_cooked.join("Sanctuary_P.upk"), b"SYNTH_SANCTUARY").unwrap();
    std::fs::write(tmp_cooked.join("SouthernShelf_P.upk"), b"SYNTH_SHELF").unwrap();

    let destinations = discover_installed_travel_destinations(&tmp_cooked, "Sanctuary_P");
    assert_eq!(destinations.len(), 2);

    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_map_name("Sanctuary_P")
        .with_money(888)
        .with_eridium(12)
        .with_save_slot(Some(5))
        .with_respawn_speed_mode(RespawnSpeedMode::FastWarp)
        .with_installed_travel_destinations(destinations, Some(tmp_cooked.clone()));

    // Open Fast Travel menu via helper / script directive.
    sim.open_fast_travel_menu();
    let s_open = sim.step(&[], FRAME_60).unwrap();
    assert!(s_open.extra_audio_cues.contains(&PlayAudioCue::FastTravelOpen));
    assert!(sim.fast_travel_menu().open);

    // Select Southern Shelf (the non-current destination) and confirm travel.
    let target_idx = sim
        .fast_travel_menu()
        .locations
        .iter()
        .position(|l| !l.is_current && l.outpost_name.eq_ignore_ascii_case("SouthernShelf_P"))
        .expect("SouthernShelf_P must appear in discovered Fast Travel destinations");
    let delta = (target_idx as i32) - (sim.fast_travel_menu().selected as i32);
    if delta != 0 {
        let mut nav = PlayActions::default();
        nav.ui_nav = delta;
        let _ = sim.step(&[HostCommand::PlayActions(nav)], FRAME_60).unwrap();
    }
    let mut confirm = PlayActions::default();
    confirm.ui_confirm = true;
    let _ = sim.step(&[HostCommand::PlayActions(confirm)], FRAME_60).unwrap();

    let req = sim
        .pending_map_transition()
        .expect("confirming another installed map must set pending_map_transition");
    assert!(!req.is_same_map);
    assert_eq!(req.target_map_name, "SouthernShelf_P");

    // Step through the FastWarp wormhole tunnel (~0.55 s = 33 ticks) until session finishes with handoff.
    let mut finished_snap = None;
    for _ in 0..60 {
        let s = sim.step(&[], FRAME_60).unwrap();
        if s.finished {
            finished_snap = Some(s);
            break;
        }
    }
    let finished_snap = finished_snap.expect("cross-map wormhole completion must finish map session cleanly");
    assert!(finished_snap.finished);

    let bridged_req = bridge
        .take_map_transition()
        .expect("ActionBridge must carry MapTransitionRequest to main.rs");
    assert_eq!(bridged_req.target_map_name, "SouthernShelf_P");
    assert!(!bridged_req.is_same_map);

    let carryover = bridge
        .take_session_save()
        .expect("ActionBridge must carry exported PlayerSaveGame carryover");
    assert_eq!(carryover.save_slot_id, 5);
    assert_eq!(carryover.wallet.money, 888);
    assert_eq!(carryover.wallet.eridium, 12);
    assert_eq!(carryover.world.last_map_name, "SouthernShelf_P");

    let _ = std::fs::remove_dir_all(&tmp_cooked);
}

#[test]
fn wab_int_r1_front_end_save_semantics_and_mouse_fast_warp_toggle() {
    use crate::down::RespawnSpeedMode;
    use crate::pause_movie::{FrontEndMenuAction, VaultHunterClass};

    let mut saved = ow_save::model::PlayerSaveGame::default();
    saved.character.character_class = VaultHunterClass::Commando.character_class_path().to_string();
    saved.character.level = 19;
    saved.wallet.money = 9_999;
    saved.wallet.eridium = 42;

    // 1. Quitting straight from Front-End MUST NOT export/overwrite any save slot on Drop.
    let bridge_quit = ActionBridge::default();
    {
        let mut sim_quit = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
            .with_action_bridge(bridge_quit.clone())
            .with_save_slot(Some(3))
            .with_front_end_open(true, true, 3, Some("LV 19".into()))
            .with_pending_continue_save(Some(saved.clone()));
        assert!(bridge_quit.is_modal_open());
        bridge_quit.push_front_end_action(FrontEndMenuAction::Quit);
        let snap = sim_quit.step(&[], FRAME_60).unwrap();
        assert!(snap.finished);
    }
    assert!(
        bridge_quit.take_session_save().is_none(),
        "quitting from Front-End before entering play must not export a session save"
    );

    // 2. Selecting StartNewGame discards the pending save (does NOT import $9,999 / Lv 19).
    let bridge_new = ActionBridge::default();
    let mut sim_new = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge_new.clone())
        .with_front_end_open(true, true, 3, Some("LV 19".into()))
        .with_pending_continue_save(Some(saved.clone()));
    bridge_new.push_front_end_action(FrontEndMenuAction::StartNewGame {
        class: VaultHunterClass::Siren,
    });
    let _ = sim_new.step(&[], FRAME_60).unwrap();
    assert_ne!(sim_new.player_money(), 9_999);
    assert_ne!(sim_new.player_level, 19);

    // 3. Selecting ContinueSession imports the deferred save (including selected_class) AND
    //    mouse-clicking ToggleFastWarpRespawn toggles host_down.speed_mode() cleanly.
    let bridge_cont = ActionBridge::default();
    let mut sim_cont = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge_cont.clone())
        .with_respawn_speed_mode(RespawnSpeedMode::ClassicBl2)
        .with_front_end_open(true, true, 3, Some("LV 19".into()))
        .with_pending_continue_save(Some(saved));
    bridge_cont.push_front_end_action(FrontEndMenuAction::ToggleFastWarpRespawn);
    let s1 = sim_cont.step(&[], FRAME_60).unwrap();
    assert_eq!(sim_cont.respawn_speed_mode(), RespawnSpeedMode::FastWarp);
    assert!(s1.front_end_menu.as_ref().unwrap().fast_warp_respawn);
    assert!(sim_cont.pause_menu.fast_warp_respawn);

    bridge_cont.push_front_end_action(FrontEndMenuAction::ContinueSession { save_slot: 3 });
    let s2 = sim_cont.step(&[], FRAME_60).unwrap();
    assert!(s2.front_end_menu.is_none());
    assert_eq!(sim_cont.player_money(), 9_999);
    assert_eq!(sim_cont.player_eridium(), 42);
    assert_eq!(sim_cont.player_level, 19);
    assert_eq!(sim_cont.front_end_menu.selected_class, VaultHunterClass::Commando);
}

// =================================================================================================
// Lane WD-INT synthetic unit tests (AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED stand-ins)
// =================================================================================================

#[test]
fn wd_int_grenade_throw_detonates_with_aoe_hitmarker_xp_and_audio_cues() {
    use crate::audio::cues::PlayAudioCue;
    use crate::inventory::{GearItem, GearSlotKind, GearStatRow, InventoryState};
    use crate::sanctuary_slice::{SanctuaryRangeCombatState, SanctuaryRangeCombatant};

    // Synthetic inventory with a short-fuse Homing fire grenade mod so detonation steers cleanly onto target.
    let mut inv = InventoryState::new();
    inv.equipped_gear[GearSlotKind::GrenadeMod.index()] = Some(GearItem::new(
        7001,
        GearSlotKind::GrenadeMod,
        "Synthetic Homing Fire Burst",
        "Torgue",
        "Rare",
        8,
        240,
        vec![
            GearStatRow::new("damage", "Grenade Damage", 280.0, "280", 0, Some(true)),
            GearStatRow::new("radius", "Blast Radius", 420.0, "420", 0, Some(true)),
            GearStatRow::new("fuse", "Fuse Time", 0.35, "0.35", 2, Some(false)),
        ],
        Some("Homing".into()),
    ));

    let mut range = SanctuaryRangeCombatState::empty();
    let mut enemy = SanctuaryRangeCombatant::new_hostile_skirmisher([240.0, 0.0, 44.0]);
    enemy.hp = 100.0;
    enemy.max_hp = 100.0;
    enemy.attack_damage = 0.0;
    range.spawn_combatant(enemy);

    let level_pawn = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0));
    let mut sim = PlayWorld::new(world(), level_pawn, None, Rc::new(RefCell::new(PlayStats::default())))
        .with_inventory(inv)
        .with_sanctuary_range(range);

    assert_eq!(sim.grenade_count(), 3);
    let throw_cmd = HostCommand::PlayActions(PlayActions {
        grenade_throw: true,
        ..PlayActions::default()
    });
    let s1 = sim.step(&[throw_cmd], FRAME_60).unwrap();
    assert_eq!(sim.grenade_count(), 2, "G throw must decrement grenade count");
    assert_eq!(s1.grenade_counts, Some((2, 3)));
    assert!(
        s1.extra_audio_cues.contains(&PlayAudioCue::GrenadeThrow),
        "grenade throw must emit PlayAudioCue::GrenadeThrow"
    );
    assert!(
        !s1.active_grenades.is_empty(),
        "thrown grenade must appear in Snapshot::active_grenades"
    );
    assert!(
        s1.combat_viewmodel_pose.grenade_t > 0.0,
        "throwing a grenade must drive combat_viewmodel_pose.grenade_t"
    );

    // Advance past the 0.25 s fuse so Longbow detonates in front of the player (enemy at X=300).
    let mut saw_explosion_cue = false;
    let mut saw_burst = false;
    let mut saw_hitmarker = false;
    let mut saw_xp_popup = false;
    for _ in 0..30 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        if snap.extra_audio_cues.contains(&PlayAudioCue::GrenadeExplosion) {
            saw_explosion_cue = true;
        }
        if !snap.elemental_bursts.is_empty() {
            saw_burst = true;
        }
        if snap.hitmarker.is_some() {
            saw_hitmarker = true;
        }
        if !snap.xp_popups.is_empty() {
            saw_xp_popup = true;
        }
    }
    assert!(saw_explosion_cue, "detonation must emit PlayAudioCue::GrenadeExplosion");
    assert!(saw_burst, "detonation must emit elemental burst VFX");
    assert!(saw_hitmarker, "grenade AoE hit must trigger reticle hitmarker");
    assert!(saw_xp_popup, "grenade kill must emit +XP popup");
    assert!(
        !sim.sanctuary_range().combatants()[0].alive,
        "enemy inside blast radius must be killed by grenade AoE"
    );

    // Throwing when at 0 grenades must be refused cleanly.
    for _ in 0..3 {
        let _ = sim.step(&[throw_cmd], FRAME_60).unwrap();
    }
    assert_eq!(sim.grenade_count(), 0);
    let refused = sim.step(&[throw_cmd], FRAME_60).unwrap();
    assert!(
        !refused.extra_audio_cues.contains(&PlayAudioCue::GrenadeThrow),
        "grenade throw must be refused cleanly at 0 grenades"
    );
}

#[test]
fn wd_int_melee_strike_deals_level_and_roid_scaled_damage_stagger_and_cues() {
    use crate::audio::cues::PlayAudioCue;
    use crate::inventory::{GearItem, GearSlotKind, GearStatRow, InventoryState};
    use crate::sanctuary_slice::{SanctuaryRangeCombatState, SanctuaryRangeCombatant};

    let mut inv = InventoryState::new();
    inv.equipped_gear[GearSlotKind::Shield.index()] = Some(GearItem::new(
        7002,
        GearSlotKind::Shield,
        "Synthetic Maylay Roid Shield",
        "Bandit",
        "Rare",
        8,
        300,
        vec![
            GearStatRow::new("capacity", "Capacity", 120.0, "120", 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", 15.0, "15", 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", 6.0, "6.0", 1, Some(false)),
            GearStatRow::new("roiddamage", "Roid Damage", 95.0, "+95", 0, Some(true)),
        ],
        None,
    ));

    let mut range = SanctuaryRangeCombatState::empty();
    let mut enemy = SanctuaryRangeCombatant::new_hostile_skirmisher([120.0, 0.0, 44.0]);
    enemy.hp = 500.0;
    enemy.max_hp = 500.0;
    enemy.attack_damage = 0.0;
    range.spawn_combatant(enemy);

    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_inventory(inv)
        .with_sanctuary_range(range);
    // Deplete shield so Roid melee bonus (+95) activates.
    sim.damage_host_shield(500.0);
    assert_eq!(sim.host_shield(), 0.0);

    let melee_cmd = HostCommand::PlayActions(PlayActions {
        melee: true,
        ..PlayActions::default()
    });
    let s1 = sim.step(&[melee_cmd], FRAME_60).unwrap();
    assert!(
        s1.extra_audio_cues.contains(&PlayAudioCue::MeleeSwing),
        "melee trigger must emit PlayAudioCue::MeleeSwing"
    );
    assert!(
        s1.combat_viewmodel_pose.melee_t > 0.0,
        "melee swing must drive combat_viewmodel_pose.melee_t"
    );

    let mut saw_impact = false;
    let mut saw_hitmarker = false;
    let mut saw_stagger = false;
    // Live-confirmed BL2 melee impact fires at 0.30 s (~18 ticks at 60 Hz; CONTROLS.md:74-81).
    for _ in 0..22 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        if snap.extra_audio_cues.contains(&PlayAudioCue::MeleeImpact) {
            saw_impact = true;
        }
        if snap.hitmarker.is_some() {
            saw_hitmarker = true;
        }
        if sim.sanctuary_range().combatants()[0].is_staggered() {
            saw_stagger = true;
        }
    }
    assert!(saw_impact, "melee strike in range must emit PlayAudioCue::MeleeImpact");
    assert!(saw_hitmarker, "melee strike hit must trigger reticle hitmarker");
    assert!(saw_stagger, "melee strike must stagger target combatant");
    let dealt = 500.0 - sim.sanctuary_range().combatants()[0].hp;
    assert!(
        dealt > 120.0,
        "expected level-scaled melee + 95 Roid bonus (> 120 dmg), got {dealt}"
    );
}

#[test]
fn wd_int_ads_smoothly_zooms_fov_tightens_spread_and_updates_viewmodel_pose() {
    use crate::play::script::parse_play_script;

    let script = parse_play_script("ads_on\nwait 0.25\nads_off\nwait 0.25\n").unwrap();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_fov_deg(90.0)
        .with_play_script(script);

    let base_fov = sim.effective_fov_deg();
    assert!((base_fov - 90.0).abs() < 1e-3);
    assert!((sim.ads_state().spread_multiplier() - 1.0).abs() < 1e-4);

    // Step through ads_on + 0.25s wait (16 ticks).
    let mut max_ads_blend = 0.0f32;
    let mut min_fov = 90.0f32;
    let mut min_spread_mult = 1.0f32;
    for _ in 0..16 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        max_ads_blend = max_ads_blend.max(snap.combat_viewmodel_pose.ads_blend);
        if let Some(fov) = snap.effective_fov_deg {
            min_fov = min_fov.min(fov);
        }
        min_spread_mult = min_spread_mult.min(sim.ads_state().spread_multiplier());
    }
    assert!(max_ads_blend > 0.95, "ADS blend must smoothly reach ~1.0 (got {max_ads_blend})");
    assert!(
        min_fov < 88.5,
        "ADS vertical-tangent AimedFov must narrow camera FOV from 90 deg (got {min_fov})"
    );
    assert!(
        min_spread_mult < 0.35,
        "ADS must tighten spread_multiplier toward 0.28 (got {min_spread_mult})"
    );

    // Step through ads_off + 0.25s wait to confirm smooth return to hip-fire.
    let mut last_snap = Snapshot::default();
    for _ in 0..20 {
        last_snap = sim.step(&[], FRAME_60).unwrap();
    }
    assert!(
        last_snap.combat_viewmodel_pose.ads_blend < 0.01,
        "ads_off must return ads_blend to 0.0"
    );
    assert!(
        last_snap.effective_fov_deg.is_none(),
        "returning to hip-fire must clear Snapshot::effective_fov_deg"
    );
}

#[test]
fn wd_int_interactive_chest_opening_spawns_3d_drops_emits_cue_and_refuses_double_open() {
    use crate::audio::cues::PlayAudioCue;
    use crate::interact::{LootContainerKind, LootContainerPlacement, LootContainerRegistry};
    use crate::play::script::parse_play_script;

    // 1. Live aim + [E] interact flow (grounded pawn at yaw 0 facing a Red Weapon Chest 150 UU ahead).
    let level_pawn = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0));
    let reg = LootContainerRegistry::from_placements([LootContainerPlacement {
        object_path: "SynthMap.RedWeaponChest_0".into(),
        kind: LootContainerKind::RedWeaponChest,
        pos: [150.0, 0.0, 86.0],
        yaw_rad: std::f32::consts::PI,
    }]);
    let mut sim = PlayWorld::new(world(), level_pawn, None, Rc::new(RefCell::new(PlayStats::default())))
        .with_loot_containers(reg);

    let s_aim = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        s_aim.interact_prompt.as_deref(),
        Some("[E] OPEN RED WEAPON CHEST"),
        "aiming at closed WD2 container must surface [E] OPEN prompt"
    );

    let s_open = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert!(
        s_open.extra_audio_cues.contains(&PlayAudioCue::ChestOpen),
        "opening WD2 container must emit PlayAudioCue::ChestOpen"
    );
    assert!(
        s_open.world_audio_cues.contains(&WorldAudioCue::ChestOpen),
        "opening WD2 container must emit WorldAudioCue::ChestOpen"
    );
    assert!(
        !sim.loot().pickups().is_empty(),
        "opening WD2 container must spawn real 3D pop-out LootPickup drops"
    );
    assert_eq!(s_open.status_toast.as_deref(), Some("OPENED RED WEAPON CHEST"));

    let drop_count_after_first = sim.loot().pickups().len();
    let s_second = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert!(
        !s_second.extra_audio_cues.contains(&PlayAudioCue::ChestOpen),
        "already-open container must refuse double-open"
    );
    assert!(
        sim.loot().pickups().len() <= drop_count_after_first,
        "double-open refusal must never spawn additional drops (a second E may only collect an existing drop)"
    );

    // 2. Deterministic play-script `open_chest` directive with empty registry falls back cleanly.
    let script = parse_play_script("open_chest\nwait 0.1\n").unwrap();
    let mut sim_script =
        PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
            .with_play_script(script);
    let s_sc = sim_script.step(&[], FRAME_60).unwrap();
    assert!(s_sc.extra_audio_cues.contains(&PlayAudioCue::ChestOpen));
    assert!(!sim_script.loot().pickups().is_empty());
}

#[test]
fn wd_int_multi_class_switching_updates_hud_icon_and_activates_6class_action_skills() {
    use crate::audio::cues::PlayAudioCue;
    use crate::hud_movie::HudVaultHunterIcon;
    use crate::overlay::MinimapBlipKind;
    use crate::play::script::parse_play_script;
    use crate::sanctuary_slice::{
        ActiveActionSkillKind, SanctuaryRangeCombatState, SanctuaryRangeCombatant,
    };

    // 1. Axton (Commando): Sabre Turret deploys, emits TurretOrCompanion minimap blip, and auto-fires.
    let mut range = SanctuaryRangeCombatState::empty();
    let mut enemy = SanctuaryRangeCombatant::new_hostile_skirmisher([400.0, 0.0, 44.0]);
    enemy.hp = 200.0;
    enemy.max_hp = 200.0;
    enemy.attack_damage = 0.0;
    range.spawn_combatant(enemy);

    let script = parse_play_script("select_class axton\nphaselock\nwait 0.8\n").unwrap();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_sanctuary_range(range)
        .with_play_script(script);

    let s1 = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        s1.hud_skill_class.as_ref().map(|o| o.class_icon),
        Some(HudVaultHunterIcon::Commando)
    );
    let s2 = sim.step(&[], FRAME_60).unwrap();
    assert!(
        s2.extra_audio_cues
            .contains(&PlayAudioCue::ActionSkillTurretDeploy),
        "Commando F must emit ActionSkillTurretDeploy"
    );
    assert_eq!(sim.action_skill().kind, ActiveActionSkillKind::SabreTurret);
    assert!(sim.action_skill().is_active());
    assert!(
        s2.hud_skill_class
            .as_ref()
            .and_then(|o| o.action_skill_active_frac)
            .is_some(),
        "active Sabre Turret must populate HUD active drain bar"
    );
    assert!(
        s2.minimap
            .as_ref()
            .is_some_and(|m| m.blips.iter().any(|b| b.kind == MinimapBlipKind::TurretOrCompanion)),
        "deployed Sabre Turret must appear on rotating minimap"
    );
    for _ in 0..40 {
        let _ = sim.step(&[], FRAME_60).unwrap();
    }
    assert!(
        sim.sanctuary_range().combatants()[0].hp < 200.0,
        "Sabre Turret must autonomously fire and damage nearby enemies"
    );

    // 2. Zer0 (Assassin): Decepti0n enters stealth and plays ActionSkillCloak.
    let script_zero = parse_play_script("select_class zero\nphaselock\nwait 0.2\n").unwrap();
    let mut sim_zero =
        PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
            .with_play_script(script_zero);
    let sz1 = sim_zero.step(&[], FRAME_60).unwrap();
    assert_eq!(
        sz1.hud_skill_class.as_ref().map(|o| o.class_icon),
        Some(HudVaultHunterIcon::Assassin)
    );
    let sz2 = sim_zero.step(&[], FRAME_60).unwrap();
    assert!(sz2.extra_audio_cues.contains(&PlayAudioCue::ActionSkillCloak));
    assert!(sim_zero.action_skill().stealth_active());

    // 3. Salvador (Gunzerker): Gunzerking activates buff slot & instant heal.
    let script_sal = parse_play_script("select_class salvador\nphaselock\nwait 0.2\n").unwrap();
    let mut sim_sal =
        PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
            .with_host_health(40.0, 200.0)
            .with_play_script(script_sal);
    let ss1 = sim_sal.step(&[], FRAME_60).unwrap();
    assert_eq!(
        ss1.hud_skill_class.as_ref().map(|o| o.class_icon),
        Some(HudVaultHunterIcon::Gunzerker)
    );
    let ss2 = sim_sal.step(&[], FRAME_60).unwrap();
    assert!(sim_sal.action_skill().is_dual_wielding());
    assert!(
        sim_sal.host_health() > 100.0,
        "Gunzerking activation must grant 50% instant heal"
    );
    assert!(
        ss2.hud_skill_class
            .as_ref()
            .is_some_and(|o| o.active_buffs.iter().any(|b| b.label == "GUNZERKING")),
        "Gunzerking must populate HUD buff badge"
    );
}

#[test]
fn wd_int_outdoor_map_auto_spawns_encounters_and_populates_minimap_blips() {
    use crate::overlay::MinimapBlipKind;

    // Sanctuary_P stays a clean hub with 0 unsolicited enemies.
    let mut hub = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("Sanctuary_P");
    let _ = hub.step(&[], FRAME_60).unwrap();
    assert!(
        hub.sanctuary_range().combatants().is_empty(),
        "Sanctuary_P must not auto-spawn unsolicited combat encounters"
    );

    // Outdoor Ice_P auto-spawns Bullymong + Bandit encounters and populates minimap Enemy blips.
    let mut ice = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("Ice_P");
    let snap = ice.step(&[], FRAME_60).unwrap();
    assert!(
        !ice.sanctuary_range().combatants().is_empty(),
        "Ice_P must auto-spawn outdoor encounter enemies at play start"
    );
    let mm = snap.minimap.as_ref().expect("minimap must be populated in Snapshot");
    assert!(mm.visible);
    assert_eq!(mm.area_label, "Ice_P");
    assert!(
        mm.blips.iter().any(|b| b.kind == MinimapBlipKind::Enemy),
        "live outdoor enemies must appear as MinimapBlipKind::Enemy blips"
    );
}

#[test]
fn wd_int_shield_break_nova_and_directional_damage_arc() {
    use crate::inventory::{GearItem, GearSlotKind, GearStatRow, InventoryState};
    use crate::sanctuary_slice::{SanctuaryRangeCombatState, SanctuaryRangeCombatant};

    let mut inv = InventoryState::new();
    inv.equipped_gear[GearSlotKind::Shield.index()] = Some(GearItem::new(
        7003,
        GearSlotKind::Shield,
        "Synthetic Fire Nova Shield",
        "Maliwan",
        "Rare",
        8,
        350,
        vec![
            GearStatRow::new("capacity", "Capacity", 50.0, "50", 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", 10.0, "10", 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", 5.0, "5.0", 1, Some(false)),
            GearStatRow::new("novadamage", "Nova Damage", 180.0, "180", 0, Some(true)),
            GearStatRow::new("novaradius", "Nova Radius", 400.0, "400", 0, Some(true)),
        ],
        None,
    ));
    inv.equipped_gear[GearSlotKind::Shield.index()]
        .as_mut()
        .unwrap()
        .element = Some("fire".into());

    let mut range = SanctuaryRangeCombatState::empty();
    // Place enemy directly to the player's right (+Y in UE3 Z-up when yaw == 0) within Nova radius.
    let mut enemy = SanctuaryRangeCombatant::new_hostile_skirmisher([0.0, 200.0, 44.0]);
    enemy.hp = 400.0;
    enemy.max_hp = 400.0;
    enemy.attack_damage = 65.0;
    enemy.attack_interval_sec = 0.05;
    enemy.attack_cooldown_sec = 0.01;
    enemy.attack_range_uu = 500.0;
    range.spawn_combatant(enemy);

    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_inventory(inv)
        .with_sanctuary_range(range);
    assert!((sim.host_shield() - 50.0).abs() < 1e-3);

    // Step 2 frames so the enemy attacks, breaks the 50-capacity Nova shield, triggers Nova burst
    // + HUD shield_breaking_pulse, and pushes a right-side (+PI/2) directional damage arc!
    let mut saw_nova_burst = false;
    let mut saw_shield_pulse = false;
    let mut saw_arc = None;
    for _ in 0..4 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        if !snap.elemental_bursts.is_empty() {
            saw_nova_burst = true;
        }
        if snap
            .hud_skill_class
            .as_ref()
            .is_some_and(|o| o.shield_breaking_pulse)
        {
            saw_shield_pulse = true;
        }
        if let Some(arc) = snap.directional_damage.first() {
            saw_arc = Some(*arc);
        }
    }
    assert!(saw_nova_burst, "shield break must trigger Nova elemental burst VFX");
    assert!(saw_shield_pulse, "shield break must emit hud_skill_class.shield_breaking_pulse");
    assert!(
        sim.sanctuary_range().combatants()[0].hp < 400.0,
        "Nova blast must damage nearby enemies"
    );
    let arc = saw_arc.expect("enemy attack must emit DirectionalDamageArc");
    assert!(
        (arc.relative_yaw_rad - std::f32::consts::FRAC_PI_2).abs() < 0.25,
        "attacker at +Y with yaw=0 should produce ~+PI/2 right-side damage arc, got {}",
        arc.relative_yaw_rad
    );
}

#[test]
fn wd_int_play_script_parses_all_new_wave_d_directives() {
    use crate::play::script::parse_play_script;

    let script = parse_play_script(
        "grenade\nmelee\nads_on\nads_off\nopen_chest\nspawn_encounters\n\
         select_class maya\nselect_class axton\nselect_class salvador\n\
         select_class zero\nselect_class gaige\nselect_class krieg\n",
    )
    .expect("all Wave D play-script directives must parse cleanly");
    assert_eq!(script.segments.len(), 12);
    assert!(script.actions_for(0).grenade);
    assert!(script.actions_for(1).melee);
    assert!(script.actions_for(2).ads_on);
    assert!(script.actions_for(3).ads_off);
    assert!(script.actions_for(4).open_chest);
    assert!(script.actions_for(5).spawn_encounters);
    assert_eq!(script.actions_for(6).select_class, Some(VaultHunterClass::Siren));
    assert_eq!(script.actions_for(7).select_class, Some(VaultHunterClass::Commando));
    assert_eq!(script.actions_for(8).select_class, Some(VaultHunterClass::Gunzerker));
    assert_eq!(script.actions_for(9).select_class, Some(VaultHunterClass::Assassin));
    assert_eq!(script.actions_for(10).select_class, Some(VaultHunterClass::Mechromancer));
    assert_eq!(script.actions_for(11).select_class, Some(VaultHunterClass::Psycho));
}

#[test]
fn wd_int_r1_non_siren_hud_cooldown_krieg_speed_reset_and_pause_latch_clear() {
    use crate::loadout::{BadassRankProfile, BadassStat};

    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_loadout(phaselock_test_loadout());
    let base_speed = sim.mover.params.ground_speed;

    // 1. Activate Krieg Buzz Axe Rampage: speed boosts, no Maya PhaselockCast arms action, HUD shows active.
    sim.select_vault_hunter(VaultHunterClass::Psycho);
    let mut act = PlayActions::default();
    act.phaselock = true;
    let s_active = sim.step(&[HostCommand::PlayActions(act)], FRAME_60).unwrap();
    assert_ne!(
        s_active.arms_action,
        Some(crate::anim::arms::ArmsAction::PhaselockCast),
        "non-Siren action skill must not trigger Maya PhaselockCast arms/audio action"
    );
    let hud_active = s_active.loadout_hud.as_ref().expect("loadout hud present");
    assert_eq!(hud_active.phaselock.state_name.as_deref(), Some("Active"));
    assert!(
        hud_active.phaselock_label.contains("BUZZ AXE RAMPAGE"),
        "non-Siren HUD label should name active class skill, got {}",
        hud_active.phaselock_label
    );
    assert!(
        sim.mover.params.ground_speed > base_speed,
        "active Buzz Axe Rampage must boost ground_speed"
    );

    // 2. Switching back to Siren (Maya) immediately resets Krieg's Rampage speed boost.
    sim.select_vault_hunter(VaultHunterClass::Siren);
    assert!(
        (sim.mover.params.ground_speed - base_speed).abs() < 1e-4,
        "switching off active Krieg back to Maya must reset ground_speed ({} vs {base_speed})",
        sim.mover.params.ground_speed
    );

    // 3. Non-Siren HUD reflects real Cooldown state after skill ends (Zer0 Decepti0n broken on attack).
    sim.select_vault_hunter(VaultHunterClass::Assassin);
    let mut cast_zero = PlayActions::default();
    cast_zero.phaselock = true;
    let _ = sim.step(&[HostCommand::PlayActions(cast_zero)], FRAME_60).unwrap();
    let _ = sim.action_skill.break_deception_on_attack();
    let s_cd = sim.step(&[], FRAME_60).unwrap();
    let hud_cd = s_cd.loadout_hud.as_ref().expect("loadout hud present");
    assert!(hud_cd.phaselock.on_cooldown, "non-Siren HUD must report on_cooldown after Decepti0n ends");
    assert_eq!(hud_cd.phaselock.state_name.as_deref(), Some("Cooldown"));
    assert!(hud_cd.phaselock.cooldown_remaining.is_some_and(|r| r > 0.0));

    // 4. Pause menu clears latched grenade/melee inputs so they do not fire upon resuming.
    let before_grenades = sim.grenade_count;
    sim.grenade_throw_latched = true;
    sim.melee_latched = true;
    sim.pause_menu.open = true;
    let _ = sim.step(&[], FRAME_60).unwrap();
    assert!(!sim.grenade_throw_latched);
    assert!(!sim.melee_latched);
    sim.pause_menu.open = false;
    let _ = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(sim.grenade_count, before_grenades, "cleared grenade latch must not fire on resume");

    // 5. BadassRankProfile melee bonus is folded once into equipped_gear_stats without double-counting.
    let mut bar = BadassRankProfile::default();
    bar.enabled = true;
    bar.spend_token(BadassStat::MeleeDamage);
    sim.set_badass_rank(bar);
    let bar_frac = sim.badass_rank.effective_bonus_fraction(BadassStat::MeleeDamage);
    assert!(bar_frac > 0.0);
    assert!(
        (sim.equipped_gear_stats.melee_damage_bonus - bar_frac).abs() < 1e-5,
        "equipped_gear_stats.melee_damage_bonus must contain BAR melee bonus once"
    );
}

#[test]
fn we_int_menumap_front_end_stage_camera_podium_and_live_transition() {
    use crate::overlay::Rect;
    use crate::pause_movie::{
        FRONT_END_MENU_MAP_NAME, FrontEndMenuAction, FrontEndPage, MenuCameraPose, MenuStageLayout,
        MenuStandInSlot, VaultHunterClass,
    };
    use crate::play::ui_layer::WindowedUiLayer;
    use ow_save::model::PlayerSaveGame;

    let stage = MenuStageLayout {
        camera: MenuCameraPose {
            name: "CameraActor_2".to_string(),
            location: [420.0, -180.0, 115.0],
            rotation: Rotator::new(-250, 32768, 0),
            fov_deg: 52.0,
        },
        primary_stand_in: MenuStandInSlot {
            name: "PlayerStandIn_2".to_string(),
            is_primary: true,
            location: [280.0, -180.0, 35.0],
            rotation: Rotator::new(0, 0, 0),
        },
        stand_ins: vec![MenuStandInSlot {
            name: "PlayerStandIn_2".to_string(),
            is_primary: true,
            location: [280.0, -180.0, 35.0],
            rotation: Rotator::new(0, 0, 0),
        }],
    };

    // Case A: Menumap + Front-End Menu -> stage camera, podium avatar, no viewmodel, no outdoor
    // encounters, and New Game triggers live transition to Sanctuary_P with chosen Vault Hunter.
    let bridge_new = ActionBridge::default();
    let mut sim_new = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge_new.clone())
        .with_map_name(FRONT_END_MENU_MAP_NAME)
        .with_menu_stage(Some(stage.clone()))
        .with_front_end_open(true, false, 1, None);
    sim_new.maybe_seed_outdoor_encounters();
    assert!(
        sim_new.sanctuary_range.combatants().is_empty(),
        "Menumap must never auto-spawn outdoor enemy encounters"
    );

    let snap_main = sim_new.step(&[], FRAME_60).unwrap();
    assert!(!snap_main.finished);
    assert!(snap_main.hide_viewmodel_for_scope, "Front-End menu must hide 1st-person viewmodel");
    assert!(snap_main.scope_overlay.is_none());
    assert!(!snap_main.hide_hip_crosshair);
    let expected_podium = (
        [280.0f32, -180.0, 35.0],
        stage.primary_stand_in.rotation,
    );
    assert_eq!(snap_main.menu_podium_avatar, Some(expected_podium));
    let (exp_loc, exp_rot, exp_fov) = stage.camera_for_front_end(
        FrontEndPage::Main,
        &sim_new.front_end_menu().podium_preview(),
        snap_main.sim_time.as_secs_f64(),
    );
    let view_main = snap_main.view.expect("Menumap Front-End snapshot must carry view");
    for axis in 0..3 {
        assert!(
            (f64::from(view_main.eye[axis]) - exp_loc[axis]).abs() < 1e-2,
            "camera eye[{axis}] mismatch: got {}, want {}",
            view_main.eye[axis],
            exp_loc[axis]
        );
    }
    assert_eq!(view_main.rotation, exp_rot);
    assert!(
        (f64::from(snap_main.effective_fov_deg.expect("stage fov")) - exp_fov).abs() < 1e-3
    );

    // Selecting Assassin on Character Select shifts camera into SelectCharacter hero framing.
    sim_new.push_front_end_action(FrontEndMenuAction::OpenSelectCharacter);
    sim_new.push_front_end_action(FrontEndMenuAction::SelectVaultHunter {
        class: VaultHunterClass::Assassin,
    });
    let snap_char = sim_new.step(&[], FRAME_60).unwrap();
    let (_, _, char_fov) = stage.camera_for_front_end(
        FrontEndPage::SelectCharacter,
        &sim_new.front_end_menu().podium_preview(),
        snap_char.sim_time.as_secs_f64(),
    );
    assert!(
        (f64::from(snap_char.effective_fov_deg.expect("char fov")) - char_fov).abs() < 1e-3
    );

    // StartNewGame from Menumap transitions to NEW_GAME_OPENING_MAP_NAME (Glacial_P) with opening CampaignSaveState.
    sim_new.push_front_end_action(FrontEndMenuAction::StartNewGame {
        class: VaultHunterClass::Assassin,
    });
    let snap_go = sim_new.step(&[], FRAME_60).unwrap();
    assert!(snap_go.finished, "StartNewGame from Menumap must request transition quit");
    let req = bridge_new
        .take_map_transition()
        .expect("StartNewGame from Menumap must publish MapTransitionRequest");
    assert_eq!(req.target_map_name, NEW_GAME_OPENING_MAP_NAME);
    assert!(!req.is_same_map);
    let carryover = bridge_new
        .take_session_save()
        .expect("StartNewGame from Menumap must publish carryover PlayerSaveGame");
    assert_eq!(carryover.world.last_map_name, NEW_GAME_OPENING_MAP_NAME);
    let mut expected_campaign = CampaignSaveState::new_game_opening();
    expected_campaign.current_map = NEW_GAME_OPENING_MAP_NAME.to_string();
    assert_eq!(carryover.campaign, expected_campaign);
    assert!(
        carryover.character.character_class.contains("Assassin"),
        "expected Assassin class in carryover save, got {}",
        carryover.character.character_class
    );

    // Case B: ContinueSession from Menumap restores saved last_map (non-Menumap) & carryover state.
    let bridge_cont = ActionBridge::default();
    let mut saved = PlayerSaveGame::default();
    saved.character.level = 12;
    saved.wallet.money = 4321;
    saved.world.last_map_name = "SouthernShelf_P".to_string();
    let mut sim_cont = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge_cont.clone())
        .with_map_name(FRONT_END_MENU_MAP_NAME)
        .with_menu_stage(Some(stage))
        .with_front_end_open(true, true, 2, Some("LV 12 Maya - SouthernShelf_P".to_string()))
        .with_pending_continue_save(Some(saved));
    sim_cont.push_front_end_action(FrontEndMenuAction::ContinueSession { save_slot: 2 });
    let snap_cont = sim_cont.step(&[], FRAME_60).unwrap();
    assert!(snap_cont.finished, "ContinueSession from Menumap must request transition quit");
    let req_cont = bridge_cont
        .take_map_transition()
        .expect("ContinueSession from Menumap must publish MapTransitionRequest");
    assert_eq!(req_cont.target_map_name, "SouthernShelf_P");
    assert!(!req_cont.is_same_map);
    let saved_out = bridge_cont
        .take_session_save()
        .expect("ContinueSession from Menumap must publish carryover PlayerSaveGame");
    assert_eq!(saved_out.world.last_map_name, "SouthernShelf_P");
    assert_eq!(saved_out.character.level, 12);
    assert_eq!(saved_out.wallet.money, 4321);

    // Case C: WindowedUiLayer tracks front_end_open flag & hip crosshair strip removes only center ticks.
    let mut ui = WindowedUiLayer::new();
    assert!(!ui.is_front_end_open());
    ui.set_front_end_open(true);
    assert!(ui.is_front_end_open());
    ui.set_front_end_open(false);
    assert!(!ui.is_front_end_open());

    let mut rects = vec![
        Rect::new(632.0, 359.0, 637.0, 361.0, [255, 255, 255, 255]),
        Rect::new(643.0, 359.0, 648.0, 361.0, [255, 255, 255, 255]),
        Rect::new(24.0, 660.0, 200.0, 680.0, [50, 204, 50, 255]),
    ];
    strip_center_hip_crosshair_rects(&mut rects, 1280, 720);
    assert_eq!(rects.len(), 1, "only center hip-fire crosshair ticks should be stripped");
    assert_eq!(rects[0].x0, 24.0);
}

#[test]
fn we_int_scoped_ads_emits_scope_overlay_and_hides_viewmodel_and_crosshair() {
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::overlay::ScopeReticleStyle;
    use crate::weapon::WeaponOpticKind;

    let make_stats = |damage: f64, fire_interval: f64, clip_size: i32, reload_time: f64| {
        let mut ws = WeaponStats::new(damage, fire_interval, Some(1.0), Some(3000.0));
        ws.clip_size = Some(clip_size);
        ws.initial_clip = Some(clip_size);
        ws.initial_total_ammo = Some(200);
        ws.reload_time = Some(reload_time);
        ws
    };

    let mut sniper_slot = LoadoutSlot::new(
        "Synth Scorching Sniper",
        "Maliwan",
        WeaponFamily::SniperRifle,
        "Rare",
        10,
        make_stats(120.0, 0.8, 6, 2.2),
        GestaltParts::default(),
    );
    sniper_slot.card_element = Some("fire".to_string());

    let mut pistol_gestalt = GestaltParts::default();
    pistol_gestalt.gestalt_fragments = vec!["Sight_None".to_string()];
    let pistol_slot = LoadoutSlot::new(
        "Synth Iron Pistol",
        "Jakobs",
        WeaponFamily::Pistol,
        "Common",
        10,
        make_stats(40.0, 0.2, 8, 1.4),
        pistol_gestalt,
    );

    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_loadout(PlayLoadout::new(vec![sniper_slot, pistol_slot]));

    assert_eq!(sim.active_weapon_optic_kind(), WeaponOpticKind::MagnifyingScope);
    assert_eq!(sim.ads_state().optic_kind(), WeaponOpticKind::MagnifyingScope);

    // 1. Hip-fire: no scope overlay, viewmodel visible, hip crosshair visible.
    let s_hip = sim.step(&[], FRAME_60).unwrap();
    assert!(s_hip.scope_overlay.is_none());
    assert!(!s_hip.hide_viewmodel_for_scope);
    assert!(!s_hip.hide_hip_crosshair);

    // 2. Aim Down Sights on scoped Maliwan SniperRifle: smoothly ramps scope_overlay, hides viewmodel & crosshair.
    let ads_on = PlayActions {
        ads_held: Some(true),
        ..PlayActions::default()
    };
    let mut saw_ramping_alpha = false;
    let mut last_snap = s_hip;
    for _ in 0..16 {
        last_snap = sim.step(&[HostCommand::PlayActions(ads_on)], FRAME_60).unwrap();
        if let Some(ov) = last_snap.scope_overlay
            && ov.alpha > 0.01
            && ov.alpha < 0.99
        {
            saw_ramping_alpha = true;
        }
    }
    assert!(saw_ramping_alpha, "scoped ADS must smoothly ramp scope_overlay.alpha before reaching 1.0");
    let scope = last_snap
        .scope_overlay
        .expect("fully aimed MagnifyingScope must emit ScopeOverlayState");
    assert!((scope.alpha - 1.0).abs() < 1e-4, "fully aimed scope alpha should reach 1.0, got {}", scope.alpha);
    assert_eq!(scope.style, ScopeReticleStyle::MaliwanElemental);
    assert!(scope.element_rgb.is_some(), "fire Maliwan sniper should populate scope element_rgb");
    assert!(scope.zoom_magnification > 2.0, "sniper zoom magnification must exceed 2x, got {}", scope.zoom_magnification);
    assert!(scope.ammo_ratio > 0.0 && scope.ammo_ratio <= 1.0);
    assert!(last_snap.hide_viewmodel_for_scope, "fully scoped ADS must hide 1st-person viewmodel");
    assert!(last_snap.hide_hip_crosshair, "scoped ADS must suppress hip-fire crosshair");

    // 3. Switch to Slot 2 (iron-sight Jakobs Pistol) while aiming: NO scope overlay, viewmodel stays visible, hip crosshair stays hidden!
    let swap_to_pistol = PlayActions {
        slot_select: Some(2),
        ads_held: Some(true),
        ..PlayActions::default()
    };
    let mut pistol_snap = sim
        .step(&[HostCommand::PlayActions(swap_to_pistol)], FRAME_60)
        .unwrap();
    for _ in 0..12 {
        pistol_snap = sim.step(&[HostCommand::PlayActions(ads_on)], FRAME_60).unwrap();
    }
    assert_eq!(sim.active_weapon_optic_kind(), WeaponOpticKind::IronSights);
    assert_eq!(sim.ads_state().optic_kind(), WeaponOpticKind::IronSights);
    assert!(pistol_snap.scope_overlay.is_none(), "iron-sight weapon must NOT emit scope_overlay");
    assert!(!pistol_snap.hide_viewmodel_for_scope, "iron-sight weapon must keep 1st-person viewmodel visible");
    assert!(pistol_snap.hide_hip_crosshair, "iron-sight ADS must still suppress hip-fire crosshair");

    // 4. Release ADS: restores hip-fire crosshair.
    let ads_off = PlayActions {
        ads_held: Some(false),
        ..PlayActions::default()
    };
    let mut released_snap = pistol_snap;
    for _ in 0..16 {
        released_snap = sim.step(&[HostCommand::PlayActions(ads_off)], FRAME_60).unwrap();
    }
    assert!(released_snap.scope_overlay.is_none());
    assert!(!released_snap.hide_viewmodel_for_scope);
    assert!(!released_snap.hide_hip_crosshair);
}

// =================================================================================================
// Lane WFG-INT synthetic regression tests (AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED)
// =================================================================================================

#[test]
fn wfg_int_aiming_at_ground_loot_populates_and_clears_ground_loot_card() {
    use crate::hud_movie::HudLootCompareArrow;
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::loot::LootWorldState;
    use crate::weapon::WeaponStats;

    let make_stats = |dmg: f64, spread: f64, interval: f64, clip: i32, reload: f64| {
        let mut ws = WeaponStats::new(dmg, interval, Some(1.0), Some(4000.0));
        ws.spread_degrees = spread;
        ws.clip_size = Some(clip);
        ws.initial_clip = Some(clip);
        ws.initial_total_ammo = Some(clip * 6);
        ws.reload_time = Some(reload);
        ws
    };

    let equipped_slot = LoadoutSlot::new(
        "Starter Repeater",
        "Dahl",
        WeaponFamily::Pistol,
        "Common",
        5,
        make_stats(25.0, 2.5, 0.25, 12, 2.2),
        GestaltParts::default(),
    );
    let ground_slot = LoadoutSlot::new(
        "Twin Iron",
        "Jakobs",
        WeaponFamily::Pistol,
        "Rare",
        6,
        make_stats(65.0, 1.2, 0.20, 8, 1.5),
        GestaltParts::default(),
    );

    let w = world();
    let mut loot = LootWorldState::empty();
    let p = pawn();
    let eye = p.eye();
    // Place the ground weapon directly ahead of the pawn along +X within pickup aim cone/range.
    let drop_pos = [(eye[0] + 120.0) as f32, eye[1] as f32, (eye[2] - 12.0) as f32];
    let _ = loot.spawn_pickup(
        drop_pos,
        crate::loot::LootPickupKind::Weapon {
            slot: Box::new(ground_slot),
        },
        None,
    );

    let mut sim = PlayWorld::new(w, p, None, Rc::new(RefCell::new(PlayStats::default())))
        .with_loadout(PlayLoadout::new(vec![equipped_slot]))
        .with_loot(loot);

    // 1. Looking directly at the ground weapon populates Snapshot::ground_loot_card with comparison arrows.
    let s_aim = sim.step(&[], FRAME_60).unwrap();
    let card = s_aim
        .ground_loot_card
        .as_ref()
        .expect("aiming at ground weapon must populate Snapshot::ground_loot_card");
    assert_eq!(card.title, "Jakobs Twin Iron");
    assert_eq!(card.manufacturer, "Jakobs");
    assert_eq!(card.rarity_name, "Rare");
    assert_eq!(card.action_prompt.as_deref(), Some("[E] Pick Up"));
    let dmg_row = card
        .stat_rows
        .iter()
        .find(|r| r.label == "Damage")
        .expect("ground loot card must carry Damage stat row");
    assert_eq!(dmg_row.compare, HudLootCompareArrow::Better);
    let mag_row = card
        .stat_rows
        .iter()
        .find(|r| r.label == "Magazine Size")
        .expect("ground loot card must carry Magazine Size stat row");
    assert_eq!(mag_row.compare, HudLootCompareArrow::Worse);

    // 2. Turning 180 degrees away clears Snapshot::ground_loot_card cleanly.
    let turn_away = PlayInput {
        yaw: 32_768,
        ..PlayInput::default()
    };
    let s_away = sim.step(&[HostCommand::Play(turn_away)], FRAME_60).unwrap();
    assert!(
        s_away.ground_loot_card.is_none(),
        "looking away from ground loot must clear Snapshot::ground_loot_card"
    );
}

#[test]
fn wfg_int_front_end_character_select_updates_active_podium_class_for_all_six_classes() {
    use crate::pause_movie::{FRONT_END_MENU_MAP_NAME, FrontEndPage, VaultHunterClass};

    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name(FRONT_END_MENU_MAP_NAME)
        .with_front_end_open(true, false, 1, None);

    // Default active podium class is Siren.
    let s0 = sim.step(&[], FRAME_60).unwrap();
    assert_eq!(s0.active_podium_class, VaultHunterClass::Siren);

    // Press [C] (`ui_compare`) on Main Front-End page to open Select Character.
    let open_char = PlayActions {
        ui_compare: true,
        ..PlayActions::default()
    };
    let s_open = sim
        .step(&[HostCommand::PlayActions(open_char)], FRAME_60)
        .unwrap();
    assert_eq!(sim.front_end_menu().page, FrontEndPage::SelectCharacter);
    assert_eq!(s_open.active_podium_class, VaultHunterClass::Siren);

    // Step through all 6 Vault Hunter classes on the live podium.
    let mut seen = vec![s_open.active_podium_class];
    for expected in VaultHunterClass::ALL.iter().copied().skip(1) {
        let nav_down = PlayActions {
            ui_nav: 1,
            ..PlayActions::default()
        };
        let s = sim
            .step(&[HostCommand::PlayActions(nav_down)], FRAME_60)
            .unwrap();
        assert_eq!(
            s.active_podium_class, expected,
            "browsing Select Character must update active_podium_class live to {expected:?}"
        );
        seen.push(s.active_podium_class);
    }
    assert_eq!(seen, VaultHunterClass::ALL.to_vec());

    // Confirming Psycho updates selected_vault_hunter and persists on Return to Main.
    let confirm = PlayActions {
        ui_confirm: true,
        ..PlayActions::default()
    };
    let s_confirmed = sim
        .step(&[HostCommand::PlayActions(confirm)], FRAME_60)
        .unwrap();
    assert_eq!(sim.selected_vault_hunter(), VaultHunterClass::Psycho);
    assert_eq!(s_confirmed.active_podium_class, VaultHunterClass::Psycho);
}

#[test]
fn wfg_int_ads_foot_speed_scaling_spread_reduction_and_viewmodel_fov() {
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::weapon::{WeaponStats, ads_foot_speed_scale, foreground_fov_deg_for_family};

    let mut ws = WeaponStats::new(45.0, 0.18, Some(1.0), Some(4000.0));
    ws.spread_degrees = 3.0;
    ws.clip_size = Some(24);
    ws.initial_clip = Some(24);
    ws.initial_total_ammo = Some(240);
    ws.reload_time = Some(1.6);

    let mut gestalt = GestaltParts::default();
    gestalt.gestalt_fragments.push("AR_Sight_Jakobs".to_string());
    let slot = LoadoutSlot::new(
        "Jakobs Sighted Rifle",
        "Jakobs",
        WeaponFamily::AssaultRifle,
        "Rare",
        10,
        ws,
        gestalt,
    );

    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_loadout(PlayLoadout::new(vec![slot]));

    assert_eq!(
        sim.active_viewmodel_fov_deg(),
        foreground_fov_deg_for_family(WeaponFamily::AssaultRifle)
    );

    let hip_speed = sim.mover().params.ground_speed;
    let hip_spread = sim.effective_weapon_spread_degrees();
    let _ = sim.step(&[], FRAME_60).unwrap();
    assert!((sim.mover().params.ground_speed - hip_speed).abs() < 1e-4);

    // Hold ADS for 16 ticks (~0.27 s) so ads_state.blend reaches 1.0.
    let ads_on = PlayActions {
        ads_held: Some(true),
        ..PlayActions::default()
    };
    for _ in 0..16 {
        let _ = sim.step(&[HostCommand::PlayActions(ads_on)], FRAME_60).unwrap();
    }
    let expected_scale = f64::from(ads_foot_speed_scale(Some("AR_Sight_Jakobs")));
    assert!(
        expected_scale < 0.99,
        "Jakobs sight must reduce ADS foot speed (scale={expected_scale})"
    );
    assert!(
        (sim.mover().params.ground_speed - hip_speed * expected_scale).abs() < 1e-2,
        "ADS walk speed must scale by ads_foot_speed_scale: got {}, expected {}",
        sim.mover().params.ground_speed,
        hip_speed * expected_scale
    );
    let ads_spread = sim.effective_weapon_spread_degrees();
    assert!(
        ads_spread < hip_spread * 0.25,
        "Jakobs sight ADS spread ({ads_spread}) must be markedly tighter than hip ({hip_spread})"
    );

    // Release ADS and verify walk speed + spread restore cleanly.
    let ads_off = PlayActions {
        ads_held: Some(false),
        ..PlayActions::default()
    };
    for _ in 0..16 {
        let _ = sim.step(&[HostCommand::PlayActions(ads_off)], FRAME_60).unwrap();
    }
    assert!(
        (sim.mover().params.ground_speed - hip_speed).abs() < 1e-2,
        "releasing ADS must restore standing walk speed"
    );
    assert!(
        (sim.effective_weapon_spread_degrees() - hip_spread).abs() < 1e-4,
        "releasing ADS must restore hip spread"
    );
}

#[test]
fn wfg_int_zone_music_track_switches_menumap_sanctuary_and_combat() {
    use crate::audio::cues::ZoneMusicTrack;
    use crate::pause_movie::FRONT_END_MENU_MAP_NAME;
    use crate::sanctuary_slice::{SanctuaryRangeCombatState, SanctuaryRangeCombatant};

    // 1. Menumap -> ZoneMusicTrack::Menumap
    let mut menu_sim =
        PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
            .with_map_name(FRONT_END_MENU_MAP_NAME)
            .with_front_end_open(true, false, 1, None);
    let s_menu = menu_sim.step(&[], FRAME_60).unwrap();
    assert_eq!(s_menu.zone_music_track, ZoneMusicTrack::Menumap);

    // 2. Peaceful Sanctuary -> ZoneMusicTrack::Sanctuary
    let mut sanct_sim =
        PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
            .with_map_name("Sanctuary_P");
    let s_sanct = sanct_sim.step(&[], FRAME_60).unwrap();
    assert_eq!(s_sanct.zone_music_track, ZoneMusicTrack::Sanctuary);

    // 3. Active hostile combatant -> ZoneMusicTrack::Combat
    let mut range = SanctuaryRangeCombatState::empty();
    range.spawn_combatant(SanctuaryRangeCombatant::new_hostile_skirmisher([400.0, 0.0, 120.0]));
    let mut combat_sim =
        PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
            .with_map_name("Sanctuary_P")
            .with_sanctuary_range(range);
    let s_combat = combat_sim.step(&[], FRAME_60).unwrap();
    assert_eq!(s_combat.zone_music_track, ZoneMusicTrack::Combat);
}

#[test]
fn wfg_int_fast_travel_warp_tunnel_ramps_alpha_before_emitting_transition() {
    use crate::down::RespawnSpeedMode;
    use crate::fast_travel_station::InstalledTravelDestination;

    let tmp_cooked =
        std::env::temp_dir().join(format!("ow_wfg_int_ft_warp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_cooked);
    std::fs::create_dir_all(&tmp_cooked).unwrap();
    let shelf_upk = tmp_cooked.join("SouthernShelf_P.upk");
    std::fs::write(&shelf_upk, b"SYNTH_UPK").unwrap();

    let destinations = vec![
        InstalledTravelDestination {
            station_id: "Sanctuary".to_string(),
            display_name: "Sanctuary".to_string(),
            map_package_name: "Sanctuary_P".to_string(),
            upk_path: Some(tmp_cooked.join("Sanctuary_P.upk")),
            installed: true,
            is_current_map: true,
        },
        InstalledTravelDestination {
            station_id: "SouthernShelf".to_string(),
            display_name: "Southern Shelf".to_string(),
            map_package_name: "SouthernShelf_P".to_string(),
            upk_path: Some(shelf_upk.clone()),
            installed: true,
            is_current_map: false,
        },
    ];

    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_map_name("Sanctuary_P")
        .with_respawn_speed_mode(RespawnSpeedMode::FastWarp)
        .with_installed_travel_destinations(destinations, Some(tmp_cooked.clone()));

    sim.open_fast_travel_menu();
    let _ = sim.step(&[], FRAME_60).unwrap();

    // Verify sort cycling works via [Q] (`ui_skill_overview`).
    let sort_before = sim.fast_travel_menu().sort_mode;
    let sort_toggle = PlayActions {
        ui_skill_overview: true,
        ..PlayActions::default()
    };
    let _ = sim
        .step(&[HostCommand::PlayActions(sort_toggle)], FRAME_60)
        .unwrap();
    assert_ne!(sim.fast_travel_menu().sort_mode, sort_before);

    // Select Southern Shelf and confirm Fast Travel.
    let target_idx = sim
        .fast_travel_menu()
        .locations
        .iter()
        .position(|l| !l.is_current && l.outpost_name.eq_ignore_ascii_case("SouthernShelf_P"))
        .expect("SouthernShelf_P must be listed");
    let delta = (target_idx as i32) - (sim.fast_travel_menu().selected as i32);
    if delta != 0 {
        let nav = PlayActions {
            ui_nav: delta,
            ..PlayActions::default()
        };
        let _ = sim.step(&[HostCommand::PlayActions(nav)], FRAME_60).unwrap();
    }
    let confirm = PlayActions {
        ui_confirm: true,
        ..PlayActions::default()
    };
    let s_start = sim
        .step(&[HostCommand::PlayActions(confirm)], FRAME_60)
        .unwrap();
    assert!(!s_start.finished, "warp must not finish before tunnel ramps");
    assert!(
        sim.completed_map_transition().is_none(),
        "completed_map_transition must wait until warp tunnel completes"
    );
    assert!(
        bridge.take_map_transition().is_none(),
        "ActionBridge map transition must not emit before warp tunnel completes"
    );

    // Step through the blue warp tunnel and confirm fast_travel_warp_alpha ramps cleanly before handoff.
    let mut peak_alpha = s_start.fast_travel_warp_alpha;
    let mut saw_positive_mid_warp = false;
    let mut finished = false;
    for _ in 0..60 {
        let s = sim.step(&[], FRAME_60).unwrap();
        if s.fast_travel_warp_alpha > peak_alpha {
            peak_alpha = s.fast_travel_warp_alpha;
        }
        if !s.finished && s.fast_travel_warp_alpha > 0.1 {
            saw_positive_mid_warp = true;
            assert!(
                s.down_post_process.new_u_tunnel_alpha >= s.fast_travel_warp_alpha - 1e-4,
                "down_post_process.new_u_tunnel_alpha must mirror fast_travel_warp_alpha"
            );
            assert!(
                sim.completed_map_transition().is_none(),
                "completed transition must remain None while tunnel is still ramping"
            );
        }
        if s.finished {
            finished = true;
            break;
        }
    }
    assert!(saw_positive_mid_warp, "warp tunnel must ramp fast_travel_warp_alpha before transition");
    assert!(peak_alpha >= 0.85, "warp tunnel alpha must approach full opacity (got {peak_alpha})");
    assert!(finished, "warp tunnel completion must finish map session cleanly");
    let completed = sim
        .completed_map_transition()
        .expect("completed_map_transition must be set once warp tunnel finishes");
    assert_eq!(completed.target_map_name, "SouthernShelf_P");
    let bridged = bridge
        .take_map_transition()
        .expect("ActionBridge must receive MapTransitionRequest after warp tunnel completes");
    assert_eq!(bridged.target_map_name, "SouthernShelf_P");

    let _ = std::fs::remove_dir_all(&tmp_cooked);
}

#[test]
fn unified_boot_pause_save_and_quit_returns_to_menumap_preserving_gameplay_save() {
    use crate::pause_movie::{FRONT_END_MENU_MAP_NAME, PauseMenuAction};

    // 1. During live gameplay on `Sanctuary_P`, Pause `SAVE & QUIT` (`QuitToDesktop`) exports the
    //    session save pointing at `Sanctuary_P` (NOT `Menumap`) AND queues a transition back to
    //    `Menumap` so the player lands on the live 3D Main Menu with `CONTINUE` ready.
    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_map_name("Sanctuary_P")
        .with_save_slot(Some(1));
    sim.set_player_money(7_777);
    sim.pause_menu.open = true;
    sim.execute_pause_action(PauseMenuAction::QuitToDesktop);
    let snap = sim.step(&[], FRAME_60).unwrap();
    assert!(snap.finished, "Pause SAVE & QUIT must end the current map session cleanly");

    let req = bridge
        .take_map_transition()
        .expect("Pause SAVE & QUIT in live gameplay must queue a transition back to Menumap");
    assert_eq!(req.target_map_name, FRONT_END_MENU_MAP_NAME);
    assert!(!req.is_same_map);
    assert_eq!(
        sim.pending_map_transition().map(|r| r.target_map_name.as_str()),
        Some(FRONT_END_MENU_MAP_NAME)
    );

    let saved = bridge
        .take_session_save()
        .expect("Pause SAVE & QUIT must export PlayerSaveGame to ActionBridge");
    assert_eq!(saved.save_slot_id, 1);
    assert_eq!(saved.wallet.money, 7_777);
    assert_eq!(
        saved.world.last_map_name, "Sanctuary_P",
        "exported save must keep gameplay map for CONTINUE, not Menumap"
    );

    // 2. If `QuitToDesktop` fires while already on `Menumap`, it must NOT loop back to `Menumap`.
    let bridge_menu = ActionBridge::default();
    let mut sim_menu =
        PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
            .with_action_bridge(bridge_menu.clone())
            .with_map_name(FRONT_END_MENU_MAP_NAME);
    sim_menu.pause_menu.open = true;
    sim_menu.execute_pause_action(PauseMenuAction::QuitToDesktop);
    let snap_menu = sim_menu.step(&[], FRAME_60).unwrap();
    assert!(snap_menu.finished);
    assert!(
        bridge_menu.take_map_transition().is_none(),
        "QuitToDesktop while already on Menumap must not queue a Menumap loopback"
    );
    assert!(sim_menu.pending_map_transition().is_none());
}

// =================================================================================================
// Lane PHASE-BC-LIVE-WIRE Integration Tests (AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED)
// =================================================================================================

/// Builds a minimal clean-room synthetic uncompressed PC BL2 `.sav` (`WSG` v2 + balanced 8-bit
/// Huffman tree + IEEE CRC-32 + FIPS 180-4 SHA-1) from a raw protobuf payload for integration tests.
fn build_synthetic_bl2_sav_bytes(protobuf_payload: &[u8]) -> Vec<u8> {
    struct BitBuf {
        out: Vec<u8>,
        cur: u8,
        used: u8,
    }
    impl BitBuf {
        fn push_bit(&mut self, bit: bool) {
            self.cur = (self.cur << 1) | u8::from(bit);
            self.used += 1;
            if self.used == 8 {
                self.out.push(self.cur);
                self.cur = 0;
                self.used = 0;
            }
        }
        fn push_u8(&mut self, b: u8) {
            for s in (0..8).rev() {
                self.push_bit(((b >> s) & 1) != 0);
            }
        }
        fn write_full_tree(&mut self, depth: u8, prefix: u8) {
            if depth == 8 {
                self.push_bit(true);
                self.push_u8(prefix);
            } else {
                self.push_bit(false);
                self.write_full_tree(depth + 1, prefix << 1);
                self.write_full_tree(depth + 1, (prefix << 1) | 1);
            }
        }
        fn finish(mut self) -> Vec<u8> {
            if self.used > 0 {
                self.cur <<= 8 - self.used;
                self.out.push(self.cur);
            }
            self.out
        }
    }

    let mut bits = BitBuf { out: Vec::new(), cur: 0, used: 0 };
    bits.write_full_tree(0, 0);
    for &b in protobuf_payload {
        bits.push_u8(b);
    }
    let huffman = bits.finish();
    let crc = ow_save::model::crc32_ieee(protobuf_payload);

    let mut wsg = Vec::with_capacity(15 + huffman.len());
    wsg.extend_from_slice(&ow_save::bl2_sav::WSG_MAGIC);
    wsg.extend_from_slice(&ow_save::bl2_sav::WSG_VERSION.to_le_bytes());
    wsg.extend_from_slice(&crc.to_le_bytes());
    wsg.extend_from_slice(&(protobuf_payload.len() as u32).to_le_bytes());
    wsg.extend_from_slice(&huffman);

    let digest = ow_save::bl2_sav::sha1(&wsg);
    let mut sav = Vec::with_capacity(20 + wsg.len());
    sav.extend_from_slice(&digest);
    sav.extend_from_slice(&wsg);
    sav
}

fn pb_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn pb_tag_varint(out: &mut Vec<u8>, field: u32, val: u64) {
    pb_varint(out, u64::from(field) << 3);
    pb_varint(out, val);
}

fn pb_tag_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    pb_varint(out, (u64::from(field) << 3) | 2);
    pb_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

#[test]
fn phase_bc_live_wire_synthetic_bl2_sav_import_applies_to_play_world() {
    // Build a purely synthetic PC BL2 `.sav` file (AGENTS.md rule 9: invented synthetic values).
    let mut pb = Vec::new();
    pb_tag_bytes(&mut pb, 1, b"GD_Assassin.Character.CharClass_Assassin");
    pb_tag_varint(&mut pb, 2, 14); // exp_level
    pb_tag_varint(&mut pb, 3, 25_400); // exp_points
    pb_tag_varint(&mut pb, 4, 3); // general_skill_points
    // Field 6: packed currency_on_hand [money=4321, eridium=17]
    let mut currency_packed = Vec::new();
    pb_varint(&mut currency_packed, 4_321);
    pb_varint(&mut currency_packed, 17);
    pb_tag_bytes(&mut pb, 6, &currency_packed);
    // Field 8: skill_data submessage
    let mut skill_msg = Vec::new();
    pb_tag_bytes(&mut skill_msg, 1, b"Synth.Skill.Headshot");
    pb_tag_varint(&mut skill_msg, 2, 5);
    pb_tag_bytes(&mut pb, 8, &skill_msg);
    // Field 18: mission_playthroughs with completed opening mission `my_first_gun`
    let mut mission_entry = Vec::new();
    pb_tag_bytes(&mut mission_entry, 1, b"my_first_gun");
    pb_tag_varint(&mut mission_entry, 2, 4); // Complete
    let mut pt_msg = Vec::new();
    pb_tag_varint(&mut pt_msg, 1, 0);
    pb_tag_bytes(&mut pt_msg, 3, &mission_entry);
    pb_tag_bytes(&mut pb, 18, &pt_msg);
    // Field 24: last_traveled_teleporter
    pb_tag_bytes(&mut pb, 24, b"SouthernShelf_P");

    let sav_bytes = build_synthetic_bl2_sav_bytes(&pb);
    let tmp_path = std::env::temp_dir().join(format!(
        "ow_phase_bc_synth_import_{}.sav",
        std::process::id()
    ));
    std::fs::write(&tmp_path, &sav_bytes).expect("write synthetic .sav");

    let (_, summary) = ow_save::bl2_sav::import_bl2_sav_file(&tmp_path).expect("import synthetic .sav");
    let _ = std::fs::remove_file(&tmp_path);

    assert_eq!(summary.character_class, ow_save::bl2_sav::CharacterClass::Assassin);
    assert_eq!(summary.exp_level, 14);
    assert_eq!(summary.money, 4_321);
    assert_eq!(summary.eridium, 17);
    assert_eq!(summary.last_traveled_teleporter, "SouthernShelf_P");

    let save_game = summary.to_player_save_game();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("SouthernShelf_P");
    sim.import_host_save(&save_game);

    assert_eq!(sim.selected_vault_hunter(), VaultHunterClass::Assassin);
    assert_eq!(sim.skill_runtime().class(), VaultHunterClass::Assassin);
    assert_eq!(sim.player_level, 14);
    assert_eq!(sim.player_experience, 25_400);
    assert_eq!(sim.player_money(), 4_321);
    assert_eq!(sim.player_eridium, 17);
    assert_eq!(sim.saved_skill_allocations.len(), 1);
    assert_eq!(sim.saved_skill_allocations[0].grade, 5);
    assert_eq!(
        sim.campaign_missions()
            .mission("my_first_gun")
            .map(|m| m.status),
        Some(crate::sanctuary_slice::CampaignMissionStatus::Completed)
    );
    assert_eq!(
        sim.campaign_missions()
            .mission("blindsided")
            .map(|m| m.status),
        Some(crate::sanctuary_slice::CampaignMissionStatus::Available),
        "completing my_first_gun in imported .sav must unlock dependent blindsided mission"
    );
}

#[test]
fn phase_bc_live_wire_opening_combat_map_encounters_loot_xp_and_campaign_turn_in() {
    use crate::ai::{WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint};
    use crate::sanctuary_slice::{
        CampaignMissionDef, CampaignMissionRunner, CampaignMissionStatus, CampaignObjective,
        CampaignObjectiveKind,
    };

    // 1. Sanctuary_P keeps biome_atmosphere = None (visually identical hub).
    let mut sanctuary_sim =
        PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
            .with_map_name("Sanctuary_P");
    let sanc_snap = sanctuary_sim.step(&[], FRAME_60).unwrap();
    assert!(
        sanc_snap.biome_atmosphere.is_none(),
        "Sanctuary_P must not alter lighting/atmosphere"
    );

    // 2. Cove_P (Southern Shelf Bay) snow combat map with a single Bullymong den directly ahead
    //    + synthetic campaign mission (non-Glacial snow map without vehicles or Ch1 story ownership).
    let spawn = WorldEnemySpawnPoint {
        id: "synth.cove.den0".to_string(),
        level_name: "Cove_P".to_string(),
        location: [420.0, 0.0, 44.0],
        yaw_deg: 180.0,
        archetype: WorldEnemyKind::BullymongMonglet,
        is_boss: false,
        den_radius_uu: 80.0,
        max_active: 1,
        respawn_delay_sec: 300.0,
        blueprint: None,
    };
    let director = WorldEncounterDirector::new(vec![spawn], 0x1234_5678).with_enemy_level(1);
    let mission = CampaignMissionDef {
        id: "synth_glacial_hunt".to_string(),
        package_object_path: None,
        source_packages: Vec::new(),
        title: "Glacial Scout Hunt".to_string(),
        summary: "Clear the bullymong scout.".to_string(),
        turn_in_summary: "Report back to Claptrap.".to_string(),
        level: 1,
        is_plot: true,
        status: CampaignMissionStatus::Available,
        prerequisite_ids: Vec::new(),
        next_mission_ids: Vec::new(),
        giver_npc: "Claptrap".to_string(),
        giver_map: "Cove_P".to_string(),
        giver_location_uu: [80.0, 0.0, 44.0],
        turn_in_npc: "Claptrap".to_string(),
        turn_in_map: "Cove_P".to_string(),
        turn_in_location_uu: [80.0, 0.0, 44.0],
        accept_dialog_toast: "Claptrap: Clear that bullymong!".to_string(),
        ready_dialog_toast: "Claptrap: Nice shot! Come turn it in.".to_string(),
        turn_in_dialog_toast: "Claptrap: Onward to the Southern Shelf!".to_string(),
        objectives: vec![CampaignObjective {
            id: "kill_monglet".to_string(),
            label: "Defeat Bullymong".to_string(),
            kind: CampaignObjectiveKind::Kill {
                target_tag: "bullymong".to_string(),
                required: 1,
            },
            progress: 0,
            waypoint_uu: Some([420.0, 0.0, 44.0]),
            map_name: "Cove_P".to_string(),
        }],
        reward_xp: 250,
        reward_money: 120,
        reward_eridium: 2,
        reward_weapon_query: None,
        hydrated_from_game_data: false,
    };

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let high_dmg_slot = synthetic_test_slot(250.0, 0.15, 12, 1.5);
    let aimed_mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0));
    let mut sim = PlayWorld::new(world(), aimed_mover, None, Rc::clone(&stats))
        .with_map_name("Cove_P")
        .with_loadout(PlayLoadout::new(vec![high_dmg_slot]))
        .with_world_encounters(director)
        .with_campaign_missions(CampaignMissionRunner::from_missions(vec![mission]));

    // Initial step (>= 1/60s) activates biome atmosphere, spawns enemy, and exposes Claptrap `!` marker.
    let tick_dt = Duration::from_millis(20);
    let s0 = sim.step(&[], tick_dt).unwrap();
    assert!(
        s0.biome_atmosphere.is_some(),
        "Glacial_P must emit non-Sanctuary biome atmosphere hint"
    );
    assert_eq!(sim.world_encounters().unwrap().active_enemy_count(), 1);
    assert!(
        s0.enemy_health_bars.iter().any(|b| b.display_name.contains("Bullymong")),
        "live world enemy must project an overhead health bar"
    );
    assert_eq!(s0.campaign_npc_markers.len(), 1);
    assert!(
        s0.interact_prompt
            .as_deref()
            .is_some_and(|p| p.contains("Talk to Claptrap")),
        "nearby Available campaign NPC must surface [E] prompt, got {:?}",
        s0.interact_prompt
    );

    // Press [E] near Claptrap to accept the mission.
    let s_acc = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], tick_dt)
        .unwrap();
    assert_eq!(
        sim.campaign_missions().mission("synth_glacial_hunt").unwrap().status,
        CampaignMissionStatus::Active
    );
    assert!(s_acc.mission_tracker.is_some());

    // Fire straight ahead at the Bullymong until dead.
    let xp_before = sim.player_experience;
    let money_before = sim.player_money();
    let fire = PlayInput { fire: true, ..PlayInput::default() };
    for _ in 0..8 {
        let _ = sim.step(&[HostCommand::Play(fire)], tick_dt).unwrap();
        if sim.world_encounters().unwrap().total_kills() > 0 {
            break;
        }
    }
    assert_eq!(
        sim.world_encounters().unwrap().total_kills(),
        1,
        "player weapon shot must damage and kill WorldEncounterDirector enemy"
    );
    assert!(sim.player_experience > xp_before, "enemy kill must award XP");
    assert!(
        !sim.loot().pickups().is_empty(),
        "enemy death loot explosion must spawn ground pickups"
    );
    assert_eq!(
        sim.campaign_missions().mission("synth_glacial_hunt").unwrap().status,
        CampaignMissionStatus::ReadyToTurnIn,
        "killing tagged world enemy must advance CampaignMissionRunner to ReadyToTurnIn"
    );

    // Press [E] near Claptrap `?` marker to turn in and collect payout.
    let xp_pre_turn_in = sim.player_experience;
    let eridium_pre_turn_in = sim.player_eridium;
    let s_turn = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], tick_dt)
        .unwrap();
    assert_eq!(
        sim.campaign_missions().mission("synth_glacial_hunt").unwrap().status,
        CampaignMissionStatus::Completed
    );
    assert_eq!(sim.player_money(), money_before + 120);
    assert_eq!(sim.player_eridium, eridium_pre_turn_in + 2);
    assert_eq!(sim.player_experience, xp_pre_turn_in + 250);
    assert!(
        s_turn
            .status_toast
            .as_deref()
            .is_some_and(|t| t.contains("Mission Complete")),
        "turn-in must surface completion toast, got {:?}",
        s_turn.status_toast
    );
}

#[test]
fn phase_bc_live_wire_all_six_vault_hunter_action_skills_trigger_live_on_f() {
    use crate::ai::{WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint};
    use crate::skill_effects::{ActionSkillArchetype, ActionSkillPhase, LiveMayaSkillModifiers};

    let make_enemy_director = || {
        WorldEncounterDirector::new(
            vec![WorldEnemySpawnPoint {
                id: "synth.vh.enemy0".to_string(),
                level_name: "Frost_P".to_string(),
                location: [400.0, 0.0, 44.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossKnuckleDragger,
                is_boss: true,
                den_radius_uu: 64.0,
                max_active: 1,
                respawn_delay_sec: 300.0,
                blueprint: None,
            }],
            0xABCDEF01,
        )
        .with_enemy_level(8)
    };
    let press_f = HostCommand::PlayActions(PlayActions::new(false, false, true));
    let tick_dt = Duration::from_millis(20);

    // 1. Maya (Siren): Phaselock with Helios + Ruin + Cloud Kill trigger + Fleet speed boost.
    let mut maya = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("Frost_P")
        .with_world_encounters(make_enemy_director());
    maya.apply_skill_modifiers(LiveMayaSkillModifiers {
        phaselock_unlocked: true,
        helios_rank: 2,
        ruin_rank: 1,
        converge_rank: 1,
        cloud_kill_rank: 1,
        move_speed_bonus: 0.40,
        ..LiveMayaSkillModifiers::default()
    });
    let _ = maya.step(&[], tick_dt).unwrap(); // spawn enemy
    let sm = maya.step(&[press_f], tick_dt).unwrap();
    assert_eq!(maya.skill_runtime().archetype(), ActionSkillArchetype::Phaselock);
    assert_eq!(maya.skill_runtime().phase(), ActionSkillPhase::Active);
    assert!(
        !sm.elemental_bursts.is_empty(),
        "Maya Phaselock with Helios/Ruin/Converge must emit elemental burst VFX"
    );
    let enemy_after_pl = maya
        .world_encounters()
        .unwrap()
        .enemies()
        .values()
        .next()
        .unwrap();
    assert!(enemy_after_pl.is_slagged(), "Ruin must Slag Phaselocked world enemy");
    assert!(enemy_after_pl.hp < enemy_after_pl.max_hp, "Helios must damage Phaselocked enemy");

    // 2. Axton (Commando): Sabre Turret deploys actor proxy and auto-fires on world enemy.
    let mut axton = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("Frost_P")
        .with_world_encounters(make_enemy_director());
    axton.select_vault_hunter(VaultHunterClass::Commando);
    let _ = axton.step(&[], FRAME_60).unwrap();
    let sa = axton.step(&[press_f], FRAME_60).unwrap();
    assert_eq!(axton.skill_runtime().archetype(), ActionSkillArchetype::DeployTurret);
    assert_eq!(axton.skill_runtime().phase(), ActionSkillPhase::Active);
    assert!(sa.deployed_actor.is_some(), "Axton Sabre Turret must surface deployed_actor proxy");
    for _ in 0..30 {
        let _ = axton.step(&[], FRAME_60).unwrap();
    }
    let axton_enemy = axton.world_encounters().unwrap().enemies().values().next().unwrap();
    assert!(
        axton_enemy.hp < axton_enemy.max_hp,
        "Axton Sabre Turret must auto-fire and damage WorldEncounterDirector enemy"
    );

    // 3. Salvador (Gunzerker): Gunzerking heals, grants 50% DR, and boosts weapon multipliers.
    let mut sal = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_host_health(50.0, 200.0);
    sal.select_vault_hunter(VaultHunterClass::Gunzerker);
    let _ = sal.step(&[press_f], FRAME_60).unwrap();
    assert!(sal.skill_runtime().is_dual_wielding());
    assert!(sal.host_health() > 100.0, "Gunzerking must heal player on activation");
    assert!(
        sal.active_damage_reduction_mult() <= 0.51,
        "Gunzerking must apply incoming damage reduction"
    );
    assert!(sal.skill_runtime().live_weapon_multipliers().fire_rate_mult > 1.1);

    // 4. Zer0 (Assassin): Decepti0n cloaks player, deploys decoy proxy, ignores enemy damage while cloaked.
    let mut zero = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_host_health(100.0, 100.0);
    zero.select_vault_hunter(VaultHunterClass::Assassin);
    let sz = zero.step(&[press_f], FRAME_60).unwrap();
    assert!(zero.skill_runtime().is_cloaked());
    assert!(sz.deployed_actor.is_some(), "Zer0 Decepti0n must surface decoy deployed_actor proxy");
    zero.apply_incoming_world_enemy_damage(40.0, [200.0, 0.0, 44.0]);
    assert!(
        (zero.host_health() - 100.0).abs() < 1e-3,
        "Zer0 must ignore incoming enemy damage while cloaked in Decepti0n"
    );

    // 5. Gaige (Mechromancer): Deathtrap deploys hovering companion proxy and attacks world enemy.
    let mut gaige = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("Frost_P")
        .with_world_encounters(make_enemy_director());
    gaige.select_vault_hunter(VaultHunterClass::Mechromancer);
    let _ = gaige.step(&[], FRAME_60).unwrap();
    let sg = gaige.step(&[press_f], FRAME_60).unwrap();
    assert_eq!(gaige.skill_runtime().archetype(), ActionSkillArchetype::SummonCompanion);
    assert_eq!(gaige.skill_runtime().phase(), ActionSkillPhase::Active);
    assert!(sg.deployed_actor.is_some(), "Gaige Deathtrap must surface deployed_actor proxy");
    for _ in 0..90 {
        let _ = gaige.step(&[], FRAME_60).unwrap();
    }
    let gaige_enemy = gaige.world_encounters().unwrap().enemies().values().next().unwrap();
    assert!(
        gaige_enemy.hp < gaige_enemy.max_hp,
        "Gaige Deathtrap must attack nearby WorldEncounterDirector enemy"
    );

    // 6. Krieg (Psycho): Buzz Axe Rampage refills health, grants 5x melee multiplier and 50% DR.
    let mut krieg = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_host_health(20.0, 200.0);
    krieg.select_vault_hunter(VaultHunterClass::Psycho);
    let _ = krieg.step(&[press_f], FRAME_60).unwrap();
    assert!(krieg.skill_runtime().is_melee_rampage());
    assert!(
        (krieg.host_health() - 200.0).abs() < 1e-3,
        "Buzz Axe Rampage must refill health on activation"
    );
    assert!(krieg.skill_runtime().live_melee_multiplier() >= 4.9);
    assert!(krieg.active_damage_reduction_mult() <= 0.51);
}

#[test]
fn phase_bc_live_wire_catch_a_ride_deploy_enter_drive_turret_exit_and_sanctuary_guard() {
    use crate::ai::{WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint};

    // 1. Vehicles must remain disabled on Sanctuary_P.
    let mut sanc = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("Sanctuary_P");
    assert!(!sanc.vehicles().supports_vehicles);
    assert!(sanc.vehicles().stations.is_empty());
    let s_sanc = sanc
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert!(s_sanc.vehicle_proxies.is_empty());
    assert!(s_sanc.driving_vehicle_hud.is_none());

    // 2. Ice_P (Three Horns Divide) enables Catch-A-Ride station -> deploy -> enter -> drive/boost/turret -> exit.
    let station_mover = Mover::spawn(MovementParams::maya(), [320.0, 0.0, 44.0], Rotator::new(0, 0, 0));
    let enemy_ahead = WorldEncounterDirector::new(
        vec![WorldEnemySpawnPoint {
            id: "synth.ice.turret_target".to_string(),
            level_name: "Ice_P".to_string(),
            location: [1450.0, 0.0, 44.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BullymongAdult,
            is_boss: false,
            den_radius_uu: 64.0,
            max_active: 1,
            respawn_delay_sec: 300.0,
            blueprint: None,
        }],
        0xCAFE_BABE,
    );
    // Open driving floor (default `world()` puts a solid wall at x=900 right through the
    // Catch-A-Ride spawn pad's front bumper, which real hull collision now rightly stops).
    let open_floor = CollisionWorld::new(vec![cuboid(
        [-5000.0, -5000.0, -100.0],
        [5000.0, 5000.0, 0.0],
        0,
    )]);
    let mut ice = PlayWorld::new(
        open_floor,
        station_mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Ice_P")
    .with_world_encounters(enemy_ahead);
    assert!(ice.vehicles().supports_vehicles);
    assert_eq!(ice.vehicles().stations.len(), 1);

    let s_near = ice.step(&[], FRAME_60).unwrap();
    assert!(
        s_near
            .interact_prompt
            .as_deref()
            .is_some_and(|p| p.contains("CATCH-A-RIDE")),
        "standing near Catch-A-Ride station must show deploy prompt, got {:?}",
        s_near.interact_prompt
    );

    // Press [E] at Catch-A-Ride station to deploy vehicle on the spawn pad.
    let s_dep = ice
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert_eq!(ice.vehicles().vehicles.len(), 1);
    assert_eq!(s_dep.vehicle_proxies.len(), 1);

    // Move next to the deployed vehicle on the spawn pad and press [E] to enter driver seat.
    let pad_pos = ice.vehicles().vehicles[0].position;
    ice.mover.location = [pad_pos[0], pad_pos[1], pad_pos[2] + 44.0];
    let s_enter = ice
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert!(ice.vehicles().is_driving());
    assert!(s_enter.driving_vehicle_hud.is_some());
    assert!(s_enter.hide_viewmodel_for_scope);

    // Drive forward with turbo boost + mounted turret firing toward enemy ahead.
    let drive_input = PlayInput {
        forward: true,
        fast: true,
        fire: true,
        ..PlayInput::default()
    };
    let mut last_snap = s_enter;
    for _ in 0..24 {
        last_snap = ice.step(&[HostCommand::Play(drive_input)], FRAME_60).unwrap();
    }
    let vhud = last_snap
        .driving_vehicle_hud
        .as_ref()
        .expect("driving_vehicle_hud must stay active while seated");
    assert!(vhud.speed_uu > 200.0, "vehicle must accelerate forward (got {})", vhud.speed_uu);
    assert!(vhud.boost_fuel < 1.0, "holding Shift must drain turbo boost fuel");
    let enemy_hp_after = ice
        .world_encounters()
        .unwrap()
        .enemies()
        .values()
        .find(|e| e.spawn_id == "synth.ice.turret_target")
        .map(|e| (e.hp, e.max_hp))
        .expect("turret target enemy must remain tracked in WorldEncounterDirector");
    assert!(
        enemy_hp_after.0 < enemy_hp_after.1,
        "vehicle mounted turret shots must damage WorldEncounterDirector enemy"
    );

    // Press [E] to exit vehicle cleanly to safe dismount offset.
    let veh_pos_before_exit = ice.vehicles().active_vehicle().unwrap().position;
    let s_exit = ice
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert!(!ice.vehicles().is_driving());
    assert!(s_exit.driving_vehicle_hud.is_none());
    let dx = ice.mover.location[0] - veh_pos_before_exit[0];
    let dy = ice.mover.location[1] - veh_pos_before_exit[1];
    assert!(
        sqrt_f64(dx * dx + dy * dy) > 80.0,
        "exiting vehicle must dismount player outside the vehicle hull"
    );
}

#[test]
fn phase_bc_live_wire_drawer_biome_atmosphere_and_proxy_helpers() {
    use crate::fast_travel_station::MapBiomeKind;
    use crate::skill_effects::{ActionSkillArchetype, DeployedActorState};
    use crate::vehicles::VehicleInstance;

    // Sanctuary / Menumap (`None`) leaves Lighting byte-identical.
    let base = Lighting::viewer();
    assert_eq!(drawer::apply_biome_atmosphere_to_lighting(base, None), base);

    // GlacialSnow biome subtly enables cool fog & sky/sun atmosphere tint.
    let glacial = drawer::apply_biome_atmosphere_to_lighting(
        base,
        Some(MapBiomeKind::GlacialSnow.atmosphere_hint()),
    );
    assert!(glacial.fog.max_opacity > 0.0);
    assert_ne!(glacial.sky_upper, base.sky_upper);

    // Deployed actor and vehicle 3D digistruct proxies emit tracer primitives cleanly.
    let mut vfx = VfxState::new();
    let turret = DeployedActorState {
        position: [100.0, 0.0, 44.0],
        yaw_rad: 0.0,
        active: true,
        fire_cooldown_sec: 0.0,
        health: 180.0,
        max_health: 180.0,
        target_id: None,
    };
    drawer::render_deployed_actor_proxy(&mut vfx, ActionSkillArchetype::DeployTurret, &turret);
    assert!(vfx.tracer_count() >= 8);

    let before_veh = vfx.tracer_count();
    let mut veh = VehicleInstance::new(
        crate::vehicles::VehicleChassisKind::LightRunner,
        crate::vehicles::VehicleTurretKind::MachineGun,
        0,
        1,
        [400.0, 0.0, 44.0],
        0.0,
    );
    veh.boost_glow = 0.8;
    drawer::render_vehicle_proxy(&mut vfx, &veh.render_proxy());
    assert!(vfx.tracer_count() > before_veh + 10);

    let hud_line = drawer::format_driving_vehicle_hud(&DrivingVehicleHudSnapshot {
        chassis_label: "Light Runner".to_string(),
        turret_label: "Machine Gun".to_string(),
        speed_uu: 1200.0,
        boost_fuel: 0.75,
        boost_active: true,
        health: 500.0,
        max_health: 600.0,
    });
    assert!(hud_line.contains("Light Runner"));
    assert!(hud_line.contains("SPD 1200"));
    assert!(hud_line.contains("BOOST 75% TURBO"));
}

// ================================================================================================
// Lane STORY-C3: Live `ow-host --play` Early-Campaign Wiring Tests
// AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only (AGENTS.md rule 9).
// ================================================================================================

#[test]
fn story_c3_menumap_new_game_boots_glacial_with_opening_campaign_save() {
    use crate::pause_movie::{FRONT_END_MENU_MAP_NAME, FrontEndMenuAction, VaultHunterClass};

    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_map_name(FRONT_END_MENU_MAP_NAME)
        .with_front_end_open(true, false, 1, None);

    sim.push_front_end_action(FrontEndMenuAction::StartNewGame {
        class: VaultHunterClass::Siren,
    });
    let snap = sim.step(&[], FRAME_60).unwrap();
    assert!(snap.finished, "StartNewGame from Menumap must trigger live map transition");
    let req = bridge
        .take_map_transition()
        .expect("StartNewGame must emit MapTransitionRequest");
    assert_eq!(req.target_map_name, NEW_GAME_OPENING_MAP_NAME);
    assert_eq!(req.target_map_name, "Glacial_P");
    assert!(!req.is_same_map);

    let session_save = bridge
        .take_session_save()
        .expect("StartNewGame must carry opening PlayerSaveGame");
    assert_eq!(session_save.world.last_map_name, "Glacial_P");
    let mut expected_campaign = CampaignSaveState::new_game_opening();
    expected_campaign.current_map = NEW_GAME_OPENING_MAP_NAME.to_string();
    assert_eq!(session_save.campaign, expected_campaign);
    assert_eq!(session_save.campaign.current_map, "Glacial_P");
    assert_eq!(
        session_save.campaign.chapter,
        ow_save::CampaignChapter::WindshearWaste
    );
    assert_eq!(
        session_save.campaign.mission_status("my_first_gun"),
        ow_save::MissionSaveStatus::Active
    );
}

#[test]
fn story_c3_continue_session_prefers_campaign_map_and_roundtrips_campaign_progress() {
    use crate::pause_movie::{FRONT_END_MENU_MAP_NAME, FrontEndMenuAction};
    use ow_save::{CampaignChapter, MissionSaveStatus};

    // Build a mid-Chapter-2 save whose `campaign.current_map` is `SouthernShelf_P` while
    // `world.last_map_name` holds an older map, proving `campaign.current_map` takes priority
    // and all story flags / defeated bosses / missions survive `export_host_save` -> `import_host_save`.
    let mut camp = CampaignSaveState::new_game_opening();
    camp.set_chapter_and_map(CampaignChapter::SouthernShelf, "SouthernShelf_P", Some("LiarBerg"));
    camp.mark_story_flag("got_first_gun");
    camp.mark_story_flag("glacial_exit_unlocked");
    camp.record_boss_defeated("knuckle_dragger");
    camp.complete_mission("my_first_gun");
    camp.start_mission("cleaning_up_the_berg", true);

    let mut saved = PlayerSaveGame::new(2);
    saved.character.level = 5;
    saved.wallet.money = 1234;
    saved.world.last_map_name = "Glacial_P".to_string();
    saved.campaign = camp.clone();

    let bridge = ActionBridge::default();
    let mut menumap = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_map_name(FRONT_END_MENU_MAP_NAME)
        .with_front_end_open(true, true, 2, Some("Lv 5 Maya - SouthernShelf_P".to_string()))
        .with_pending_continue_save(Some(saved));

    menumap.push_front_end_action(FrontEndMenuAction::ContinueSession { save_slot: 2 });
    let snap = menumap.step(&[], FRAME_60).unwrap();
    assert!(snap.finished);

    let req = bridge
        .take_map_transition()
        .expect("ContinueSession must publish MapTransitionRequest");
    assert_eq!(req.target_map_name, "SouthernShelf_P");

    let carryover = bridge
        .take_session_save()
        .expect("ContinueSession must export carryover save");
    assert_eq!(carryover.campaign.current_map, "SouthernShelf_P");
    assert_eq!(carryover.campaign.chapter, CampaignChapter::SouthernShelf);
    assert!(carryover.campaign.has_story_flag("got_first_gun"));
    assert!(carryover.campaign.has_story_flag("glacial_exit_unlocked"));
    assert!(carryover.campaign.is_boss_defeated("knuckle_dragger"));
    assert_eq!(
        carryover.campaign.mission_status("my_first_gun"),
        MissionSaveStatus::Completed
    );
    assert_eq!(
        carryover.campaign.mission_status("cleaning_up_the_berg"),
        MissionSaveStatus::Active
    );

    // Boot `SouthernShelf_P` with the carryover save, tick once, and verify `export_host_save`
    // retains every single campaign flag, boss defeat, and mission status.
    let mut shelf = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("SouthernShelf_P");
    shelf.import_host_save(&carryover);
    let shelf_snap = shelf.step(&[], FRAME_60).unwrap();
    assert!(
        shelf_snap
            .world_discovery
            .as_ref()
            .is_some_and(|w| w.area_name.to_ascii_uppercase().contains("SOUTHERN SHELF")),
        "expected Southern Shelf world discovery banner, got {:?}",
        shelf_snap.world_discovery
    );
    let reexported = shelf.export_host_save(2, "SouthernShelf_P");
    assert_eq!(reexported.campaign.current_map, "SouthernShelf_P");
    assert_eq!(reexported.campaign.chapter, CampaignChapter::SouthernShelf);
    assert!(reexported.campaign.has_story_flag("got_first_gun"));
    assert!(reexported.campaign.is_boss_defeated("knuckle_dragger"));
    assert_eq!(
        reexported.campaign.mission_status("my_first_gun"),
        MissionSaveStatus::Completed
    );
}

#[test]
fn story_c3_glacial_live_play_emits_opening_hud_beats_ground_snapped_claptrap_and_forwards_to_bl2_hud() {
    use ow_assets::story_cast::StoryActorArchetype;
    use crate::play::ui_layer::bl2_hud_state_from_sim_snapshot;

    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("Glacial_P")
        .with_campaign_save(CampaignSaveState::new_game_opening());

    let snap = sim.step(&[], FRAME_60).unwrap();
    // Frame 1 on fresh `Glacial_P` starts pre-ECHO (no HUD chrome, no premature discovery/bootup/ECHO portrait).
    assert!(
        !snap.hud_booted,
        "fresh Glacial_P Frame 1 must stay pre-ECHO until Claptrap hands over the ECHO"
    );
    assert!(
        snap.world_discovery.is_none()
            && snap.hud_bootup.is_none()
            && snap.echo_caller.is_none()
            && snap.mission_fanfare.is_none(),
        "opening HUD beats must wait for Claptrap ECHO handover instead of colliding on Frame 1"
    );

    let frame1_snap = snap.clone();
    assert!(
        !frame1_snap.story_dialog_requests.is_empty(),
        "Glacial_P opening frame must emit at least one in-person Claptrap DialogLineRequest"
    );

    // Move next to Claptrap to receive the ECHO device and boot the HUD.
    let claptrap_pos = snap
        .story_actors
        .iter()
        .find(|a| a.archetype == StoryActorArchetype::Claptrap)
        .expect("Claptrap must be present on Glacial_P Frame 1")
        .feet_pos_uu;
    let mut handover_snap = snap.clone();
    let mut got_wd = None;
    let mut got_bootup = None;
    let mut got_fanfare = None;
    sim.mover.location = [
        f64::from(claptrap_pos[0]) - 60.0,
        f64::from(claptrap_pos[1]),
        f64::from(claptrap_pos[2]) + 42.0,
    ];
    for _ in 0..5 {
        handover_snap = sim.step(&[], FRAME_60).unwrap();
        if handover_snap.world_discovery.is_some() {
            got_wd = handover_snap.world_discovery.clone();
        }
        if handover_snap.hud_bootup.is_some() {
            got_bootup = handover_snap.hud_bootup;
        }
        if handover_snap.mission_fanfare.is_some() {
            got_fanfare = handover_snap.mission_fanfare.clone();
        }
    }
    assert!(
        handover_snap.hud_booted,
        "approaching Claptrap must hand over the ECHO and set hud_booted"
    );
    let wd = got_wd.expect("Claptrap ECHO handover must emit WorldDiscovery banner");
    assert_eq!(wd.area_name, "WINDSHEAR WASTE");
    assert!(wd.is_first_discovery);

    let bootup = got_bootup.expect("Claptrap ECHO handover must emit p1.init HudBootup");
    assert!(bootup.active);

    let fanfare = got_fanfare.expect("Claptrap ECHO handover must emit MY FIRST GUN mission fanfare");
    assert_eq!(fanfare.mission_title, "MY FIRST GUN");

    let snap = handover_snap;
    let tracker = snap
        .mission_tracker
        .as_ref()
        .expect("Glacial_P must populate Snapshot::mission_tracker with MY FIRST GUN");
    assert_eq!(tracker.mission, "MY FIRST GUN");

    let claptrap = snap
        .story_actors
        .iter()
        .find(|a| a.archetype == StoryActorArchetype::Claptrap)
        .expect("Glacial_P must emit visible StoryActorArchetype::Claptrap in Snapshot::story_actors");
    assert!(claptrap.visible);
    // Floor in `world()` sits at Z = 0.0; verify ground-snapped Claptrap stands flush at Z = 0.0.
    assert!(
        claptrap.feet_pos_uu[2].abs() < 1.0,
        "expected Claptrap feet snapped flush to Z=0.0 floor, got {}",
        claptrap.feet_pos_uu[2]
    );

    // Verify all 4 native STORY-A1 HUD beats forward cleanly through `bl2_hud_state_from_sim_snapshot`.
    let hud_state = bl2_hud_state_from_sim_snapshot(&snap);
    assert_eq!(hud_state.world_discovery, snap.world_discovery);
    assert_eq!(hud_state.echo_caller, snap.echo_caller);
    assert_eq!(hud_state.mission_fanfare, snap.mission_fanfare);
    assert_eq!(hud_state.hud_bootup, snap.hud_bootup);
    assert_eq!(hud_state.mission_tracker, snap.mission_tracker);
}

#[test]
fn story_c3_glacial_combat_pistol_pickup_boss_hud_and_level_travel_carryover() {
    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_action_bridge(bridge.clone())
        .with_map_name("Glacial_P")
        .with_campaign_save(CampaignSaveState::new_game_opening());

    // 1. First tick initializes EarlyCampaignController and emits opening actors.
    let s0 = sim.step(&[], FRAME_60).unwrap();
    assert!(!s0.story_actors.is_empty());

    // 2. Walk up to Claptrap's pistol cabinet and press [E] twice (Step 1: Open cabinet doors,
    //    Step 2: Pick Up Basic Repeater).
    let cabinet_pos = sim
        .early_campaign()
        .unwrap()
        .interactables()
        .items()
        .iter()
        .find(|i| i.id == crate::early_campaign::INTERACTABLE_PISTOL_CABINET)
        .expect("Chapter 1 must have pistol cabinet interactable")
        .position_uu;
    let half_h = 78.0f64;
    sim.mover.location = [
        f64::from(cabinet_pos[0]) - 60.0,
        f64::from(cabinet_pos[1]),
        f64::from(cabinet_pos[2]) + half_h,
    ];
    sim.mover.view = Rotator::new(0, 0, 0);
    let _s_open_cab = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    let s_pistol = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert!(
        sim.loadout().is_some_and(|lo| !lo.slots.is_empty()),
        "looting Chapter 1 pistol cabinet must equip a starter pistol in loadout slot 0"
    );
    assert_eq!(
        s_pistol.status_toast.as_deref(),
        Some("Equipped Dahl Basic Repeater (+36 Pistol Ammo)"),
        "starter pistol pickup must fire once per step via apply_starter_pistol_cabinet_grant"
    );
    assert!(
        sim.early_campaign()
            .unwrap()
            .save_state()
            .has_story_flag(crate::early_campaign::FLAG_GOT_FIRST_GUN),
        "pistol pickup must mark FLAG_GOT_FIRST_GUN"
    );

    // 2b. Flip Claptrap's power switch via [E] so Knuckle Dragger's arena wave activates.
    let switch_pos = sim
        .early_campaign()
        .unwrap()
        .interactables()
        .items()
        .iter()
        .find(|i| i.id == crate::early_campaign::INTERACTABLE_CLAPTRAP_POWER_SWITCH)
        .expect("Chapter 1 must have Claptrap power switch interactable")
        .position_uu;
    sim.mover.location = [
        f64::from(switch_pos[0]) - 60.0,
        f64::from(switch_pos[1]),
        f64::from(switch_pos[2]) + half_h,
    ];
    sim.mover.view = Rotator::new(0, 0, 0);
    let s_switch = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    // Beat 8 isolation: courtyard GenericButton (`INTERACTABLE_CLAPTRAP_POWER_SWITCH`) opens ONLY
    // optional side room `DOOR_TAG_GLACIAL_GATE` and NEVER hijacks `FLAG_GLACIAL_GATE_UNLOCKED`!
    assert!(
        !sim.early_campaign()
            .unwrap()
            .save_state()
            .has_story_flag(crate::early_campaign::FLAG_GLACIAL_GATE_UNLOCKED),
        "GenericButton must NOT hijack FLAG_GLACIAL_GATE_UNLOCKED (Wave G2-1 Beat 8)"
    );

    // 3. Approach Knuckle Dragger (owned exclusively by unified `WorldEncounterDirector`,
    //    projected ONCE into `Snapshot::story_actors` with entity_id >= 20_000!) & verify
    //    boss intro card + boss_enemy_hud + live weapon damage!
    assert_eq!(
        s_switch
            .story_actors
            .iter()
            .filter(|a| a.archetype == ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger)
            .count(),
        1,
        "Snapshot::story_actors must project the single unified WorldEncounterDirector Knuckle Dragger"
    );
    let kd = {
        let kd_enemy = sim
            .world_encounters()
            .and_then(|d| {
                d.enemies_matching_boss_id(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER)
                    .into_iter()
                    .next()
            })
            .expect(
                "Knuckle Dragger must be live in unified WorldEncounterDirector after flipping power switch",
            );
        [
            kd_enemy.location[0] as f32,
            kd_enemy.location[1] as f32,
            (kd_enemy.location[2] - kd_enemy.collision_cylinder_uu().1) as f32,
        ]
    };
    sim.mover.location = [
        f64::from(kd[0]) - 220.0,
        f64::from(kd[1]),
        f64::from(kd[2]) + half_h,
    ];
    sim.mover.view = Rotator::new(0, 0, 0);
    let s_boss = sim.step(&[], FRAME_60).unwrap();
    assert!(
        s_boss.boss_intro_card.is_some(),
        "approaching Knuckle Dragger must trigger BossIntroCardView"
    );
    let boss_before = s_boss
        .hud
        .as_ref()
        .and_then(|h| h.boss_enemy_hud.as_ref())
        .expect("engaged Knuckle Dragger must populate HudSnapshot::boss_enemy_hud")
        .clone();
    assert!(boss_before.health_frac > 0.99);

    // Verify live firing is suppressed while the 3-second boss intro title card is active, then
    // advance past the title card and verify firing damages Knuckle Dragger + activates target HUD.
    let mut card_fire = PlayInput::default();
    card_fire.fire = true;
    let s_during_card = sim.step(&[HostCommand::Play(card_fire)], FRAME_60).unwrap();
    let boss_during_card = s_during_card
        .hud
        .as_ref()
        .and_then(|h| h.boss_enemy_hud.as_ref())
        .expect("Knuckle Dragger must remain in HudSnapshot::boss_enemy_hud during intro card");
    assert!(
        (boss_during_card.health_frac - boss_before.health_frac).abs() < 1e-4,
        "live firing must stay gated while BossIntroCardView is active"
    );
    let mut card_dismissed = false;
    for _ in 0..360 {
        let s_wait = sim.step(&[], FRAME_60).unwrap();
        if s_wait.boss_intro_card.is_none() {
            card_dismissed = true;
            break;
        }
    }
    assert!(card_dismissed, "BossIntroCardView must dismiss within 6 seconds");
    let kd_after_card = sim
        .early_campaign()
        .unwrap()
        .actor_position("knuckle_dragger")
        .unwrap_or(kd);
    sim.mover.location = [
        f64::from(kd_after_card[0]) - 220.0,
        f64::from(kd_after_card[1]),
        f64::from(kd_after_card[2]) + half_h,
    ];
    sim.mover.view = Rotator::new(0, 0, 0);

    // Fire the newly equipped starter pistol directly at Knuckle Dragger and verify HP drops + target HUD activates.
    let mut fire_in = PlayInput::default();
    fire_in.fire = true;
    let _ = sim.step(&[HostCommand::Play(fire_in)], FRAME_60).unwrap();
    let s_after_hit = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    let boss_after = s_after_hit
        .hud
        .as_ref()
        .and_then(|h| h.boss_enemy_hud.as_ref())
        .expect("damaged Knuckle Dragger must remain in HudSnapshot::boss_enemy_hud");
    assert!(
        boss_after.health_frac < boss_before.health_frac,
        "firing at Knuckle Dragger must reduce boss health via apply_early_campaign_weapon_hits ({} -> {})",
        boss_before.health_frac,
        boss_after.health_frac
    );
    assert!(
        s_after_hit
            .hud
            .as_ref()
            .and_then(|h| h.target_enemy_hud.as_ref())
            .is_some(),
        "aiming/firing at Knuckle Dragger must populate HudSnapshot::target_enemy_hud"
    );

    // 4. Mark Chapter 1 exit unlocked, stand at the Southern Shelf portal, and press [E] to travel.
    let portal_pos = sim
        .early_campaign()
        .unwrap()
        .portals()
        .portals()
        .iter()
        .find(|p| p.destination_map.eq_ignore_ascii_case("SouthernShelf_P"))
        .expect("Glacial_P must have SouthernShelf_P travel portal")
        .position;
    let mut unlocked_save = sim.early_campaign().unwrap().save_state().clone();
    unlocked_save.mark_story_flag(ow_save::campaign::FLAG_KNUCKLE_DRAGGER_DEFEATED);
    unlocked_save.mark_story_flag(crate::early_campaign::FLAG_GLACIAL_EXIT_UNLOCKED);
    unlocked_save.record_boss_defeated(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER);
    sim = sim.with_campaign_save(unlocked_save);
    sim.mover.location = [
        f64::from(portal_pos[0]),
        f64::from(portal_pos[1]),
        f64::from(portal_pos[2]) + half_h,
    ];
    sim.mover.velocity = ZERO;
    let s_travel = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert!(
        s_travel.finished,
        "activating unlocked Glacial -> SouthernShelf portal must trigger cross-map transition"
    );
    let req = bridge
        .take_map_transition()
        .expect("level travel portal must publish MapTransitionRequest");
    assert_eq!(req.target_map_name, "SouthernShelf_P");
    let save_out = bridge
        .take_session_save()
        .expect("level travel portal must publish carryover PlayerSaveGame");
    assert_eq!(save_out.campaign.current_map, "SouthernShelf_P");
    assert!(save_out.campaign.is_boss_defeated("knuckle_dragger"));
}

#[test]
fn parity_wire_campaign_start_profile_glacial_hud_and_sanctuary_preservation() {
    use crate::fast_travel_station::map_zone_profile_for;
    use crate::hud_movie::{PLAY_FALLBACK_GRENADES, PLAY_FALLBACK_HEALTH, PLAY_FALLBACK_SHIELD};
    use crate::inventory::InventoryState;
    use crate::loadout::{CampaignStartProfile, DEFAULT_LOADOUT_LEVEL};
    use crate::play::ui_layer::bl2_hud_state_from_sim_snapshot;

    // 1. Glacial_P campaign start profile: Lv 1, 90 HP (`80 * 1.13^1` live-confirmed base; integer rounding UNVERIFIED host HUD convention), 0 shield (no blue shield bar), 0/0 grenades, $0, 0 Eridium.
    let glacial_profile = CampaignStartProfile::for_map("Glacial_P");
    let glacial_inv = InventoryState::with_campaign_profile(&glacial_profile, Vec::new());
    let mut glacial_sim = PlayWorld::new(
        world(),
        pawn(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_inventory(glacial_inv)
    .with_map_name("Glacial_P")
    .with_campaign_start_profile(&glacial_profile);

    assert_eq!(glacial_sim.player_level(), 1);
    assert_eq!(glacial_sim.host_health(), 90.0);
    assert_eq!(glacial_sim.host_max_shield(), 0.0);
    assert_eq!(glacial_sim.host_shield(), 0.0);
    assert_eq!(glacial_sim.grenade_count(), 0);
    assert_eq!(glacial_sim.grenade_max(), 0);
    assert_eq!(glacial_sim.player_money(), 0);
    assert_eq!(glacial_sim.player_eridium(), 0);
    assert_eq!(glacial_sim.inventory().grenade_count, 0);
    assert_eq!(glacial_sim.inventory().grenade_cap, 0);

    let snap = glacial_sim.step(&[], FRAME_60).unwrap();
    let hud = snap
        .hud
        .as_ref()
        .expect("non-Sanctuary CampaignStartProfile must emit authoritative HudSnapshot");
    assert_eq!(hud.exp_level, Some(1));
    assert_eq!(hud.health, Some(90.0));
    assert_eq!(hud.max_health, Some(90.0));
    assert_eq!(hud.shield, Some(0.0));
    assert_eq!(hud.max_shield, Some(0.0));
    assert_eq!(snap.grenade_counts, Some((0, 0)));

    let bl2_hud = bl2_hud_state_from_sim_snapshot(&snap);
    assert_eq!(bl2_hud.level, 1);
    assert_eq!(bl2_hud.health, 90.0);
    assert_eq!(bl2_hud.max_health, 90.0);
    assert_eq!(bl2_hud.shield, None, "Glacial_P without shield must suppress HUD shield bar");
    assert_eq!(bl2_hud.max_shield, None);
    assert_eq!(bl2_hud.grenades, 0);
    assert_eq!(bl2_hud.grenades_max, 0);

    // 2. Bare `PlayWorld::new` on `Sanctuary_P` (used by `--slice-gate` / `--walk` without a
    //    CampaignStartProfile) remains 100% untouched at fallback defaults.
    let mut bare_sanctuary_sim = PlayWorld::new(
        world(),
        pawn(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P");
    assert!(bare_sanctuary_sim.campaign_start_profile().is_none());
    assert_eq!(bare_sanctuary_sim.player_level(), DEFAULT_LOADOUT_LEVEL);
    assert_eq!(bare_sanctuary_sim.host_health(), PLAY_FALLBACK_HEALTH);
    assert_eq!(bare_sanctuary_sim.host_max_shield(), PLAY_FALLBACK_SHIELD);
    assert_eq!(bare_sanctuary_sim.grenade_count(), PLAY_FALLBACK_GRENADES);
    assert_eq!(bare_sanctuary_sim.grenade_max(), PLAY_FALLBACK_GRENADES);
    assert_eq!(
        bare_sanctuary_sim.player_money(),
        crate::loot::DEFAULT_STARTING_MONEY
    );
    assert_eq!(
        bare_sanctuary_sim.player_eridium(),
        crate::inventory::DEFAULT_STARTING_ERIDIUM
    );
    let s_bare = bare_sanctuary_sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        s_bare.grenade_counts,
        Some((PLAY_FALLBACK_GRENADES, PLAY_FALLBACK_GRENADES))
    );

    // 3. `Sanctuary_P` with `with_campaign_start_profile` syncs HUD level & HP to Lv 8 / 213 HP
    //    (matching Sanctuary's rolled Level 8 weapons, eliminating the `LV 01 / 90 HP` mismatch;
    //    lane PERF-4).
    let sanctuary_profile = CampaignStartProfile::for_map("Sanctuary_P");
    assert!(sanctuary_profile.is_sanctuary_sandbox);
    assert_eq!(sanctuary_profile.level, 8);
    assert!((sanctuary_profile.max_health - 213.0).abs() < 1e-3);
    let mut sanctuary_sim = PlayWorld::new(
        world(),
        pawn(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
    .with_campaign_start_profile(&sanctuary_profile);

    assert!(sanctuary_sim.campaign_start_profile().is_some());
    assert_eq!(sanctuary_sim.player_level(), 8);
    assert!((sanctuary_sim.host_health() - 213.0).abs() < 1e-3);
    assert!((sanctuary_sim.host_max_health - 213.0).abs() < 1e-3);
    assert_eq!(sanctuary_sim.host_max_shield(), PLAY_FALLBACK_SHIELD);
    assert_eq!(sanctuary_sim.grenade_count(), PLAY_FALLBACK_GRENADES);
    assert_eq!(sanctuary_sim.grenade_max(), PLAY_FALLBACK_GRENADES);
    assert_eq!(
        sanctuary_sim.player_money(),
        sanctuary_profile.starting_money
    );
    assert_eq!(
        sanctuary_sim.player_eridium(),
        sanctuary_profile.starting_eridium
    );
    let s_sanct = sanctuary_sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        s_sanct.grenade_counts,
        Some((PLAY_FALLBACK_GRENADES, PLAY_FALLBACK_GRENADES))
    );
    let sanct_hud = s_sanct
        .hud
        .as_ref()
        .expect("Sanctuary_P CampaignStartProfile must emit authoritative Lv 8 / 213 HP HudSnapshot");
    assert_eq!(sanct_hud.exp_level, Some(8));
    assert!((sanct_hud.health.unwrap_or(0.0) - 213.0).abs() < 1e-3);
    assert!((sanct_hud.max_health.unwrap_or(0.0) - 213.0).abs() < 1e-3);
    let sanct_bl2 = bl2_hud_state_from_sim_snapshot(&s_sanct);
    assert_eq!(sanct_bl2.level, 8);
    assert!((sanct_bl2.health - 213.0).abs() < 1e-3);
    assert!((sanct_bl2.max_health - 213.0).abs() < 1e-3);
    assert!(sanct_bl2.shield.unwrap_or(0.0) > 0.0);
    assert_eq!(sanct_bl2.grenades, PLAY_FALLBACK_GRENADES);
    assert_eq!(sanct_bl2.grenades_max, PLAY_FALLBACK_GRENADES);

    // 4. PlayWorld forwards Chapter 2 & Chapter 3 cooked anchors cleanly into EarlyCampaignController.
    let syn_ch2 = crate::early_campaign::CookedChapter2Anchors {
        hammerlock: Some([720.0, -140.0, 20.0]),
        boom_bewm_arena: Some([1850.0, 320.0, 45.0]),
        captain_flynt_arena: Some([3200.0, -260.0, 90.0]),
        liars_berg_switch: Some([1150.0, 180.0, 50.0]),
        ..Default::default()
    };
    let mut ch2_sim = PlayWorld::new(
        world(),
        pawn(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SouthernShelf_P")
    .with_cooked_chapter2_anchors(syn_ch2);
    let _ = ch2_sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        ch2_sim
            .early_campaign()
            .expect("SouthernShelf_P early campaign")
            .cooked_chapter2_anchors(),
        syn_ch2
    );

    let syn_ch3 = crate::early_campaign::CookedChapter3Anchors {
        catch_a_ride_terminal: Some([540.0, -280.0, 35.0]),
        reiss_camp: Some([1920.0, 410.0, 60.0]),
        sanctuary_gate: Some([4250.0, -780.0, 100.0]),
    };
    let mut ch3_sim = PlayWorld::new(
        world(),
        pawn(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Ice_P")
    .with_cooked_chapter3_anchors(syn_ch3);
    let _ = ch3_sim.step(&[], FRAME_60).unwrap();
    assert_eq!(
        ch3_sim
            .early_campaign()
            .expect("Ice_P early campaign")
            .cooked_chapter3_anchors(),
        syn_ch3
    );

    // 5. AmbientVfxState snowfall wiring across chapters vs Sanctuary sunlit dust.
    for (map, want_snow) in [
        ("Glacial_P", true),
        ("SouthernShelf_P", true),
        ("Ice_P", true),
        ("Sanctuary_P", false),
    ] {
        let biome_snow = map_zone_profile_for(map).atmosphere_hint().snowfall_intensity;
        let state = crate::ambient_vfx::AmbientVfxState::empty();
        let snow = state.snowfall_intensity().max(biome_snow);
        let wired = state.with_snowfall_intensity(snow);
        assert_eq!(
            wired.weather_mode() == crate::ambient_vfx::AmbientWeatherMode::SnowBlizzard,
            want_snow,
            "unexpected ambient weather mode for {map}"
        );
    }
}

#[test]
fn parity_wire_biome_atmosphere_preserves_bright_cooked_glacial_fog_and_rim_color() {
    use crate::fast_travel_station::{BiomeAtmosphereHint, MapBiomeKind};
    use crate::render::FogParams;

    let cooked_fog = FogParams {
        color: [0.60, 0.78, 0.98],
        start: 1200.0,
        end: 14_000.0,
        max_opacity: 0.86,
        height: 7500.0,
        height_falloff: 0.000_25,
        rim_color: Some([0.45, 0.72, 1.0]),
        ..FogParams::disabled()
    };
    let base = Lighting::viewer().with_fog(cooked_fog);
    let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let orig_luma = luma(base.fog.color);

    // Applying GlacialSnow hint must preserve cooked start/end/max_opacity/rim_color and luminance.
    let glacial = drawer::apply_biome_atmosphere_to_lighting(
        base,
        Some(MapBiomeKind::GlacialSnow.atmosphere_hint()),
    );
    assert_eq!(glacial.fog.start, cooked_fog.start);
    assert_eq!(glacial.fog.end, cooked_fog.end);
    assert_eq!(glacial.fog.max_opacity, cooked_fog.max_opacity);
    assert_eq!(glacial.fog.height, cooked_fog.height);
    assert_eq!(glacial.fog.height_falloff, cooked_fog.height_falloff);
    assert_eq!(glacial.rim_color(), cooked_fog.rim_color);
    assert!(
        luma(glacial.fog.color) + 1e-4 >= orig_luma,
        "bright cooked Glacial fog luminance must not darken ({} -> {})",
        orig_luma,
        luma(glacial.fog.color)
    );

    // Even a deliberately dark biome hint must never darken bright cooked fog luminance.
    let dark_hint = BiomeAtmosphereHint {
        ambient_tint: [0.2, 0.2, 0.25],
        sun_tint: [0.3, 0.3, 0.35],
        fog_tint: [0.18, 0.22, 0.28],
        fog_density: 0.40,
        snowfall_intensity: 0.50,
    };
    let after_dark = drawer::apply_biome_atmosphere_to_lighting(base, Some(dark_hint));
    assert_eq!(after_dark.fog.start, cooked_fog.start);
    assert_eq!(after_dark.fog.max_opacity, cooked_fog.max_opacity);
    assert!(
        luma(after_dark.fog.color) + 1e-4 >= orig_luma,
        "dark biome hint must not darken bright cooked fog ({} -> {})",
        orig_luma,
        luma(after_dark.fog.color)
    );
}

#[test]
fn parity_wire_continue_session_clears_glacial_profile_and_menumap_new_game_preserves_it() {
    use crate::hud_movie::PLAY_FALLBACK_GRENADES;
    use crate::loadout::{CampaignStartProfile, bl2_player_max_health_for_level};
    use crate::pause_movie::{FrontEndMenuAction, VaultHunterClass};
    use ow_save::{CampaignChapter, CampaignSaveState, PlayerSaveGame};

    // 1. Deferred ContinueSession on Glacial_P booted with --front-end must NOT stay pinned to Lv 1.
    let mut progressed = PlayerSaveGame::default();
    progressed.character.level = 15;
    progressed.character.experience = 42_000;
    progressed.wallet.money = 9_500;
    progressed.wallet.eridium = 14;
    progressed.campaign.chapter = CampaignChapter::Sanctuary;
    progressed.campaign.new_game_intro_completed = true;

    let mut continued = PlayWorld::new(
        world(),
        pawn(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_front_end_open(true, true, 1, None)
    .with_campaign_start_profile(&CampaignStartProfile::for_map("Glacial_P"))
    .with_pending_continue_save(Some(progressed));

    assert!(continued.campaign_start_profile().is_some());
    assert_eq!(continued.player_level(), 1);
    assert_eq!(continued.grenade_max(), 0);

    continued.execute_front_end_action(FrontEndMenuAction::ContinueSession { save_slot: 1 });
    assert!(
        continued.campaign_start_profile().is_none(),
        "ContinueSession with progressed save must clear Glacial_P CampaignStartProfile"
    );
    assert_eq!(continued.player_level(), 15);
    assert_eq!(continued.player_money(), 9_500);
    assert_eq!(continued.player_eridium(), 14);
    assert_eq!(continued.grenade_max(), PLAY_FALLBACK_GRENADES);
    assert!(
        continued.host_health() >= bl2_player_max_health_for_level(15) - 1.0,
        "continued save must not remain pinned to 90 HP: {}",
        continued.host_health()
    );
    assert!(
        continued.host_max_shield() > 0.0,
        "continued save must restore non-zero shield capacity: {}",
        continued.host_max_shield()
    );
    let snap = continued.step(&[], FRAME_60).unwrap();
    assert_eq!(
        snap.grenade_counts,
        Some((PLAY_FALLBACK_GRENADES, PLAY_FALLBACK_GRENADES))
    );
    if let Some(hud) = snap.hud.as_ref() {
        assert_eq!(hud.exp_level, Some(15));
        assert!(hud.max_health.unwrap_or(0.0) >= bl2_player_max_health_for_level(15) - 1.0);
        assert!(hud.max_shield.unwrap_or(0.0) > 0.0);
    }

    // 2. Clicking StartNewGame on Menumap_P must export a Lv 1 / $0 / 0 Eridium carryover save
    //    that activates Glacial_P's CampaignStartProfile (90 HP, 0 shield, 0/0 grenades) on handoff.
    let mut menu_world = PlayWorld::new(
        world(),
        pawn(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Menumap_P")
    .with_front_end_open(true, false, 1, None);
    menu_world.execute_front_end_action(FrontEndMenuAction::StartNewGame {
        class: VaultHunterClass::Siren,
    });
    assert_eq!(menu_world.player_level(), 1);
    assert_eq!(menu_world.player_money(), 0);
    assert_eq!(menu_world.player_eridium(), 0);

    let mut exported = menu_world.export_host_save(1, "Glacial_P");
    exported.campaign = CampaignSaveState::new_game_opening();

    let mut glacial_handoff = PlayWorld::new(
        world(),
        pawn(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_inventory(InventoryState::with_campaign_profile(
        &CampaignStartProfile::for_map("Glacial_P"),
        Vec::new(),
    ));
    glacial_handoff.import_host_save(&exported);
    assert!(
        glacial_handoff.campaign_start_profile().is_some(),
        "fresh Menumap_P -> Glacial_P New Game carryover must activate Glacial_P profile"
    );
    let ng_snap = glacial_handoff.step(&[], FRAME_60).unwrap();
    let ng_hud = ng_snap.hud.expect("new-game Glacial_P HUD snapshot");
    assert_eq!(ng_hud.exp_level, Some(1));
    assert!((ng_hud.max_health.unwrap_or(0.0) - 90.0).abs() < 1e-3);
    assert!((ng_hud.max_shield.unwrap_or(-1.0)).abs() < 1e-3);
    assert_eq!(ng_snap.grenade_counts, Some((0, 0)));
}

#[test]
fn player_sprint_shift_toggle_hold_speed_fov_and_cancel_rules() {
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())));
    let base_speed = sim.mover().params.ground_speed;
    assert!((base_speed - 440.0).abs() < 1e-6);
    assert!(!sim.is_sprinting());

    // 0. While airborne (pawn spawns 40 uu above the floor), pressing Shift + W queues sprint intent
    //    without starting sprint in mid-air, then begins sprinting automatically upon landing.
    let mut inp = PlayInput {
        forward: true,
        fast: true,
        ..PlayInput::default()
    };
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(!sim.is_sprinting(), "cannot begin sprint while airborne");
    // Release Shift while still falling — pending `sprint_wanted` engages once the pawn lands.
    inp.fast = false;
    for _ in 0..45 {
        sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    }
    assert_eq!(sim.mover().physics, Physics::Walking, "pawn must have landed on the floor");
    assert!(sim.is_sprinting(), "queued Shift + W must start sprinting upon landing");
    assert!(
        (sim.mover().params.ground_speed - base_speed * SPRINT_SPEED_MULTIPLIER).abs() < 1e-4,
        "sprint speed should be 1.35x base (594 uu/s), got {}",
        sim.mover().params.ground_speed
    );

    // 1. Continuing to hold W without Shift keeps sprinting (BL2 PC toggle-sprint feel) and widens FOV.
    for _ in 0..10 {
        sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    }
    assert!(sim.is_sprinting(), "releasing Shift while still holding W keeps sprinting");
    assert!(
        sim.effective_fov_deg() > PLAY_DEFAULT_FOV_DEG as f32 + 2.0,
        "sprinting should widen effective FOV, got {}",
        sim.effective_fov_deg()
    );

    // 2. Active sprint continues smoothly through a jump (`Physics::Falling`).
    inp.jump = true;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    inp.jump = false;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(sim.is_sprinting(), "active sprint must continue in the air across a jump");

    // Land back on the floor (JumpZ 630 / gravity ~500 => ~2.5s hang time).
    for _ in 0..180 {
        sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    }
    assert_eq!(sim.mover().physics, Physics::Walking, "pawn must have landed after jump");

    // 3. Pressing Shift again while sprinting toggles sprint off cleanly even while Shift stays held.
    inp.fast = true;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(!sim.is_sprinting(), "second Shift press must toggle sprint off");
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(!sim.is_sprinting(), "holding Shift after toggle-off must not immediately re-enter sprint");

    // Release Shift, then hold Shift + W -> enters sprint again.
    inp.fast = false;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    inp.fast = true;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(sim.is_sprinting(), "fresh Shift + W must enter sprint");

    // 4. Firing cancels sprint immediately and restores normal ground speed.
    inp.fire = true;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(!sim.is_sprinting(), "firing must cancel sprint");
    assert!((sim.mover().params.ground_speed - base_speed).abs() < 1e-4);

    // 5. Releasing forward movement (strafing only / standing still) cancels sprint.
    inp.fire = false;
    inp.fast = false;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    inp.fast = true;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(sim.is_sprinting());
    inp.forward = false;
    inp.left = true;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(!sim.is_sprinting(), "pure strafe without forward input must stop sprint");

    // 6. Tapping Shift while stationary must NOT latch sprint_wanted indefinitely for a later W press.
    inp.left = false;
    inp.fast = false;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    inp.fast = true;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    inp.fast = false;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    inp.forward = true;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(!sim.is_sprinting(), "stationary Shift tap must not unexpectedly trigger sprint later");

    // 7. Opening the Pause Menu while sprinting immediately cancels sprint & FOV kick, and resuming
    //    while holding W does not auto-resume sprint.
    inp.fast = true;
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    inp.fast = false;
    for _ in 0..8 {
        sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    }
    assert!(sim.is_sprinting());
    let mut pause_act = PlayActions::default();
    pause_act.ui_cancel = true;
    sim.step(&[HostCommand::Play(inp), HostCommand::PlayActions(pause_act)], FRAME_60).unwrap();
    assert!(!sim.is_sprinting(), "Pause Menu must cancel active sprint immediately");
    assert!((sim.effective_fov_deg() - PLAY_DEFAULT_FOV_DEG as f32).abs() < 1e-3);
    sim.step(&[HostCommand::Play(inp), HostCommand::PlayActions(pause_act)], FRAME_60).unwrap();
    sim.step(&[HostCommand::Play(inp)], FRAME_60).unwrap();
    assert!(!sim.is_sprinting(), "resuming from Pause while holding W must not auto-resume sprint");
}

#[test]
fn face_power_switch_aims_elevated_to_center_wall_button_and_suppresses_unverified_subtitles() {
    use crate::early_campaign::CookedChapter1Anchors;
    use crate::play::script::parse_play_script;

    // Place the synthetic power switch at Z = 18.0 above the test floor (Z = 0.0) so
    // `face_power_switch`'s `floor_z_probe = sw[2] - 18.0` lands right on the floor with
    // zero post-teleport step-down shift during the tick.
    let sw = [400.0f32, 0.0, 18.0];
    let mut sim = PlayWorld::new(world(), pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("Glacial_P")
        .with_campaign_save(CampaignSaveState::new_game_opening())
        .with_cooked_chapter1_anchors(CookedChapter1Anchors {
            power_switch: Some(sw),
            ..CookedChapter1Anchors::default()
        })
        .with_play_script(parse_play_script("face_power_switch\n").unwrap());

    // Frame 1 executes `face_power_switch` AND with empty `GameTextCatalog` must NOT display
    // `[UNVERIFIED]` stand-in narration as a subtitle.
    let s0 = sim.step(&[], FRAME_60).unwrap();
    assert!(
        !s0.story_dialog_requests.is_empty(),
        "opening frame should still emit Wwise VO dialog request"
    );
    assert!(
        s0.dialog_subtitle.is_none(),
        "unlocalized [UNVERIFIED] stand-in narration must not appear in dialog_subtitle, got {:?}",
        s0.dialog_subtitle
    );

    let eye = sim.mover().eye();
    let expected_elevated = frame::direction_to_rotator([
        (f64::from(sw[0]) - eye[0]) as f32,
        (f64::from(sw[1]) - eye[1]) as f32,
        (f64::from(sw[2]) + 34.0 - eye[2]) as f32,
    ]);
    let raw_anchor_look = frame::direction_to_rotator([
        (f64::from(sw[0]) - eye[0]) as f32,
        (f64::from(sw[1]) - eye[1]) as f32,
        (f64::from(sw[2]) - eye[2]) as f32,
    ]);
    let actual_pitch = frame::normalize_axis(sim.mover().view.pitch);
    let expected_pitch = frame::normalize_axis(expected_elevated.pitch).clamp(
        sim.mover().params.view_pitch_min,
        sim.mover().params.view_pitch_max,
    );
    let raw_pitch = frame::normalize_axis(raw_anchor_look.pitch);
    assert!(
        (actual_pitch - expected_pitch).abs() <= 200,
        "face_power_switch must aim at sw[2] + 34.0 within 1.1 deg (actual_pitch={actual_pitch}, expected_pitch={expected_pitch})"
    );
    assert!(
        actual_pitch > raw_pitch + 1000,
        "elevated look target (+34 uu) must pitch clearly higher than aiming at sw[2] directly ({actual_pitch} vs {raw_pitch})"
    );
}

#[test]
fn l5_g1_glacial_single_combat_owner_boss_intro_freeze_and_health_gate() {
    use crate::ai::{WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint};
    use crate::down::DownPhase;
    use crate::early_campaign::{FLAG_GLACIAL_GATE_UNLOCKED, FLAG_GOT_FIRST_GUN};
    use crate::loadout::CampaignStartProfile;
    use crate::overlay::MinimapBlipKind;
    use crate::sanctuary_slice::{SanctuaryRangeCombatState, SanctuaryRangeCombatant};
    use ow_assets::story_cast::StoryActorArchetype;
    use ow_save::campaign::CampaignSaveState;

    // Build a Glacial_P PlayWorld initialized with BOTH EarlyCampaignController (at the Knuckle
    // Dragger arena beat) AND a generic WorldEncounterDirector carrying duplicate BossKnuckleDragger
    // and Bullymong dens (the exact Loop 4 double-simulation failure mode).
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

    let duplicate_glacial_spawns = vec![
        WorldEnemySpawnPoint {
            id: "Glacial_Dynamic.TheWorld:PersistentLevel.PopulationOpportunityDen_0".to_string(),
            level_name: "Glacial_Dynamic".to_string(),
            location: [400.0, 0.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BossKnuckleDragger,
            is_boss: true,
            den_radius_uu: 120.0,
            max_active: 1,
            respawn_delay_sec: 300.0,
            blueprint: None,
        },
        WorldEnemySpawnPoint {
            id: "Glacial_Dynamic.TheWorld:PersistentLevel.PopulationOpportunityDen_1".to_string(),
            level_name: "Glacial_Dynamic".to_string(),
            location: [350.0, 120.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BullymongAdult,
            is_boss: false,
            den_radius_uu: 120.0,
            max_active: 2,
            respawn_delay_sec: 300.0,
            blueprint: None,
        },
        WorldEnemySpawnPoint {
            id: "Glacial_Dynamic.TheWorld:PersistentLevel.PopulationOpportunityDen_2".to_string(),
            level_name: "Glacial_Dynamic".to_string(),
            location: [350.0, -120.0, 0.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BullymongMonglet,
            is_boss: false,
            den_radius_uu: 120.0,
            max_active: 3,
            respawn_delay_sec: 300.0,
            blueprint: None,
        },
    ];
    let director = WorldEncounterDirector::new(duplicate_glacial_spawns, 0x574F_524C_445F_4149)
        .with_enemy_level(1);

    let open_floor = CollisionWorld::new(vec![cuboid(
        [-8000.0, -8000.0, -100.0],
        [8000.0, 8000.0, 0.0],
        0,
    )]);
    let profile = CampaignStartProfile::for_map("Glacial_P");
    let mut sim = PlayWorld::new(open_floor, pawn(), None, Rc::new(RefCell::new(PlayStats::default())))
        .with_map_name("Glacial_P")
        .with_campaign_start_profile(&profile)
        .with_campaign_save(save)
        .with_world_encounters(director);

    // (a) Unified Phase 3 architecture: ALL Glacial Bullymongs & Knuckle Dragger stay inside the ONE
    //     grounded `WorldEncounterDirector` (NEVER stripped, NEVER duplicated in `story_actors` or `sanctuary_range`).
    assert_eq!(
        sim.world_encounters().unwrap().spawns().len(),
        3,
        "all Glacial_P Bullymong & Knuckle Dragger dens must stay unified in WorldEncounterDirector"
    );
    let s0 = sim.step(&[], FRAME_60).unwrap();
    assert!(
        sim.world_encounters().unwrap().active_enemy_count() >= 1,
        "unified WorldEncounterDirector must activate Glacial_P Bullymongs & Knuckle Dragger"
    );
    assert!(
        sim.sanctuary_range().combatants().is_empty(),
        "maybe_seed_outdoor_encounters must NOT reseed sanctuary_range duplicates on Glacial_P"
    );
    let projected_kds: Vec<_> = s0
        .story_actors
        .iter()
        .filter(|a| a.archetype == StoryActorArchetype::BossKnuckleDragger)
        .collect();
    assert_eq!(
        projected_kds.len(),
        1,
        "Snapshot::story_actors must project the single unified WorldEncounterDirector Knuckle Dragger (Wave G2-1)"
    );
    assert!(
        projected_kds[0].id.starts_with("world_enemy:"),
        "projected Knuckle Dragger must come from WorldEncounterDirector, not an early_campaign duplicate (got {})",
        projected_kds[0].id
    );
    let world_kd_count = sim
        .world_encounters()
        .unwrap()
        .enemies_matching_boss_id("knuckle_dragger")
        .iter()
        .filter(|e| e.is_alive())
        .count();
    assert_eq!(
        world_kd_count, 1,
        "exactly one logical Knuckle Dragger actor must exist in WorldEncounterDirector on Glacial_P"
    );
    let minimap_kd_count = s0
        .minimap
        .as_ref()
        .map(|m| {
            m.blips
                .iter()
                .filter(|b| {
                    b.kind == MinimapBlipKind::Enemy
                        && b.host_label
                            .as_deref()
                            .is_some_and(|l| l.to_ascii_lowercase().contains("knuckle"))
                })
                .count()
        })
        .unwrap_or(0);
    assert_eq!(
        minimap_kd_count, 1,
        "minimap must show exactly one Knuckle Dragger marker"
    );

    // (b) Step into Knuckle Dragger's boss-intro trigger radius with a nearby melee enemy,
    //     `sanctuary_range` skirmisher, and in-flight enemy projectile: Maya MUST take EXACTLY 0
    //     incoming damage on the trigger tick AND across the ENTIRE boss_intro_card duration!
    let kd_inst = sim
        .world_encounters()
        .unwrap()
        .enemies_matching_boss_id("knuckle_dragger")
        .into_iter()
        .find(|e| e.is_alive())
        .expect("Knuckle Dragger must be present in WorldEncounterDirector");
    let (_, kd_hh) = kd_inst.collision_cylinder_uu();
    let kd_pos = [
        kd_inst.location[0] as f32,
        kd_inst.location[1] as f32,
        (kd_inst.location[2] - kd_hh) as f32,
    ];
    let half_h = sim.player_capsule_half_height();
    let player_stand = [
        f64::from(kd_pos[0]) - 474.0,
        f64::from(kd_pos[1]),
        f64::from(kd_pos[2]) + half_h,
    ];
    let _ = sim.world_encounters_mut().unwrap().spawn_scripted_enemy(
        crate::ai::ScriptedEnemySpawn {
            scripted_id: "synth.non_story.melee_probe".to_string(),
            level_name: "Glacial_P".to_string(),
            location: [player_stand[0] + 40.0, player_stand[1], player_stand[2]],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::PsychoMelee,
            level: 1,
            max_hp_override: None,
            max_shield_override: None,
            display_name_override: None,
            boss_id: None,
            encounter_tag: None,
            blueprint: None,
        },
        None,
    );

    let mut skirm = SanctuaryRangeCombatant::new_hostile_skirmisher([
        player_stand[0] + 80.0,
        player_stand[1],
        player_stand[2],
    ]);
    skirm.attack_interval_sec = 0.05;
    skirm.attack_cooldown_sec = 0.0;
    skirm.attack_damage = 45.0;
    let mut range = SanctuaryRangeCombatState::empty();
    range.spawn_combatant(skirm);
    sim = sim.with_sanctuary_range(range);

    // Inject an in-flight enemy projectile aimed straight at Maya's chest.
    sim.enemy_projectiles.push(combat::ActiveEnemyProjectile {
        origin: [player_stand[0] as f32 + 120.0, player_stand[1] as f32, player_stand[2] as f32 + 40.0],
        position: [player_stand[0] + 10.0, player_stand[1], player_stand[2] + 40.0],
        velocity: [-600.0, 0.0, 0.0],
        damage: 40.0,
        element: None,
        remaining_sec: 2.0,
    });

    sim.mover.location = player_stand;
    sim.mover.view = Rotator::new(0, 0, 0);
    let hp_before_intro = sim.host_health();
    assert!(
        (hp_before_intro - 90.0).abs() < 1e-3,
        "Lv 1 Maya on Glacial_P must start at 90.0 HP, got {hp_before_intro}"
    );

    let s_trigger = sim.step(&[], FRAME_60).unwrap();
    assert!(
        s_trigger.boss_intro_card.is_some(),
        "approaching Knuckle Dragger at 474 uu must trigger boss_intro_card"
    );
    assert_eq!(
        sim.host_health(),
        hp_before_intro,
        "Maya must take EXACTLY 0 damage on the boss_intro_card trigger tick"
    );
    assert_eq!(
        sim.enemy_projectiles.len(),
        1,
        "in-flight enemy projectile must freeze during boss_intro_card trigger tick"
    );

    // Step across the full boss intro card (up to 6.0 s = 360 ticks at 60 Hz, covering the
    // 4.65 s Knuckle Dragger title-card window): ZERO damage across every active tick.
    let mut active_card_ticks = 0u32;
    for _ in 0..360 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        if snap.boss_intro_card.is_some() {
            active_card_ticks += 1;
            assert_eq!(
                sim.host_health(),
                hp_before_intro,
                "Maya must take EXACTLY 0 damage while boss_intro_card is active (tick {active_card_ticks})"
            );
            assert_eq!(
                sim.enemy_projectiles.len(),
                1,
                "in-flight enemy projectiles must stay frozen across boss_intro_card"
            );
        } else if active_card_ticks > 0 {
            break;
        }
    }
    assert!(
        active_card_ticks >= 140,
        "expected >= 2.3s of active boss_intro_card ticks at 60Hz, saw {active_card_ticks}"
    );

    // Confirm the test-only probes unfroze once the card expired, then remove them and restore
    // Maya's fresh post-intro 90.0 HP to test pure Chapter 1 single-owner Glacial combat.
    assert!(
        sim.host_health() < hp_before_intro,
        "non-story probes must unfreeze cleanly once boss_intro_card expires"
    );
    // Drop the test-only synthetic probes so the next `step()` creates a clean unified
    // `WorldEncounterDirector` populated strictly by Chapter 1's story enemies.
    sim.world_encounters = None;
    sim.enemy_projectiles.clear();
    sim.sanctuary_range = SanctuaryRangeCombatState::empty();
    sim.host_health = hp_before_intro;
    sim.host_shield = 0.0;

    // (c1) Stand stationary for 3.8 seconds (228 ticks at 60 Hz) after the boss intro ends:
    //      Knuckle Dragger & flanking Bullymongs deal real damage, yet Lv 1 unshielded Maya (90 HP)
    //      SURVIVES without entering FFYL!
    let mut last_combat_snap = Snapshot::default();
    for _ in 0..228 {
        last_combat_snap = sim.step(&[], FRAME_60).unwrap();
    }
    assert!(
        sim.host_health() < hp_before_intro,
        "Knuckle Dragger & Bullymongs must actively deal damage after boss intro ends"
    );
    assert!(
        sim.host_health() > 0.0 && sim.host_down().phase() == DownPhase::Alive,
        "Lv 1 unshielded Maya (90 HP) must survive 3.8s stationary window after intro without FFYL (hp={}, phase={:?})",
        sim.host_health(),
        sim.host_down().phase()
    );
    let boss_bar_before_shot = last_combat_snap
        .hud
        .as_ref()
        .and_then(|h| h.boss_enemy_hud.as_ref())
        .expect("single logical Knuckle Dragger must drive boss_enemy_hud")
        .clone();
    assert!(boss_bar_before_shot.display_name.to_ascii_lowercase().contains("knuckle"));

    // Step clear of flanking monglets (on the +X side of Knuckle Dragger), aim directly at
    // Knuckle Dragger's chest, and verify the single logical boss bar drops cleanly (never masked
    // by a phantom Lv-01 full-HP bar).
    let live_kd = sim
        .early_campaign()
        .unwrap()
        .actor_position("knuckle_dragger")
        .expect("live KD pos");
    let kd_snapped_z = sim.snap_story_actor_feet_z(live_kd);
    sim.mover.location = [
        f64::from(live_kd[0]) + 180.0,
        f64::from(live_kd[1]),
        f64::from(kd_snapped_z) + half_h,
    ];
    let look = frame::direction_to_rotator([
        (f64::from(live_kd[0]) - sim.mover.eye()[0]) as f32,
        (f64::from(live_kd[1]) - sim.mover.eye()[1]) as f32,
        (f64::from(kd_snapped_z) + 75.0 - sim.mover.eye()[2]) as f32,
    ]);
    sim.mover.view = look;
    let fire = PlayInput { fire: true, ..PlayInput::default() };
    let _ = sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();
    let s_after_shot = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    let boss_bar_after_shot = s_after_shot
        .hud
        .as_ref()
        .and_then(|h| h.boss_enemy_hud.as_ref())
        .expect("damaged Knuckle Dragger must remain in boss_enemy_hud");
    assert!(
        boss_bar_after_shot.health_frac < boss_bar_before_shot.health_frac,
        "shooting Knuckle Dragger must drop the single logical boss bar ({} -> {})",
        boss_bar_before_shot.health_frac,
        boss_bar_after_shot.health_frac
    );

    // (c2) Verify AI incoming damage routes through Stage 15 health-gate protection (`down.rs:1985`):
    //      from full 90/90 HP (> 50%), a single massive 500-damage AI hit must NOT down Maya into FFYL
    //      and must activate `health_gate_remaining_sec() > 0.0`.
    sim.host_health = 90.0;
    sim.host_max_health = 90.0;
    sim.host_shield = 0.0;
    sim.apply_incoming_world_enemy_damage(500.0, [player_stand[0] + 100.0, player_stand[1], player_stand[2]]);
    assert!(
        sim.host_health() > 0.0 && sim.host_down().phase() == DownPhase::Alive,
        "massive AI hit from >50% HP must be caught by Stage 15 health-gate (hp={}, phase={:?})",
        sim.host_health(),
        sim.host_down().phase()
    );
    assert!(
        sim.host_down().health_gate_remaining_sec() > 0.0,
        "Stage 15 health-gate protection timer must arm after clamping a lethal AI hit"
    );
}

#[test]
fn w5_int_ads_scales_mouse_sensitivity_and_cancels_on_reload() {
    let mut ws = WeaponStats::new(45.0, 0.25, Some(1.0), Some(8000.0));
    ws.clip_size = Some(10);
    ws.initial_clip = Some(6);
    ws.initial_total_ammo = Some(60);
    ws.reload_time = Some(2.0);
    let slot = LoadoutSlot::new(
        "Maliwan Sniper",
        "Maliwan",
        WeaponFamily::SniperRifle,
        "Rare",
        5,
        ws,
        crate::loadout::GestaltParts::default(),
    );
    let loadout = PlayLoadout::new(vec![slot]);
    let open_floor = CollisionWorld::new(vec![cuboid(
        [-5000.0, -5000.0, -100.0],
        [5000.0, 5000.0, 0.0],
        0,
    )]);
    let mut sim = PlayWorld::new(
        open_floor,
        pawn(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_loadout(loadout);

    // Step into full ADS (ZoomTime = 0.20 s -> ~25 frames at 60 Hz).
    let ads_actions = PlayActions {
        ads_held: Some(true),
        ..PlayActions::default()
    };
    let mut snap = Snapshot::default();
    for _ in 0..25 {
        snap = sim
            .step(&[HostCommand::PlayActions(ads_actions)], FRAME_60)
            .expect("ads settle step");
    }
    assert!(
        sim.ads_state().blend > 0.99 && snap.active_ads_blend > 0.99,
        "expected full ADS blend, got state={} snap={}",
        sim.ads_state().blend,
        snap.active_ads_blend
    );
    assert_eq!(snap.active_weapon_manufacturer.as_deref(), Some("Maliwan"));
    assert!(
        (snap.active_reload_duration_secs.unwrap_or(0.0) - 2.0).abs() < 1e-3,
        "expected reload duration 2.0 s, got {:?}",
        snap.active_reload_duration_secs
    );

    // Verify mouse sensitivity scaling on repeated dx = 10 rotator-unit inputs with fractional
    // remainder accumulation matches tan(fov_ads/2) / tan(fov_hip/2) within 1e-3.
    let fov_ads = f64::from(sim.ads_state().effective_fov_deg(PLAY_DEFAULT_FOV_DEG as f32));
    let expected_scale = (ow_core::num::tan_f64(fov_ads.to_radians() * 0.5)
        / ow_core::num::tan_f64(PLAY_DEFAULT_FOV_DEG.to_radians() * 0.5))
    .clamp(0.05, 1.0);
    assert!(
        expected_scale < 0.9,
        "Sniper ADS must strictly zoom in and reduce mouse sensitivity, got {expected_scale}"
    );

    let start_yaw = sim.mover.view.yaw;
    let steps = 100usize;
    let dx = 10i32;
    for _ in 0..steps {
        let _ = sim
            .step(
                &[
                    HostCommand::PlayActions(ads_actions),
                    HostCommand::Play(PlayInput {
                        yaw: dx,
                        ..PlayInput::default()
                    }),
                ],
                FRAME_60,
            )
            .expect("ads yaw step");
    }
    let delta_yaw = sim.mover.view.yaw.wrapping_sub(start_yaw);
    let measured_scale = f64::from(delta_yaw) / f64::from(dx * (steps as i32));
    assert!(
        (measured_scale - expected_scale).abs() < 1e-3,
        "ADS dx=10 sensitivity scale mismatch: measured={measured_scale:?}, expected={expected_scale:?} (delta_yaw={delta_yaw})"
    );

    // Starting manual reload [R] while RMB is still held MUST immediately cancel ADS & hide scope.
    let reload_snap = sim
        .step(
            &[HostCommand::PlayActions(PlayActions {
                reload: true,
                ads_held: Some(true),
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .expect("reload cancel ads step");
    assert!(sim.gun().is_reloading(), "expected weapon to enter reloading state");
    assert!(
        !sim.ads_state().aiming,
        "starting reload must force ads_state.aiming == false"
    );
    // Subsequent step while reloading keeps ADS disabled and clears any scope overlay.
    let follow_snap = sim
        .step(&[HostCommand::PlayActions(ads_actions)], FRAME_60)
        .expect("post-reload ads guard step");
    assert!(
        !sim.ads_state().aiming,
        "holding RMB during reload must keep ads_state.aiming == false (first snap scope={:?})",
        reload_snap.scope_overlay
    );
    assert!(
        follow_snap.scope_overlay.is_none()
            || follow_snap.scope_overlay.is_some_and(|s| s.alpha < 1.0),
        "reloading must drop ADS/scope"
    );
}

#[test]
fn w5_int_snapshot_carries_3d_pickups_and_perched_container_drops_do_not_jump() {
    use crate::interact::{LootContainerKind, LootContainerPlacement, LootContainerRegistry};

    let registry = LootContainerRegistry::from_placements([
        LootContainerPlacement {
            object_path: "Synth.StorageLocker_0".to_string(),
            kind: LootContainerKind::Locker,
            pos: [120.0, 0.0, 0.0],
            yaw_rad: 0.0,
        },
        LootContainerPlacement {
            object_path: "Synth.BullymongPile_0".to_string(),
            kind: LootContainerKind::TrashPile,
            pos: [320.0, 0.0, 0.0],
            yaw_rad: 0.0,
        },
    ]);
    let open_floor = CollisionWorld::new(vec![cuboid(
        [-5000.0, -5000.0, -100.0],
        [5000.0, 5000.0, 0.0],
        0,
    )]);
    let mut sim = PlayWorld::new(
        open_floor,
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 96.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_loot_containers(registry);

    // 1. Open Locker (id = 1): drops must sit perched inside with zero bounce arc and appear in
    //    Snapshot::loot_pickups_3d.
    let mut cues = Vec::new();
    assert!(
        sim.open_loot_container_by_id(1, &mut cues),
        "expected synthetic Locker container 1 to open"
    );
    let snap_locker = sim
        .step(&[HostCommand::Play(PlayInput::default())], FRAME_60)
        .expect("step after opening locker");
    let locker_count = sim.loot().pickups().len();
    assert!(locker_count >= 1, "Locker must spawn at least one pickup");
    assert_eq!(
        snap_locker.loot_pickups_3d.len(),
        locker_count,
        "Snapshot::loot_pickups_3d must carry all spawned 3D pickups"
    );
    let initial_positions: Vec<[f32; 3]> = sim.loot().pickups().iter().map(|p| p.position).collect();
    for p in sim.loot().pickups() {
        assert!(p.perched, "Locker drop {} must be perched stationary", p.id);
        assert!(
            !p.is_airborne() && p.bounce_arc.is_none(),
            "Locker drop {} must have zero jump arc/velocity",
            p.id
        );
    }

    // Move player directly onto the perched pickup and step > 1.0 s (> AUTO_PICKUP_SETTLE_SEC):
    // perched container drops must NOT jump or auto-vacuum on walk-over.
    let first_pos = initial_positions[0];
    sim.mover.location = [
        f64::from(first_pos[0]),
        f64::from(first_pos[1]),
        f64::from(first_pos[2]) + 78.0,
    ];
    for _ in 0..65 {
        let _ = sim
            .step(&[HostCommand::Play(PlayInput::default())], FRAME_60)
            .expect("walk-over perched pickup step");
    }
    assert_eq!(
        sim.loot().pickups().len(),
        locker_count,
        "perched Locker pickups must NEVER auto-vacuum on walk-over"
    );
    for (p, orig) in sim.loot().pickups().iter().zip(initial_positions.iter()) {
        for axis in 0..3 {
            assert!(
                (p.position[axis] - orig[axis]).abs() < 1e-4,
                "perched pickup must stay stationary on shelf (axis {axis}: {} vs {})",
                p.position[axis],
                orig[axis]
            );
        }
    }

    // 2. Open BullymongPile (id = 2): drops must use parabolic arc ejection (`perched == false`,
    //    `bounce_arc.is_some()`).
    sim.mover.location = [0.0, 0.0, 96.0];
    assert!(
        sim.open_loot_container_by_id(2, &mut cues),
        "expected synthetic BullymongPile container 2 to open"
    );
    let pile_pickups: Vec<_> = sim.loot().pickups()[locker_count..].to_vec();
    assert!(
        !pile_pickups.is_empty(),
        "BullymongPile must spawn at least one ejected pickup"
    );
    assert!(
        pile_pickups
            .iter()
            .all(|p| !p.perched && (p.ballistic.is_some() || p.bounce_arc.is_some())),
        "BullymongPile drops must use ballistic / parabolic ejection (got {:?})",
        pile_pickups
            .iter()
            .map(|p| (p.perched, p.ballistic.is_some(), p.bounce_arc.is_some()))
            .collect::<Vec<_>>()
    );
    let snap_pile = sim
        .step(&[HostCommand::Play(PlayInput::default())], FRAME_60)
        .expect("step after opening bullymong pile");
    assert_eq!(
        snap_pile.loot_pickups_3d.len(),
        sim.loot().pickups().len(),
        "Snapshot::loot_pickups_3d must include both perched and arc-ejected pickups"
    );
}

#[test]
fn w5_int_opening_locks_movement_and_look_and_emits_white_fade() {
    use crate::early_campaign::{CookedChapter1Anchors, OpeningCinematicPhase};
    use crate::loadout::CampaignStartProfile;
    use ow_save::campaign::CampaignSaveState;

    let open_floor = CollisionWorld::new(vec![cuboid(
        [-5000.0, -5000.0, -100.0],
        [5000.0, 5000.0, 0.0],
        0,
    )]);
    let profile = CampaignStartProfile::for_map("Glacial_P");
    let anchors = CookedChapter1Anchors {
        claptrap_hub: Some([2200.0, 0.0, 0.0]),
        pistol_cabinet: Some([2260.0, 60.0, 0.0]),
        ..CookedChapter1Anchors::default()
    };
    let mut sim = PlayWorld::new(
        open_floor,
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 96.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_cooked_chapter1_anchors(anchors)
    .with_campaign_start_profile(&profile)
    .with_campaign_save(CampaignSaveState::new_game_opening());

    let start_xy = [sim.mover.location[0], sim.mover.location[1]];
    let start_rot = sim.mover.view;

    // 1. Early Act1SnowWake (~0.02 s): white fade near 1.0, movement AND look both locked.
    let s0 = sim
        .step(
            &[HostCommand::Play(PlayInput {
                forward: true,
                jump: true,
                yaw: 600,
                pitch: 300,
                ..PlayInput::default()
            })],
            FRAME_60,
        )
        .expect("act1 frame 1");
    assert!(
        s0.opening_fade_from_white_alpha > 0.95,
        "Act1SnowWake must begin with white fade alpha near 1.0, got {}",
        s0.opening_fade_from_white_alpha
    );
    assert!(
        (sim.mover.location[0] - start_xy[0]).abs() < 1e-3
            && (sim.mover.location[1] - start_xy[1]).abs() < 1e-3,
        "Act1SnowWake must lock WASD movement"
    );
    assert_eq!(sim.mover.view, start_rot, "Act1SnowWake < 27.4 s must lock camera look");

    // 2. Mid white fade (~2.5 s): fade alpha strictly decreased (~0.5), still locked.
    let step_100ms = Duration::from_millis(100);
    let mut s_mid = s0.clone();
    for _ in 0..25 {
        s_mid = sim
            .step(
                &[HostCommand::Play(PlayInput {
                    forward: true,
                    yaw: 400,
                    ..PlayInput::default()
                })],
                step_100ms,
            )
            .expect("act1 mid-fade step");
    }
    assert!(
        s_mid.opening_fade_from_white_alpha < s0.opening_fade_from_white_alpha
            && s_mid.opening_fade_from_white_alpha > 0.35
            && s_mid.opening_fade_from_white_alpha < 0.65,
        "white fade must smoothly decrease over 5.0 s, got {}",
        s_mid.opening_fade_from_white_alpha
    );
    assert_eq!(sim.mover.view, start_rot, "look must stay locked at t ~ 2.5 s");

    // 3. Advance to t ~ 28.0 s (> 27.4 s look unlock, still inside Act1SnowWake < 30.0667 s):
    //    white fade is 0.0, look unlocks, movement stays locked.
    let mut s_look = s_mid;
    for _ in 0..255 {
        s_look = sim
            .step(&[HostCommand::Play(PlayInput::default())], step_100ms)
            .expect("advance to 28.0 s");
    }
    assert_eq!(
        s_look.opening_fade_from_white_alpha, 0.0,
        "white fade must reach 0.0 after 5.0 s"
    );
    assert!(
        matches!(
            sim.early_campaign().unwrap().opening_phase(),
            OpeningCinematicPhase::Act1SnowWake { .. }
        ),
        "expected still in Act1SnowWake near t = 28.0 s, got {:?}",
        sim.early_campaign().unwrap().opening_phase()
    );
    let xy_before_look = [sim.mover.location[0], sim.mover.location[1]];
    let yaw_before_look = sim.mover.view.yaw;
    let _ = sim
        .step(
            &[HostCommand::Play(PlayInput {
                forward: true,
                yaw: 800,
                ..PlayInput::default()
            })],
            FRAME_60,
        )
        .expect("look unlock test step");
    assert_ne!(
        sim.mover.view.yaw, yaw_before_look,
        "camera look MUST unlock at t >= 27.4 s"
    );
    assert!(
        (sim.mover.location[0] - xy_before_look[0]).abs() < 1e-3
            && (sim.mover.location[1] - xy_before_look[1]).abs() < 1e-3,
        "movement must remain locked at t = 28.0 s"
    );

    // 4. Advance past Act1SnowWake (30.0667 s) + Act2WelcomeEcho (27.1857 s) -> Complete (~58 s):
    //    movement unlocks cleanly.
    for _ in 0..310 {
        let _ = sim
            .step(&[HostCommand::Play(PlayInput::default())], step_100ms)
            .expect("advance past Act2WelcomeEcho");
    }
    assert_eq!(
        sim.early_campaign().unwrap().opening_phase(),
        OpeningCinematicPhase::Complete,
        "expected OpeningCinematicPhase::Complete after ~59 s"
    );
    let xy_before_walk = [sim.mover.location[0], sim.mover.location[1]];
    for _ in 0..15 {
        let _ = sim
            .step(
                &[HostCommand::Play(PlayInput {
                    forward: true,
                    ..PlayInput::default()
                })],
                FRAME_60,
            )
            .expect("post-opening walk step");
    }
    let dx = sim.mover.location[0] - xy_before_walk[0];
    let dy = sim.mover.location[1] - xy_before_walk[1];
    let moved_dist = ow_core::num::sqrt_f64(dx * dx + dy * dy);
    assert!(
        moved_dist > 10.0,
        "WASD movement MUST unlock after Act2WelcomeEcho completes (moved {moved_dist:?} uu; loc={:?}, phys={:?}, move_locked={}, eye_rip={:?}, down={:?})",
        sim.mover.location,
        sim.mover.physics,
        sim.early_campaign().unwrap().is_opening_movement_locked(),
        sim.early_campaign().unwrap().active_eye_rip_cutscene(),
        sim.host_down().phase(),
    );
}

#[test]
fn phase3_cooked_boom_den_spawns_bewm_without_duplicate_boom_and_requires_both_kills() {
    use std::sync::Arc;
    use crate::ai::{EnemyBehaviorHooks, EnemyBlueprint, WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint};
    use crate::doors::{Door, DoorLockState, DoorMotion, DoorPhase, DoorsState};
    use crate::early_campaign::{
        BOSS_ID_BOOM_BEWM, DOOR_TAG_BOOM_BEWM_GATE, FLAG_HAMMERLOCK_MET, FLAG_LIARS_BERG_CLEARED,
    };
    use ow_assets::scene::ExportKey;
    use ow_save::CampaignSaveState;
    use ow_save::campaign::{FLAG_BOOM_BEWM_DEFEATED, FLAG_LIARS_BERG_POWER_ON};

    // Cooked single-member Boom den (`scripted_id: None`, `display_name: "Boom"`, `PopDef_Boom`).
    let boom_bp = Arc::new(EnemyBlueprint {
        balance_path: "SouthernShelf.PawnBalance_Boom".to_string(),
        ai_class_path: None,
        ai_def_path: None,
        den_def_path: None,
        display_name: Some("Boom".to_string()),
        health_multiplier: Some(4.0),
        base_health: None,
        shield_capacity: Some(0.0),
        non_weapon_damage_multiplier: None,
        move_speed_uu: Some(360.0),
        collision_cylinder_uu: Some((52.0, 80.0)),
        aggro_radius_uu: Some(2800.0),
        min_engagement_time_sec: None,
        min_provoked_time_sec: None,
        xp_reward: Some(250),
        is_champion: true,
        behavior_hooks: EnemyBehaviorHooks::default(),
    });
    let cooked_boom_den = WorldEnemySpawnPoint {
        id: "SouthernShelf_P.TheWorld.PersistentLevel.PopulationOpportunityDen_10.PopDef_Boom".to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location: [600.0, 0.0, 80.0],
        yaw_deg: 180.0,
        archetype: WorldEnemyKind::BossBoomBewm,
        is_boss: true,
        den_radius_uu: 120.0,
        max_active: 1,
        respawn_delay_sec: 0.0,
        blueprint: Some(boom_bp),
    };
    let director = WorldEncounterDirector::new(vec![cooked_boom_den], 0xB00B_E001).with_enemy_level(4);

    let doors = DoorsState::from_doors(vec![Door {
        key: ExportKey { level: 0, export: 101 },
        path: "SouthernShelf_P.BoomBewmGate".to_string(),
        mesh: "Synth_Mesh_BoomBewmGate".to_string(),
        display_name: "Boom & Bewm Gate".to_string(),
        rest_affine: crate::frame::Affine::IDENTITY,
        local_min: [-20.0, -80.0, 0.0],
        local_max: [20.0, 80.0, 200.0],
        motion: DoorMotion::Slide {
            delta_local: [0.0, 0.0, 200.0],
        },
        travel_seconds: 0.5,
        phase: DoorPhase::Closed,
        progress: 0.0,
        collision_source: None,
        collision_enabled: true,
        world_min: [880.0, -80.0, 0.0],
        world_max: [920.0, 80.0, 200.0],
        rest_world_min: [880.0, -80.0, 0.0],
        rest_world_max: [920.0, 80.0, 200.0],
        lock_state: DoorLockState::LockedByStory {
            reason: "Defeat Boom & Bewm".to_string(),
        },
        story_tag: Some(DOOR_TAG_BOOM_BEWM_GATE.to_string()),
        attachments: Vec::new(),
    }]);

    let mut save = CampaignSaveState::default();
    save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    save.mark_story_flag(FLAG_HAMMERLOCK_MET);
    save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);

    let open_floor = CollisionWorld::new(vec![cuboid([-4000.0, -4000.0, -100.0], [4000.0, 4000.0, 0.0], 0)]);
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::new(0, 0, 0));
    let mut sim = PlayWorld::new(open_floor, mover, None, Rc::new(RefCell::new(PlayStats::default())))
        .with_doors(doors)
        .with_map_name("SouthernShelf_P")
        .with_world_encounters(director)
        .with_campaign_save(save);

    let _ = sim.step(&[], FRAME_60).expect("initial SouthernShelf step");

    // (a) Must have EXACTLY 2 Boom & Bewm instances: 1 cooked Boom (`scripted_id: None`) + 1 scripted Bewm (`scripted_id: Some("bewm")`), ZERO duplicate Boom!
    let brothers: Vec<(u64, Option<String>, Option<&'static str>, String)> = sim
        .world_encounters()
        .unwrap()
        .enemies_matching_boss_id(BOSS_ID_BOOM_BEWM)
        .into_iter()
        .map(|e| {
            (
                e.entity_id,
                e.scripted_id.clone(),
                e.inferred_boss_member_id(),
                e.display_name().to_string(),
            )
        })
        .collect();
    assert_eq!(
        brothers.len(),
        2,
        "cooked Boom den must spawn Bewm without duplicating Boom, got {brothers:?}"
    );
    let boom_entry = brothers
        .iter()
        .find(|(_, sid, mem, _)| sid.is_none() && *mem == Some("boom"))
        .expect("cooked Boom den (`scripted_id: None`, inferred `boom`) must be preserved");
    let bewm_entry = brothers
        .iter()
        .find(|(_, sid, _, _)| sid.as_deref() == Some("bewm"))
        .expect("scripted Bewm (`scripted_id: Some(\"bewm\")`) must still spawn alongside cooked Boom");
    assert_ne!(boom_entry.0, bewm_entry.0);

    // (b) Kill ONLY the cooked Boom (`scripted_id: None`) -> Bewm MUST stay alive and gate MUST stay locked!
    let kill_boom = sim
        .damage_world_enemy(boom_entry.0, 99_999.0, None, false, 0.0, 0.0, None)
        .expect("kill cooked Boom");
    assert!(kill_boom.killed);
    assert!(
        !sim.early_campaign()
            .unwrap()
            .save_state()
            .has_story_flag(FLAG_BOOM_BEWM_DEFEATED),
        "killing only cooked Boom must NOT mark FLAG_BOOM_BEWM_DEFEATED while Bewm lives"
    );
    assert!(
        sim.doors().door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).unwrap().is_locked(),
        "boom_bewm_gate must stay LOCKED until Bewm is also defeated"
    );
    assert!(
        sim.world_encounters().unwrap().enemy(bewm_entry.0).unwrap().is_alive(),
        "Bewm must remain alive after cooked Boom dies"
    );

    // (c) Now kill Bewm -> FLAG_BOOM_BEWM_DEFEATED flips true and boom_bewm_gate unlocks!
    let kill_bewm = sim
        .damage_world_enemy(bewm_entry.0, 99_999.0, None, false, 0.0, 0.0, None)
        .expect("kill scripted Bewm");
    assert!(kill_bewm.killed);
    assert!(
        sim.early_campaign()
            .unwrap()
            .save_state()
            .has_story_flag(FLAG_BOOM_BEWM_DEFEATED),
        "killing both Boom and Bewm must mark FLAG_BOOM_BEWM_DEFEATED"
    );
    assert!(
        !sim.doors().door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).unwrap().is_locked(),
        "boom_bewm_gate must unlock once both brothers are defeated"
    );
}

#[test]
fn phase3_delegated_boss_hp_phases_trigger_kd_enrage_boom_dismount_and_flynt_fire_immunity() {
    use crate::ai::ElementalDotKind;
    use crate::early_campaign::{
        BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, BOSS_ID_KNUCKLE_DRAGGER, BossSignaturePhase,
        FLAG_EYE_RIP_COMPLETED, FLAG_GLACIAL_GATE_UNLOCKED, FLAG_GOT_FIRST_GUN,
        FLAG_HAMMERLOCK_MET, FLAG_LIARS_BERG_CLEARED,
    };
    use ow_save::CampaignSaveState;
    use ow_save::campaign::{
        FLAG_BOOM_BEWM_DEFEATED, FLAG_FIRST_GUN_LOOTED, FLAG_HUD_BOOTED, FLAG_LIARS_BERG_POWER_ON,
    };

    let open_floor = || {
        CollisionWorld::new(vec![cuboid(
            [-4000.0, -4000.0, -100.0],
            [4000.0, 4000.0, 0.0],
            0,
        )])
    };

    // 1. Knuckle Dragger enrage (< 50% HP) through unified `PlayWorld::damage_world_enemy`.
    let mut kd_save = CampaignSaveState::default();
    kd_save.mark_story_flag(FLAG_HUD_BOOTED);
    kd_save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    kd_save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    kd_save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
    kd_save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    kd_save.record_boss_intro_shown(BOSS_ID_KNUCKLE_DRAGGER);
    let mut kd_sim = PlayWorld::new(
        open_floor(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_campaign_save(kd_save);
    let _ = kd_sim.step(&[], FRAME_60).unwrap();
    let (kd_eid, kd_max_hp) = {
        let kd = kd_sim
            .world_encounters()
            .unwrap()
            .enemies_matching_boss_id(BOSS_ID_KNUCKLE_DRAGGER)
            .into_iter()
            .next()
            .expect("KD live in WorldEncounterDirector");
        (kd.entity_id, kd.max_hp)
    };
    assert!(!kd_sim.early_campaign().unwrap().is_boss_enraged("knuckle_dragger"));
    let _ = kd_sim
        .damage_world_enemy(kd_eid, kd_max_hp * 0.65, None, false, 0.0, 0.0, None)
        .expect("damage KD below 50% HP");
    assert!(
        kd_sim.early_campaign().unwrap().is_boss_enraged("knuckle_dragger"),
        "Knuckle Dragger must enrage below 50% HP in delegated WorldEncounterDirector combat"
    );
    assert_eq!(
        kd_sim.early_campaign().unwrap().boss_signature_phase("knuckle_dragger"),
        Some(BossSignaturePhase::KnuckleDraggerEnragedFrenzy)
    );

    // 2. Boom dismount (< 60% HP) through unified `PlayWorld::damage_world_enemy`.
    let mut bb_save = CampaignSaveState::default();
    bb_save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    bb_save.mark_story_flag(FLAG_HAMMERLOCK_MET);
    bb_save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    bb_save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);
    let mut bb_sim = PlayWorld::new(
        open_floor(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SouthernShelf_P")
    .with_campaign_save(bb_save);
    let _ = bb_sim.step(&[], FRAME_60).unwrap();
    let (boom_eid, boom_max_hp, boom_shield) = {
        let boom = bb_sim
            .world_encounters()
            .unwrap()
            .enemies_matching_boss_id(BOSS_ID_BOOM_BEWM)
            .into_iter()
            .find(|e| e.scripted_id.as_deref() == Some("boom"))
            .expect("Boom live in WorldEncounterDirector");
        (boom.entity_id, boom.max_hp, boom.shield)
    };
    assert_eq!(
        bb_sim.early_campaign().unwrap().boss_signature_phase("boom"),
        Some(BossSignaturePhase::BoomCannonMounted)
    );
    let _ = bb_sim
        .damage_world_enemy(
            boom_eid,
            boom_shield + boom_max_hp * 0.55,
            None,
            false,
            0.0,
            0.0,
            None,
        )
        .expect("damage Boom below 60% HP");
    assert_eq!(
        bb_sim.early_campaign().unwrap().boss_signature_phase("boom"),
        Some(BossSignaturePhase::BoomDismounted),
        "Boom must dismount Big Bertha below 60% HP in delegated WorldEncounterDirector combat"
    );

    // 3. Captain Flynt flame-cloak telegraph -> FlyntFlameCloakEnraged -> FireImmune resistance in unified combat!
    let mut fl_save = CampaignSaveState::default();
    fl_save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    fl_save.mark_story_flag(FLAG_HAMMERLOCK_MET);
    fl_save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    fl_save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    fl_save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
    fl_save.record_boss_intro_shown(BOSS_ID_CAPTAIN_FLYNT);
    let mut fl_sim = PlayWorld::new(
        open_floor(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SouthernShelf_P")
    .with_campaign_save(fl_save);
    let _ = fl_sim.step(&[], FRAME_60).unwrap();
    let (flynt_eid, flynt_max_hp, flynt_shield) = {
        let fl = fl_sim
            .world_encounters()
            .unwrap()
            .enemies_matching_boss_id(BOSS_ID_CAPTAIN_FLYNT)
            .into_iter()
            .next()
            .expect("Captain Flynt live in WorldEncounterDirector");
        (fl.entity_id, fl.max_hp, fl.shield)
    };
    let _ = fl_sim
        .damage_world_enemy(
            flynt_eid,
            flynt_shield + flynt_max_hp * 0.50,
            None,
            false,
            0.0,
            0.0,
            None,
        )
        .expect("damage Captain Flynt below 60% HP");
    assert_eq!(
        fl_sim.early_campaign().unwrap().boss_signature_phase("captain_flynt"),
        Some(BossSignaturePhase::FlyntDeckBurstTelegraph),
        "Captain Flynt must enter FlyntDeckBurstTelegraph below 60% HP"
    );
    // Step 1.5s (90 ticks at 60Hz) to transition from telegraph (1.2s) -> FlyntFlameCloakEnraged!
    for _ in 0..90 {
        let _ = fl_sim.step(&[], FRAME_60).unwrap();
    }
    assert_eq!(
        fl_sim.early_campaign().unwrap().boss_signature_phase("captain_flynt"),
        Some(BossSignaturePhase::FlyntFlameCloakEnraged),
        "Captain Flynt must ignite into FlyntFlameCloakEnraged after telegraph"
    );
    assert!(fl_sim.early_campaign().unwrap().is_boss_fire_immune("captain_flynt"));

    // Fire damage must be resisted to 0.0 with HP unchanged during flame cloak!
    let hp_before_fire = fl_sim.world_encounters().unwrap().enemy(flynt_eid).unwrap().hp;
    let fire_out = fl_sim
        .damage_world_enemy(
            flynt_eid,
            50.0,
            Some(ElementalDotKind::Fire),
            false,
            25.0,
            4.0,
            None,
        )
        .expect("fire damage call returns 0-damage outcome");
    assert_eq!(fire_out.total_damage, 0.0, "Fire damage must be resisted during FlyntFlameCloakEnraged");
    assert_eq!(
        fl_sim.world_encounters().unwrap().enemy(flynt_eid).unwrap().hp,
        hp_before_fire,
        "Flynt HP must stay unchanged when hit by Fire while FireImmune"
    );
    assert!(
        fl_sim
            .world_encounters()
            .unwrap()
            .enemy(flynt_eid)
            .unwrap()
            .active_dots
            .is_empty(),
        "Fire DoT must not attach while Flynt is FireImmune"
    );

    // Non-fire Shock damage still hurts Flynt cleanly!
    let shock_out = fl_sim
        .damage_world_enemy(flynt_eid, 20.0, Some(ElementalDotKind::Shock), true, 0.0, 0.0, None)
        .expect("shock damage hits Flynt");
    assert!(
        shock_out.total_damage > 0.0,
        "Non-fire Shock damage must still damage Flynt during flame cloak"
    );
    assert!(fl_sim.world_encounters().unwrap().enemy(flynt_eid).unwrap().hp < hp_before_fire);
}

#[test]
fn phase4a_standalone_play_world_keeps_kismet_live_authority_false_until_vm_runtime_attaches() {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, stats).with_map_name("Glacial_P");
    assert!(!sim.kismet_live_authority());
    assert_eq!(sim.kismet_live_telemetry().ticks_with_live_kismet, 0);
    let snap = sim.step(&[], FRAME_60).expect("standalone Glacial_P step");
    assert!(!sim.kismet_live_authority());
    assert!(
        snap.opening_fade_from_white_alpha > 0.0,
        "without a live VM KismetRuntime, standalone Glacial_P keeps early_campaign fade fallback"
    );
}

#[test]
fn phase4a_halted_gameplay_world_releases_kismet_live_authority() {
    use crate::anim::pawns::WorldPawnSnapshot;
    use crate::down::{DownConfig, DownConstraints, DownPhase};
    use crate::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest};
    use crate::sim::{HudSnapshot, UiSnapshot};
    use crate::world::matinee::{DirectorCameraState, MatineePresentationFrame};
    use crate::world::{Halt, WorldFrame};
    use ow_mission::kismet::{
        KismetAiCommand, KismetCameraFadeState, KismetDialogCommand, KismetDoorCommand,
        KismetMissionCommand, KismetPopulationCommand,
    };

    let mut cam_space = ow_object::heap::ObjectSpace::new();
    let cam_cls = cam_space
        .classes
        .define("Engine.CameraActor", None, Vec::new())
        .unwrap();
    let cam_ref = cam_space
        .alloc(cam_cls, "HaltTestCam", None, ow_object::heap::Origin::Runtime)
        .unwrap();

    struct HaltingStep {
        tick: u64,
        cam_ref: ow_object::ids::ObjRef,
    }
    impl GameplayStep for HaltingStep {
        fn initial_frame(&self) -> WorldFrame {
            WorldFrame::default()
        }
        fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
            Vec::new()
        }
        fn initial_down_constraints(&self) -> DownConstraints {
            DownConstraints::for_phase(DownPhase::Alive, &DownConfig::default(), false)
        }
        fn initial_hud(&self) -> HudSnapshot {
            HudSnapshot::default()
        }
        fn initial_ui(&self) -> Option<UiSnapshot> {
            None
        }
        fn initial_kismet_active(&self) -> bool {
            true
        }
        fn step_gameplay(&mut self, _req: &GameplayStepRequest) -> GameplayStepReply {
            self.tick += 1;
            let mut rep = GameplayStepReply::default();
            rep.world_frame.ticks = self.tick;
            if self.tick == 1 {
                rep.kismet_camera_fade = Some(KismetCameraFadeState {
                    alpha: 0.75,
                    from_alpha: 0.0,
                    to_alpha: 0.75,
                    color: [1.0, 0.5, 0.25],
                    duration_sec: 1.0,
                    elapsed_sec: 0.5,
                    hold_when_finished: true,
                    fade_audio: false,
                });
                rep.matinee_presentation = MatineePresentationFrame {
                    fade_alpha: Some(0.4),
                    director_camera: Some(DirectorCameraState {
                        view_target: self.cam_ref,
                        camera_group: "LiveCam".to_string(),
                        transition_time: 0.0,
                        location: [10.0, 20.0, 30.0],
                        rotation: Rotator::new(0, 0, 0),
                        fov_angle_deg: Some(70.0),
                        fade_alpha: Some(0.4),
                        color_scale: None,
                    }),
                    ..MatineePresentationFrame::default()
                };
            } else {
                rep.world_frame.halted = Some(Halt {
                    tick: self.tick,
                    message: "synthetic halt".to_string(),
                    not_yet: true,
                    partial_writes: false,
                });
                // Non-empty channels attached to a halted reply MUST be ignored completely!
                rep.kismet_dialogs.push(KismetDialogCommand {
                    ak_event_id: Some(0xDEAD_BEEF),
                    event_name: "Ak_Halted_Should_Not_Fire".to_string(),
                    speaker_hint: Some("DialogName_Claptrap".to_string()),
                    is_echo: false,
                    output_delay_sec: 0.0,
                    group_path: None,
                    tag_path: Some("Halted.Tag".to_string()),
                });
                rep.kismet_camera_fade = Some(KismetCameraFadeState {
                    alpha: 1.0,
                    from_alpha: 1.0,
                    to_alpha: 1.0,
                    color: [1.0, 0.0, 0.0],
                    duration_sec: 1.0,
                    elapsed_sec: 0.0,
                    hold_when_finished: true,
                    fade_audio: false,
                });
                rep.matinee_presentation = MatineePresentationFrame {
                    fade_alpha: Some(0.9),
                    director_camera: Some(DirectorCameraState {
                        view_target: self.cam_ref,
                        camera_group: "HaltedCam".to_string(),
                        transition_time: 0.0,
                        location: [99.0, 99.0, 99.0],
                        rotation: Rotator::new(0, 0, 0),
                        fov_angle_deg: Some(50.0),
                        fade_alpha: Some(0.9),
                        color_scale: None,
                    }),
                    ..MatineePresentationFrame::default()
                };
                rep.kismet_population_cmds.push(KismetPopulationCommand {
                    op_class: "WillowGame.WillowSeqAct_PopulationSpawn".to_string(),
                    op_name: "HaltedPop".to_string(),
                    action: "Spawn".to_string(),
                    targets: vec!["Synth_Den_Alpha".to_string()],
                    population_def: None,
                });
                rep.kismet_door_cmds.push(KismetDoorCommand {
                    op_class: "WillowGame.WillowSeqAct_Door".to_string(),
                    op_name: "HaltedDoor".to_string(),
                    action: "Open".to_string(),
                    targets: vec!["synth_gate".to_string()],
                    state: None,
                });
                rep.kismet_ai_cmds.push(KismetAiCommand {
                    op_class: "WillowGame.WillowSeqAct_AIScriptedMove".to_string(),
                    op_name: "HaltedAi".to_string(),
                    action: "Move".to_string(),
                    targets: vec!["Actor_0".to_string()],
                    destinations: Vec::new(),
                    look_at: None,
                    behavior_class: None,
                });
                rep.kismet_mission_cmds.push(KismetMissionCommand {
                    op_class: "WillowGame.WillowSeqAct_UpdateMission".to_string(),
                    op_name: "HaltedMission".to_string(),
                    action: "Update".to_string(),
                    mission_path: Some("M_Halted".to_string()),
                    objective_name: None,
                    event_name: None,
                });
            }
            rep
        }
    }

    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world(), pawn(), None, stats)
        .with_map_name("Glacial_P")
        .with_action_bridge(bridge.clone())
        .with_gameplay_world(Box::new(HaltingStep { tick: 0, cam_ref }));
    let mut drawer =
        PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
            .with_action_bridge(bridge);

    assert!(sim.kismet_live_authority());
    let snap1 = sim.step(&[], FRAME_60).expect("tick 1");
    drawer.snapshot(&snap1);
    assert!(sim.kismet_live_authority());
    assert!(sim.live_kismet_camera_fade().is_some());
    assert!(snap1.matinee_director_camera.is_some());
    assert_eq!(drawer.effective_camera_fade_rgba(), Some([255, 128, 64, 191]));

    let snap2 = sim.step(&[], FRAME_60).expect("tick 2");
    drawer.snapshot(&snap2);
    assert!(
        !sim.kismet_live_authority(),
        "halted GameplayWorld must cleanly release kismet_live_authority"
    );
    assert!(sim.live_kismet_camera_fade().is_none());
    assert!(sim.live_matinee_presentation().director_camera.is_none());
    assert!(snap2.matinee_director_camera.is_none());
    assert!(
        !snap2
            .story_dialog_requests
            .iter()
            .any(|d| d.ak_event_id == Some(0xDEAD_BEEF)),
        "halted reply dialogs must NOT fire"
    );
    assert_eq!(sim.kismet_live_telemetry().dialogs_received, 0);
    assert_eq!(sim.kismet_live_telemetry().population_cmds_received, 0);
    assert_eq!(sim.kismet_live_telemetry().door_cmds_received, 0);
    assert_eq!(sim.kismet_live_telemetry().ai_cmds_received, 0);
    assert_eq!(sim.kismet_live_telemetry().mission_cmds_received, 0);
    assert!(
        drawer.kismet_camera_fade().is_none(),
        "halted reply must clear bridged PlayDrawer Kismet camera fade"
    );
}
