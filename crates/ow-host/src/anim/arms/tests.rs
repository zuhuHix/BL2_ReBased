//! Owner: lane H6-SKIN. The installed-game check of the arms: Maya's `Hands_Siren` posed by the hands AnimTree's
//! idle, skinned on the GPU and on the CPU (stage 1's reference), compared vertex by vertex. Needs the install, UModel
//! exports under `local/` and a GPU adapter, so it is `#[ignore]`d:
//! `OW_H6_SKIN_COOKED=<CookedPCConsole> OW_H6_SKIN_EXPORTS=<export folder>[;<more>] OW_H6_SKIN_OUT=<file under local/>
//! cargo test -p ow-host --lib anim::arms::tests::installed_gpu_matches_cpu -- --ignored`.

use std::fmt::Write as _;
use std::path::PathBuf;

use ow_core::ParityMode;
use ow_core::fmt::fmt_g;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;

use super::*;
use crate::anim::gpu::tests::{GPU_TOLERANCE, headless};
use crate::anim::skin::skin;
use crate::frame::Affine;

fn worst(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    a.iter()
        .zip(b)
        .flat_map(|(p, q)| (0..3).map(move |k| (p[k] - q[k]).abs()))
        .fold(0.0, f32::max)
}

#[test]
#[ignore = "needs the installed game, UModel exports under local/ and a GPU adapter"]
fn installed_gpu_matches_cpu() {
    let cooked =
        PathBuf::from(std::env::var_os("OW_H6_SKIN_COOKED").expect("set OW_H6_SKIN_COOKED"));
    let roots: Vec<PathBuf> = std::env::var("OW_H6_SKIN_EXPORTS")
        .expect("set OW_H6_SKIN_EXPORTS")
        .split(';')
        .map(PathBuf::from)
        .collect();
    let out = std::env::var_os("OW_H6_SKIN_OUT").expect("set OW_H6_SKIN_OUT");
    let mut defs =
        DefStore::open(cooked, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut space = ObjectSpace::new();
    let mut arms = load(&mut defs, &mut space, &roots).unwrap();
    let (device, queue, errors) = headless().expect("no adapter");
    let gpu = SkinnedMesh::new(
        &device,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &arms.mesh,
        &arms.normals,
    )
    .unwrap();
    let mut text = String::new();
    let _ = writeln!(
        text,
        "Hands_Siren: {} bones, {} vertices, {} triangles; GPU tolerance {} uu",
        arms.mesh.bones.len(),
        arms.mesh.vertices.len(),
        arms.mesh.triangle_count(),
        fmt_g(f64::from(GPU_TOLERANCE), 3)
    );
    // Poses along the idle, model space and placed at an eye in Sanctuary-sized coordinates.
    let view = ViewPose {
        eye: [1200.0, -3400.0, 250.0],
        rotation: Rotator::new(-1200, 21000, 0),
        fly: false,
    };
    let mut model_worst: f32 = 0.0;
    let mut world_worst: f32 = 0.0;
    for step in 0..6 {
        let pose = arms.advance(if step == 0 { 0.0 } else { 0.5 }).unwrap();
        let matrices = crate::anim::skin::skin_matrices(&arms.skeleton, &pose);
        let cpu = skin(&arms.mesh, &matrices).unwrap();
        let palette: Vec<Mat4> = matrices.iter().map(Affine::to_engine).collect();
        let got = gpu
            .read_back(&device, &queue, &palette, &Mat4::IDENTITY)
            .unwrap();
        let m = worst(&got, &cpu);
        model_worst = model_worst.max(m);
        // Placed as the window places them: the model-space result, then the placement.
        let placement = arms.placement(&pose, &view).unwrap();
        // Positions of a few thousand uu: f64 to f32 rounds.
        let cpu_world: Vec<[f32; 3]> = cpu
            .iter()
            .map(|p| placement.point(p.map(f64::from)).map(|c| c as f32))
            .collect();
        let mut model_palette = Vec::new();
        arms.palette_into(&pose, &mut model_palette);
        let got_world = gpu
            .read_back(&device, &queue, &model_palette, &placement.to_engine())
            .unwrap();
        let w = worst(&got_world, &cpu_world);
        world_worst = world_worst.max(w);
        // Where the hands sit in the view's frame (x forward, y right, z up): through the inverse of the posed
        // Camera bone, which the placement puts at the eye with its axes on the view's.
        let to_view = crate::anim::math::rigid_inverse(&pose.model[arms.camera_bone]);
        let hand = |name: &str| {
            arms.mesh
                .bone_index(name)
                .map(|i| pose.model[i].translation)
        };
        let rel = |p: [f64; 3]| to_view.point(p);
        let _ = writeln!(
            text,
            "t {} s: model worst {} uu, world worst {} uu; in the view's frame R_Hand {:?}, L_Hand {:?}",
            fmt_g(f64::from(u8::try_from(step).unwrap()) * 0.5, 3),
            fmt_g(f64::from(m), 3),
            fmt_g(f64::from(w), 3),
            hand("R_Hand").map(|p| rel(p).map(|c| fmt_g(c, 4))),
            hand("L_Hand").map(|p| rel(p).map(|c| fmt_g(c, 4)))
        );
    }
    let _ = writeln!(
        text,
        "model-space worst {} uu, world worst {} uu",
        fmt_g(f64::from(model_worst), 3),
        fmt_g(f64::from(world_worst), 3)
    );
    std::fs::write(out, &text).unwrap();
    assert!(model_worst <= GPU_TOLERANCE, "{text}");
    // Placed thousands of uu from the origin, f32 has a coarser step: 1e-3 uu there.
    assert!(world_worst <= 1e-3, "{text}");
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn whole_steps_carry_the_remainder_and_cap_a_stall() {
    let step = 1.0 / 60.0;
    let mut carry = 0.0;
    // Less than a step: nothing yet, all carried.
    assert_eq!(whole_steps(&mut carry, 0.01, step), 0);
    // 0.01 + 0.01 = 0.02: one step, 0.00333 carried.
    assert_eq!(whole_steps(&mut carry, 0.01, step), 1);
    assert!((carry - (0.02 - step)).abs() < 1e-12);
    // The same total in other frame times gives the same number of steps.
    let (mut a, mut b) = (0.0, 0.0);
    let mut sa = 0;
    for dt in [0.007, 0.033, 0.004, 0.25, 0.016] {
        sa += whole_steps(&mut a, dt, step);
    }
    let sb = whole_steps(&mut b, 0.007 + 0.033 + 0.004 + 0.25 + 0.016, step);
    assert_eq!(sa, sb);
    // A stall past the cap advances MAX_POSE_STEPS and drops the rest.
    let mut c = 0.0;
    assert_eq!(whole_steps(&mut c, 60.0, step), MAX_POSE_STEPS);
    assert!(c < step);
    // A huge jump still leaves the carry in 0..step.
    let mut e = 0.0;
    assert_eq!(whole_steps(&mut e, 1.0e12, step), MAX_POSE_STEPS);
    assert!((0.0..step).contains(&e), "{e}");
    // Bad input changes nothing.
    let mut d = 0.005;
    assert_eq!(whole_steps(&mut d, f64::NAN, step), 0);
    assert_eq!(whole_steps(&mut d, -1.0, step), 0);
    assert_eq!(d, 0.005);
}

#[test]
fn the_arms_projection_has_its_own_near_plane() {
    // A point 2 uu in front of the eye: inside the arms' clip volume (near 1 uu), outside the scene's (near 10 uu).
    let view = ViewPose {
        eye: [0.0; 3],
        rotation: Rotator::default(),
        fly: false,
    };
    let arms = ArmsLayer::view_projection(&view, (1280, 720)).unwrap();
    let scene = crate::play::view_projection(&view, 1280, 720).unwrap();
    let depth = |m: &Mat4| {
        let c = m.apply([2.0, 0.0, 0.0, 1.0]);
        c[2] / c[3]
    };
    // Reverse-Z: depth 1 at the near plane, falling toward 0; past the near plane it exceeds 1 (clipped).
    assert!(
        depth(&arms) > 0.0 && depth(&arms) <= 1.0,
        "{}",
        depth(&arms)
    );
    assert!(depth(&scene) > 1.0, "{}", depth(&scene));
    assert!(ArmsLayer::view_projection(&view, (0, 720)).is_none());
}

fn synthetic_arms_mesh() -> SkeletalMesh {
    use ow_assets::skeletal::{Bone, BoneTransform};
    let id = [0.0, 0.0, 0.0, 1.0];
    let bones = vec![
        Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
        Bone::new("R_Hand", Some(0), BoneTransform::new(id, [10.0, 0.0, 0.0])),
    ];
    SkeletalMesh::new(bones, Vec::new(), Vec::new(), Vec::new(), Vec::new())
}

fn hold_clip(name: &str, frames: usize, hand_x: f32) -> crate::anim::tree::ClipInfo {
    use ow_assets::animation::BoundClip;
    use ow_assets::skeletal::BoneTransform;
    let id = [0.0, 0.0, 0.0, 1.0];
    let cam = vec![BoneTransform::new(id, [0.0; 3]); frames];
    let hand = vec![BoneTransform::new(id, [hand_x, 0.0, 0.0]); frames];
    crate::anim::tree::ClipInfo::new(
        BoundClip::new(name, 10.0, frames, vec![Some(cam), Some(hand)]),
        1.0,
        Vec::new(),
    )
}

fn synthetic_hands_tree(with_slot: bool, with_weapon_action: bool) -> TreeDef {
    use crate::anim::tree::{Child, Kind, Node, SequenceParams};
    use ow_core::OrderedMap;
    let seq_idle = Node::new(
        "TestHands.Idle",
        "Engine.AnimNodeSequence",
        Kind::Sequence(SequenceParams::new(Some("Idle".into()), 1.0, true, true)),
        Vec::new(),
    );
    let mut nodes: OrderedMap<i32, Node> = OrderedMap::new();
    let mut next_child = 4;
    nodes.insert(4, seq_idle);
    if with_slot {
        nodes.insert(
            3,
            Node::new(
                "TestHands.MainSlot",
                "WillowGame.WillowAnimNodeSlot",
                Kind::Slot,
                vec![Child::new("Source", Some(next_child)), Child::new("Channel 0", None)],
            ),
        );
        next_child = 3;
    }
    if with_weapon_action {
        nodes.insert(
            2,
            Node::new(
                "TestHands.Move",
                "GearboxFramework.AnimNodeSpecialMoveBlend",
                Kind::SpecialMove,
                vec![Child::new("Normal", Some(next_child)), Child::new("Child1", None)],
            )
            .with_name("WeaponAction"),
        );
        next_child = 2;
    }
    nodes.insert(
        1,
        Node::new(
            "TestHands.Root",
            "Engine.AnimTree",
            Kind::Root,
            vec![Child::new("Child", Some(next_child))],
        ),
    );
    TreeDef::new("TestHands.Tree", 1, nodes)
}

fn synthetic_arms(
    with_slot: bool,
    with_weapon_action: bool,
    clips: Vec<crate::anim::tree::ClipInfo>,
) -> Arms {
    let mesh = synthetic_arms_mesh();
    let skeleton = Skeleton::new(&mesh).unwrap();
    let tree = synthetic_hands_tree(with_slot, with_weapon_action);
    let mut lib = ClipLibrary::new();
    lib.add_set("SyntheticHands", clips);
    Arms::from_parts(mesh, skeleton, tree, lib, Vec::new(), 0).unwrap()
}

#[test]
fn fire_reload_and_phaselock_cast_drive_poses_and_return_to_idle() {
    let mut arms = synthetic_arms(
        true,
        true,
        vec![
            hold_clip("Idle", 4, 10.0),
            hold_clip("Fire", 4, 25.0),
            hold_clip("Reload_Jakobs", 6, 40.0),
            hold_clip("Phase_Lock_Lift", 5, 60.0),
            hold_clip("Phase_Lock_Fail", 5, 52.0),
        ],
    );
    assert_eq!(arms.action(), ArmsAction::Idle);
    let idle = arms.advance_steps(1, 0.05).unwrap();
    assert!((idle.model[1].translation[0] - 10.0).abs() < 1e-9);

    // Fire plays on MainSlot (blend_in 0.02, blend_out 0.08, length 0.4 s) and returns to Idle after completion.
    let active = arms.trigger_action(ArmsAction::Fire).unwrap();
    assert_eq!(active.action, ArmsAction::Fire);
    assert_eq!(active.slot.as_deref(), Some("MainSlot"));
    assert_eq!(active.clip.as_deref(), Some("Fire"));
    let mid_fire = arms.advance_steps(3, 0.05).unwrap();
    assert_eq!(arms.action(), ArmsAction::Fire);
    assert!(
        (mid_fire.model[1].translation[0] - 25.0).abs() < 1e-5,
        "at t=0.15 s fire is fully weighted: {}",
        mid_fire.model[1].translation[0]
    );
    let after_fire = arms.advance_steps(6, 0.05).unwrap();
    assert_eq!(arms.action(), ArmsAction::Idle);
    assert_eq!(arms.active_action().slot, None);
    assert_eq!(arms.active_action().clip, None);
    assert!((after_fire.model[1].translation[0] - 10.0).abs() < 1e-9);

    // Reload plays Reload_Jakobs on MainSlot (0.6 s) and returns to Idle on completion.
    let active = arms.trigger_action(ArmsAction::Reload).unwrap();
    assert_eq!(active.action, ArmsAction::Reload);
    assert_eq!(active.clip.as_deref(), Some("Reload_Jakobs"));
    let mid_reload = arms.advance_steps(6, 0.05).unwrap();
    assert_eq!(arms.action(), ArmsAction::Reload);
    assert!((mid_reload.model[1].translation[0] - 40.0).abs() < 1e-5);
    let after_reload = arms.advance_steps(7, 0.05).unwrap();
    assert_eq!(arms.action(), ArmsAction::Idle);
    assert!((after_reload.model[1].translation[0] - 10.0).abs() < 1e-9);

    // Triggering PhaselockCast during Reload cancels Reload on MainSlot and plays Phase_Lock_Lift on WeaponAction.
    arms.trigger_action(ArmsAction::Reload).unwrap();
    let _ = arms.advance_steps(2, 0.05).unwrap();
    let cast = arms.trigger_action(ArmsAction::PhaselockCast).unwrap();
    assert_eq!(cast.action, ArmsAction::PhaselockCast);
    assert_eq!(cast.slot.as_deref(), Some("WeaponAction"));
    assert_eq!(cast.clip.as_deref(), Some("Phase_Lock_Lift"));
    let mid_cast = arms.advance_steps(4, 0.05).unwrap();
    assert_eq!(arms.action(), ArmsAction::PhaselockCast);
    assert!((mid_cast.model[1].translation[0] - 60.0).abs() < 1e-5);
    let after_cast = arms.advance_steps(7, 0.05).unwrap();
    assert_eq!(arms.action(), ArmsAction::Idle);
    assert!((after_cast.model[1].translation[0] - 10.0).abs() < 1e-9);

    // PhaselockMiss plays Phase_Lock_Fail on WeaponAction (blends 0.1/0.1 s, OnAnimEnd) and returns to Idle.
    let miss_binding = arms.action_map().binding(ArmsAction::PhaselockMiss).unwrap();
    assert_eq!(miss_binding.target, SlotTarget::Named("WeaponAction".into()));
    assert_eq!(miss_binding.clips, vec!["Phase_Lock_Fail"]);
    assert!((miss_binding.blend_in - 0.1).abs() < 1e-6);
    assert!((miss_binding.blend_out - 0.1).abs() < 1e-6);
    let miss = arms.trigger_action(ArmsAction::PhaselockMiss).unwrap();
    assert_eq!(miss.action, ArmsAction::PhaselockMiss);
    assert_eq!(miss.slot.as_deref(), Some("WeaponAction"));
    assert_eq!(miss.clip.as_deref(), Some("Phase_Lock_Fail"));
    let mid_miss = arms.advance_steps(4, 0.05).unwrap();
    assert_eq!(arms.action(), ArmsAction::PhaselockMiss);
    assert!((mid_miss.model[1].translation[0] - 52.0).abs() < 1e-5);
    let after_miss = arms.advance_steps(7, 0.05).unwrap();
    assert_eq!(arms.action(), ArmsAction::Idle);
    assert!((after_miss.model[1].translation[0] - 10.0).abs() < 1e-9);

    // Explicit Idle trigger cancels an active action immediately.
    arms.trigger_action(ArmsAction::Fire).unwrap();
    let _ = arms.advance_steps(2, 0.05).unwrap();
    assert_eq!(arms.action(), ArmsAction::Fire);
    let idle_now = arms.trigger_action(ArmsAction::Idle).unwrap();
    assert_eq!(idle_now.action, ArmsAction::Idle);
    let pose = arms.advance_steps(0, 0.0).unwrap();
    assert!((pose.model[1].translation[0] - 10.0).abs() < 1e-9);
}

#[test]
fn missing_clip_and_missing_slot_refuse_with_not_yet_and_leave_state_unchanged() {
    use ow_core::Missing;

    // Missing clips: only Idle is loaded.
    let mut arms = synthetic_arms(true, true, vec![hold_clip("Idle", 4, 10.0)]);
    for action in [
        ArmsAction::Fire,
        ArmsAction::Reload,
        ArmsAction::PhaselockCast,
        ArmsAction::PhaselockMiss,
    ] {
        let err = arms.trigger_action(action).unwrap_err();
        assert!(matches!(err, ArmsActionError::MissingClip { action: a, .. } if a == action));
        let ny = err.not_yet().expect("missing clip must carry typed NotYet");
        assert_eq!(ny.missing, Missing::NotRead);
        assert!(ny.what.contains("UNVERIFIED"), "{ny}");
        assert_eq!(arms.action(), ArmsAction::Idle);
    }

    // Write-free preflight: failing Fire trigger while Reload is active leaves Reload running undisturbed.
    let mut arms_partial = synthetic_arms(
        true,
        true,
        vec![hold_clip("Idle", 4, 10.0), hold_clip("Reload_Jakobs", 6, 40.0)],
    );
    arms_partial.trigger_action(ArmsAction::Reload).unwrap();
    let _ = arms_partial.advance_steps(5, 0.05).unwrap();
    let err = arms_partial.trigger_action(ArmsAction::Fire).unwrap_err();
    assert!(matches!(err, ArmsActionError::MissingClip { action: ArmsAction::Fire, .. }));
    assert_eq!(arms_partial.action(), ArmsAction::Reload);
    assert_eq!(arms_partial.active_action().clip.as_deref(), Some("Reload_Jakobs"));
    let still_reload = arms_partial.advance_steps(1, 0.05).unwrap();
    assert!((still_reload.model[1].translation[0] - 40.0).abs() < 1e-5);

    // Missing slots: tree without WeaponAction refuses PhaselockCast/PhaselockMiss; slotless tree refuses Fire/Reload.
    let mut no_special = synthetic_arms(
        true,
        false,
        vec![
            hold_clip("Idle", 4, 10.0),
            hold_clip("Phase_Lock_Lift", 5, 60.0),
            hold_clip("Phase_Lock_Fail", 5, 52.0),
        ],
    );
    let err = no_special.trigger_action(ArmsAction::PhaselockCast).unwrap_err();
    assert!(matches!(err, ArmsActionError::MissingSlot { action: ArmsAction::PhaselockCast, .. }));
    assert_eq!(err.not_yet().map(|n| n.missing), Some(Missing::NotRead));
    assert_eq!(no_special.action(), ArmsAction::Idle);
    let err_miss = no_special.trigger_action(ArmsAction::PhaselockMiss).unwrap_err();
    assert!(matches!(err_miss, ArmsActionError::MissingSlot { action: ArmsAction::PhaselockMiss, .. }));
    assert_eq!(err_miss.not_yet().map(|n| n.missing), Some(Missing::NotRead));
    assert_eq!(no_special.action(), ArmsAction::Idle);

    let mut no_slots = synthetic_arms(
        false,
        false,
        vec![hold_clip("Idle", 4, 10.0), hold_clip("Reload", 6, 40.0)],
    );
    let err = no_slots.trigger_action(ArmsAction::Reload).unwrap_err();
    assert!(matches!(err, ArmsActionError::MissingSlot { action: ArmsAction::Reload, .. }));
    assert!(err.not_yet().is_some());

    // Bad binding values refused before touching state.
    let mut bad_map = ArmsActionMap::default();
    bad_map.fire.rate = f32::NAN;
    arms.set_action_map(bad_map);
    assert!(matches!(
        arms.trigger_action(ArmsAction::Fire),
        Err(ArmsActionError::BadBinding { action: ArmsAction::Fire, .. })
    ));
    let mut bad_blend = ArmsActionMap::default();
    bad_blend.reload.blend_in = f32::INFINITY;
    arms.set_action_map(bad_blend);
    assert!(matches!(
        arms.trigger_action(ArmsAction::Reload),
        Err(ArmsActionError::BadBinding { action: ArmsAction::Reload, .. })
    ));
    assert!(arms.advance_steps(1, f64::NAN).is_err());
    assert!(arms.advance_steps(1, -0.1).is_err());
}

#[test]
fn arms_action_playback_is_deterministic_across_equal_runs() {
    let run = || {
        let mut layer = ArmsLayer::new(synthetic_arms(
            true,
            true,
            vec![
                hold_clip("Idle", 4, 10.0),
                hold_clip("Fire", 4, 25.0),
                hold_clip("Reload_Jakobs", 6, 40.0),
                hold_clip("Phase_Lock_Lift", 5, 60.0),
                hold_clip("Phase_Lock_Fail", 5, 52.0),
            ],
        ));
        let mut trace = Vec::new();
        let mut pal = Vec::new();
        for action in [
            ArmsAction::Fire,
            ArmsAction::Reload,
            ArmsAction::PhaselockCast,
            ArmsAction::PhaselockMiss,
        ] {
            let active = layer.trigger_action(action).unwrap();
            trace.push((active.action, active.slot, active.clip, 0u32, [0.0; 3], Vec::new()));
            for tick in 1..=14 {
                let pose = layer.arms_mut().advance_steps(1, 0.05).unwrap();
                layer.arms().palette_into(&pose, &mut pal);
                let active = layer.active_action();
                trace.push((
                    active.action,
                    active.slot,
                    active.clip,
                    tick,
                    pose.model[1].translation,
                    pal.clone(),
                ));
            }
        }
        trace
    };
    let a = run();
    let b = run();
    assert_eq!(a, b);
    assert_eq!(a.last().unwrap().0, ArmsAction::Idle);
}

#[test]
fn apply_additive_locals_uses_parent_frame_delta_for_child_and_shortest_arc() {
    use ow_core::num::{cos_f64, sin_f64};

    let mesh = synthetic_arms_mesh();
    let skeleton = Skeleton::new(&mesh).unwrap();
    // Base: root rotated 90 deg about Y, child rotated 90 deg about X.
    let q_root_base = [0.0, sin_f64(std::f64::consts::FRAC_PI_4), 0.0, cos_f64(std::f64::consts::FRAC_PI_4)];
    let q_child_base = [sin_f64(std::f64::consts::FRAC_PI_4), 0.0, 0.0, cos_f64(std::f64::consts::FRAC_PI_4)];
    // Additive delta: +30 deg about Z, encoded with NEGATIVE w on child to verify shortest-arc hemisphere flip!
    let half = std::f64::consts::FRAC_PI_6 * 0.5;
    let q_delta_pos = [0.0, 0.0, sin_f64(half), cos_f64(half)];
    let q_delta_neg = [-q_delta_pos[0], -q_delta_pos[1], -q_delta_pos[2], -q_delta_pos[3]];

    let base = vec![
        Local {
            rotation: q_root_base,
            translation: [1.0, 2.0, 3.0],
        },
        Local {
            rotation: q_child_base,
            translation: [10.0, 0.0, 0.0],
        },
    ];
    let delta = vec![
        Local {
            rotation: q_delta_pos,
            translation: [0.0, 4.0, 0.0],
        },
        Local {
            rotation: q_delta_neg,
            translation: [-6.0, 0.0, 2.0],
        },
    ];

    // Half weight (0.5): child must compose `dw * b` (parent frame), root `b * dw`, with shortest-arc nlerp.
    let out = apply_additive_locals(&skeleton, &base, &delta, 0.5);
    let dw_expected = nlerp([0.0, 0.0, 0.0, 1.0], q_delta_pos, 0.5).unwrap();
    let root_expected = quat_norm(quat_mul(q_root_base, dw_expected)).unwrap();
    let child_expected = quat_norm(quat_mul(dw_expected, q_child_base)).unwrap();
    let child_wrong = quat_norm(quat_mul(q_child_base, dw_expected)).unwrap();

    let quat_dist = |a: [f64; 4], b: [f64; 4]| {
        let d1 = (0..4).map(|k| (a[k] - b[k]).abs()).fold(0.0f64, f64::max);
        let d2 = (0..4).map(|k| (a[k] + b[k]).abs()).fold(0.0f64, f64::max);
        d1.min(d2)
    };
    assert!(
        quat_dist(out[0].rotation, root_expected) < 1e-12,
        "root rotation mismatch: got {:?}, expected {:?}",
        out[0].rotation,
        root_expected
    );
    assert!(
        quat_dist(out[1].rotation, child_expected) < 1e-12,
        "child rotation must compose dw * b (not b * dw): got {:?}, expected {:?}, wrong {:?}",
        out[1].rotation,
        child_expected,
        child_wrong
    );
    assert!(
        quat_dist(child_expected, child_wrong) > 0.1,
        "test axes must distinguish dw * b from b * dw"
    );
    assert!((out[0].translation[1] - 4.0).abs() < 1e-12);
    assert!((out[1].translation[0] - 7.0).abs() < 1e-12);
    assert!((out[1].translation[2] - 1.0).abs() < 1e-12);
}

#[test]
fn rapid_fire_retrigger_on_native_additive_clip_avoids_zero_step_idle_pop() {
    use ow_assets::animation::BoundClip;
    use ow_assets::skeletal::BoneTransform;

    let mesh = synthetic_arms_mesh();
    let skeleton = Skeleton::new(&mesh).unwrap();
    let id = [0.0, 0.0, 0.0, 1.0];
    let idle_clip = BoundClip::new(
        "Idle",
        30.0,
        4,
        vec![
            Some(vec![BoneTransform::new(id, [0.0; 3]); 4]),
            Some(vec![BoneTransform::new(id, [20.0, 0.0, 0.0]); 4]),
        ],
    );
    // Additive fire clip: frame 0 is identity (like BL2 Pistol ADD_Fire_Recoil), frames 1..5 kick -8 uu on X.
    let fire_clip = BoundClip::new(
        "ADD_Fire_Recoil",
        30.0,
        6,
        vec![
            Some(vec![BoneTransform::new(id, [0.0; 3]); 6]),
            Some(vec![
                BoneTransform::new(id, [0.0, 0.0, 0.0]),
                BoneTransform::new(id, [-8.0, 0.0, 0.0]),
                BoneTransform::new(id, [-6.0, 0.0, 0.0]),
                BoneTransform::new(id, [-4.0, 0.0, 0.0]),
                BoneTransform::new(id, [-2.0, 0.0, 0.0]),
                BoneTransform::new(id, [0.0, 0.0, 0.0]),
            ]),
        ],
    );
    let mut native = NativeHandsClips::default();
    native.by_family.insert(
        WeaponFamily::Pistol,
        NativeWeaponClips {
            idle: Some(idle_clip),
            fire: Some(NativeFireClip::Additive(fire_clip)),
            reload: None,
            equip: None,
        },
    );
    let mut arms = Arms::from_native_clips(
        mesh,
        skeleton,
        TreeDef::empty("SynthTree"),
        ClipLibrary::new(),
        Vec::new(),
        0,
        native,
    )
    .unwrap();

    // First shot kicks R_Hand from x=20 back toward x=12 at t=0.05s.
    arms.trigger_action(ArmsAction::Fire).unwrap();
    let mid = arms.advance_steps(3, 1.0 / 60.0).unwrap();
    assert!(mid.model[1].translation[0] < 14.0, "got {}", mid.model[1].translation[0]);

    // Rapid re-trigger on a 0-step render frame must NOT pop back to idle x=20.
    arms.trigger_action(ArmsAction::Fire).unwrap();
    let retriggered = arms.advance_steps(0, 1.0 / 60.0).unwrap();
    assert!(
        (retriggered.model[1].translation[0] - mid.model[1].translation[0]).abs() < 1e-6,
        "rapid re-trigger at dt=0 must hold prior pose (got {}, expected {})",
        retriggered.model[1].translation[0],
        mid.model[1].translation[0]
    );

    // Advancing past the clip duration cleanly returns to Idle (x=20).
    let after = arms.advance_steps(20, 1.0 / 60.0).unwrap();
    assert_eq!(arms.action(), ArmsAction::Idle);
    assert!((after.model[1].translation[0] - 20.0).abs() < 1e-6);
}

#[test]
fn wave32_blend_helpers_and_oneshot_envelope_guard_non_finite_inputs() {
    let a = Local {
        rotation: [0.0, 0.0, 0.0, 1.0],
        translation: [1.0, 2.0, 3.0],
    };
    let b = Local {
        rotation: [0.0, 0.0, 0.0, 1.0],
        translation: [f64::NAN, f64::INFINITY, 6.0],
    };
    let blended_nan_w = blend_local(a, b, f64::NAN);
    assert!(blended_nan_w.translation.iter().all(|c| c.is_finite()));
    assert!(blended_nan_w.rotation.iter().all(|c| c.is_finite()));

    let blended_half = blend_local(a, b, 0.5);
    assert!(blended_half.translation.iter().all(|c| c.is_finite()));
    assert!((blended_half.translation[2] - 4.5).abs() < 1e-6);

    assert_eq!(oneshot_envelope(f64::NAN, 1.0, 0.1, 0.1), 0.0);
    assert_eq!(oneshot_envelope(0.5, f64::NAN, 0.1, 0.1), 0.0);
    assert_eq!(oneshot_envelope(0.5, 1.0, f64::NAN, f64::INFINITY), 1.0);
    assert_eq!(oneshot_envelope(0.05, 0.1, 0.2, 0.2), 1.0);
}

#[test]
fn wave32_missing_clip_fallback_degrades_gracefully_across_all_seven_action_sites() {
    use ow_assets::animation::BoundClip;
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};

    let bones = vec![
        Bone::new("Camera", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])),
        Bone::new("R_Hand", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [20.0, 5.0, -5.0])),
    ];
    let mesh = SkeletalMesh::new(
        bones,
        vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat".into()],
    );
    let skeleton = Skeleton::new(&mesh).unwrap();
    let id = [0.0, 0.0, 0.0, 1.0];
    let idle_clip = BoundClip::new(
        "Idle",
        30.0,
        4,
        vec![
            Some(vec![BoneTransform::new(id, [0.0, 0.0, 0.0]); 4]),
            Some(vec![BoneTransform::new(id, [20.0, 5.0, -5.0]); 4]),
        ],
    );
    let mut native = NativeHandsClips::default();
    native.by_family.insert(
        WeaponFamily::Pistol,
        NativeWeaponClips {
            idle: Some(idle_clip.clone()),
            fire: None,
            reload: None,
            equip: None,
        },
    );
    native.unarmed_idle = Some(idle_clip);
    let arms = Arms::from_native_clips(
        mesh,
        skeleton,
        TreeDef::empty("SynthTree"),
        ClipLibrary::new(),
        vec![[0.0, 0.0, 1.0]; 3],
        0,
        native,
    )
    .unwrap();
    let mut layer = ArmsLayer::new(arms);

    // Non-finite feel_offset must sanitize cleanly.
    layer.set_feel_offset(([f32::NAN, f32::INFINITY, 1.0], [f32::NAN, 0.0, f32::NEG_INFINITY]));
    let (pos, rot) = layer.combined_camera_offset();
    assert!(pos.iter().all(|c| c.is_finite()) && rot.iter().all(|c| c.is_finite()));

    // All 6 armed missing-clip actions + unarmed Equip must still return Err(MissingClip) on strict
    // trigger_action, while trigger_action_or_fallback degrades cleanly with an explicit diagnostic.
    for action in [
        ArmsAction::Fire,
        ArmsAction::Reload,
        ArmsAction::Equip,
        ArmsAction::Melee,
        ArmsAction::PhaselockCast,
        ArmsAction::PhaselockMiss,
    ] {
        assert!(
            matches!(layer.trigger_action(action), Err(ArmsActionError::MissingClip { .. })),
            "strict trigger_action must preserve MissingClip error for {action:?}"
        );
        let outcome = layer.trigger_action_or_fallback(action);
        assert!(outcome.degraded_to_fallback, "expected fallback for {action:?}");
        assert!(outcome.diagnostic.is_some(), "expected explicit diagnostic for {action:?}");
        assert_eq!(outcome.active.action, action);
        // Advancing pose stays finite and eventually returns cleanly to Idle.
        let pose = layer.arms_mut().advance_dt(0.05).expect("advance during fallback");
        assert!(pose.model.iter().all(Affine::is_finite));
        for _ in 0..30 {
            let _ = layer.arms_mut().advance_dt(0.05).expect("advance to settle");
        }
        assert_eq!(layer.action(), ArmsAction::Idle);
    }

    // 7th site: unarmed Equip with no unarmed_intro clip.
    layer.set_unarmed(true);
    assert!(matches!(
        layer.trigger_action(ArmsAction::Equip),
        Err(ArmsActionError::MissingClip { .. })
    ));
    let unarmed_outcome = layer.trigger_action_or_fallback(ArmsAction::Equip);
    assert!(unarmed_outcome.degraded_to_fallback);
    assert!(unarmed_outcome.diagnostic.is_some());
    assert_eq!(unarmed_outcome.active.action, ArmsAction::Equip);
}
