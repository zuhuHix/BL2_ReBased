//! Wave 4B synthetic and `#[ignore]`d real-install E2E verification suite:
//! - `SkelControlLookAt` aim accuracy across 30 deg left, 30 deg right, 20 deg above, 20 deg
//!   below for BOTH Claptrap (`Bone_Body` + `Bone_Lens`) AND humanoid (`Neck` + `Head` /
//!   `Bip01_Head` + `lEye`/`rEye`) skeletons, including parent-first ordering and `UpAxis` roll
//!   stabilization;
//! - Smooth behind-the-back decay across the 180-degree rear seam with zero instantaneous flips
//!   or NaN quaternions (both stateless `apply_skel_control_look_at` and stateful `StoryActorLayer`);
//! - Claptrap `Bone_FingerR_A` held shovel (`Prop_Tools.Meshes.Shovel`) socket matrix finiteness,
//!   non-degeneracy, and `IntroDig` (`0..22.75 s`) lifecycle;
//! - Smooth clip-to-clip crossfade (`IntroDig -> IntroSpeech -> Move -> Wave -> Idle -> EyeRip`
//!   plus combat role switches) with clean non-duplicated `AnimNotify_AkEvent` dispatch.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). All non-ignored tests use 100% synthetic
//! fixtures (`AGENTS.md` rule 9) and comply with `crate_edges_test.py` (N2/N3/N6/N7).

use std::path::PathBuf;

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::{
    StoryActorArchetype, StoryAnimNotifyAkEvent, StoryAnimRole, StoryHeldPropKind,
    load_story_cast_for_map,
};
use ow_core::fmt::fmt_f;
use ow_core::install;
use ow_core::num::{acos_f64, cos_f64, sin_f64, sqrt_f64};
use ow_core::DetMap;
use ow_host::anim::math::{mul as quat_mul, normalize as quat_normalize};
use ow_host::anim::pose::{Local, Skeleton, Wrap};
use ow_host::anim::tree::data::{LookAtAxis, SkelControlLookAtSpec};
use ow_host::anim::tree::eval::{
    apply_skel_control_look_at, extract_look_at_controls_from_package,
};
use ow_host::frame::{Affine, Mat4};
use ow_host::story_actors::{
    CLAPTRAP_SHOVEL_DETACH_SEC, CROSSFADE_DURATION_SEC, StoryActorDrawInstance, StoryActorLayer,
    StoryCombatAnimRole, compose_held_prop_local_affine, compute_held_prop_world_matrix,
    default_look_at_controls_for_skeleton, held_prop_local_in_bone_affine,
    infer_story_actor_held_prop, story_actor_world_matrix,
    story_actor_world_matrix_with_pitch_roll, world_point_to_actor_model_uu_with_pitch_roll,
};
use ow_package::package::Package;

fn fmt2(v: f64) -> String {
    fmt_f(v, 2)
}

fn vec3_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vec3_norm(v: [f64; 3]) -> [f64; 3] {
    let l = sqrt_f64(vec3_dot(v, v));
    assert!(l.is_finite() && l > 1e-8, "degenerate vector {v:?}");
    [v[0] / l, v[1] / l, v[2] / l]
}

fn angle_deg_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    let ua = vec3_norm(a);
    let ub = vec3_norm(b);
    acos_f64(vec3_dot(ua, ub).clamp(-1.0, 1.0)).to_degrees()
}

fn bone_axis_in_model(bm: &Affine, local_axis: [f64; 3]) -> [f64; 3] {
    vec3_norm([
        local_axis[0] * bm.rows[0][0]
            + local_axis[1] * bm.rows[1][0]
            + local_axis[2] * bm.rows[2][0],
        local_axis[0] * bm.rows[0][1]
            + local_axis[1] * bm.rows[1][1]
            + local_axis[2] * bm.rows[2][1],
        local_axis[0] * bm.rows[0][2]
            + local_axis[1] * bm.rows[1][2]
            + local_axis[2] * bm.rows[2][2],
    ])
}

fn bone_axis_in_world(world_mat: &Mat4, bm: &Affine, local_axis: [f64; 3]) -> [f64; 3] {
    let m_dir = bone_axis_in_model(bm, local_axis);
    let w = world_mat.apply([m_dir[0] as f32, m_dir[1] as f32, m_dir[2] as f32, 0.0]);
    vec3_norm([f64::from(w[0]), f64::from(w[1]), f64::from(w[2])])
}

fn bone_pos_in_world(world_mat: &Mat4, bm: &Affine) -> [f64; 3] {
    let w = world_mat.apply([
        bm.translation[0] as f32,
        bm.translation[1] as f32,
        bm.translation[2] as f32,
        1.0,
    ]);
    [f64::from(w[0]), f64::from(w[1]), f64::from(w[2])]
}

fn target_at_angles_in_world(
    actor_feet: [f32; 3],
    actor_yaw_rad: f32,
    eye_height_uu: f64,
    rel_yaw_deg: f64,
    rel_pitch_deg: f64,
    dist_uu: f64,
) -> [f32; 3] {
    let yaw = f64::from(actor_yaw_rad) + rel_yaw_deg.to_radians();
    let pitch = rel_pitch_deg.to_radians();
    let cp = cos_f64(pitch);
    let sp = sin_f64(pitch);
    let dx = dist_uu * cp * cos_f64(yaw);
    let dy = dist_uu * cp * sin_f64(yaw);
    let dz = dist_uu * sp;
    [
        (f64::from(actor_feet[0]) + dx) as f32,
        (f64::from(actor_feet[1]) + dy) as f32,
        (f64::from(actor_feet[2]) + eye_height_uu + dz) as f32,
    ]
}

fn quat_axis_angle_f32(axis: [f64; 3], angle_deg: f64) -> [f32; 4] {
    let u = vec3_norm(axis);
    let half = angle_deg.to_radians() * 0.5;
    let s = sin_f64(half);
    let c = cos_f64(half);
    [
        (u[0] * s) as f32,
        (u[1] * s) as f32,
        (u[2] * s) as f32,
        c as f32,
    ]
}

