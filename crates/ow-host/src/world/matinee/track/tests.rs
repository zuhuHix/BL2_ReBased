//! Owner: lane H-MATINEE. The curve rules on invented keys (AGENTS.md rule 9).

use super::*;

fn key(time: f32, value: [f32; 3], mode: Mode) -> Key {
    Key { time, value, arrive: [0.0; 3], leave: [0.0; 3], mode }
}

fn curve(keys: Vec<Key>) -> Curve {
    Curve { keys, broken: false }
}

#[test]
fn no_keys_is_zero_and_one_key_holds() {
    assert_eq!(curve(Vec::new()).eval(3.0), [0.0; 3]);
    let one = curve(vec![key(2.0, [1.0, 2.0, 3.0], Mode::Linear)]);
    for t in [-1.0, 2.0, 9.0] {
        assert_eq!(one.eval(t), [1.0, 2.0, 3.0]);
    }
}

#[test]
fn the_ends_hold_without_extrapolation() {
    let c = curve(vec![key(1.0, [10.0, 0.0, 0.0], Mode::Linear), key(3.0, [30.0, 0.0, 0.0], Mode::Linear)]);
    assert_eq!(c.eval(0.0), [10.0, 0.0, 0.0]);
    assert_eq!(c.eval(1.0), [10.0, 0.0, 0.0]);
    assert_eq!(c.eval(3.0), [30.0, 0.0, 0.0]);
    assert_eq!(c.eval(7.0), [30.0, 0.0, 0.0]);
}

#[test]
fn the_previous_key_s_mode_picks_the_segment_rule() {
    let to = key(2.0, [20.0, -4.0, 8.0], Mode::Constant);
    // Linear: halfway is the mean.
    let linear = curve(vec![key(0.0, [0.0; 3], Mode::Linear), to]);
    assert_eq!(linear.eval(1.0), [10.0, -2.0, 4.0]);
    assert_eq!(linear.eval(0.5), [5.0, -1.0, 2.0]);
    // Constant: the previous value until the next key.
    let constant = curve(vec![key(0.0, [1.0; 3], Mode::Constant), to]);
    assert_eq!(constant.eval(1.999), [1.0; 3]);
    assert_eq!(constant.eval(2.0), [20.0, -4.0, 8.0]);
    // A curve with zero tangents is the smoothstep 3s^2 - 2s^3: at s = 0.25, 0.15625.
    let smooth = curve(vec![key(0.0, [0.0; 3], Mode::Curve), key(4.0, [100.0, 0.0, 0.0], Mode::Linear)]);
    assert_eq!(smooth.eval(1.0), [15.625, 0.0, 0.0]);
    assert_eq!(smooth.eval(2.0), [50.0, 0.0, 0.0]);
}

#[test]
fn tangents_scale_by_the_segment_length_unless_broken() {
    // From 0 to 0 over 2 s with leave tangent 1 and arrive tangent 0: at s = 0.5, h10 = 0.125.
    let mut a = key(0.0, [0.0; 3], Mode::Curve);
    a.leave = [1.0, 0.0, 0.0];
    let b = key(2.0, [0.0; 3], Mode::Linear);
    let c = Curve { keys: vec![a, b], broken: false };
    assert_eq!(c.eval(1.0), [0.25, 0.0, 0.0]);
    let broken = Curve { keys: vec![a, b], broken: true };
    assert_eq!(broken.eval(1.0), [0.125, 0.0, 0.0]);
}

#[test]
fn two_keys_at_one_time_the_later_starts_the_next_segment() {
    // Two keys at the same time, then a later one: just after the pair, the second of the pair starts the segment.
    let c = curve(vec![
        key(1.0, [1.0; 3], Mode::Linear),
        key(1.0, [5.0; 3], Mode::Linear),
        key(3.0, [9.0; 3], Mode::Linear),
    ]);
    assert_eq!(c.eval(2.0), [7.0; 3]);
}

#[test]
fn the_key_pose_turns_euler_degrees_into_truncated_rotator_units() {
    let track = MoveTrack {
        position: curve(vec![key(0.0, [1.0, 2.0, 3.0], Mode::Linear)]),
        // X roll 90, Y pitch -45, Z yaw 1 degree (182.04 units, truncated to 182).
        euler: curve(vec![key(0.0, [90.0, -45.0, 1.0], Mode::Linear)]),
        frame: MoveFrame::RelativeToInitial,
        rot_mode: RotMode::Keyframed,
        disable_movement: false,
        use_quat_interpolation: false,
    };
    assert_eq!(track.key_pose(0.0), ([1.0, 2.0, 3.0], Rotator::new(-8192, 182, 16384)));
    assert_eq!(track.length(), 0.0);
}

#[test]
fn disabled_movement_evaluates_at_time_zero() {
    let moving = curve(vec![key(0.0, [0.0; 3], Mode::Linear), key(1.0, [10.0, 0.0, 0.0], Mode::Linear)]);
    let mut track = MoveTrack {
        position: moving,
        euler: Curve::default(),
        frame: MoveFrame::World,
        rot_mode: RotMode::Ignore,
        disable_movement: false,
        use_quat_interpolation: false,
    };
    assert_eq!(track.key_pose(0.5).0, [5.0, 0.0, 0.0]);
    track.disable_movement = true;
    assert_eq!(track.key_pose(0.5).0, [0.0; 3]);
    assert_eq!(track.length(), 1.0);
}

