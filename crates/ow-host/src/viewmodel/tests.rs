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
        vec![SkinnedMaterialSpec::flat([0.5, 0.5, 0.5])],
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

fn synthetic_solid_texture(rgba: [u8; 4], size: u32) -> TextureAsset {
    use ow_package::package::Package;
    use ow_package::props::NoArrayTypes;
    use ow_package::testkit::{PackageBuilder, words};

    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_A8R8G8B8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[1]));
    let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
    let bytes = size * size * 4;
    payload.extend(words(&[0, bytes, bytes, 0]));
    for _ in 0..(size * size) {
        payload.extend_from_slice(&bgra);
    }
    payload.extend(words(&[size, size]));
    b.add_export(class, "SynthTex", payload);
    let package = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
    read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new(".")).unwrap()
}

#[test]
fn native_hands_clips_play_switch_and_mask_phaselock_cleanly() {
    use ow_assets::animation::BoundClip;

    // Synthetic skeleton with Camera, R_Hand, R_Weapon_Bone, and L_Clavicle -> L_Hand.
    let bone = |name: &str, parent: Option<usize>, pos: [f32; 3]| {
        Bone::new(name, parent, BoneTransform::new([0.0, 0.0, 0.0, 1.0], pos))
    };
    let mesh = SkeletalMesh::new(
        vec![
            bone("Root", None, [0.0, 0.0, 0.0]),
            bone("Camera", Some(0), [0.0, 0.0, 165.0]),
            bone("R_Hand", Some(0), [30.0, 15.0, 145.0]),
            bone("R_Weapon_Bone", Some(2), [10.0, 0.0, 0.0]),
            bone("L_Clavicle", Some(0), [0.0, -15.0, 150.0]),
            bone("L_Hand", Some(4), [30.0, 0.0, -10.0]),
        ],
        vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat0".to_string()],
    );
    let make_clip = |name: &str, frames: usize, r_hand_x: f32, l_hand_z: f32| -> BoundClip {
        let tracks = mesh
            .bones
            .iter()
            .map(|b| {
                let mut t = b.bind.translation;
                if b.name == "R_Hand" {
                    t[0] = r_hand_x;
                } else if b.name == "L_Hand" {
                    t[2] = l_hand_z;
                }
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], t); frames])
            })
            .collect();
        BoundClip::new(name, 30.0, frames, tracks)
    };
    let make_add_clip = |name: &str, frames: usize, dx: f32| -> BoundClip {
        let tracks = mesh
            .bones
            .iter()
            .map(|b| {
                let t = if b.name == "R_Hand" { [dx, 0.0, 0.0] } else { [0.0; 3] };
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], t); frames])
            })
            .collect();
        BoundClip::new(name, 30.0, frames, tracks)
    };

    let mut native_clips = NativeHandsClips {
        by_family: DetMap::new(),
        unarmed_idle: None,
        unarmed_sprint: None,
        melee: None,
        // Phase_Lock_Lift puts R_Hand low (-99) and raises L_Hand (+25); Phase_Lock_Fail raises L_Hand (+15).
        phaselock_cast: Some(make_clip("Phase_Lock_Lift", 12, -99.0, 25.0)),
        phaselock_miss: Some(make_clip("Phase_Lock_Fail", 10, -80.0, 15.0)),
        anim_set_count: 3,
        sequence_count: 10,
    };
    native_clips.by_family.insert(
        WeaponFamily::Pistol,
        NativeWeaponClips {
            idle: Some(make_clip("Idle", 10, 42.0, -10.0)),
            fire: Some(NativeFireClip::Additive(make_add_clip("ADD_Fire_Recoil", 6, -5.0))),
            reload: Some(make_clip("Reload_Vladof", 12, 15.0, -25.0)),
            equip: Some(make_clip("Draw", 6, 20.0, -18.0)),
        },
    );
    native_clips.by_family.insert(
        WeaponFamily::Shotgun,
        NativeWeaponClips {
            idle: Some(make_clip("Idle", 10, 32.0, -14.0)),
            fire: Some(NativeFireClip::Full(make_clip("Fire", 6, 24.0, -14.0))),
            reload: Some(make_clip("Reload_Tediore", 12, 12.0, -28.0)),
            equip: Some(make_clip("Draw", 6, 18.0, -20.0)),
        },
    );

    let skel = Skeleton::new(&mesh).unwrap();
    let cam = mesh.bone_index("Camera").unwrap();
    let rh = mesh.bone_index("R_Hand").unwrap();
    let lh = mesh.bone_index("L_Hand").unwrap();
    let mut arms = Arms::from_native_clips(
        mesh,
        skel,
        TreeDef::empty("SynthTree"),
        ClipLibrary::new(),
        vec![[0.0, 0.0, 1.0]; 3],
        cam,
        native_clips,
    )
    .unwrap();
    assert!(!arms.is_procedural());
    assert!(arms.has_native_clips());

    // Pistol idle holds R_Hand at x=42.
    let p_idle = arms.advance_steps(1, 1.0 / 60.0).unwrap();
    assert!((p_idle.model[rh].translation[0] - 42.0).abs() < 1e-4);

    // Pistol additive fire recoil kicks R_Hand back toward 37 then returns to Idle.
    let active_fire = arms.trigger_action(ArmsAction::Fire).unwrap();
    assert_eq!(active_fire.clip.as_deref(), Some("ADD_Fire_Recoil"));
    let p_fire = arms.advance_steps(5, 1.0 / 60.0).unwrap();
    assert!(p_fire.model[rh].translation[0] < 39.0, "got {}", p_fire.model[rh].translation[0]);
    let _ = arms.advance_steps(20, 1.0 / 60.0).unwrap();
    assert_eq!(arms.action(), ArmsAction::Idle);

    // PhaselockCast plays full-pose Phase_Lock_Lift (matching AnimTree_PlayerHands' WeaponAction special move),
    // raising L_Hand prominently and returning cleanly to Idle after completion.
    let active_pl = arms.trigger_action(ArmsAction::PhaselockCast).unwrap();
    assert_eq!(active_pl.clip.as_deref(), Some("Phase_Lock_Lift"));
    let p_pl = arms.advance_steps(12, 1.0 / 60.0).unwrap();
    assert!(
        p_pl.model[lh].translation[2] > 165.0,
        "left hand must lift during Phase_Lock_Lift: got {:?}",
        p_pl.model[lh].translation
    );
    let _ = arms.advance_steps(30, 1.0 / 60.0).unwrap();
    assert_eq!(arms.action(), ArmsAction::Idle);
    let p_after_pl = arms.advance_steps(1, 1.0 / 60.0).unwrap();
    assert!(
        (p_after_pl.model[rh].translation[0] - 42.0).abs() < 1e-4,
        "right hand must return to Pistol idle after Phase_Lock_Lift: got {}",
        p_after_pl.model[rh].translation[0]
    );

    // PhaselockMiss plays full-pose Phase_Lock_Fail and returns cleanly to Pistol Idle.
    let active_miss = arms.trigger_action(ArmsAction::PhaselockMiss).unwrap();
    assert_eq!(active_miss.clip.as_deref(), Some("Phase_Lock_Fail"));
    let p_miss = arms.advance_steps(10, 1.0 / 60.0).unwrap();
    assert!(
        p_miss.model[lh].translation[2] > 155.0,
        "left hand must lift during Phase_Lock_Fail: got {:?}",
        p_miss.model[lh].translation
    );
    let _ = arms.advance_steps(30, 1.0 / 60.0).unwrap();
    assert_eq!(arms.action(), ArmsAction::Idle);
    let p_after_miss = arms.advance_steps(1, 1.0 / 60.0).unwrap();
    assert!(
        (p_after_miss.model[rh].translation[0] - 42.0).abs() < 1e-4,
        "right hand must return to Pistol idle after Phase_Lock_Fail: got {}",
        p_after_miss.model[rh].translation[0]
    );

    // Switching weapon family to Shotgun triggers Equip and settles into Shotgun Idle (R_Hand x=32).
    arms.set_weapon_family(WeaponFamily::Shotgun);
    let active_eq = arms.trigger_action(ArmsAction::Equip).unwrap();
    assert_eq!(active_eq.clip.as_deref(), Some("Draw"));
    let _ = arms.advance_steps(30, 1.0 / 60.0).unwrap();
    assert_eq!(arms.action(), ArmsAction::Idle);
    let p_shotgun = arms.advance_steps(1, 1.0 / 60.0).unwrap();
    assert!(
        (p_shotgun.model[rh].translation[0] - 32.0).abs() < 1e-4,
        "shotgun idle R_Hand x=32, got {}",
        p_shotgun.model[rh].translation[0]
    );
}