fn mesh_from_bones(bones: Vec<Bone>) -> (SkeletalMesh, Skeleton) {
    let vertices = vec![
        SkinVertex::new([-5.0, -5.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([5.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([0.0, 5.0, 80.0], [0.5, 1.0], 2, vec![Influence::new(0, 1.0)]),
    ];
    let mesh = SkeletalMesh::new(
        bones,
        vertices,
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat_Wave4B_Synth".to_string()],
    );
    let skel = Skeleton::new(&mesh).expect("synthetic skeleton builds");
    (mesh, skel)
}

/// Synthetic Claptrap rig matching the axis conventions observed on `Skel_ClapTrap`:
/// - `Bone_ROOT`: non-identity axis conversion (`X=(0,-1,0), Y=(0,0,-1), Z=(1,0,0)`);
/// - `Bone_Body`: child of `Bone_ROOT`, `+Z` forward, `-Y` up;
/// - `Bone_Lens`: child of `Bone_Body`, `+X` forward, `-Y` up (rotated -90 deg around local Y from Body);
/// - `Bone_FingerR_A`: child of `Bone_Body`, right hand socket anchor.
fn synthetic_claptrap_mesh() -> (SkeletalMesh, Skeleton) {
    let root_q = [0.5f32, -0.5, 0.5, -0.5];
    // Under Bone_ROOT=[0.5,-0.5,0.5,-0.5]: local -Y = model +Z, local +Z = model +X, local -X = model +Y.
    // Rotating Bone_Lens by +90 deg around local Y maps Lens local +X -> Body +Z (model +X),
    // Lens local +Y -> Body +Y (model -Z, so -Y = model +Z), Lens local +Z -> Body -X (model +Y).
    let lens_local_q = quat_axis_angle_f32([0.0, 1.0, 0.0], -90.0);
    let bones = vec![
        Bone::new("Bone_ROOT", None, BoneTransform::new(root_q, [0.0, 0.0, 0.0])),
        Bone::new(
            "Bone_WheelFulcrum",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
        ),
        Bone::new(
            "Bone_Body",
            Some(1),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, -59.0, 0.0]),
        ),
        Bone::new(
            "Bone_Lens",
            Some(2),
            BoneTransform::new(lens_local_q, [0.0, -30.0, 37.0]),
        ),
        Bone::new(
            "Bone_FingerR_A",
            Some(2),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [-40.0, -10.0, 20.0]),
        ),
    ];
    let (mesh, skel) = mesh_from_bones(bones);
    let bp = skel.bind_pose();
    // Sanity-check that our synthetic Claptrap rig reproduces the exact model-space bind axes!
    let body_fwd = bone_axis_in_model(&bp.model[2], [0.0, 0.0, 1.0]);
    let lens_fwd = bone_axis_in_model(&bp.model[3], [1.0, 0.0, 0.0]);
    let lens_up = bone_axis_in_model(&bp.model[3], [0.0, -1.0, 0.0]);
    assert!(vec3_dot(body_fwd, [1.0, 0.0, 0.0]) > 0.999, "body_fwd={body_fwd:?}");
    assert!(vec3_dot(lens_fwd, [1.0, 0.0, 0.0]) > 0.999, "lens_fwd={lens_fwd:?}");
    assert!(vec3_dot(lens_up, [0.0, 0.0, 1.0]) > 0.999, "lens_up={lens_up:?}");
    (mesh, skel)
}

/// Synthetic humanoid rig matching the real BL2 human `Neck` + `Head` axis convention
/// (`X = +Z up`, `Y = -X back`, `Z = -Y left` so `-Y` is forward and `+X` is up) plus
/// `lEye` / `rEye` (`+X` forward).
fn synthetic_human_bl2_rig() -> (SkeletalMesh, Skeleton) {
    // q_spine maps local +X -> model +Z, local +Y -> model -X, local +Z -> model -Y:
    // That is R_z(+90 deg) followed by R_y(-90 deg) -> check:
    //   X=(1,0,0) -> (0,0,1)
    //   Y=(0,1,0) -> (-1,0,0)
    //   Z=(0,0,1) -> (0,-1,0)
    // Apply R_y(-90 deg) first (X->+Z, Y->+Y, Z->-X), then R_z(+90 deg) (X->+Z, Y->-X, Z->-Y).
    let q_z90 = [0.0, 0.0, sin_f64(std::f64::consts::FRAC_PI_4), cos_f64(std::f64::consts::FRAC_PI_4)];
    let q_y_neg90 = [0.0, -sin_f64(std::f64::consts::FRAC_PI_4), 0.0, cos_f64(std::f64::consts::FRAC_PI_4)];
    let q_spine_64 = quat_normalize(quat_mul(q_z90, q_y_neg90)).expect("unit quat");
    let q_spine = [
        q_spine_64[0] as f32,
        q_spine_64[1] as f32,
        q_spine_64[2] as f32,
        q_spine_64[3] as f32,
    ];
    let q_inv_spine = [-q_spine[0], -q_spine[1], -q_spine[2], q_spine[3]];
    let bones = vec![
        Bone::new("Root", None, BoneTransform::IDENTITY),
        Bone::new("Neck", Some(0), BoneTransform::new(q_spine, [0.0, 0.0, 155.0])),
        Bone::new("Head", Some(1), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0])),
        Bone::new("lEye", Some(2), BoneTransform::new(q_inv_spine, [8.0, -10.0, 3.0])),
        Bone::new("rEye", Some(2), BoneTransform::new(q_inv_spine, [8.0, -10.0, -3.0])),
    ];
    let (mesh, skel) = mesh_from_bones(bones);
    let bp = skel.bind_pose();
    let head_fwd = bone_axis_in_model(&bp.model[2], [0.0, -1.0, 0.0]);
    let head_up = bone_axis_in_model(&bp.model[2], [1.0, 0.0, 0.0]);
    let eye_fwd = bone_axis_in_model(&bp.model[3], [1.0, 0.0, 0.0]);
    assert!(vec3_dot(head_fwd, [1.0, 0.0, 0.0]) > 0.999, "head_fwd={head_fwd:?}");
    assert!(vec3_dot(head_up, [0.0, 0.0, 1.0]) > 0.999, "head_up={head_up:?}");
    assert!(vec3_dot(eye_fwd, [1.0, 0.0, 0.0]) > 0.999, "eye_fwd={eye_fwd:?}");
    (mesh, skel)
}

/// Synthetic identity-bind `Bip01_Head` rig (`+X` forward, `+Z` up).
fn synthetic_bip01_head_rig() -> (SkeletalMesh, Skeleton) {
    let bones = vec![
        Bone::new("Root", None, BoneTransform::IDENTITY),
        Bone::new(
            "Bip01_Head",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 160.0]),
        ),
    ];
    mesh_from_bones(bones)
}

// =================================================================================================
// 1. Synthetic LookAt Aim Accuracy (Left / Right / Above / Below on Claptrap + Humanoid Rigs)
// =================================================================================================

