//! Synthetic unit tests for `crate::viewmodel` (AGENTS.md rule 9: no game payloads).

use ow_assets::gestalt_mesh::{
    DecodedGestaltDef, GestaltPartInfo, GestaltSocketMapping, filter_gestalt_mesh,
};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};
use ow_core::units::Rotator;

use super::*;
use crate::anim::arms::ArmsAction;
use crate::anim::pose::Skeleton;
use crate::frame::Affine;
use crate::loadout::WeaponFamily;
use crate::sim::ViewPose;

fn synthetic_arms_mesh() -> SkeletalMesh {
    let bone = |name: &str, parent: Option<usize>, pos: [f32; 3]| {
        Bone::new(name, parent, BoneTransform::new([0.0, 0.0, 0.0, 1.0], pos))
    };
    let bones = vec![
        bone("Root", None, [0.0, 0.0, 0.0]),
        bone("Camera", Some(0), [0.0, 0.0, 165.0]),
        bone("R_UpperArm", Some(0), [5.0, 15.0, 145.0]),
        bone("R_Forearm", Some(2), [0.0, 5.0, -25.0]),
        bone("R_Hand", Some(3), [0.0, 0.0, -24.0]),
        bone("R_Weapon_Bone", Some(4), [0.0, 0.0, 0.0]),
        bone("L_UpperArm", Some(0), [5.0, -15.0, 145.0]),
        bone("L_Forearm", Some(6), [0.0, -5.0, -25.0]),
        bone("L_Hand", Some(7), [0.0, 0.0, -24.0]),
    ];
    let v = |i: usize, p: [f32; 3]| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(0, 1.0)]);
    SkeletalMesh::new(
        bones,
        vec![v(0, [0.0, 0.0, 0.0]), v(1, [1.0, 0.0, 0.0]), v(2, [0.0, 1.0, 0.0])],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat0".to_string()],
    )
}

fn synthetic_weapon_assembled() -> AssembledGestaltMesh {
    let mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([1.0, -20.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([0.0, -20.0, 5.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["None".to_string()],
    );
    let base = NativeSkeletalMesh::new(
        mesh,
        vec![[0.0, 0.0, 1.0]; 3],
        vec!["None".to_string()],
        vec![SkeletalSocket::new(
            "Barrel_Muzzle",
            "Root",
            [0.0, -30.0, 10.0],
            Rotator::default(),
            [1.0, 1.0, 1.0],
        )],
        [0.0, -10.0, 2.5],
        [1.0, 10.0, 2.5],
    );
    let def = DecodedGestaltDef::new(
        1,
        Some("Test.Mesh".to_string()),
        vec![GestaltPartInfo::new("Barrel", 0, 0, 1)],
        Vec::new(),
        vec![GestaltSocketMapping::new("Barrel", "Muzzle", "Barrel_Muzzle")],
    );
    filter_gestalt_mesh(&base, &def, &["Barrel"]).expect("filter synthetic gestalt")
}

#[test]
fn weapon_bone_local_alignment_maps_neg_y_barrel_to_pos_x_forward_proper_rotation() {
    for family in [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
    ] {
        let a = weapon_bone_local_alignment(family);
        assert!(a.is_finite());
        // Determinant of 3x3 basis must be +1 (no mirroring).
        let r = a.rows;
        let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
            - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
        assert!((det - 1.0).abs() < 1e-4, "expected det=+1 for {family:?}, got {det}");
        // Local barrel point [0, -30, 0] should move ahead along +X.
        let p_origin = a.point([0.0, 0.0, 0.0]);
        let p_barrel = a.point([0.0, -30.0, 0.0]);
        assert!(
            p_barrel[0] - p_origin[0] > 29.0,
            "barrel -Y must map to +X forward for {family:?}: delta = {:?}",
            [p_barrel[0] - p_origin[0], p_barrel[1] - p_origin[1], p_barrel[2] - p_origin[2]]
        );
    }
}

#[test]
fn procedural_arms_pose_brings_hands_in_front_of_camera_and_phaselock_lifts_left_hand() {
    let mesh = synthetic_arms_mesh();
    let skel = Skeleton::new(&mesh).expect("skeleton");
    let cam = mesh.bone_index("Camera").unwrap();
    let rh = mesh.bone_index("R_Hand").unwrap();
    let lh = mesh.bone_index("L_Hand").unwrap();
    let wb = mesh.bone_index("R_Weapon_Bone").unwrap();

    let idle = evaluate_procedural_arms_pose(&skel, cam, 0.5, ArmsAction::Idle, 0.0, WeaponFamily::Pistol)
        .expect("idle pose");
    let cam_p = idle.model[cam].translation;
    let rh_p = idle.model[rh].translation;
    let wb_p = idle.model[wb].translation;
    assert!(rh_p[0] > cam_p[0] + 15.0, "right hand should be ahead of camera: {rh_p:?} vs {cam_p:?}");
    assert!(wb_p[0] > cam_p[0] + 15.0, "weapon bone should be ahead of camera: {wb_p:?} vs {cam_p:?}");

    let cast = evaluate_procedural_arms_pose(
        &skel,
        cam,
        0.5,
        ArmsAction::PhaselockCast,
        0.5,
        WeaponFamily::Pistol,
    )
    .expect("cast pose");
    assert!(
        cast.model[lh].translation[2] > idle.model[lh].translation[2] + 3.0,
        "Phaselock cast should visibly lift left hand: idle={:?}, cast={:?}",
        idle.model[lh].translation,
        cast.model[lh].translation
    );
}

#[test]
fn muzzle_world_position_resolves_through_weapon_alignment() {
    let assembled = synthetic_weapon_assembled();
    let slot = WeaponVisualSlot::from_assembled(
        "Synthetic Pistol",
        WeaponFamily::Pistol,
        assembled,
        vec![SkinnedMaterialInput::flat([0.5, 0.5, 0.5])],
    )
    .expect("slot");
    let visuals = LoadoutVisuals::new(vec![Some(slot)]);
    let view = ViewPose {
        eye: [100.0, 200.0, 300.0],
        rotation: Rotator::default(),
        fly: false,
    };
    let weapon_world = visuals
        .compute_weapon_world(&view, None, ([0.0; 3], [0.0; 3]))
        .expect("weapon world");
    let muzzle = visuals
        .active_slot()
        .unwrap()
        .muzzle_world_position(&weapon_world)
        .expect("muzzle");
    // Barrel socket at local [0, -30, 10] rotated +90 deg yaw moves +30 along +X ahead of weapon origin.
    assert!(muzzle[0] > view.eye[0] + 55.0, "muzzle should be ahead of eye: {muzzle:?}");
    assert!(muzzle.iter().all(|c| c.is_finite()));
}

#[test]
fn feel_local_affine_handles_finite_and_non_finite_inputs() {
    let shifted = feel_local_affine([-3.0, 1.5, -2.0], [0.1, -0.05, 0.02]);
    assert!(shifted.is_finite());
    assert!((shifted.translation[0] - (-3.0)).abs() < 1e-6);

    let fallback = feel_local_affine([f32::NAN, 0.0, 0.0], [0.0; 3]);
    assert_eq!(fallback, Affine::IDENTITY);
}
