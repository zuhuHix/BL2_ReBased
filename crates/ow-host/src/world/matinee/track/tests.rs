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

#[test]
fn matinee_attached_actor_propagation_in_off_and_strict_refusal_in_reference() {
    use std::rc::Rc;

    use ow_attr::registry::AttributeSystem;
    use ow_core::{Missing, ParityMode};
    use ow_defs::DefStore;
    use ow_object::heap::{ObjectSpace, Origin};
    use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::Value;
    use ow_vm::api::Vm;
    use ow_vm::error::VmError;

    use crate::world::matinee::{Input, MatineeRuntime, Start};
    use crate::world::transform;

    struct Ids {
        vec_ty: StructId,
        rot_ty: StructId,
        interp_pt_ty: StructId,
        interp_curve_ty: StructId,
        var_link_ty: StructId,
        actor_cls: ClassId,
        skel_comp_cls: ClassId,
        op_cls: ClassId,
        data_cls: ClassId,
        group_cls: ClassId,
        move_track_cls: ClassId,
        var_obj_cls: ClassId,
    }

    let add_struct = |space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]| {
        let decls = fields.iter().map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone())).collect();
        space.classes.define_struct(path, None, decls).unwrap()
    };
    let add_class = |space: &mut ObjectSpace, path: &str, sup: Option<ClassId>, fields: &[(&str, PropKind)]| {
        let decls = fields.iter().map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone())).collect();
        space.classes.define(path, sup, decls).unwrap()
    };

    let build_vm = |parity: ParityMode| -> (Vm, Ids) {
        let mut space = ObjectSpace::new();
        let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
        let any_obj = PropKind::Object { class: obj_cls };
        let vec_ty = add_struct(
            &mut space,
            "Core.Object.Vector",
            &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
        );
        let rot_ty = add_struct(
            &mut space,
            "Core.Object.Rotator",
            &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
        );
        let interp_mode_enum = space
            .classes
            .define_enum(
                "Core.Object.EInterpCurveMode",
                vec![
                    space.names.intern("CIM_Linear"),
                    space.names.intern("CIM_CurveAuto"),
                    space.names.intern("CIM_Constant"),
                ],
            )
            .unwrap();
        let move_frame_enum = space
            .classes
            .define_enum(
                "Engine.InterpTrackMove.EInterpTrackMoveFrame",
                vec![space.names.intern("IMF_World"), space.names.intern("IMF_RelativeToInitial")],
            )
            .unwrap();
        let rot_mode_enum = space
            .classes
            .define_enum(
                "Engine.InterpTrackMove.EInterpTrackMoveRotMode",
                vec![
                    space.names.intern("IMR_Keyframed"),
                    space.names.intern("IMR_LookAtGroup"),
                    space.names.intern("IMR_Ignore"),
                ],
            )
            .unwrap();
        let interp_pt_ty = add_struct(
            &mut space,
            "Core.Object.InterpCurvePointVector",
            &[
                ("InVal", PropKind::Float),
                ("OutVal", PropKind::Struct(vec_ty)),
                ("ArriveTangent", PropKind::Struct(vec_ty)),
                ("LeaveTangent", PropKind::Struct(vec_ty)),
                ("InterpMode", PropKind::Byte { enum_: Some(interp_mode_enum) }),
            ],
        );
        let interp_curve_ty = add_struct(
            &mut space,
            "Core.Object.InterpCurveVector",
            &[("Points", PropKind::Array(Box::new(PropKind::Struct(interp_pt_ty))))],
        );
        let var_link_ty = add_struct(
            &mut space,
            "Engine.SequenceOp.SeqVarLink",
            &[
                ("LinkDesc", PropKind::Str),
                ("LinkedVariables", PropKind::Array(Box::new(any_obj.clone()))),
            ],
        );
        let skel_comp_cls = add_class(&mut space, "Engine.SkeletalMeshComponent", Some(obj_cls), &[]);
        let actor_cls = add_class(
            &mut space,
            "Engine.Actor",
            Some(obj_cls),
            &[
                ("Location", PropKind::Struct(vec_ty)),
                ("Rotation", PropKind::Struct(rot_ty)),
                ("RelativeLocation", PropKind::Struct(vec_ty)),
                ("RelativeRotation", PropKind::Struct(rot_ty)),
                ("bDeleteMe", PropKind::Bool),
                ("bIgnoreBaseRotation", PropKind::Bool),
                ("Base", any_obj.clone()),
                ("BaseSkelComponent", PropKind::Object { class: skel_comp_cls }),
                ("Attached", PropKind::Array(Box::new(any_obj.clone()))),
            ],
        );
        let op_cls = add_class(
            &mut space,
            "Engine.SeqAct_Interp",
            Some(obj_cls),
            &[
                ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty)))),
                ("Position", PropKind::Float),
                ("PlayRate", PropKind::Float),
                ("bIsPlaying", PropKind::Bool),
                ("bPaused", PropKind::Bool),
                ("bReversePlayback", PropKind::Bool),
            ],
        );
        let data_cls = add_class(
            &mut space,
            "Engine.InterpData",
            Some(obj_cls),
            &[
                ("InterpLength", PropKind::Float),
                ("InterpGroups", PropKind::Array(Box::new(any_obj.clone()))),
            ],
        );
        let group_cls = add_class(
            &mut space,
            "Engine.InterpGroup",
            Some(obj_cls),
            &[
                ("GroupName", PropKind::Name),
                ("InterpTracks", PropKind::Array(Box::new(any_obj.clone()))),
            ],
        );
        let move_track_cls = add_class(
            &mut space,
            "Engine.InterpTrackMove",
            Some(obj_cls),
            &[
                ("PosTrack", PropKind::Struct(interp_curve_ty)),
                ("EulerTrack", PropKind::Struct(interp_curve_ty)),
                ("MoveFrame", PropKind::Byte { enum_: Some(move_frame_enum) }),
                ("RotMode", PropKind::Byte { enum_: Some(rot_mode_enum) }),
            ],
        );
        let var_obj_cls = add_class(
            &mut space,
            "Engine.SeqVar_Object",
            Some(obj_cls),
            &[("ObjValue", any_obj)],
        );
        let sys = Rc::new(AttributeSystem::standard().unwrap());
        let vm = Vm::new(space, DefStore::new_empty(), sys, parity);
        let ids = Ids {
            vec_ty,
            rot_ty,
            interp_pt_ty,
            interp_curve_ty,
            var_link_ty,
            actor_cls,
            skel_comp_cls,
            op_cls,
            data_cls,
            group_cls,
            move_track_cls,
            var_obj_cls,
        };
        (vm, ids)
    };

    let vec_v = |ty: StructId, xyz: [f32; 3]| {
        Value::structure(ty, vec![Value::Float(xyz[0]), Value::Float(xyz[1]), Value::Float(xyz[2])])
    };
    let rot_v = |ty: StructId, r: Rotator| {
        Value::structure(ty, vec![Value::Int(r.pitch), Value::Int(r.yaw), Value::Int(r.roll)])
    };
    let write = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let make_curve = |ids: &Ids, keys: &[(f32, [f32; 3])]| {
        let pts: Vec<Value> = keys
            .iter()
            .map(|&(t, v)| {
                Value::structure(
                    ids.interp_pt_ty,
                    vec![
                        Value::Float(t),
                        vec_v(ids.vec_ty, v),
                        vec_v(ids.vec_ty, [0.0; 3]),
                        vec_v(ids.vec_ty, [0.0; 3]),
                        Value::Byte(0), // CIM_Linear
                    ],
                )
            })
            .collect();
        Value::structure(ids.interp_curve_ty, vec![Value::array(pts)])
    };
    let setup_op = |vm: &mut Vm, ids: &Ids, base_actor: ObjRef| -> ObjRef {
        let track = vm.space.alloc(ids.move_track_cls, "Move_0", None, Origin::Runtime).unwrap();
        // Move base from (0,0,0) yaw 0 -> (100,0,0) yaw 90 deg over [0, 1].
        write(vm, track, "PosTrack", make_curve(ids, &[(0.0, [0.0; 3]), (1.0, [100.0, 0.0, 0.0])]));
        write(vm, track, "EulerTrack", make_curve(ids, &[(0.0, [0.0; 3]), (1.0, [0.0, 0.0, 90.0])]));
        write(vm, track, "MoveFrame", Value::Byte(0)); // IMF_World
        write(vm, track, "RotMode", Value::Byte(0)); // IMR_Keyframed

        let group = vm.space.alloc(ids.group_cls, "Group_0", None, Origin::Runtime).unwrap();
        let gname = vm.space.names.intern("Lift");
        write(vm, group, "GroupName", Value::Name(gname));
        write(vm, group, "InterpTracks", Value::array(vec![Value::Object(Some(track))]));

        let data = vm.space.alloc(ids.data_cls, "Data_0", None, Origin::Runtime).unwrap();
        write(vm, data, "InterpLength", Value::Float(1.0));
        write(vm, data, "InterpGroups", Value::array(vec![Value::Object(Some(group))]));

        let var_obj = vm.space.alloc(ids.var_obj_cls, "Var_0", None, Origin::Runtime).unwrap();
        write(vm, var_obj, "ObjValue", Value::Object(Some(base_actor)));

        let op = vm.space.alloc(ids.op_cls, "Op_0", None, Origin::Runtime).unwrap();
        write(vm, op, "PlayRate", Value::Float(1.0));
        let data_link = Value::structure(
            ids.var_link_ty,
            vec![Value::Str(Rc::from("Data")), Value::array(vec![Value::Object(Some(data))])],
        );
        let actor_link = Value::structure(
            ids.var_link_ty,
            vec![Value::Str(Rc::from("Lift")), Value::array(vec![Value::Object(Some(var_obj))])],
        );
        write(vm, op, "VariableLinks", Value::array(vec![data_link, actor_link]));
        op
    };

    // 1. ParityMode::Off propagates rigid base-relative transforms through multi-level Attached hierarchy,
    //    honors bIgnoreBaseRotation, skips destroyed/bDeleteMe/skeletal children, and handles cycles safely.
    {
        let (mut vm, ids) = build_vm(ParityMode::Off);
        let base = vm.space.alloc(ids.actor_cls, "Base", None, Origin::Runtime).unwrap();
        let child = vm.space.alloc(ids.actor_cls, "Child", None, Origin::Runtime).unwrap();
        let grand = vm.space.alloc(ids.actor_cls, "Grand", None, Origin::Runtime).unwrap();
        let ign_rot = vm.space.alloc(ids.actor_cls, "IgnoreRot", None, Origin::Runtime).unwrap();
        let skel_child = vm.space.alloc(ids.actor_cls, "SkelChild", None, Origin::Runtime).unwrap();
        let skel_comp = vm.space.alloc(ids.skel_comp_cls, "SkelComp", None, Origin::Runtime).unwrap();
        let deleting = vm.space.alloc(ids.actor_cls, "Deleting", None, Origin::Runtime).unwrap();
        let destroyed = vm.space.alloc(ids.actor_cls, "Destroyed", None, Origin::Runtime).unwrap();
        vm.space.heap.destroy(destroyed).unwrap();

        write(&mut vm, child, "RelativeLocation", vec_v(ids.vec_ty, [10.0, 0.0, 0.0]));
        write(&mut vm, child, "RelativeRotation", rot_v(ids.rot_ty, Rotator::new(0, 0, 0)));

        write(&mut vm, grand, "RelativeLocation", vec_v(ids.vec_ty, [0.0, 5.0, 0.0]));
        write(&mut vm, grand, "RelativeRotation", rot_v(ids.rot_ty, Rotator::new(0, 0, 0)));

        write(&mut vm, ign_rot, "RelativeLocation", vec_v(ids.vec_ty, [0.0, 20.0, 0.0]));
        write(&mut vm, ign_rot, "Rotation", rot_v(ids.rot_ty, Rotator::new(0, 4096, 0)));
        write(&mut vm, ign_rot, "bIgnoreBaseRotation", Value::Bool(true));

        write(&mut vm, skel_child, "Location", vec_v(ids.vec_ty, [7.0, 8.0, 9.0]));
        write(&mut vm, skel_child, "BaseSkelComponent", Value::Object(Some(skel_comp)));

        write(&mut vm, deleting, "Location", vec_v(ids.vec_ty, [1.0, 2.0, 3.0]));
        write(&mut vm, deleting, "bDeleteMe", Value::Bool(true));

        // Include a back-edge cycle (`child.Attached` contains `base`) to verify cycle safety.
        write(
            &mut vm,
            child,
            "Attached",
            Value::array(vec![Value::Object(Some(grand)), Value::Object(Some(base))]),
        );
        write(
            &mut vm,
            base,
            "Attached",
            Value::array(vec![
                Value::Object(Some(child)),
                Value::Object(Some(ign_rot)),
                Value::Object(Some(skel_child)),
                Value::Object(Some(deleting)),
                Value::Object(Some(destroyed)),
                Value::Object(None),
            ]),
        );

        let op = setup_op(&mut vm, &ids, base);
        let mut rt = MatineeRuntime::default();
        rt.register_op(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
        rt.tick(&mut vm, 1.0).unwrap();

        // At t=1.0: Base is at (100, 0, 0) yaw +90 deg (+16384): X-axis maps to +Y, Y-axis maps to -X.
        let (base_loc, base_rot) = transform(&vm.space, base).unwrap();
        assert!((base_loc[0] - 100.0).abs() < 1e-3 && base_loc[1].abs() < 1e-3 && base_loc[2].abs() < 1e-3, "{base_loc:?}");
        assert_eq!(base_rot.yaw, 16384);

        // Child at relative (10, 0, 0) rotated +90 deg around Z -> (100, 10, 0), yaw 16384.
        let (child_loc, child_rot) = transform(&vm.space, child).unwrap();
        assert!(
            (child_loc[0] - 100.0).abs() < 1e-2 && (child_loc[1] - 10.0).abs() < 1e-2 && child_loc[2].abs() < 1e-2,
            "child_loc={child_loc:?}"
        );
        assert!((child_rot.yaw - 16384).abs() <= 2, "child_rot={child_rot:?}");

        // Grandchild at relative (0, 5, 0) on Child -> (-5, 0, 0) offset from (100, 10, 0) -> (95, 10, 0).
        let (grand_loc, grand_rot) = transform(&vm.space, grand).unwrap();
        assert!(
            (grand_loc[0] - 95.0).abs() < 1e-2 && (grand_loc[1] - 10.0).abs() < 1e-2 && grand_loc[2].abs() < 1e-2,
            "grand_loc={grand_loc:?}"
        );
        assert!((grand_rot.yaw - 16384).abs() <= 2, "grand_rot={grand_rot:?}");

        // IgnoreRot at relative (0, 20, 0) -> (80, 0, 0), keeping its own yaw 4096.
        let (ign_loc, ign_rot_after) = transform(&vm.space, ign_rot).unwrap();
        assert!(
            (ign_loc[0] - 80.0).abs() < 1e-2 && ign_loc[1].abs() < 1e-2 && ign_loc[2].abs() < 1e-2,
            "ign_loc={ign_loc:?}"
        );
        assert_eq!(ign_rot_after.yaw, 4096);

        // SkelChild and Deleting skipped untouched.
        assert_eq!(transform(&vm.space, skel_child).unwrap().0, [7.0, 8.0, 9.0]);
        assert_eq!(transform(&vm.space, deleting).unwrap().0, [1.0, 2.0, 3.0]);
    }

    // 2. ParityMode::Reference strictly refuses MatineeRuntime::activate/tick and check_no_attached_actors write-free.
    {
        let (mut vm, ids) = build_vm(ParityMode::Reference);
        let base = vm.space.alloc(ids.actor_cls, "BaseRef", None, Origin::Runtime).unwrap();
        let child = vm.space.alloc(ids.actor_cls, "ChildRef", None, Origin::Runtime).unwrap();
        write(&mut vm, base, "Attached", Value::array(vec![Value::Object(Some(child))]));
        let op = setup_op(&mut vm, &ids, base);
        let writes_before = vm.space.heap.committed_writes();

        let mut rt = MatineeRuntime::default();
        rt.register_op(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
        let err = rt.activate(&mut vm, op, Input::Play).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref ny) if matches!(ny.missing, Missing::NotPorted)));
        assert_eq!(vm.space.heap.committed_writes(), writes_before);

        let err2 = rt.tick(&mut vm, 0.5).unwrap_err();
        assert!(matches!(err2, VmError::NotYet(ref ny) if matches!(ny.missing, Missing::NotPorted)));
        assert_eq!(vm.space.heap.committed_writes(), writes_before);

        // Direct attached-update planner in Reference refuses strictly with NotRead on Actor.Attached.
        let ref_plan_err = super::super::plan_attached_updates(&vm, base, [0.0; 3], Rotator::default())
            .err()
            .expect("Reference plan_attached_updates must refuse");
        let VmError::NotYet(ny) = ref_plan_err else {
            panic!("expected NotYet::not_read in Reference, got {ref_plan_err:?}");
        };
        assert!(matches!(ny.missing, Missing::NotRead), "{ny}");
        assert!(ny.what.contains("Actor.Attached"), "{ny}");
        assert_eq!(vm.space.heap.committed_writes(), writes_before);
    }
}