#[test]
fn quat_interpolation_uses_shortest_arc_ignores_interp_mode_and_discards_winding() {
    // Yaw from 350 deg to 10 deg across t=[0, 1] with Mode::Constant: quaternion slerp ignores Constant and takes the
    // 20-degree shortest arc through 0 deg at t=0.5 (not 180 deg via Euler linear lerp).
    let track = MoveTrack {
        position: curve(vec![key(0.0, [0.0; 3], Mode::Linear), key(1.0, [10.0, 0.0, 0.0], Mode::Linear)]),
        euler: curve(vec![
            key(0.0, [0.0, 0.0, 350.0], Mode::Constant),
            key(1.0, [0.0, 0.0, 10.0], Mode::Constant),
        ]),
        frame: MoveFrame::World,
        rot_mode: RotMode::Keyframed,
        disable_movement: false,
        use_quat_interpolation: true,
    };
    let (loc_mid, rot_mid) = track.key_pose(0.5);
    assert_eq!(loc_mid, [5.0, 0.0, 0.0], "PosTrack unchanged by bUseQuatInterpolation");
    assert!(rot_mid.yaw.abs() <= 2, "expected ~0 yaw at midpoint of 350->10, got {:?}", rot_mid);
    assert!(rot_mid.pitch.abs() <= 2 && rot_mid.roll.abs() <= 2, "{rot_mid:?}");

    // Multi-turn 720-degree winding is discarded by the quaternion round-trip (§5.8).
    let wind = MoveTrack {
        position: Curve::default(),
        euler: curve(vec![
            key(0.0, [0.0; 3], Mode::Linear),
            key(1.0, [0.0, 0.0, 720.0], Mode::Linear),
        ]),
        frame: MoveFrame::World,
        rot_mode: RotMode::Keyframed,
        disable_movement: false,
        use_quat_interpolation: true,
    };
    let (_, rot_end) = wind.key_pose(1.0);
    assert_eq!(rot_end, Rotator::new(0, 0, 0));
}

#[test]
fn visibility_toggle_color_and_director_track_rules() {
    // 1. VisibilityTrackInst: forward inclusive window + reverse + gore filter.
    let mut vis = VisibilityTrackInst::new(VisibilityTrack {
        keys: vec![
            VisibilityKey { time: 0.0, action: VisibilityAction::Hide, active_condition: VisibilityCondition::Always },
            VisibilityKey { time: 0.5, action: VisibilityAction::Show, active_condition: VisibilityCondition::GoreEnabled },
            VisibilityKey { time: 1.0, action: VisibilityAction::Toggle, active_condition: VisibilityCondition::Always },
        ],
        fire_forwards: true,
        fire_backwards: true,
        fire_jumping_forwards: false,
    });
    assert_eq!(
        vis.eval_step(0.5, 1.0, false, true, false, false),
        vec![(VisibilityAction::Hide, VisibilityCondition::Always, false)]
    );
    assert_eq!(
        vis.eval_step(1.0, 1.0, false, true, false, true),
        vec![
            (VisibilityAction::Show, VisibilityCondition::GoreEnabled, false),
            (VisibilityAction::Toggle, VisibilityCondition::Always, false),
        ]
    );

    // 2. ToggleTrackInst: half-open forward [last, new) with end nudge at InterpLength.
    let mut tog = ToggleTrackInst::new(
        ToggleTrack {
            keys: vec![
                ToggleKey { time: 0.0, action: ToggleAction::On },
                ToggleKey { time: 1.0, action: ToggleAction::Off },
            ],
            fire_forwards: true,
            fire_backwards: true,
            fire_jumping_forwards: false,
            activate_system_each_update: false,
        },
        0.0,
    );
    assert_eq!(tog.eval_step(0.5, 1.0, false, true, false), Some((ToggleAction::On, false)));
    assert_eq!(tog.eval_step(1.0, 1.0, false, true, false), Some((ToggleAction::Off, false)));

    // 3. Linear-to-sRGB gamma conversion (§5.3), including HDR overflow clamping.
    assert_eq!(linear_to_srgb_byte(0.0), 0);
    assert_eq!(linear_to_srgb_byte(-1.0), 0);
    assert_eq!(linear_to_srgb_byte(1.0), 255);
    assert_eq!(linear_to_srgb_byte(1e20), 255);
    assert_eq!(linear_to_srgb_byte(0.5), 186);

    // 4. DirectorTrack::cut_at_time (§5.7).
    let dir = DirectorTrack {
        cuts: vec![
            DirectorCut { time: 0.5, transition_time: 0.25, target_cam_group: "CamA".into() },
            DirectorCut { time: 1.5, transition_time: 0.0, target_cam_group: "CamB".into() },
        ],
        simulate_camera_cuts_on_clients: false,
    };
    assert_eq!(dir.cut_at_time(0.5, "DirGroup"), ("DirGroup".into(), 0.0));
    assert_eq!(dir.cut_at_time(0.6, "DirGroup"), ("CamA".into(), 0.25));
    assert_eq!(dir.cut_at_time(2.0, "DirGroup"), ("CamB".into(), 0.0));
}