#[test]
fn synthetic_lookat_tracks_left_right_above_below_for_claptrap_and_humanoid() {
    let test_angles: [(&str, f64, f64); 5] = [
        ("30 deg left", -30.0, 0.0),
        ("30 deg right", 30.0, 0.0),
        ("20 deg above", 0.0, 20.0),
        ("20 deg below", 0.0, -20.0),
        ("30 deg left + 20 deg above", -30.0, 20.0),
    ];

    // 1a. Verify full yaw + pitch + roll world-to-model roundtrip accuracy.
    let feet = [1200.0f32, -450.0, 320.0];
    let yaw = 1.23f32;
    let pitch_deg = 12.5f32;
    let roll_deg = -8.0f32;
    let scale = 1.15f32;
    let ground_off = -3.5f32;
    let wm = story_actor_world_matrix_with_pitch_roll(
        feet, yaw, pitch_deg, roll_deg, scale, ground_off,
    )
    .expect("valid world matrix");
    let model_pt = [180.0f32, -95.0, 140.0];
    let world_pt4 = wm.apply([model_pt[0], model_pt[1], model_pt[2], 1.0]);
    let roundtrip = world_point_to_actor_model_uu_with_pitch_roll(
        feet,
        yaw,
        pitch_deg,
        roll_deg,
        scale,
        ground_off,
        [world_pt4[0], world_pt4[1], world_pt4[2]],
    )
    .expect("roundtrip finite");
    for k in 0..3 {
        assert!(
            (roundtrip[k] - model_pt[k]).abs() < 1e-3,
            "world->model roundtrip mismatch on axis {k}: expected {:?}, got {:?}",
            model_pt[k],
            roundtrip[k]
        );
    }

    // 1b. Claptrap synthetic rig (including +10 deg idle pitch on Bone_Body just like Idle_var1!).
    let (ct_mesh, ct_skel) = synthetic_claptrap_mesh();
    let ct_controls = default_look_at_controls_for_skeleton(StoryActorArchetype::Claptrap, &ct_skel);
    assert_eq!(ct_controls.len(), 2, "Claptrap must configure Bone_Body + Bone_Lens");
    assert_eq!(ct_controls[0].bone, "Bone_Body");
    assert_eq!(ct_controls[0].look_at_axis, LookAtAxis::Z);
    assert!(!ct_controls[0].invert_look_at_axis);
    assert_eq!(ct_controls[1].bone, "Bone_Lens");
    assert_eq!(ct_controls[1].look_at_axis, LookAtAxis::X);
    assert!(!ct_controls[1].invert_look_at_axis);

    let mut ct_idle_tracks: Vec<Option<Vec<BoneTransform>>> =
        ct_mesh.bones.iter().map(|b| Some(vec![b.bind; 4])).collect();
    // Tilt Bone_Body upward by 10 deg in idle clip (around local +X = model -Y -> upward pitch).
    let idle_tilt = quat_axis_angle_f32([1.0, 0.0, 0.0], 10.0);
    ct_idle_tracks[2] = Some(vec![BoneTransform::new(idle_tilt, [0.0, -59.0, 0.0]); 4]);
    let mut ct_clips = DetMap::new();
    ct_clips.insert(
        StoryAnimRole::Idle,
        BoundClip::new("Synth_CT_Idle", 30.0, 4, ct_idle_tracks),
    );

    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        ct_mesh,
        ct_clips,
        DetMap::new(),
        0.0
    ));

    for (label, rel_yaw, rel_pitch) in test_angles {
        let mut ct_layer = StoryActorLayer::new();
        let (m, _) = synthetic_claptrap_mesh();
        let mut clips = DetMap::new();
        let mut tracks: Vec<Option<Vec<BoneTransform>>> =
            m.bones.iter().map(|b| Some(vec![b.bind; 4])).collect();
        tracks[2] = Some(vec![BoneTransform::new(idle_tilt, [0.0, -59.0, 0.0]); 4]);
        clips.insert(StoryAnimRole::Idle, BoundClip::new("Synth_CT_Idle", 30.0, 4, tracks));
        assert!(ct_layer.register_mesh_template(
            StoryActorArchetype::Claptrap,
            m,
            clips,
            DetMap::new(),
            0.0
        ));

        let inst = StoryActorDrawInstance::new(
            "ct",
            StoryActorArchetype::Claptrap,
            [500.0, -200.0, 100.0],
            0.75,
        );
        // Baseline without LookAt.
        let base_res = ct_layer.evaluate_cpu_frame_with_bones(&[inst.clone()], None);
        let (world_mat, ref base_bones) = (base_res[0].1, &base_res[0].2);
        let lens_pos_world = bone_pos_in_world(&world_mat, &base_bones[3]);
        let target_world =
            target_at_angles_in_world(inst.feet_pos_uu, inst.yaw_rad, 89.0, rel_yaw, rel_pitch, 250.0);
        let to_player = vec3_norm([
            f64::from(target_world[0]) - lens_pos_world[0],
            f64::from(target_world[1]) - lens_pos_world[1],
            f64::from(target_world[2]) - lens_pos_world[2],
        ]);
        let fwd_before = bone_axis_in_world(&world_mat, &base_bones[3], [1.0, 0.0, 0.0]);
        let dot_before = vec3_dot(fwd_before, to_player);

        // Apply LookAt target and converge over 30 frames (0.5 s).
        ct_layer.set_actor_look_at_target("ct", Some(target_world));
        let mut after_res = Vec::new();
        for _ in 0..45 {
            after_res = ct_layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(1.0 / 60.0));
        }
        let (after_wm, ref after_bones) = (after_res[0].1, &after_res[0].2);
        let lens_pos_after = bone_pos_in_world(&after_wm, &after_bones[3]);
        let to_player_after = vec3_norm([
            f64::from(target_world[0]) - lens_pos_after[0],
            f64::from(target_world[1]) - lens_pos_after[1],
            f64::from(target_world[2]) - lens_pos_after[2],
        ]);
        let fwd_after = bone_axis_in_world(&after_wm, &after_bones[3], [1.0, 0.0, 0.0]);
        let up_after = bone_axis_in_world(&after_wm, &after_bones[3], [0.0, -1.0, 0.0]);
        let dot_after = vec3_dot(fwd_after, to_player_after);
        let err_deg = angle_deg_between(fwd_after, to_player_after);

        assert!(
            dot_after > dot_before,
            "Claptrap {label}: dot must improve ({dot_before:?} -> {dot_after:?})"
        );
        assert!(
            dot_after > 0.998 && err_deg < 3.5,
            "Claptrap {label}: Bone_Lens must lock onto player eye, err_deg={err_deg:?}, dot={dot_after:?}"
        );
        assert!(
            up_after[2] > 0.85,
            "Claptrap {label}: Bone_Lens must stay upright without weird roll, up_after={up_after:?}"
        );
    }

    // 1c. Humanoid BL2 rig (`Neck` + `Head` `-Y` forward, `+X` up) AND `Bip01_Head` rig (`+X` forward).
    for (rig_label, is_bip01) in [("BL2 Humanoid Head (-Y fwd)", false), ("Bip01_Head (+X fwd)", true)]
    {
        let (h_mesh, h_skel) = if is_bip01 {
            synthetic_bip01_head_rig()
        } else {
            synthetic_human_bl2_rig()
        };
        let head_idx = if is_bip01 { 1 } else { 2 };
        let head_fwd_local = if is_bip01 { [1.0, 0.0, 0.0] } else { [0.0, -1.0, 0.0] };
        let head_up_local = if is_bip01 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let controls = default_look_at_controls_for_skeleton(StoryActorArchetype::SirHammerlock, &h_skel);
        assert!(
            !controls.is_empty(),
            "{rig_label} must infer LookAt controls"
        );

        for (dir_label, rel_yaw, rel_pitch) in test_angles {
            let mut locals = h_skel.bind.clone();
            let bp = h_skel.bind_pose();
            let head_pos = bp.model[head_idx].translation;
            let yaw_r = rel_yaw.to_radians();
            let pitch_r = rel_pitch.to_radians();
            let target_model = [
                (head_pos[0] + 250.0 * cos_f64(pitch_r) * cos_f64(yaw_r)) as f32,
                (head_pos[1] + 250.0 * cos_f64(pitch_r) * sin_f64(yaw_r)) as f32,
                (head_pos[2] + 250.0 * sin_f64(pitch_r)) as f32,
            ];
            let to_player = vec3_norm([
                f64::from(target_model[0]) - head_pos[0],
                f64::from(target_model[1]) - head_pos[1],
                f64::from(target_model[2]) - head_pos[2],
            ]);
            let fwd_before = bone_axis_in_model(&bp.model[head_idx], head_fwd_local);
            let dot_before = vec3_dot(fwd_before, to_player);

            let rotated =
                apply_skel_control_look_at(&h_skel, &mut locals, &controls, target_model, 1.0);
            assert!(rotated >= 1, "{rig_label} {dir_label} must rotate >= 1 bone");
            let pose_after = h_skel.pose_from_locals(locals).expect("valid pose");
            let head_pos_after = pose_after.model[head_idx].translation;
            let to_player_after = vec3_norm([
                f64::from(target_model[0]) - head_pos_after[0],
                f64::from(target_model[1]) - head_pos_after[1],
                f64::from(target_model[2]) - head_pos_after[2],
            ]);
            let fwd_after = bone_axis_in_model(&pose_after.model[head_idx], head_fwd_local);
            let up_after = bone_axis_in_model(&pose_after.model[head_idx], head_up_local);
            let dot_after = vec3_dot(fwd_after, to_player_after);
            let err_deg = angle_deg_between(fwd_after, to_player_after);

            assert!(
                dot_after > dot_before,
                "{rig_label} {dir_label}: dot must improve ({dot_before:?} -> {dot_after:?})"
            );
            assert!(
                dot_after > 0.9995 && err_deg < 1.5,
                "{rig_label} {dir_label}: Head must aim directly at player, err_deg={err_deg:?}, dot={dot_after:?}"
            );
            assert!(
                up_after[2] > 0.85,
                "{rig_label} {dir_label}: Head must stay upright, up_after={up_after:?}"
            );
        }
        let _ = h_mesh;
    }
    let _ = layer;
}

// =================================================================================================
// 2. Parent-First Topological Ordering Prevents Cooked `Neck` + `Head` 2x Overshoot
// =================================================================================================