#[test]
fn compose_skinned_material_spec_wires_live_master_gun_params_and_family_detail_channel() {
    use crate::material::{MasterGunGpuParams, SkinnedMaterialResolved};

    let mut mg = MasterGunGpuParams::default();
    mg.enabled = true;
    mg.midtone_a = [0.8, 0.2, 0.1];
    mg.detail_channel = 3;

    let resolved = SkinnedMaterialResolved {
        base: Some("WEP_Materials.Master_Gun".to_string()),
        diffuse: Vec::new(),
        normal: Vec::new(),
        emissive: Vec::new(),
        diffuse_tint: [0.5, 0.5, 0.5],
        emissive_color: [0.0, 0.0, 0.0],
        constant_color: None,
        alpha_clip: None,
        named_textures: DetMap::new(),
        scalars: Vec::new(),
        vectors: Vec::new(),
        static_component_masks: Vec::new(),
        normal_texture: None,
        masks_texture: None,
        pattern_texture: None,
        decal_texture: Some(synthetic_solid_texture([255, 128, 0, 255], 2)),
        reflect_texture: Some(synthetic_solid_texture([128, 128, 128, 255], 2)),
        pattern_address: [crate::material::TexAddressMode::Wrap; 2],
        decal_address: [crate::material::TexAddressMode::Clamp; 2],
        master_gun_params: Some(mg),
    };

    let spec = compose_skinned_material_spec(
        &resolved,
        Some(WeaponFamily::Shotgun),
        WEAPON_FALLBACK_COLOR,
        Some(synthetic_solid_texture([200, 200, 200, 255], 2)),
        Some(synthetic_solid_texture([128, 128, 255, 255], 2)),
        None,
        Some(synthetic_solid_texture([255, 0, 0, 255], 2)),
        Some(synthetic_solid_texture([64, 128, 255, 255], 2)),
    );
    let out_mg = spec.master_gun.expect("live GPU MasterGunGpuParams must be preserved");
    assert!(out_mg.enabled);
    assert_eq!(out_mg.detail_channel, 1, "Shotgun uses G channel (1)");
    assert_eq!(out_mg.midtone_a, [0.8, 0.2, 0.1]);
    assert_eq!(spec.base.diffuse_tint, [1.0, 1.0, 1.0]);
    assert!(spec.base.diffuse.is_some());
    assert!(spec.base.normal.is_some());
    assert!(spec.masks.is_some());
    assert!(spec.pattern.is_some());
    assert!(spec.decal.is_some());
    assert!(spec.reflect.is_some());
    assert_eq!(spec.decal_address, [crate::material::TexAddressMode::Clamp; 2]);

    // When `p_WeapClassSelect` already chose a channel (0..=2), family fallback does NOT overwrite it.
    let mut resolved_static = resolved.clone();
    resolved_static.master_gun_params.as_mut().unwrap().detail_channel = 2;
    let spec_static = compose_skinned_material_spec(
        &resolved_static,
        Some(WeaponFamily::AssaultRifle),
        WEAPON_FALLBACK_COLOR,
        None,
        None,
        None,
        None,
        None,
    );
    assert_eq!(spec_static.master_gun.unwrap().detail_channel, 2);

    // Non-weapon (e.g. Maya Siren arms) keeps normal map and diffuse tint without enabling Master_Gun.
    let arms_spec = compose_skinned_material_spec(
        &resolved,
        None,
        SKIN_COLOR,
        Some(synthetic_solid_texture([210, 170, 150, 255], 2)),
        Some(synthetic_solid_texture([128, 128, 255, 255], 2)),
        None,
        None,
        None,
    );
    assert!(arms_spec.master_gun.is_none());
    assert!(arms_spec.base.normal.is_some());
    assert_eq!(arms_spec.base.diffuse_tint, [0.5, 0.5, 0.5]);
}