#[test]
fn synthetic_lookat_parent_first_ordering_prevents_neck_head_double_rotation() {
    let (_mesh, skel) = synthetic_human_bl2_rig();

    // Deliberately list child bones BEFORE parent `Neck`, matching cooked BL2 `SkelControlLists`
    // (`AnimTree_Hammerlock`, `AnimTree_Moxxi`, `AnimTree_LilithNPC`, `AnimTree_NPCShared`).
    let mut head_ctrl = SkelControlLookAtSpec::new(
        "Head",
        "WillowGame.WillowSkelControl_LookAtActor",
        "Synth.Head",
    );
    head_ctrl.look_at_axis = LookAtAxis::Y;
    head_ctrl.invert_look_at_axis = true;
    head_ctrl.up_axis = LookAtAxis::X;
    head_ctrl.define_up_axis = true;
    head_ctrl.max_angle_deg = 60.0;

    let mut neck_ctrl = SkelControlLookAtSpec::new(
        "Neck",
        "WillowGame.WillowSkelControl_LookAtActor",
        "Synth.Neck",
    );
    neck_ctrl.look_at_axis = LookAtAxis::Y;
    neck_ctrl.invert_look_at_axis = true;
    neck_ctrl.up_axis = LookAtAxis::X;
    neck_ctrl.define_up_axis = true;
    neck_ctrl.max_angle_deg = 30.0;

    let controls_child_first = vec![head_ctrl, neck_ctrl];

    for rel_yaw_deg in [-45.0f64, -20.0, 20.0, 45.0] {
        let mut locals = skel.bind.clone();
        let yaw_r = rel_yaw_deg.to_radians();
        let target = [
            (250.0 * cos_f64(yaw_r)) as f32,
            (250.0 * sin_f64(yaw_r)) as f32,
            165.0,
        ];
        let rotated =
            apply_skel_control_look_at(&skel, &mut locals, &controls_child_first, target, 1.0);
        assert!(rotated >= 1);
        let pose = skel.pose_from_locals(locals).expect("valid pose");
        let head_pos = pose.model[2].translation;
        let to_target = vec3_norm([
            f64::from(target[0]) - head_pos[0],
            f64::from(target[1]) - head_pos[1],
            f64::from(target[2]) - head_pos[2],
        ]);
        let head_fwd = bone_axis_in_model(&pose.model[2], [0.0, -1.0, 0.0]);
        let err_deg = angle_deg_between(head_fwd, to_target);
        assert!(
            err_deg < 1.0,
            "child-before-parent [Head, Neck] order must NOT double-rotate! yaw={rel_yaw_deg:?}, err_deg={err_deg:?}"
        );
    }
}

// =================================================================================================
// 3. Behind-the-Back 180-Degree Seam Smooth Decay (Zero Instant Flip, Zero NaN)
// =================================================================================================

#[test]
fn synthetic_lookat_behind_the_back_seam_decays_smoothly_without_flip_or_nan() {
    // 3a. Stateless `apply_skel_control_look_at` full 360-deg sweep (both limited & unlimited!).
    let (_mesh, skel) = synthetic_human_bl2_rig();
    for disable_beyond_limit in [true, false] {
        let mut ctrl = SkelControlLookAtSpec::new(
            "Head",
            "WillowGame.WillowSkelControl_LookAtActor",
            "Synth.Head",
        );
        ctrl.look_at_axis = LookAtAxis::Y;
        ctrl.invert_look_at_axis = true;
        ctrl.up_axis = LookAtAxis::X;
        ctrl.define_up_axis = true;
        ctrl.max_angle_deg = 60.0;
        ctrl.outer_max_angle_deg = 95.0;
        ctrl.disable_beyond_limit = disable_beyond_limit;

        let mut prev_fwd: Option<[f64; 3]> = None;
        for deg in (0..=360).step_by(5) {
            let rad = f64::from(deg).to_radians();
            let target = [
                (200.0 * cos_f64(rad)) as f32,
                (200.0 * sin_f64(rad)) as f32,
                165.0,
            ];
            let mut locals = skel.bind.clone();
            let _ = apply_skel_control_look_at(&skel, &mut locals, &[ctrl.clone()], target, 1.0);
            for l in &locals {
                assert!(
                    l.rotation.iter().all(|c| c.is_finite()),
                    "NaN/Inf rotation at {deg} deg"
                );
            }
            let pose = skel.pose_from_locals(locals).expect("valid pose");
            let fwd = bone_axis_in_model(&pose.model[2], [0.0, -1.0, 0.0]);
            if let Some(prev) = prev_fwd {
                let jump_deg = angle_deg_between(prev, fwd);
                assert!(
                    jump_deg < 15.0,
                    "smooth sweep (disable_beyond={disable_beyond_limit}) snapped by {jump_deg:?} deg at {deg} deg!"
                );
            }
            if (175..=185).contains(&deg) {
                let from_neutral = angle_deg_between(fwd, [1.0, 0.0, 0.0]);
                assert!(
                    from_neutral < 1.0,
                    "directly behind actor ({deg} deg) must decay cleanly to neutral, got {from_neutral:?} deg"
                );
            }
            prev_fwd = Some(fwd);
        }
    }

    // 3b. Stateful `StoryActorLayer` sweep on Claptrap stepping across 180 deg behind his back.
    let (ct_mesh, _) = synthetic_claptrap_mesh();
    let mut clips = DetMap::new();
    let tracks: Vec<Option<Vec<BoneTransform>>> =
        ct_mesh.bones.iter().map(|b| Some(vec![b.bind; 2])).collect();
    clips.insert(StoryAnimRole::Idle, BoundClip::new("Idle", 30.0, 2, tracks));
    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        ct_mesh,
        clips,
        DetMap::new(),
        0.0
    ));
    let inst = StoryActorDrawInstance::new("ct", StoryActorArchetype::Claptrap, [0.0; 3], 0.0);

    let mut prev_fwd: Option<[f64; 3]> = None;
    let mut weight_at_front = 0.0f32;
    let mut weight_at_rear = 1.0f32;
    for step in 0..=180 {
        // Walk a full circle over 3.0 seconds (2 deg per 60 Hz frame).
        let deg = f64::from(step) * 2.0;
        let target = target_at_angles_in_world([0.0; 3], 0.0, 89.0, deg, 5.0, 200.0);
        layer.set_actor_look_at_target("ct", Some(target));
        let res = layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(1.0 / 60.0));
        let (wm, ref bones) = (res[0].1, &res[0].2);
        let fwd = bone_axis_in_world(&wm, &bones[3], [1.0, 0.0, 0.0]);
        if let Some(prev) = prev_fwd {
            let jump = angle_deg_between(prev, fwd);
            assert!(
                jump < 8.0,
                "Claptrap stateful 360-deg sweep snapped by {jump:?} deg at {deg:?} deg!"
            );
        }
        if step == 15 {
            weight_at_front = layer.actor_look_at_blend_weight("ct").unwrap_or(0.0);
        }
        if step == 90 {
            weight_at_rear = layer.actor_look_at_blend_weight("ct").unwrap_or(1.0);
        }
        prev_fwd = Some(fwd);
    }
    assert!(
        weight_at_front > 0.85,
        "front hemisphere must hold strong look-at weight, got {weight_at_front:?}"
    );
    assert!(
        weight_at_rear < 0.25,
        "behind-the-back seam must smoothly decay look-at weight, got {weight_at_rear:?}"
    );
}

// =================================================================================================
// 4. Synthetic Clip Crossfade Chain + Combat Role Crossfade + Non-Duplicated Notifies
// =================================================================================================

#[test]
fn synthetic_clip_crossfade_chain_and_notify_cleanliness() {
    let (ct_mesh, _) = synthetic_claptrap_mesh();
    let mk_pose_clip = |name: &str, body_angle_deg: f64, lens_z_shift: f32| -> BoundClip {
        let mut tracks: Vec<Option<Vec<BoneTransform>>> =
            ct_mesh.bones.iter().map(|b| Some(vec![b.bind; 30])).collect();
        let q_body = quat_axis_angle_f32([0.0, 1.0, 0.0], body_angle_deg);
        tracks[2] = Some(vec![BoneTransform::new(q_body, [0.0, -59.0, 0.0]); 30]);
        let mut lens = ct_mesh.bones[3].bind;
        lens.translation[1] -= lens_z_shift;
        tracks[3] = Some(vec![lens; 30]);
        BoundClip::new(name, 30.0, 30, tracks)
    };

    let mut clips = DetMap::new();
    clips.insert(StoryAnimRole::IntroDig, mk_pose_clip("Synth_Dig", -25.0, 0.0));
    clips.insert(StoryAnimRole::IntroSpeech, mk_pose_clip("Synth_Speech", 15.0, 10.0));
    clips.insert(StoryAnimRole::Move, mk_pose_clip("Synth_Move", 0.0, 20.0));
    clips.insert(StoryAnimRole::Wave, mk_pose_clip("Synth_Wave", 25.0, 30.0));
    clips.insert(StoryAnimRole::Idle, mk_pose_clip("Synth_Idle", -10.0, 40.0));
    clips.insert(StoryAnimRole::EyeRip, mk_pose_clip("Synth_EyeRip", 45.0, 80.0));
    let combat_throw_clip = mk_pose_clip("Synth_CombatThrow", -35.0, 55.0);

    let mut notifies = DetMap::new();
    notifies.insert(
        StoryAnimRole::IntroSpeech,
        vec![
            StoryAnimNotifyAkEvent::new(
                0.05,
                "Ak_Play_CT_CrossfadeServo",
                "Ake_Synth.Ak_Play_CT_CrossfadeServo",
                Some("Bone_Body".into()),
            )
            .expect("notify"),
        ],
    );

    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        ct_mesh,
        clips,
        notifies,
        0.0
    ));
    assert!(layer.register_combat_clip(
        StoryActorArchetype::Claptrap,
        StoryCombatAnimRole::ThrowRock,
        combat_throw_clip,
    ));

    let mut inst = StoryActorDrawInstance::new("ct", StoryActorArchetype::Claptrap, [0.0; 3], 0.0);
    inst.anim_role = StoryAnimRole::IntroDig;
    inst.anim_time_sec = 0.0;
    let dig_res = layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(0.0));
    let dig_z = dig_res[0].2[3].translation[2];

    // Transition IntroDig -> IntroSpeech: verify smooth interpolation at 0.0 -> 0.5 -> 1.0 AND
    // single non-duplicated notify emission!
    inst.anim_role = StoryAnimRole::IntroSpeech;
    inst.anim_time_sec = 0.0;
    let r0 = layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(0.0));
    assert_eq!(layer.actor_crossfade_alpha("ct"), Some(0.0));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    let half_dt = CROSSFADE_DURATION_SEC * 0.5;
    inst.anim_time_sec = half_dt;
    let r_mid = layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(half_dt));
    let mid_alpha = layer.actor_crossfade_alpha("ct").unwrap_or(0.0);
    assert!(
        (mid_alpha - 0.5).abs() < 1e-3,
        "midpoint crossfade alpha must be ~0.5, got {mid_alpha:?}"
    );
    let speech_events = layer.take_anim_notify_audio_events();
    assert_eq!(
        speech_events.len(),
        1,
        "notify at 0.05s must fire exactly once during crossfade, got {speech_events:?}"
    );
    assert_eq!(speech_events[0].event_name, "Ak_Play_CT_CrossfadeServo");

    inst.anim_time_sec = CROSSFADE_DURATION_SEC;
    let r_end = layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(half_dt));
    assert_eq!(layer.actor_crossfade_alpha("ct"), None);
    assert!(
        layer.take_anim_notify_audio_events().is_empty(),
        "notify must NOT duplicate as crossfade finishes"
    );

    let z0 = r0[0].2[3].translation[2];
    let z_mid = r_mid[0].2[3].translation[2];
    let z_end = r_end[0].2[3].translation[2];
    assert!((z0 - dig_z).abs() < 1e-3);
    assert!(
        z_mid > z0 + 2.0 && z_mid < z_end - 2.0,
        "crossfade Z must smoothly interpolate {z0:?} -> {z_mid:?} -> {z_end:?}"
    );

    // Continue full role chain: IntroSpeech -> Move -> Wave -> Idle must all initiate crossfade!
    for next_role in [StoryAnimRole::Move, StoryAnimRole::Wave, StoryAnimRole::Idle] {
        inst.anim_role = next_role;
        inst.anim_time_sec = 0.0;
        let _ = layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(0.0));
        assert_eq!(
            layer.actor_crossfade_alpha("ct"),
            Some(0.0),
            "transition into {next_role:?} must start smooth crossfade"
        );
        inst.anim_time_sec = CROSSFADE_DURATION_SEC;
        let _ = layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(CROSSFADE_DURATION_SEC));
        assert_eq!(layer.actor_crossfade_alpha("ct"), None);
    }

    // Combat role switch (same anim_role = Idle, clip changes!) must ALSO smooth crossfade!
    layer.set_actor_combat_role("ct", Some(StoryCombatAnimRole::ThrowRock));
    inst.anim_time_sec = 0.0;
    let _ = layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(0.0));
    assert_eq!(
        layer.actor_crossfade_alpha("ct"),
        Some(0.0),
        "combat_role clip change must initiate smooth crossfade"
    );
    inst.anim_time_sec = CROSSFADE_DURATION_SEC;
    let _ = layer.evaluate_cpu_frame_with_bones(&[inst.clone()], Some(CROSSFADE_DURATION_SEC));
    assert_eq!(layer.actor_crossfade_alpha("ct"), None);
    layer.set_actor_combat_role("ct", None);

    // EyeRip must cut immediately without blending.
    inst.anim_role = StoryAnimRole::EyeRip;
    inst.anim_time_sec = 0.0;
    let _ = layer.evaluate_cpu_frame_with_bones(&[inst], Some(0.0));
    assert_eq!(
        layer.actor_crossfade_alpha("ct"),
        None,
        "EyeRip cinematic cut must skip crossfade"
    );
}

// =================================================================================================
// 5. Synthetic Shovel Socket Validation & Degenerate Scale Rejection
// =================================================================================================

#[test]
fn synthetic_shovel_socket_rejects_degenerate_scale_and_tracks_hand_bone() {
    let valid_aff = compose_held_prop_local_affine(
        [0.0, 30.0, 70.0],
        [-3096, 9640, -28735],
        [1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0],
        [0, 0, 0],
        [1.0, 1.0, 1.0],
    )
    .expect("valid shovel local affine");
    let det = valid_aff.determinant();
    assert!((det - 1.0).abs() < 1e-4, "expected unit det, got {det:?}");

    let wm = story_actor_world_matrix([100.0, 200.0, 50.0], 0.5, 1.0, 0.0).expect("wm");
    let (_, ct_skel) = synthetic_claptrap_mesh();
    let bp = ct_skel.bind_pose();
    let prop_wm =
        compute_held_prop_world_matrix(&wm, &bp.model[4], &valid_aff).expect("valid world mat");
    assert!(prop_wm.is_finite());

    // Zero scale or NaN must be rejected cleanly (`None`), never producing a collapsed matrix.
    assert!(compose_held_prop_local_affine(
        [0.0, 30.0, 70.0],
        [-3096, 9640, -28735],
        [1.0, 0.0, 1.0],
        [0.0; 3],
        [0; 3],
        [1.0; 3],
    )
    .is_none());
    assert!(compose_held_prop_local_affine(
        [0.0, 30.0, 70.0],
        [-3096, 9640, -28735],
        [1.0; 3],
        [0.0; 3],
        [0; 3],
        [f32::NAN, 1.0, 1.0],
    )
    .is_none());
    assert!(compute_held_prop_world_matrix(&Mat4::IDENTITY, &Affine::IDENTITY, &Affine {
        rows: [[0.0; 3]; 3],
        translation: [0.0; 3],
    }).is_none());

    // Lifecycle check: attached on IntroDig < 22.75 s, detached at >= 22.75 s.
    let mut ct = StoryActorDrawInstance::new("ct", StoryActorArchetype::Claptrap, [0.0; 3], 0.0);
    ct.anim_role = StoryAnimRole::IntroDig;
    ct.anim_time_sec = 0.0;
    assert_eq!(infer_story_actor_held_prop(&ct, false), StoryHeldPropKind::Shovel);
    ct.anim_time_sec = CLAPTRAP_SHOVEL_DETACH_SEC - 0.01;
    assert_eq!(infer_story_actor_held_prop(&ct, false), StoryHeldPropKind::Shovel);
    ct.anim_time_sec = CLAPTRAP_SHOVEL_DETACH_SEC;
    assert_eq!(infer_story_actor_held_prop(&ct, false), StoryHeldPropKind::None);
}