#[test]
fn multi_section_weapon_skin_overrides_master_gun_sections_but_keeps_scope_lens() {
    assert!(should_apply_weapon_skin_to_section(0, "None", false));
    assert!(should_apply_weapon_skin_to_section(1, "None", false));
    assert!(should_apply_weapon_skin_to_section(
        1,
        "Common_GunMaterials.Materials.Pistol.Mati_DahlUncommon",
        true
    ));
    assert!(!should_apply_weapon_skin_to_section(
        1,
        "Weap_Sights.Materials.Mat_ScopeGlass",
        false
    ));
}

#[test]
fn part_vector_overrides_propagate_emissive_color_and_weapon_ink_strength() {
    use crate::anim::gpu::{DEFAULT_SKINNED_INK_STRENGTH, DEFAULT_WEAPON_INK_STRENGTH};
    use crate::material::{MasterGunGpuParams, SkinnedMaterialResolved, TexAddressMode};

    let mut resolved = SkinnedMaterialResolved {
        base: Some("Common_Materials.Weapons.Master_Gun".to_string()),
        diffuse: Vec::new(),
        normal: Vec::new(),
        emissive: Vec::new(),
        diffuse_tint: [1.0, 1.0, 1.0],
        emissive_color: [0.0, 0.0, 0.0],
        constant_color: None,
        alpha_clip: None,
        named_textures: DetMap::new(),
        scalars: vec![("p_EmissiveScale".to_string(), 1.0)],
        vectors: vec![("p_EmissiveColor".to_string(), [0.0, 0.0, 0.0, 1.0])],
        static_component_masks: Vec::new(),
        normal_texture: None,
        masks_texture: None,
        pattern_texture: None,
        decal_texture: None,
        reflect_texture: None,
        pattern_address: [TexAddressMode::Wrap; 2],
        decal_address: [TexAddressMode::Wrap; 2],
        master_gun_params: Some(MasterGunGpuParams {
            enabled: true,
            ..MasterGunGpuParams::default()
        }),
    };

    // Case-insensitive overwrite applies Fire elemental p_EmissiveColor while ignoring non-finite overrides.
    apply_part_vector_overrides(
        &mut resolved,
        &[
            ("p_emissivecolor".to_string(), [4.02, 0.27, 0.0, 1.0]),
            ("p_DColor".to_string(), [f32::NAN, 0.5, 0.5, 1.0]),
        ],
    );
    let mg = resolved.master_gun_params.expect("master_gun_params refreshed");
    assert_eq!(mg.emissive_color, [4.02, 0.27, 0.0]);
    assert_eq!(mg.diffuse_scale, 0.50);

    let weapon_spec = compose_skinned_material_spec(
        &resolved,
        Some(WeaponFamily::Pistol),
        WEAPON_FALLBACK_COLOR,
        None,
        Some(synthetic_solid_texture([128, 128, 255, 255], 2)),
        None,
        None,
        None,
    );
    assert_eq!(weapon_spec.master_gun.unwrap().emissive_color, [4.02, 0.27, 0.0]);
    assert_eq!(weapon_spec.ink_strength, DEFAULT_WEAPON_INK_STRENGTH);

    let arms_spec = compose_skinned_material_spec(
        &resolved,
        None,
        SKIN_COLOR,
        None,
        None,
        None,
        None,
        None,
    );
    assert!(arms_spec.master_gun.is_none());
    assert_eq!(arms_spec.ink_strength, DEFAULT_SKINNED_INK_STRENGTH);
}