// =================================================================================================
// 6. Real-Install Proof (`#[ignore = "requires local BL2 install"]`)
// =================================================================================================

fn find_installed_cooked() -> PathBuf {
    for var in ["BL2_COOKED", "BL2_COOKED_DIR", "OPENWILLOW_COOKED"] {
        if let Ok(p) = std::env::var(var) {
            let pb = PathBuf::from(p);
            if pb.is_dir() {
                return pb;
            }
        }
    }
    if let Ok(root) = std::env::var("OW_BL2_ROOT") {
        if let Ok(Some(c)) = install::cooked_folder(&PathBuf::from(root)) {
            return c;
        }
    }
    for cand in [
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole",
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
    ] {
        let pb = PathBuf::from(cand);
        if pb.is_dir() {
            return pb;
        }
    }
    panic!("local BL2 CookedPCConsole install required (set BL2_COOKED / BL2_COOKED_DIR / OW_BL2_ROOT)");
}

fn verify_skeleton_lookat_accuracy(
    label: &str,
    skel: &Skeleton,
    base_locals: &[Local],
    controls: &[SkelControlLookAtSpec],
    aim_bone_name: &str,
    aim_local_axis: [f64; 3],
    max_allowed_err_deg: f64,
) {
    let aim_idx = skel
        .names
        .iter()
        .position(|n| n.eq_ignore_ascii_case(aim_bone_name))
        .unwrap_or_else(|| panic!("{label}: missing aim bone {aim_bone_name}"));
    let base_pose = skel
        .pose_from_locals(base_locals.to_vec())
        .expect("valid base pose");
    let origin = base_pose.model[aim_idx].translation;
    let fwd_before = bone_axis_in_model(&base_pose.model[aim_idx], aim_local_axis);

    let cases: [(&str, f64, f64); 4] = [
        ("30L", -30.0, 0.0),
        ("30R", 30.0, 0.0),
        ("20U", 0.0, 20.0),
        ("20D", 0.0, -20.0),
    ];
    let mut parts = Vec::new();
    for (tag, yaw_deg, pitch_deg) in cases {
        let yr = yaw_deg.to_radians();
        let pr = pitch_deg.to_radians();
        let target = [
            (origin[0] + 250.0 * cos_f64(pr) * cos_f64(yr)) as f32,
            (origin[1] + 250.0 * cos_f64(pr) * sin_f64(yr)) as f32,
            (origin[2] + 250.0 * sin_f64(pr)) as f32,
        ];
        let to_before = vec3_norm([
            f64::from(target[0]) - origin[0],
            f64::from(target[1]) - origin[1],
            f64::from(target[2]) - origin[2],
        ]);
        let before_err = angle_deg_between(fwd_before, to_before);

        let mut locals = base_locals.to_vec();
        let rotated = apply_skel_control_look_at(skel, &mut locals, controls, target, 1.0);
        assert!(
            rotated >= 1,
            "{label} ({tag}): expected >= 1 bone rotated, got 0"
        );
        for l in &locals {
            assert!(
                l.rotation.iter().all(|c| c.is_finite()),
                "{label} ({tag}): non-finite quaternion"
            );
        }
        let pose_after = skel.pose_from_locals(locals).expect("valid after pose");
        let pos_after = pose_after.model[aim_idx].translation;
        let to_after = vec3_norm([
            f64::from(target[0]) - pos_after[0],
            f64::from(target[1]) - pos_after[1],
            f64::from(target[2]) - pos_after[2],
        ]);
        let fwd_after = bone_axis_in_model(&pose_after.model[aim_idx], aim_local_axis);
        let after_err = angle_deg_between(fwd_after, to_after);

        parts.push(format!("{tag}: {}->{}deg", fmt2(before_err), fmt2(after_err)));
        assert!(
            after_err < before_err,
            "{label} ({tag}): error must decrease! before={before_err:?}, after={after_err:?}"
        );
        assert!(
            after_err <= max_allowed_err_deg,
            "{label} ({tag}): after_err={after_err:?} exceeded max_allowed={max_allowed_err_deg:?}"
        );
    }
    println!("[real_install LookAt] {label}: {}", parts.join(" | "));
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_all_four_maps_lookat_reduces_angular_error_and_shovel_socket_audit() {
    let cooked = find_installed_cooked();

    // 1. Glacial_P: Claptrap (Idle, IntroSpeech, Move, Wave) + Bullymong + KnuckleDragger + Shovel!
    let glacial_cast = load_story_cast_for_map(
        &cooked,
        "Glacial_P",
        &[
            StoryActorArchetype::Claptrap,
            StoryActorArchetype::BullymongAdult,
            StoryActorArchetype::BossKnuckleDragger,
        ],
    );
    let gd_path = install::resolve_or_join(&cooked, "Glacial_Dynamic.upk").expect("Glacial_Dynamic");
    let gd_pkg = Package::load(&gd_path).expect("load Glacial_Dynamic");
    let cooked_primal_ctrls =
        extract_look_at_controls_from_package(&gd_pkg, Some("AnimTree_PrimalBeastShared"));
    assert!(
        !cooked_primal_ctrls.is_empty(),
        "AnimTree_PrimalBeastShared must extract cooked LookAt controls"
    );
    assert_eq!(cooked_primal_ctrls[0].look_at_axis, LookAtAxis::Z);
    assert!(cooked_primal_ctrls[0].invert_look_at_axis);
    assert!(cooked_primal_ctrls[0].define_up_axis);
    assert_eq!(cooked_primal_ctrls[0].up_axis, LookAtAxis::Y);
    assert!(cooked_primal_ctrls[0].invert_up_axis);

    let ct = glacial_cast
        .get(&StoryActorArchetype::Claptrap)
        .expect("Claptrap loaded");
    let ct_skel = Skeleton::new(&ct.mesh.mesh).expect("Claptrap skeleton");
    let ct_controls =
        default_look_at_controls_for_skeleton(StoryActorArchetype::Claptrap, &ct_skel);
    verify_skeleton_lookat_accuracy(
        "Glacial_P Claptrap (Bind)",
        &ct_skel,
        &ct_skel.bind,
        &ct_controls,
        "Bone_Lens",
        [1.0, 0.0, 0.0],
        1.5,
    );
    for (role_label, role, sample_t) in [
        ("Idle", StoryAnimRole::Idle, 0.5),
        ("IntroSpeech", StoryAnimRole::IntroSpeech, 2.0),
        ("Move", StoryAnimRole::Move, 0.5),
        ("Wave", StoryAnimRole::Wave, 0.5),
    ] {
        let clip = ct.clips.get(&role).expect("Claptrap clip");
        let pose = ct_skel
            .sample(&clip.bound, sample_t, Wrap::Loop)
            .expect("sample clip");
        verify_skeleton_lookat_accuracy(
            &format!("Glacial_P Claptrap ({role_label})"),
            &ct_skel,
            &pose.locals,
            &ct_controls,
            "Bone_Lens",
            [1.0, 0.0, 0.0],
            2.0,
        );
    }

    // Audit Claptrap's cooked `Bone_FingerR_A` Shovel socket across `IntroDig` (`0..22.75 s`)!
    let shovel = ct
        .held_props
        .iter()
        .find(|p| p.kind == StoryHeldPropKind::Shovel)
        .expect("Claptrap must extract cooked Shovel prop");
    assert_eq!(shovel.bone_name, "Bone_FingerR_A");
    let shovel_local = held_prop_local_in_bone_affine(shovel).expect("valid shovel local affine");
    let shovel_local_det = shovel_local.determinant();
    assert!(
        (shovel_local_det - 1.0).abs() < 1e-3,
        "Shovel local_in_bone det must be ~1.0, got {shovel_local_det:?}"
    );
    let dig_clip = ct.clips.get(&StoryAnimRole::IntroDig).expect("IntroDig clip");
    let ct_wm = story_actor_world_matrix([43990.0, 31220.0, 7660.0], 0.35, 1.0, ct.ground_offset_z_uu)
        .expect("Claptrap world mat");
    for &t in &[0.0f64, 5.0, 10.0, 15.0, 20.0, 22.0, 22.74] {
        let pose = ct_skel
            .sample(&dig_clip.bound, t, Wrap::Clamp)
            .expect("IntroDig pose");
        let bm = &pose.model[shovel.bone_index];
        let prop_wm = compute_held_prop_world_matrix(&ct_wm, bm, &shovel_local)
            .expect("Shovel world matrix must be finite and non-singular");
        let c = prop_wm.cols;
        let det = f64::from(c[0][0])
            * (f64::from(c[1][1]) * f64::from(c[2][2]) - f64::from(c[1][2]) * f64::from(c[2][1]))
            - f64::from(c[1][0])
                * (f64::from(c[0][1]) * f64::from(c[2][2]) - f64::from(c[0][2]) * f64::from(c[2][1]))
            + f64::from(c[2][0])
                * (f64::from(c[0][1]) * f64::from(c[1][2]) - f64::from(c[0][2]) * f64::from(c[1][1]));
        assert!(
            det.is_finite() && (det - 1.0).abs() < 1e-2,
            "IntroDig t={t:?}s shovel world det must be ~1.0, got {det:?}"
        );
        // Verify shovel handle stays attached near `Bone_FingerR_A` (distance < 100 uu from bone origin).
        let hand_w = bone_pos_in_world(&ct_wm, bm);
        let shovel_origin_w = [f64::from(c[3][0]), f64::from(c[3][1]), f64::from(c[3][2])];
        let d = sqrt_f64(
            (shovel_origin_w[0] - hand_w[0]) * (shovel_origin_w[0] - hand_w[0])
                + (shovel_origin_w[1] - hand_w[1]) * (shovel_origin_w[1] - hand_w[1])
                + (shovel_origin_w[2] - hand_w[2]) * (shovel_origin_w[2] - hand_w[2]),
        );
        assert!(
            d.is_finite() && d < 100.0,
            "IntroDig t={t:?}s shovel drifted from Bone_FingerR_A: dist={d:?}"
        );
    }
    println!(
        "[real_install Shovel] Claptrap Bone_FingerR_A (idx={}) local_det={} verified across 0..22.74s",
        shovel.bone_index,
        fmt2(shovel_local_det)
    );

    // Bullymong & Knuckle Dragger with BOTH cooked and default LookAt controls.
    for (arch, name) in [
        (StoryActorArchetype::BullymongAdult, "Glacial_P BullymongAdult"),
        (StoryActorArchetype::BossKnuckleDragger, "Glacial_P BossKnuckleDragger"),
    ] {
        let asset = glacial_cast.get(&arch).expect("PrimalBeast loaded");
        let skel = Skeleton::new(&asset.mesh.mesh).expect("skel");
        verify_skeleton_lookat_accuracy(
            &format!("{name} (Cooked AnimTree)"),
            &skel,
            &skel.bind,
            &cooked_primal_ctrls,
            "Head",
            [0.0, 0.0, -1.0],
            2.0,
        );
    }

    // 2. SouthernShelf_P: SirHammerlock (cooked AnimTree_Hammerlock + default) & bandits!
    let ss_path = install::resolve_or_join(&cooked, "SouthernShelf_Dynamic.upk")
        .expect("SouthernShelf_Dynamic");
    let ss_pkg = Package::load(&ss_path).expect("load SouthernShelf_Dynamic");
    let cooked_hammerlock =
        extract_look_at_controls_from_package(&ss_pkg, Some("AnimTree_Hammerlock"));
    assert_eq!(
        cooked_hammerlock.len(),
        4,
        "AnimTree_Hammerlock must extract Head, lEye, rEye, Neck"
    );
    assert_eq!(cooked_hammerlock[0].look_at_axis, LookAtAxis::Y);
    assert!(cooked_hammerlock[0].invert_look_at_axis);
    assert_eq!(cooked_hammerlock[0].up_axis, LookAtAxis::X);
    assert!(cooked_hammerlock[0].define_up_axis);
    assert!(!cooked_hammerlock[0].invert_up_axis);

    let ss_cast = load_story_cast_for_map(
        &cooked,
        "SouthernShelf_P",
        &[
            StoryActorArchetype::SirHammerlock,
            StoryActorArchetype::BanditMarauder,
            StoryActorArchetype::BanditPsycho,
            StoryActorArchetype::BossCaptainFlynt,
        ],
    );
    let hl = ss_cast
        .get(&StoryActorArchetype::SirHammerlock)
        .expect("Hammerlock loaded");
    let hl_skel = Skeleton::new(&hl.mesh.mesh).expect("Hammerlock skeleton");
    verify_skeleton_lookat_accuracy(
        "SouthernShelf_P SirHammerlock (Cooked AnimTree_Hammerlock)",
        &hl_skel,
        &hl_skel.bind,
        &cooked_hammerlock,
        "Head",
        [0.0, -1.0, 0.0],
        2.0,
    );
    let hl_default =
        default_look_at_controls_for_skeleton(StoryActorArchetype::SirHammerlock, &hl_skel);
    verify_skeleton_lookat_accuracy(
        "SouthernShelf_P SirHammerlock (Default)",
        &hl_skel,
        &hl_skel.bind,
        &hl_default,
        "Head",
        [0.0, -1.0, 0.0],
        2.0,
    );
    for (arch, name) in [
        (StoryActorArchetype::BanditMarauder, "SouthernShelf_P BanditMarauder"),
        (StoryActorArchetype::BanditPsycho, "SouthernShelf_P BanditPsycho"),
        (StoryActorArchetype::BossCaptainFlynt, "SouthernShelf_P BossCaptainFlynt"),
    ] {
        let asset = ss_cast.get(&arch).expect("SouthernShelf actor loaded");
        let skel = Skeleton::new(&asset.mesh.mesh).expect("skel");
        let ctrls = default_look_at_controls_for_skeleton(arch, &skel);
        verify_skeleton_lookat_accuracy(name, &skel, &skel.bind, &ctrls, "Head", [0.0, -1.0, 0.0], 2.0);
    }

    // 3. Sanctuary_P: Roland, Lilith, Scooter, Moxxi, Marcus, DrZed, Tannis, Citizens!
    let sanc_path =
        install::resolve_or_join(&cooked, "Sanctuary_Dynamic.upk").expect("Sanctuary_Dynamic");
    let sanc_pkg = Package::load(&sanc_path).expect("load Sanctuary_Dynamic");
    let sanc_cast = load_story_cast_for_map(
        &cooked,
        "Sanctuary_P",
        &[
            StoryActorArchetype::Roland,
            StoryActorArchetype::Lilith,
            StoryActorArchetype::Scooter,
            StoryActorArchetype::Moxxi,
            StoryActorArchetype::Marcus,
            StoryActorArchetype::DrZed,
            StoryActorArchetype::Tannis,
            StoryActorArchetype::CitizenMale,
            StoryActorArchetype::CitizenFemale,
            StoryActorArchetype::ResistanceFighter,
        ],
    );
    let sanc_cooked_trees: [(StoryActorArchetype, &str, Option<&str>, f64); 10] = [
        (StoryActorArchetype::Roland, "Sanctuary_P Roland", Some("AnimTree_RolandNPC"), 6.0),
        (StoryActorArchetype::Lilith, "Sanctuary_P Lilith", Some("AnimTree_LilithNPC"), 2.0),
        (StoryActorArchetype::Scooter, "Sanctuary_P Scooter", Some("AnimTree_NPCShared"), 2.0),
        (StoryActorArchetype::Moxxi, "Sanctuary_P Moxxi", Some("AnimTree_Moxxi"), 2.0),
        (StoryActorArchetype::Marcus, "Sanctuary_P Marcus", Some("AnimTree_Marcus"), 2.0),
        (StoryActorArchetype::DrZed, "Sanctuary_P DrZed", Some("AnimTree_NPCIdleShared"), 2.0),
        (StoryActorArchetype::Tannis, "Sanctuary_P Tannis", Some("AnimTree_Tannis"), 2.0),
        (StoryActorArchetype::CitizenMale, "Sanctuary_P CitizenMale", None, 2.0),
        (StoryActorArchetype::CitizenFemale, "Sanctuary_P CitizenFemale", None, 2.0),
        (StoryActorArchetype::ResistanceFighter, "Sanctuary_P ResistanceFighter", None, 2.0),
    ];
    for (arch, name, cooked_filter, max_err) in sanc_cooked_trees {
        let asset = sanc_cast.get(&arch).expect("Sanctuary NPC loaded");
        let skel = Skeleton::new(&asset.mesh.mesh).expect("NPC skel");
        let def_ctrls = default_look_at_controls_for_skeleton(arch, &skel);
        verify_skeleton_lookat_accuracy(
            &format!("{name} (Default)"),
            &skel,
            &skel.bind,
            &def_ctrls,
            "Head",
            [0.0, -1.0, 0.0],
            2.0,
        );
        if let Some(filter) = cooked_filter {
            let cooked_ctrls = extract_look_at_controls_from_package(&sanc_pkg, Some(filter));
            assert!(!cooked_ctrls.is_empty(), "{filter} must extract cooked LookAt controls");
            verify_skeleton_lookat_accuracy(
                &format!("{name} (Cooked {filter})"),
                &skel,
                &skel.bind,
                &cooked_ctrls,
                "Head",
                [0.0, -1.0, 0.0],
                max_err,
            );
        }
    }

    // 4. Ice_P: Corporal Reiss & SkagPup!
    let ice_cast = load_story_cast_for_map(
        &cooked,
        "Ice_P",
        &[StoryActorArchetype::CorporalReiss, StoryActorArchetype::SkagPup],
    );
    let reiss = ice_cast
        .get(&StoryActorArchetype::CorporalReiss)
        .expect("CorporalReiss loaded");
    let reiss_skel = Skeleton::new(&reiss.mesh.mesh).expect("Reiss skel");
    let reiss_ctrls =
        default_look_at_controls_for_skeleton(StoryActorArchetype::CorporalReiss, &reiss_skel);
    verify_skeleton_lookat_accuracy(
        "Ice_P CorporalReiss",
        &reiss_skel,
        &reiss_skel.bind,
        &reiss_ctrls,
        "Head",
        [0.0, -1.0, 0.0],
        2.0,
    );

    let skag = ice_cast
        .get(&StoryActorArchetype::SkagPup)
        .expect("SkagPup loaded");
    let skag_skel = Skeleton::new(&skag.mesh.mesh).expect("Skag skel");
    let skag_ctrls =
        default_look_at_controls_for_skeleton(StoryActorArchetype::SkagPup, &skag_skel);
    verify_skeleton_lookat_accuracy(
        "Ice_P SkagPup (Default)",
        &skag_skel,
        &skag_skel.bind,
        &skag_ctrls,
        "Head",
        [1.0, 0.0, 0.0],
        2.0,
    );
    let ice_path = install::resolve_or_join(&cooked, "Ice_Dynamic.upk").expect("Ice_Dynamic");
    let ice_pkg = Package::load(&ice_path).expect("load Ice_Dynamic");
    let cooked_skag = extract_look_at_controls_from_package(&ice_pkg, Some("AnimTree_SkagPup"));
    assert!(!cooked_skag.is_empty(), "AnimTree_SkagPup must extract cooked LookAt controls");
    verify_skeleton_lookat_accuracy(
        "Ice_P SkagPup (Cooked AnimTree_SkagPup)",
        &skag_skel,
        &skag_skel.bind,
        &cooked_skag,
        "Head",
        [1.0, 0.0, 0.0],
        2.0,
    );

    // 5. Real Claptrap stateful StoryActorLayer: 360-deg behind-the-back smoothness +
    //    IntroDig -> IntroSpeech -> Move -> Wave -> Idle -> EyeRip crossfade + exact notifies!
    let mut layer = StoryActorLayer::new();
    layer.ingest_loaded_cast(glacial_cast);
    let mut ct_inst = StoryActorDrawInstance::new(
        "claptrap_live",
        StoryActorArchetype::Claptrap,
        [43990.0, 31220.0, 7660.0],
        0.5,
    );
    ct_inst.anim_role = StoryAnimRole::Idle;

    let mut prev_fwd: Option<[f64; 3]> = None;
    let lens_idx = ct_skel
        .names
        .iter()
        .position(|n| n.eq_ignore_ascii_case("Bone_Lens"))
        .expect("Bone_Lens");
    for step in 0..=180 {
        let deg = f64::from(step) * 2.0;
        ct_inst.anim_time_sec = (step as f32) / 60.0;
        let target = target_at_angles_in_world(
            ct_inst.feet_pos_uu,
            ct_inst.yaw_rad,
            90.0,
            deg,
            10.0,
            220.0,
        );
        layer.set_actor_look_at_target("claptrap_live", Some(target));
        let res = layer.evaluate_cpu_frame_with_bones(&[ct_inst.clone()], Some(1.0 / 60.0));
        let fwd = bone_axis_in_world(&res[0].1, &res[0].2[lens_idx], [1.0, 0.0, 0.0]);
        if let Some(prev) = prev_fwd {
            let jump = angle_deg_between(prev, fwd);
            assert!(
                jump < 10.0,
                "real Claptrap 360-deg sweep snapped by {jump:?} deg at {deg:?} deg"
            );
        }
        prev_fwd = Some(fwd);
    }

    // Real IntroDig -> IntroSpeech crossfade + non-duplicated notify count check!
    layer.set_actor_look_at_target("claptrap_live", None);
    let _ = layer.take_anim_notify_audio_events();
    ct_inst.anim_role = StoryAnimRole::IntroDig;
    ct_inst.anim_time_sec = 0.0;
    let _ = layer.evaluate_cpu_frame_with_bones(&[ct_inst.clone()], Some(0.0));
    let mut dig_notifies = 0usize;
    let mut t = 0.0f32;
    while t < 30.0 {
        t = (t + 0.05).min(30.02);
        ct_inst.anim_time_sec = t;
        let _ = layer.evaluate_cpu_frame_with_bones(&[ct_inst.clone()], Some(0.05));
        dig_notifies += layer.take_anim_notify_audio_events().len();
    }
    assert_eq!(dig_notifies, 5, "real IntroDig must fire all 5 notifies once");

    // Transition IntroDig -> IntroSpeech: smooth crossfade + all 14 notifies once!
    ct_inst.anim_role = StoryAnimRole::IntroSpeech;
    ct_inst.anim_time_sec = 0.0;
    let _ = layer.evaluate_cpu_frame_with_bones(&[ct_inst.clone()], Some(0.0));
    assert_eq!(
        layer.actor_crossfade_alpha("claptrap_live"),
        Some(0.0),
        "IntroDig -> IntroSpeech must start crossfade"
    );
    let mut speech_notifies = 0usize;
    let mut t2 = 0.0f32;
    while t2 < 27.15 {
        t2 = (t2 + 0.05).min(27.16);
        ct_inst.anim_time_sec = t2;
        let _ = layer.evaluate_cpu_frame_with_bones(&[ct_inst.clone()], Some(0.05));
        speech_notifies += layer.take_anim_notify_audio_events().len();
    }
    assert_eq!(
        speech_notifies, 14,
        "real IntroSpeech across crossfade must fire all 14 notifies without duplication"
    );
    println!(
        "[real_install Crossfade+Notifies] Claptrap IntroDig(5) -> IntroSpeech(14) smooth crossfade verified!"
    );
}