#[test]
#[ignore = "requires local Borderlands 2 installation"]
fn real_install_loads_phaselock_fail_clip_in_arms_layer() {
    use std::path::PathBuf;
    use ow_assets::anim_seq::load_siren_hands_anim_sets;
    use ow_assets::skeletal_lods::lod0_to_skeletal_mesh;
    use ow_package::package::Package;

    let root = std::env::var_os("OPENWILLOW_BL2")
        .or_else(|| std::env::var_os("OW_BL2_ROOT"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
    let cooked = ow_core::install::cooked_or_join(&root).expect("cooked dir");
    let siren_upk = ow_core::install::resolve_or_join(&cooked, SIREN_STREAMING_PACKAGE).expect("siren upk");
    let pkg = Package::load(&siren_upk).expect("load GD_Siren_Streaming_SF.upk");
    let hands_idx = (1..=pkg.exports.len())
        .filter_map(|i| i32::try_from(i).ok())
        .find(|&exp| {
            let cls = pkg
                .object(exp)
                .ok()
                .and_then(|e| if e.class != 0 { pkg.path_of(e.class).ok() } else { None })
                .unwrap_or_default();
            cls.ends_with("SkeletalMesh")
                && pkg.path_of(exp).is_ok_and(|p| p.eq_ignore_ascii_case(SIREN_HANDS_PATH))
        })
        .expect("Char_Siren.Hands_Siren export");
    let native = lod0_to_skeletal_mesh(&pkg, hands_idx).expect("decode Hands_Siren");
    let skeleton = Skeleton::new(&native.mesh).expect("skeleton");
    let camera_bone = native.mesh.bone_index(CAMERA_BONE).expect("Camera bone");

    let sets = load_siren_hands_anim_sets(&cooked).expect("load_siren_hands_anim_sets");
    let clips = build_native_hands_clips(&native.mesh, &sets);
    let lift = clips.phaselock_cast.as_ref().expect("Phase_Lock_Lift must bind");
    let fail = clips.phaselock_miss.as_ref().expect("Phase_Lock_Fail must bind");
    assert_eq!(lift.name, "Phase_Lock_Lift");
    assert_eq!(lift.frame_count, 26);
    assert_eq!(fail.name, "Phase_Lock_Fail");
    assert_eq!(fail.frame_count, 16);
    assert!((fail.frame_rate - 30.0).abs() < 0.05);
    let fail_dur = fail.frame_count as f64 / f64::from(fail.frame_rate);
    assert!((fail_dur - 0.533_333).abs() < 0.005, "expected ~0.533 s, got {fail_dur}");

    let lift_dur = lift.frame_count as f64 / f64::from(lift.frame_rate);
    eprintln!(
        "real-install ArmsLayer: {} sets, {} seqs, Phase_Lock_Lift=true ({} frames / {}s), Phase_Lock_Fail=true ({} frames / {}s)",
        clips.anim_set_count,
        clips.sequence_count,
        lift.frame_count,
        ow_core::fmt::fmt_f(lift_dur, 3),
        fail.frame_count,
        ow_core::fmt::fmt_f(fail_dur, 3),
    );

    let arms = Arms::from_native_clips(
        native.mesh,
        skeleton,
        TreeDef::empty("GD_PlayerShared.Character.AnimTree_PlayerHands"),
        ClipLibrary::new(),
        native.normals,
        camera_bone,
        clips,
    )
    .expect("Arms::from_native_clips");
    let mut layer = ArmsLayer::new(arms);
    assert!(layer.has_native_clips());
    assert!(!layer.is_procedural());

    let active = layer.trigger_action(ArmsAction::PhaselockMiss).expect("trigger PhaselockMiss");
    assert_eq!(active.action, ArmsAction::PhaselockMiss);
    assert_eq!(active.clip.as_deref(), Some("Phase_Lock_Fail"));

    // Mid-clip (~0.25 s): still playing Phase_Lock_Fail with finite transforms.
    let mid = layer.arms_mut().advance_steps(15, 1.0 / 60.0).expect("advance mid");
    assert_eq!(layer.action(), ArmsAction::PhaselockMiss);
    assert!(mid.model.iter().all(|m| m.translation.iter().all(|v| v.is_finite())));

    // Past 0.533 s (~0.75 s total): automatically settles back to Idle.
    let _end = layer.arms_mut().advance_steps(30, 1.0 / 60.0).expect("advance end");
    assert_eq!(layer.action(), ArmsAction::Idle);
}

#[test]
fn build_native_hands_clips_prefers_additive_fire_recoil_with_full_fire_fallback() {
    use ow_assets::animation::read_psa;

    let mesh = synthetic_arms_mesh();
    let track_bones: Vec<&str> = mesh.bones.iter().map(|b| b.name.as_str()).collect();

    let fixed_str = |s: &str, len: usize| -> Vec<u8> {
        let mut buf = vec![0u8; len];
        let b = s.as_bytes();
        buf[..b.len().min(len)].copy_from_slice(&b[..b.len().min(len)]);
        buf
    };
    let push_chunk = |out: &mut Vec<u8>, tag: &str, ver: u32, rec_size: i32, count: i32, body: &[u8]| {
        out.extend_from_slice(&fixed_str(tag, 20));
        out.extend_from_slice(&ver.to_le_bytes());
        out.extend_from_slice(&rec_size.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(body);
    };
    let make_psa = |seq_names: &[&str]| -> AnimSet {
        let mut psa = Vec::new();
        push_chunk(&mut psa, "ANIMHEAD", 20100422, 0, 0, &[]);
        let mut bones_body = Vec::new();
        for &bname in &track_bones {
            bones_body.extend_from_slice(&fixed_str(bname, 64));
            bones_body.extend_from_slice(&[0u8; 56]);
        }
        push_chunk(&mut psa, "BONENAMES", 0, 120, track_bones.len() as i32, &bones_body);

        let frames = 2i32;
        let nbones = track_bones.len() as i32;
        let mut info_body = Vec::new();
        for (i, &sname) in seq_names.iter().enumerate() {
            info_body.extend_from_slice(&fixed_str(sname, 64));
            info_body.extend_from_slice(&fixed_str("None", 64));
            info_body.extend_from_slice(&nbones.to_le_bytes());
            info_body.extend_from_slice(&0i32.to_le_bytes());
            info_body.extend_from_slice(&0i32.to_le_bytes());
            info_body.extend_from_slice(&(frames * nbones).to_le_bytes());
            info_body.extend_from_slice(&0.0f32.to_le_bytes());
            info_body.extend_from_slice(&(frames as f32).to_le_bytes());
            info_body.extend_from_slice(&30.0f32.to_le_bytes());
            info_body.extend_from_slice(&0i32.to_le_bytes());
            info_body.extend_from_slice(&((i as i32) * frames).to_le_bytes());
            info_body.extend_from_slice(&frames.to_le_bytes());
        }
        push_chunk(&mut psa, "ANIMINFO", 0, 168, seq_names.len() as i32, &info_body);

        let total_keys = seq_names.len() * (frames as usize) * track_bones.len();
        let mut keys_body = Vec::with_capacity(total_keys * 32);
        for _ in 0..total_keys {
            for f in [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0] {
                keys_body.extend_from_slice(&f.to_le_bytes());
            }
        }
        push_chunk(&mut psa, "ANIMKEYS", 0, 32, total_keys as i32, &keys_body);
        push_chunk(&mut psa, "SCALEKEYS", 0, 16, 0, &[]);
        read_psa(&psa).expect("valid synthetic psa")
    };

    // Shotgun set with BOTH `Fire` and `ADD_Fire_Recoil` must prefer `ADD_Fire_Recoil` (Additive).
    let shotgun_set = make_psa(&["Idle", "Fire", "ADD_Fire_Recoil"]);
    // Pistol set with only full `Fire` must fall back cleanly to `NativeFireClip::Full("Fire")`.
    let pistol_full_only = make_psa(&["Idle", "Fire"]);

    let clips = build_native_hands_clips(
        &mesh,
        &[
            ("Anim_1st_Person.1st_Person_Shotgun".to_string(), shotgun_set),
            ("Anim_1st_Person.1st_Person_Pistol".to_string(), pistol_full_only),
        ],
    );
    match clips.fire_for(WeaponFamily::Shotgun) {
        Some(NativeFireClip::Additive(c)) => assert_eq!(c.name, "ADD_Fire_Recoil"),
        other => panic!("expected Additive ADD_Fire_Recoil for Shotgun, got {other:?}"),
    }
    match clips.fire_for(WeaponFamily::Pistol) {
        Some(NativeFireClip::Full(c)) => assert_eq!(c.name, "Fire"),
        other => panic!("expected Full Fire fallback for Pistol, got {other:?}"),
    }
}

#[test]
#[ignore = "requires local Borderlands 2 installation"]
fn real_install_verifies_pistol_and_weapon_fire_animations_stay_bounded() {
    use std::path::PathBuf;
    use ow_assets::anim_seq::load_siren_hands_anim_sets;
    use ow_assets::skeletal_lods::lod0_to_skeletal_mesh;
    use ow_core::fmt::fmt_f;
    use ow_core::num::atan2_f64;
    use ow_package::package::Package;

    let root = std::env::var_os("OPENWILLOW_BL2")
        .or_else(|| std::env::var_os("OW_BL2_ROOT"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
    let cooked = ow_core::install::cooked_or_join(&root).expect("cooked dir");
    let siren_upk = ow_core::install::resolve_or_join(&cooked, SIREN_STREAMING_PACKAGE).expect("siren upk");
    let pkg = Package::load(&siren_upk).expect("load GD_Siren_Streaming_SF.upk");
    let hands_idx = pkg
        .find_export(SIREN_HANDS_PATH)
        .expect("find_export")
        .expect("Char_Siren.Hands_Siren export");
    let native = lod0_to_skeletal_mesh(&pkg, hands_idx).expect("decode Hands_Siren");
    let skeleton = Skeleton::new(&native.mesh).expect("skeleton");
    let camera_bone = native.mesh.bone_index(CAMERA_BONE).expect("Camera bone");
    let wb_idx = native.mesh.bone_index("R_Weapon_Bone").expect("R_Weapon_Bone");
    let rh_idx = native.mesh.bone_index("R_Hand").expect("R_Hand");
    let lh_idx = native.mesh.bone_index("L_Hand").expect("L_Hand");

    let sets = load_siren_hands_anim_sets(&cooked).expect("load_siren_hands_anim_sets");
    let clips = build_native_hands_clips(&native.mesh, &sets);

    for fam in [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ] {
        match clips.fire_for(fam) {
            Some(NativeFireClip::Additive(c)) => assert_eq!(c.name, "ADD_Fire_Recoil"),
            other => panic!("expected Additive ADD_Fire_Recoil for {fam:?}, got {other:?}"),
        }
    }

    let mut arms = Arms::from_native_clips(
        native.mesh,
        skeleton,
        TreeDef::empty("GD_PlayerShared.Character.AnimTree_PlayerHands"),
        ClipLibrary::new(),
        native.normals,
        camera_bone,
        clips,
    )
    .expect("Arms::from_native_clips");

    let view_rel = |p: &Pose, bidx: usize| {
        let inv_cam = crate::anim::math::rigid_inverse(&p.model[camera_bone]);
        p.model[bidx].then(&inv_cam)
    };
    let dist3 = |a: [f64; 3], b: [f64; 3]| {
        let dx = a[0] - b[0];
        let dy = a[1] - b[1];
        let dz = a[2] - b[2];
        sqrt_f64(dx * dx + dy * dy + dz * dz)
    };
    let yaw_deg_of = |fwd: [f64; 3]| atan2_f64(fwd[1], fwd[0]).to_degrees();
    let pitch_deg_of = |fwd: [f64; 3]| {
        let horiz = sqrt_f64(fwd[0] * fwd[0] + fwd[1] * fwd[1]);
        atan2_f64(fwd[2], horiz).to_degrees()
    };

    let families = [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ];
    for fam in families {
        arms.set_weapon_family(fam);
        let idle = arms.advance_steps(30, 1.0 / 60.0).expect("settle idle");
        let idle_wb = view_rel(&idle, wb_idx);
        let idle_rh = view_rel(&idle, rh_idx);
        let idle_lh = view_rel(&idle, lh_idx);
        let idle_grip = dist3(idle_lh.translation, idle_rh.translation);
        let idle_yaw = yaw_deg_of(idle_wb.rows[0]);
        let idle_pitch = pitch_deg_of(idle_wb.rows[0]);

        let active = arms.trigger_action(ArmsAction::Fire).expect("trigger Fire");
        assert_eq!(active.action, ArmsAction::Fire);
        assert_eq!(active.clip.as_deref(), Some("ADD_Fire_Recoil"));

        let mut min_dwb_x = 0.0f64;
        let mut max_dwb_mag = 0.0f64;
        let mut max_drh_mag = 0.0f64;
        let mut max_grip_err = 0.0f64;
        let mut max_abs_yaw_delta = 0.0f64;
        let mut max_pitch_delta = 0.0f64;

        let max_ticks = if fam == WeaponFamily::Launcher { 220 } else { 60 };
        for _ in 0..max_ticks {
            let p = arms.advance_steps(1, 1.0 / 60.0).expect("step fire");
            for m in &p.model {
                assert!(m.is_finite(), "non-finite bone transform during {fam:?} Fire");
            }
            let wb = view_rel(&p, wb_idx);
            let rh = view_rel(&p, rh_idx);
            let lh = view_rel(&p, lh_idx);
            let dwb_x = wb.translation[0] - idle_wb.translation[0];
            let dwb_mag = dist3(wb.translation, idle_wb.translation);
            let drh_mag = dist3(rh.translation, idle_rh.translation);
            let grip_err = (dist3(lh.translation, rh.translation) - idle_grip).abs();
            let yaw_delta = (yaw_deg_of(wb.rows[0]) - idle_yaw).abs();
            let pitch_delta = pitch_deg_of(wb.rows[0]) - idle_pitch;

            min_dwb_x = min_dwb_x.min(dwb_x);
            max_dwb_mag = max_dwb_mag.max(dwb_mag);
            max_drh_mag = max_drh_mag.max(drh_mag);
            max_grip_err = max_grip_err.max(grip_err);
            max_abs_yaw_delta = max_abs_yaw_delta.max(yaw_delta);
            max_pitch_delta = max_pitch_delta.max(pitch_delta);
        }

        eprintln!(
            "  [OK] {:?}: clip=ADD_Fire_Recoil min_dWB_x={}uu max_dWB={}uu max_dRH={}uu max_grip_err={}uu max_|dyaw|={}deg max_dpitch={}deg final={}",
            fam,
            fmt_f(min_dwb_x, 2),
            fmt_f(max_dwb_mag, 2),
            fmt_f(max_drh_mag, 2),
            fmt_f(max_grip_err, 3),
            fmt_f(max_abs_yaw_delta, 2),
            fmt_f(max_pitch_delta, 2),
            arms.action().label(),
        );

        assert_eq!(arms.action(), ArmsAction::Idle, "{fam:?} must return to Idle");
        assert!(
            min_dwb_x < -5.0,
            "{fam:?} must exhibit genuine kickback recoil (-X), got min_dWB_x={min_dwb_x}"
        );
        assert!(
            max_dwb_mag <= 35.0 && max_drh_mag <= 30.0,
            "{fam:?} recoil displacement out of bounds: max_dWB={max_dwb_mag}, max_dRH={max_drh_mag}"
        );
        assert!(
            max_grip_err <= 1.5,
            "{fam:?} two-hand grip detached during Fire: max_grip_err={max_grip_err} uu"
        );
        assert!(
            max_abs_yaw_delta <= 2.0,
            "{fam:?} gun twisted sideways during Fire: max_|dyaw|={max_abs_yaw_delta} deg"
        );
    }

    // Verify rapid re-trigger on Pistol stays smoothly bounded with zero grip detachment or idle pop.
    arms.set_weapon_family(WeaponFamily::Pistol);
    let idle = arms.advance_steps(30, 1.0 / 60.0).expect("settle pistol idle");
    let idle_rh = view_rel(&idle, rh_idx);
    let idle_lh = view_rel(&idle, lh_idx);
    let idle_grip = dist3(idle_lh.translation, idle_rh.translation);
    for _shot in 0..4 {
        arms.trigger_action(ArmsAction::Fire).expect("rapid fire");
        for _tick in 0..6 {
            let p = arms.advance_steps(1, 1.0 / 60.0).expect("rapid step");
            let rh = view_rel(&p, rh_idx);
            let lh = view_rel(&p, lh_idx);
            let grip_err = (dist3(lh.translation, rh.translation) - idle_grip).abs();
            assert!(grip_err <= 1.5, "rapid pistol fire grip_err={grip_err}");
        }
    }
    let _ = arms.advance_steps(50, 1.0 / 60.0).expect("settle after rapid fire");
    assert_eq!(arms.action(), ArmsAction::Idle);
}

#[test]
fn compose_skinned_material_spec_forwards_weapon_specular_metallic_and_satin_arms_defaults() {
    use crate::anim::gpu::{
        DEFAULT_SKINNED_INK_STRENGTH, DEFAULT_SKINNED_RIM_STRENGTH, DEFAULT_SKINNED_SPECULAR_INTENSITY,
        DEFAULT_SKINNED_SPECULAR_POWER, DEFAULT_WEAPON_INK_STRENGTH, DEFAULT_WEAPON_RIM_STRENGTH,
        DEFAULT_WEAPON_SPECULAR_INTENSITY,
    };
    use crate::material::{MasterGunGpuParams, SkinnedMaterialResolved, TexAddressMode};

    let make_resolved = |mg: Option<MasterGunGpuParams>, scalars: Vec<(String, f32)>| SkinnedMaterialResolved {
        base: Some("Common_Materials.Weapons.Master_Gun".to_string()),
        diffuse: Vec::new(),
        normal: Vec::new(),
        emissive: Vec::new(),
        diffuse_tint: [1.0, 1.0, 1.0],
        emissive_color: [0.0, 0.0, 0.0],
        constant_color: None,
        alpha_clip: None,
        named_textures: DetMap::new(),
        scalars,
        vectors: Vec::new(),
        static_component_masks: Vec::new(),
        normal_texture: None,
        masks_texture: None,
        pattern_texture: None,
        decal_texture: None,
        reflect_texture: None,
        pattern_address: [TexAddressMode::Wrap; 2],
        decal_address: [TexAddressMode::Wrap; 2],
        master_gun_params: mg,
    };

    // 1. All 6 weapon families with Master_Gun get metallic Fresnel, calibrated specular, BL2 rim, and weapon ink.
    let mg_default = MasterGunGpuParams {
        enabled: true,
        spec_power: 32.0,
        reflect_color_scale: 1.0,
        ..MasterGunGpuParams::default()
    };
    let resolved_default = make_resolved(Some(mg_default), Vec::new());
    for family in [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::Shotgun,
        WeaponFamily::AssaultRifle,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ] {
        let spec = compose_skinned_material_spec(
            &resolved_default,
            Some(family),
            WEAPON_FALLBACK_COLOR,
            None,
            None,
            None,
            None,
            None,
        );
        assert_eq!(spec.ink_strength, DEFAULT_WEAPON_INK_STRENGTH);
        assert_eq!(spec.specular_intensity, DEFAULT_WEAPON_SPECULAR_INTENSITY);
        assert_eq!(spec.specular_power, 32.0);
        assert!(spec.metallic >= 0.80, "Master_Gun metallic should gleam for {family:?}: {}", spec.metallic);
        assert_eq!(spec.rim_strength, DEFAULT_WEAPON_RIM_STRENGTH);
    }

    // 2. Explicit MIC scalar overrides (`p_SpecularIntensity`, `p_SpecPower`) propagate cleanly.
    let resolved_override = make_resolved(
        Some(mg_default),
        vec![
            ("p_SpecularIntensity".to_string(), 0.92),
            ("p_SpecPower".to_string(), 64.0),
        ],
    );
    let spec_ov = compose_skinned_material_spec(
        &resolved_override,
        Some(WeaponFamily::SniperRifle),
        WEAPON_FALLBACK_COLOR,
        None,
        None,
        None,
        None,
        None,
    );
    assert!((spec_ov.specular_intensity - 0.92).abs() < 1e-6);
    assert!((spec_ov.specular_power - 64.0).abs() < 1e-6);
    assert!(
        (spec_ov.master_gun.expect("master_gun present").spec_power - 64.0).abs() < 1e-6,
        "p_SpecPower override must also update MasterGunGpuParams::spec_power for GPU shading"
    );

    // 3. Non-Master_Gun weapon sections (scopes/sights) receive crisp optic steel specular & weapon ink.
    let resolved_scope = make_resolved(None, Vec::new());
    let spec_scope = compose_skinned_material_spec(
        &resolved_scope,
        Some(WeaponFamily::AssaultRifle),
        WEAPON_FALLBACK_COLOR,
        None,
        None,
        None,
        None,
        None,
    );
    assert!(spec_scope.master_gun.is_none());
    assert_eq!(spec_scope.ink_strength, DEFAULT_WEAPON_INK_STRENGTH);
    assert!(spec_scope.metallic >= 0.45);
    assert_eq!(spec_scope.rim_strength, DEFAULT_WEAPON_RIM_STRENGTH);

    // 4. Maya's arms / character sections stay softly satin dielectric (metallic == 0.0, never plastic).
    let spec_arms = compose_skinned_material_spec(
        &resolved_scope,
        None,
        SKIN_COLOR,
        None,
        None,
        None,
        None,
        None,
    );
    assert_eq!(spec_arms.ink_strength, DEFAULT_SKINNED_INK_STRENGTH);
    assert_eq!(spec_arms.specular_intensity, DEFAULT_SKINNED_SPECULAR_INTENSITY);
    assert_eq!(spec_arms.specular_power, DEFAULT_SKINNED_SPECULAR_POWER);
    assert_eq!(spec_arms.metallic, 0.0);
    assert_eq!(spec_arms.rim_strength, DEFAULT_SKINNED_RIM_STRENGTH);
}

#[test]
fn wave32_firing_glow_impulse_rejects_non_finite_delay_and_scale_hazards() {
    let mut glow = FiringGlowImpulse::for_manufacturer(Some("Maliwan"), 1.0);
    glow.on_shot();
    assert!(glow.emissive_scale() > 1.0);
    // Corrupt public fields with Inf/NaN to simulate hostile caller mutation.
    glow.decay_delay_remaining_s = f32::INFINITY;
    glow.final_glow_scale = f32::NAN;
    assert!(glow.emissive_scale().is_finite());
    let updated = glow.tick(0.05);
    assert!(updated.is_some());
    assert!(glow.decay_delay_remaining_s.is_finite());
    assert!(glow.emissive_scale().is_finite());
    // Must continue decaying cleanly to baseline 1.0 rather than freezing on Inf delay.
    for _ in 0..40 {
        let _ = glow.tick(0.05);
    }
    assert!((glow.emissive_scale() - 1.0).abs() < 1e-5);
}

#[test]
fn wave32_muzzle_flash_and_elemental_barrel_glow_anchors_are_finite_and_oriented() {
    let assembled = synthetic_weapon_assembled();
    let slot = WeaponVisualSlot::from_assembled("Maliwan Pistol", WeaponFamily::Pistol, assembled, Vec::new())
        .expect("slot");
    let view = ViewPose {
        eye: [100.0, 200.0, 64.0],
        rotation: Rotator::default(),
        fly: false,
    };
    let mut visuals = LoadoutVisuals::new(vec![Some(slot)]);
    *visuals.glow_impulse_mut() = FiringGlowImpulse::for_manufacturer(Some("Maliwan"), 1.0);
    let world = visuals
        .compute_weapon_world(&view, None, ([0.0; 3], [0.0; 3]))
        .expect("weapon world");
    let slot_anchor = visuals
        .active_slot()
        .expect("active slot")
        .muzzle_flash_anchor(&world)
        .expect("muzzle flash anchor");
    assert!(slot_anchor.from_cooked_socket);
    assert_eq!(slot_anchor.socket_name.as_deref(), Some("Muzzle"));
    assert!(slot_anchor.world_pos_uu.iter().all(|c| c.is_finite()));
    let fwd = slot_anchor.barrel_forward_world;
    let fwd_len = ow_core::num::sqrt_f64(
        f64::from(fwd[0]) * f64::from(fwd[0])
            + f64::from(fwd[1]) * f64::from(fwd[1])
            + f64::from(fwd[2]) * f64::from(fwd[2]),
    );
    assert!((fwd_len - 1.0).abs() < 1e-4, "barrel forward must be unit length, got {fwd_len}");
    assert!(
        slot_anchor.barrel_forward_world[0] > 0.9,
        "aligned barrel must point along +X forward, got {:?}",
        slot_anchor.barrel_forward_world
    );

    visuals.on_weapon_fired();
    let glow_anchor = visuals.active_elemental_barrel_glow_anchor(&view);
    assert!(glow_anchor.world_pos_uu.iter().all(|c| c.is_finite()));
    assert!(glow_anchor.emissive_scale > 1.0);
    assert!(glow_anchor.glow_intensity_0_to_1 > 0.0 && glow_anchor.glow_intensity_0_to_1 <= 1.0);

    // Non-finite view eye must degrade safely to finite fallback.
    let bad_view = ViewPose {
        eye: [f32::NAN, f32::INFINITY, 0.0],
        rotation: Rotator::default(),
        fly: false,
    };
    let bad_anchor = visuals.active_muzzle_flash_anchor(&bad_view);
    assert!(bad_anchor.world_pos_uu.iter().all(|c| c.is_finite()));
    assert!(bad_anchor.barrel_forward_world.iter().all(|c| c.is_finite()));
}

#[test]
fn wave32_melee_swing_and_phaselock_cast_offset_curves_are_smooth_and_bounded() {
    assert_eq!(evaluate_melee_swing_pose(0.0), ([0.0; 3], [0.0; 3]));
    assert_eq!(evaluate_melee_swing_pose(1.0), ([0.0; 3], [0.0; 3]));
    assert_eq!(evaluate_melee_swing_pose(f32::NAN), ([0.0; 3], [0.0; 3]));
    let mid_melee = evaluate_melee_swing_pose(0.5);
    assert!(mid_melee.0.iter().all(|c| c.is_finite()) && mid_melee.1.iter().all(|c| c.is_finite()));
    assert!(mid_melee.0[0] > 0.0, "melee mid-swing lunges forward");

    let dur = crate::anim::arms::PHASELOCK_CAST_CLIP_DURATION_SECS;
    assert_eq!(evaluate_phaselock_cast_offset(0.0, dur, false), ([0.0; 3], [0.0; 3]));
    assert_eq!(evaluate_phaselock_cast_offset(dur, dur, false), ([0.0; 3], [0.0; 3]));
    assert_eq!(evaluate_phaselock_cast_offset(f64::NAN, dur, false), ([0.0; 3], [0.0; 3]));
    let cast_mid = evaluate_phaselock_cast_offset(0.25, dur, false);
    let miss_mid = evaluate_phaselock_cast_offset(0.05, crate::anim::arms::PHASELOCK_MISS_CLIP_DURATION_SECS, true);
    assert!(cast_mid.0.iter().all(|c| c.is_finite()) && cast_mid.1.iter().all(|c| c.is_finite()));
    assert!(miss_mid.0.iter().all(|c| c.is_finite()) && miss_mid.1.iter().all(|c| c.is_finite()));
    assert!(cast_mid.0[1] > 0.0, "cast shifts held weapon slightly right while left hand casts");
}
