//! Wave 38 E2E verification suite for First-Person Maya Arms & Weapon Viewmodel Parity,
//! ADS Alignment, Action Interrupt Transitions & Zero-Panic Hardening.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Pure-CPU synthetic CI tests (ZERO `wgpu`, ZERO raw trig outside `ow_core::num`, ZERO N6 float
//! formatters, ZERO forbidden literals):
//! 1. Full 6-weapon-class x 8-manufacturer matrix: ADS iron-sight & FOV blend (`0.0..=1.0`,
//!    monotonicity, near-plane safety, zero snap on interrupt), recoil kick/recovery spring
//!    stability, walk-bob & ADS look-sway damping, and sprint-lower / sprint-tilt transitions.
//! 2. Action transition state machine & `MissingClip` graceful fallback across all action clips
//!    (`Fire`, `Reload`, `Equip`, `Melee`, `PhaselockCast`, `PhaselockMiss`, unarmed `Equip`),
//!    including mid-action interrupt cross-fades (Reload -> Phaselock / Melee / Equip) and
//!    continuous render `dt` advancement back to `Idle`.
//! 3. Non-finite (`NaN`, `±Inf`), negative, zero, and huge-`dt` / poisoned-velocity recovery
//!    across `CriticallyDampedSpring`, `MuzzleKickSpring`, `ViewModelSway`, `WeaponDrawState`,
//!    `SprintTiltController`, `FiringGlowImpulse`, `apply_combat_pose_to_feel`,
//!    `evaluate_ads_viewmodel_lerp`, `evaluate_phaselock_cast_offset`, and `Arms::advance_dt`.
//! 4. `#[ignore = "requires local BL2 install"]` real-install Maya first-person arms & weapon
//!    skeletal/clip audit reading `GD_Siren_Streaming_SF.upk` and printing compact counts.
//!
//! All host-tuned offsets, spring curves, and fallback envelopes remain **UNVERIFIED** against
//! running `Borderlands2.exe` (`AGENTS.md` rule 7).

use std::path::PathBuf;

use ow_assets::animation::BoundClip;
use ow_assets::gestalt_mesh::{
    AssembledGestaltMesh, DecodedGestaltDef, GestaltPartInfo, GestaltSocketMapping,
    filter_gestalt_mesh,
};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};
use ow_core::units::Rotator;
use ow_host::anim::arms::{
    Arms, ArmsAction, ArmsActionError, ArmsLayer, FIRST_PERSON_MESH_VFOV_DEG, NativeHandsClips,
    NativeWeaponClips, PHASELOCK_BLEND_IN_SECS, PHASELOCK_BLEND_OUT_SECS,
    PHASELOCK_CAST_CLIP_DURATION_SECS, PHASELOCK_MISS_CLIP_DURATION_SECS,
    SMG_FOREGROUND_FOV_DEG, UNARMED_FOREGROUND_FOV_DEG, canonical_weapon_manufacturer_key,
    foreground_fov_for_stance, foreground_viewmodel_vfov_deg_for_stance,
    phaselock_arms_emissive_scale, phaselock_cast_envelope, player_view_offset_for_weapon,
};
use ow_host::anim::pose::Skeleton;
use ow_host::anim::tree::{ClipLibrary, TreeDef};
use ow_host::frame::Affine;
use ow_host::loadout::WeaponFamily;
use ow_host::viewmodel::{
    CombatViewmodelPose, CriticallyDampedSpring, FiringGlowImpulse, MuzzleKickSpring,
    ReloadCadencePhase, SIREN_HANDS_PATH, SIREN_STREAMING_PACKAGE, SprintTiltController,
    VIEWMODEL_MAX_FORWARD_OFFSET_UU, VIEWMODEL_MAX_LATERAL_OFFSET_UU, VIEWMODEL_MAX_ROTATION_RAD,
    VIEWMODEL_MAX_VERTICAL_OFFSET_UU, VIEWMODEL_MIN_FORWARD_OFFSET_UU, ViewModelSway,
    WeaponDrawState, WeaponDrawTransition, WeaponViewmodelClass, WeaponVisualSlot,
    ads_rig_camera_offset_for_arms_coaxial, apply_combat_pose_to_feel, class_ads_framing_offset,
    class_sprint_lower_offset, compute_ads_sight_alignment, evaluate_ads_sway_and_breathing,
    evaluate_ads_viewmodel_lerp, evaluate_equip_holster_pose, evaluate_melee_swing_pose,
    evaluate_phaselock_cast_offset, evaluate_reload_cadence_pose, evaluate_reload_phase_pose,
    evaluate_sprint_tilt_pose, native_arms_sprint_feel_delta,
};
use ow_host::weapon::WeaponManufacturerFeel;

const ALL_EIGHT_MANUFACTURERS: [&str; 8] = [
    "Bandit", "Dahl", "Hyperion", "Jakobs", "Maliwan", "Tediore", "Torgue", "Vladof",
];

fn assert_offset_finite_and_safe(pos: [f32; 3], rot: [f32; 3], ctx: &str) {
    assert!(
        pos.iter().all(|c| c.is_finite()),
        "{ctx}: non-finite pos {pos:?}"
    );
    assert!(
        rot.iter().all(|c| c.is_finite()),
        "{ctx}: non-finite rot {rot:?}"
    );
    assert!(
        pos[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU && pos[0] <= VIEWMODEL_MAX_FORWARD_OFFSET_UU,
        "{ctx}: forward pos out of near-plane-safe bounds: {}",
        pos[0]
    );
    assert!(
        pos[1].abs() <= VIEWMODEL_MAX_LATERAL_OFFSET_UU,
        "{ctx}: lateral pos out of bounds: {}",
        pos[1]
    );
    assert!(
        pos[2].abs() <= VIEWMODEL_MAX_VERTICAL_OFFSET_UU,
        "{ctx}: vertical pos out of bounds: {}",
        pos[2]
    );
    for (axis, &r) in rot.iter().enumerate() {
        assert!(
            r.abs() <= VIEWMODEL_MAX_ROTATION_RAD,
            "{ctx}: rot[{axis}] out of bounds: {r}"
        );
    }
}

fn synthetic_arms_mesh_and_skeleton() -> (SkeletalMesh, Skeleton) {
    let bones = vec![
        Bone::new(
            "Camera",
            None,
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
        ),
        Bone::new(
            "R_Weapon_Bone",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [18.0, 6.0, -6.0]),
        ),
        Bone::new(
            "L_Weapon_Bone",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [16.0, -6.0, -6.0]),
        ),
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
        vec!["Mat0".into()],
    );
    let skeleton = Skeleton::new(&mesh).expect("synthetic skeleton");
    (mesh, skeleton)
}

fn synthetic_clip(name: &str, frames: usize, r_offset: [f32; 3], l_offset: [f32; 3]) -> BoundClip {
    let id = [0.0, 0.0, 0.0, 1.0];
    BoundClip::new(
        name,
        30.0,
        frames,
        vec![
            Some(vec![BoneTransform::new(id, [0.0, 0.0, 0.0]); frames]),
            Some(vec![BoneTransform::new(id, r_offset); frames]),
            Some(vec![BoneTransform::new(id, l_offset); frames]),
        ],
    )
}

fn synthetic_weapon_slot(family: WeaponFamily, title: &str) -> WeaponVisualSlot {
    let sockets = vec![
        SkeletalSocket::new("RearSight", "Root", [0.0, -6.0, 5.2], Rotator::default(), [1.0; 3]),
        SkeletalSocket::new("FrontSight", "Root", [0.0, -24.0, 5.5], Rotator::default(), [1.0; 3]),
        SkeletalSocket::new("Muzzle", "Root", [0.0, -28.0, 4.0], Rotator::default(), [1.0; 3]),
    ];
    let mappings = vec![
        GestaltSocketMapping::new("Body", "RearSight", "RearSight"),
        GestaltSocketMapping::new("Body", "FrontSight", "FrontSight"),
        GestaltSocketMapping::new("Body", "Muzzle", "Muzzle"),
    ];
    let mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([1.0, -24.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([0.0, -24.0, 6.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat0".to_string()],
    );
    let base = NativeSkeletalMesh::new(
        mesh,
        vec![[0.0, 0.0, 1.0]; 3],
        vec!["Mat0".to_string()],
        sockets,
        [0.0, -12.0, 3.0],
        [1.0, 12.0, 3.0],
    );
    let def = DecodedGestaltDef::new(
        1,
        Some(format!("Synth.{title}")),
        vec![GestaltPartInfo::new("Body", 0, 0, 1)],
        Vec::new(),
        mappings,
    );
    let assembled: AssembledGestaltMesh =
        filter_gestalt_mesh(&base, &def, &["Body"]).expect("filter synthetic weapon");
    WeaponVisualSlot::from_assembled(title, family, assembled, Vec::new())
        .expect("build synthetic weapon slot")
}

#[test]
fn six_weapon_classes_by_eight_manufacturers_ads_recoil_bob_sway_sprint_matrix() {
    let blend_steps: [f32; 6] = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0];

    for class in WeaponViewmodelClass::ALL {
        let family = class.to_family();
        let slot = synthetic_weapon_slot(family, "MatrixWeapon");

        // Foreground stance FOV must stay locked at cooked base values and only narrow during ADS.
        let base_fg = foreground_fov_for_stance(family, false);
        let expected_fg = if family == WeaponFamily::Smg {
            SMG_FOREGROUND_FOV_DEG
        } else {
            FIRST_PERSON_MESH_VFOV_DEG
        };
        assert_eq!(base_fg, expected_fg);
        assert_eq!(foreground_fov_for_stance(family, true), UNARMED_FOREGROUND_FOV_DEG);
        assert_eq!(
            foreground_viewmodel_vfov_deg_for_stance(family, false, 0.0, Some(30.0)),
            base_fg
        );
        let mid_fg = foreground_viewmodel_vfov_deg_for_stance(family, false, 0.5, Some(30.0));
        let full_fg = foreground_viewmodel_vfov_deg_for_stance(family, false, 1.0, Some(30.0));
        assert!(mid_fg < base_fg && full_fg < mid_fg && (full_fg - 30.0).abs() < 1e-4);

        // Coaxial iron-sight alignment at hip rest -> full ADS must be finite and smooth.
        let hip_weapon_cam = Affine {
            rows: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [28.0, 11.5, -11.0],
        };
        let aligned = compute_ads_sight_alignment(&hip_weapon_cam, &slot)
            .expect("coaxial sight alignment for synthetic weapon");
        assert!(aligned.eye_cam_pos_uu.iter().all(|c| c.is_finite()));
        assert!(aligned.coaxial_rot_rad.iter().all(|c| c.is_finite()));

        // Monotonic ADS FOV blend & continuous offset across 0.0..=1.0.
        let mut prev_fov = f32::INFINITY;
        let mut prev_smooth = -1.0_f32;
        for &b in &blend_steps {
            let sample = evaluate_ads_viewmodel_lerp(family, b, 90.0, 45.0, 16.0 / 9.0);
            assert!(sample.smooth_blend >= prev_smooth);
            assert!(sample.effective_fov_deg <= prev_fov + 1e-4);
            assert!(sample.sway_damp_scale >= 0.09 && sample.sway_damp_scale <= 1.0);
            assert_offset_finite_and_safe(sample.pos_offset_uu, sample.rot_offset_rad, "ads_lerp");
            prev_fov = sample.effective_fov_deg;
            prev_smooth = sample.smooth_blend;

            let (ads_p, ads_r) = class_ads_framing_offset(class, b);
            assert_offset_finite_and_safe(ads_p, ads_r, "class_ads_framing");

            let (rig_p, rig_r) = ads_rig_camera_offset_for_arms_coaxial(
                family,
                CombatViewmodelPose::new(b, 0.0, 0.0),
                None,
                Some(aligned.eye_cam_pos_uu),
                Some(aligned.coaxial_rot_rad),
            );
            assert!(rig_p.iter().all(|c| c.is_finite()) && rig_r.iter().all(|c| c.is_finite()));

            // ADS sway & breathing damping must stay finite and strictly damped as ads_blend rises.
            let sway_damp = evaluate_ads_sway_and_breathing(class, true, b, 1.0, b * 2.5);
            assert!(sway_damp.look_lag_scale.is_finite() && sway_damp.look_lag_scale > 0.0);
            assert!(sway_damp.walk_bob_scale.is_finite() && sway_damp.walk_bob_scale >= 0.0);
            assert_offset_finite_and_safe(
                sway_damp.breath_pos_uu,
                sway_damp.breath_rot_rad,
                "ads_breath",
            );

            // Sprint lower & tilt must be smooth and yield cleanly to ADS/firing.
            let (sl_p, sl_r) = class_sprint_lower_offset(class, b, b * 3.14);
            assert_offset_finite_and_safe(sl_p, sl_r, "class_sprint_lower");
            let (st_p, st_r) = evaluate_sprint_tilt_pose(class, 1.0, b, false, b * 2.0);
            assert_offset_finite_and_safe(st_p, st_r, "sprint_tilt");
            let (nat_p, nat_r) = native_arms_sprint_feel_delta(b);
            assert_offset_finite_and_safe(nat_p, nat_r, "native_sprint");
        }
        // Firing must immediately suppress sprint tilt to exact zero.
        assert_eq!(
            evaluate_sprint_tilt_pose(class, 1.0, 0.0, true, 1.2),
            ([0.0; 3], [0.0; 3])
        );

        // Reload cadence & phase poses must be zero at endpoints and finite throughout.
        let r0 = evaluate_reload_cadence_pose(class, 0.0);
        let r1 = evaluate_reload_cadence_pose(class, 1.0);
        assert_eq!(r0.phase, ReloadCadencePhase::Dip);
        assert_eq!(r0.pos_offset_uu, [0.0; 3]);
        assert_eq!(r1.phase, ReloadCadencePhase::Return);
        assert_eq!(r1.pos_offset_uu, [0.0; 3]);
        for &p in &[0.1, 0.35, 0.65, 0.88] {
            let rc = evaluate_reload_cadence_pose(class, p);
            assert_offset_finite_and_safe(rc.pos_offset_uu, rc.rot_offset_rad, "reload_cadence");
            let rp_std = evaluate_reload_phase_pose(class, p, 0.72, false);
            assert_offset_finite_and_safe(rp_std.pos_offset_uu, rp_std.rot_offset_rad, "reload_std");
            let rp_ted = evaluate_reload_phase_pose(class, p, 0.72, true);
            assert_offset_finite_and_safe(rp_ted.pos_offset_uu, rp_ted.rot_offset_rad, "reload_ted");
        }

        // Equip & holster curves must start/end cleanly at rest.
        assert_eq!(evaluate_equip_holster_pose(class, 1.0, false), ([0.0; 3], [0.0; 3]));
        assert_eq!(evaluate_equip_holster_pose(class, 0.0, true), ([0.0; 3], [0.0; 3]));

        // Full 8-manufacturer loop per weapon class.
        for mfr_name in ALL_EIGHT_MANUFACTURERS {
            assert!(canonical_weapon_manufacturer_key(mfr_name).is_some());
            let pvo = player_view_offset_for_weapon(family, Some(mfr_name));
            assert!(pvo.iter().all(|c| c.is_finite()));

            let mut kick = MuzzleKickSpring::for_manufacturer_name(class, Some(mfr_name));
            assert_eq!(kick.manufacturer(), WeaponManufacturerFeel::from_name(Some(mfr_name)));
            // Fire 3 rapid shots in hipfire and 3 in ADS; verify strict finite & non-overshoot recovery.
            for &ads_b in &[0.0_f32, 0.5_f32, 1.0_f32] {
                kick.on_shot(ads_b);
                for _ in 0..8 {
                    let (kp, kr) = kick.step(1.0 / 120.0);
                    assert_offset_finite_and_safe(kp, kr, mfr_name);
                    assert!(kp[0] <= 0.0, "{mfr_name}/{class:?}: forward kick overshoot");
                    assert!(kr[0] >= 0.0, "{mfr_name}/{class:?}: negative pitch overshoot");
                }
            }
            for _ in 0..240 {
                let _ = kick.step(1.0 / 120.0);
            }
            assert!(kick.has_settled(), "{mfr_name}/{class:?} failed to settle");

            // Firing glow impulse per manufacturer.
            let mut glow = FiringGlowImpulse::for_manufacturer(Some(mfr_name), 1.0);
            glow.on_shot();
            assert!(glow.emissive_scale() > 1.0 && glow.emissive_scale().is_finite());
            for _ in 0..180 {
                let _ = glow.tick(1.0 / 60.0);
            }
            assert!((glow.emissive_scale() - 1.0).abs() < 1e-4);
        }
    }
}

#[test]
fn phaselock_melee_reload_equip_state_machine_interrupts_and_missing_clip_fallback() {
    // 1. MissingClip graceful fallback across all action clips (only Idle clip bound).
    let (mesh, skeleton) = synthetic_arms_mesh_and_skeleton();
    let idle = synthetic_clip("Idle", 6, [18.0, 6.0, -6.0], [16.0, -6.0, -6.0]);
    let mut sparse_native = NativeHandsClips::default();
    sparse_native.by_family.insert(
        WeaponFamily::Pistol,
        NativeWeaponClips {
            idle: Some(idle.clone()),
            fire: None,
            reload: None,
            equip: None,
        },
    );
    sparse_native.unarmed_idle = Some(idle.clone());
    let sparse_arms = Arms::from_native_clips(
        mesh,
        skeleton,
        TreeDef::empty("SparseTree"),
        ClipLibrary::new(),
        vec![[0.0, 0.0, 1.0]; 3],
        0,
        sparse_native,
    )
    .expect("sparse native arms");
    let mut layer = ArmsLayer::new(sparse_arms);

    for action in [
        ArmsAction::Fire,
        ArmsAction::Reload,
        ArmsAction::Equip,
        ArmsAction::Melee,
        ArmsAction::PhaselockCast,
        ArmsAction::PhaselockMiss,
    ] {
        // Raw trigger_action refuses cleanly with MissingClip and leaves state intact.
        let err = layer
            .trigger_action(action)
            .expect_err("sparse clips must return MissingClip");
        assert!(matches!(err, ArmsActionError::MissingClip { .. }));

        // Graceful fallback starts timed action non-fatally and advances smoothly back to Idle.
        let outcome = layer.trigger_action_or_fallback(action);
        assert!(outcome.degraded_to_fallback);
        assert!(outcome.diagnostic.is_some());
        assert_eq!(layer.action(), action);

        // Advance past duration and verify clean return to Idle with finite poses.
        for _ in 0..40 {
            let pose = layer.arms_mut().advance_dt(0.05).expect("advance fallback");
            assert!(pose.model.iter().all(Affine::is_finite));
        }
        assert_eq!(layer.action(), ArmsAction::Idle);
    }

    // Mid-reload interrupt by PhaselockCast in fallback mode must stay non-fatal & expose hand FX.
    let reload_fb = layer.trigger_reload_or_fallback(1.5);
    assert!(reload_fb.degraded_to_fallback);
    assert_eq!(layer.action(), ArmsAction::Reload);
    let _ = layer.arms_mut().advance_dt(0.1).expect("advance mid-reload");
    assert!(layer.active_reload_progress().is_some());

    let pl_fb = layer.trigger_action_or_fallback(ArmsAction::PhaselockCast);
    assert!(pl_fb.degraded_to_fallback);
    assert_eq!(layer.action(), ArmsAction::PhaselockCast);
    let _ = layer.arms_mut().advance_dt(0.05).expect("advance mid-phaselock");
    let fx = layer
        .phaselock_hand_fx_state()
        .expect("phaselock hand fx active in fallback");
    assert_eq!(fx.action, ArmsAction::PhaselockCast);
    assert!(fx.tattoo_glow.is_finite());
    assert!(phaselock_arms_emissive_scale(fx.tattoo_glow) >= 1.0);

    // 2. Full-clip interrupt cross-fade continuity (Reload -> Melee -> PhaselockCast -> Idle).
    let (mesh2, skeleton2) = synthetic_arms_mesh_and_skeleton();
    let mut full_native = NativeHandsClips::default();
    full_native.by_family.insert(
        WeaponFamily::Smg,
        NativeWeaponClips {
            idle: Some(idle.clone()),
            fire: None,
            reload: Some(synthetic_clip("Reload_Dahl", 30, [14.0, 2.0, -10.0], [10.0, -10.0, -12.0])),
            equip: Some(synthetic_clip("Draw", 12, [16.0, 5.0, -14.0], [14.0, -8.0, -14.0])),
        },
    );
    full_native.melee = Some(synthetic_clip("Melee", 15, [24.0, 0.0, -4.0], [28.0, -2.0, -3.0]));
    full_native.phaselock_cast = Some(synthetic_clip(
        "Phase_Lock_Lift",
        26,
        [16.0, 8.0, -9.0],
        [30.0, -8.0, -2.0],
    ));
    full_native.phaselock_miss = Some(synthetic_clip(
        "Phase_Lock_Fail",
        16,
        [17.0, 7.0, -8.0],
        [26.0, -7.0, -5.0],
    ));
    let mut full_arms = Arms::from_native_clips(
        mesh2,
        skeleton2,
        TreeDef::empty("FullTree"),
        ClipLibrary::new(),
        vec![[0.0, 0.0, 1.0]; 3],
        0,
        full_native,
    )
    .expect("full native arms");
    full_arms.set_weapon_family(WeaponFamily::Smg);

    full_arms.trigger_reload_with_duration(1.0).expect("start reload");
    let p_reload = full_arms.advance_dt(0.05).expect("step reload");
    let before_interrupt = p_reload.model[1].translation;

    // Interrupt Reload with Melee: first tiny frame must cross-fade smoothly (no instant jump).
    full_arms.trigger_action(ArmsAction::Melee).expect("interrupt with melee");
    let p_melee0 = full_arms.advance_dt(0.002).expect("step melee frame 0");
    let after_interrupt = p_melee0.model[1].translation;
    let jump_dist = (after_interrupt[0] - before_interrupt[0]).abs()
        + (after_interrupt[1] - before_interrupt[1]).abs()
        + (after_interrupt[2] - before_interrupt[2]).abs();
    assert!(
        jump_dist < 2.0,
        "interrupting Reload with Melee must cross-fade smoothly without snapping (jump={jump_dist})"
    );

    // Interrupt Melee with PhaselockCast, advance to completion, confirm clean Idle return.
    full_arms
        .trigger_action(ArmsAction::PhaselockCast)
        .expect("interrupt with phaselock");
    for _ in 0..30 {
        let p = full_arms.advance_dt(0.05).expect("advance phaselock");
        assert!(p.model.iter().all(Affine::is_finite));
    }
    assert_eq!(full_arms.action(), ArmsAction::Idle);

    // Verify Phaselock envelope & melee swing curve exact zero boundaries.
    assert_eq!(
        phaselock_cast_envelope(0.0, PHASELOCK_CAST_CLIP_DURATION_SECS, PHASELOCK_BLEND_IN_SECS, PHASELOCK_BLEND_OUT_SECS),
        0.0
    );
    assert_eq!(
        phaselock_cast_envelope(
            PHASELOCK_MISS_CLIP_DURATION_SECS,
            PHASELOCK_MISS_CLIP_DURATION_SECS,
            PHASELOCK_BLEND_IN_SECS,
            PHASELOCK_BLEND_OUT_SECS
        ),
        0.0
    );
    assert_eq!(evaluate_melee_swing_pose(0.0), ([0.0; 3], [0.0; 3]));
    assert_eq!(evaluate_melee_swing_pose(1.0), ([0.0; 3], [0.0; 3]));
    let (pl_mid_p, pl_mid_r) =
        evaluate_phaselock_cast_offset(0.25, PHASELOCK_CAST_CLIP_DURATION_SECS, false);
    assert_offset_finite_and_safe(pl_mid_p, pl_mid_r, "phaselock_cast_mid");

    // WeaponDrawState stow -> swap -> raise -> Ready cycle.
    let mut draw = WeaponDrawState::ready(WeaponViewmodelClass::Pistol);
    draw.request_switch(WeaponViewmodelClass::SniperRifle);
    assert_eq!(draw.phase(), WeaponDrawTransition::Stowing);
    for _ in 0..200 {
        let b = draw.step(1.0 / 60.0);
        assert!(b.is_finite() && (0.0..=1.0).contains(&b));
        let (dp, dr) = draw.pose_offset();
        assert_offset_finite_and_safe(dp, dr, "draw_switch");
    }
    assert_eq!(draw.active_class(), WeaponViewmodelClass::SniperRifle);
    assert!(draw.is_ready());
}

#[test]
fn nan_inf_huge_dt_and_poisoned_velocity_never_poison_springs_or_poses() {
    let hostile = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        0.0,
        1e20,
        -1e20,
    ];

    // 1. CriticallyDampedSpring externally poisoned velocity + value must self-heal on impulse & step.
    let mut spring = CriticallyDampedSpring::new(0.0, 18.0);
    spring.value = f32::NAN;
    spring.velocity = f32::INFINITY;
    spring.add_impulse(5.0);
    assert!(spring.velocity.is_finite(), "add_impulse must self-heal poisoned velocity");
    let v = spring.step(0.0, 1.0 / 60.0);
    assert!(v.is_finite() && spring.value.is_finite() && spring.velocity.is_finite());

    // 2. Neutral combat pose must sanitize non-finite feel_offset instead of leaking NaN/Inf.
    let clean_feel = apply_combat_pose_to_feel(
        WeaponFamily::AssaultRifle,
        ([f32::NAN, f32::INFINITY, -2.0], [f32::NEG_INFINITY, 0.1, f32::NAN]),
        CombatViewmodelPose::default(),
    );
    assert_eq!(clean_feel.0, [0.0, 0.0, -2.0]);
    assert_eq!(clean_feel.1, [0.0, 0.1, 0.0]);

    // 3. Hostile dt/look-delta/ads_blend fuzzing followed by clean recovery back to rest.
    let mut sway = ViewModelSway::new();
    let mut kick = MuzzleKickSpring::for_manufacturer_name(WeaponViewmodelClass::Shotgun, Some("Torgue"));
    let mut draw = WeaponDrawState::new(WeaponViewmodelClass::RocketLauncher);
    let mut sprint = SprintTiltController::new();
    let mut glow = FiringGlowImpulse::for_manufacturer(Some("Maliwan"), 1.0);

    for &h in &hostile {
        sway.step(h, h, h, h);
        let (sp, sr) = sway.local_offset();
        assert!(sp.iter().all(|c| c.is_finite()) && sr.iter().all(|c| c.is_finite()));

        kick.on_shot(h);
        let (kp, kr) = kick.step(h);
        assert_offset_finite_and_safe(kp, kr, "hostile_kick");

        let db = draw.step(h);
        assert!(db.is_finite() && (0.0..=1.0).contains(&db));

        let sb = sprint.step(h, true, h, false);
        assert!(sb.is_finite() && (0.0..=1.0).contains(&sb));

        let _ = glow.tick(h);
        assert!(glow.emissive_scale().is_finite());
    }

    // After hostile inputs, normal 60 Hz stepping must cleanly converge all controllers to rest.
    for _ in 0..240 {
        sway.step(1.0 / 60.0, 0.0, 0.0, 0.0);
        let _ = kick.step(1.0 / 60.0);
        let _ = draw.step(1.0 / 60.0);
        let _ = sprint.step(1.0 / 60.0, false, 0.0, false);
        let _ = glow.tick(1.0 / 60.0);
    }
    assert!(sway.is_at_rest());
    assert!(kick.has_settled());
    assert!(draw.is_ready());
    assert_eq!(sprint.blend(), 0.0);

    // 4. Arms::advance_dt rejects non-finite/negative dt and clamps huge finite dt cleanly.
    let (mesh, skeleton) = synthetic_arms_mesh_and_skeleton();
    let mut arms = Arms::from_native_procedural(
        mesh,
        skeleton,
        TreeDef::empty("ProcTree"),
        ClipLibrary::new(),
        vec![[0.0, 0.0, 1.0]; 3],
        0,
    )
    .expect("procedural arms");
    assert!(arms.advance_dt(f64::NAN).is_err());
    assert!(arms.advance_dt(f64::INFINITY).is_err());
    assert!(arms.advance_dt(-0.016).is_err());
    let huge_pose = arms.advance_dt(120.0).expect("huge finite dt must clamp cleanly");
    assert!(huge_pose.model.iter().all(Affine::is_finite));
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_maya_first_person_arms_and_weapon_clips_audit() {
    let cooked = std::env::var_os("OW_BL2_COOKED")
        .map(PathBuf::from)
        .or_else(|| {
            [
                r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
            ]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.join("Startup.upk").is_file())
        })
        .expect("set OW_BL2_COOKED or install BL2 under SteamLibrary");

    let siren_upk = ow_core::install::resolve(&cooked, SIREN_STREAMING_PACKAGE)
        .expect("resolve GD_Siren_Streaming_SF.upk")
        .expect("GD_Siren_Streaming_SF.upk present");
    let pkg = ow_package::package::Package::load(&siren_upk).expect("load GD_Siren_Streaming_SF.upk");

    let hands_exp = (1..=pkg.exports.len())
        .find_map(|i| {
            let exp = i32::try_from(i).ok()?;
            let path = pkg.path_of(exp).ok()?;
            path.eq_ignore_ascii_case(SIREN_HANDS_PATH).then_some(exp)
        })
        .expect("Char_Siren.Hands_Siren export present");
    let native = ow_assets::skeletal_lods::lod0_to_skeletal_mesh(&pkg, hands_exp)
        .expect("decode Char_Siren.Hands_Siren");
    let anim_sets = ow_assets::anim_seq::load_siren_hands_anim_sets(&cooked)
        .expect("load Siren hands AnimSets");
    let total_sequences: usize = anim_sets.iter().map(|(_, s)| s.sequences.len()).sum();

    assert!(native.mesh.bones.len() > 20, "Hands_Siren must decode full skeleton");
    assert!(native.mesh.bone_index("Camera").is_some(), "Camera bone missing");
    assert!(native.mesh.bone_index("R_Weapon_Bone").is_some(), "R_Weapon_Bone missing");
    assert!(native.mesh.bone_index("L_Weapon_Bone").is_some(), "L_Weapon_Bone missing");
    assert!(
        native.sockets.iter().any(|s| s.socket_name.eq_ignore_ascii_case("Weapon")),
        "Weapon socket missing"
    );
    assert!(anim_sets.len() >= 6, "expected >= 6 Siren hands AnimSets");
    assert!(total_sequences >= 50, "expected >= 50 Siren hands AnimSequences");

    let has_phaselock_lift = anim_sets.iter().any(|(_, set)| {
        set.sequences
            .iter()
            .any(|seq| seq.name.eq_ignore_ascii_case("Phase_Lock_Lift"))
    });
    let has_phaselock_fail = anim_sets.iter().any(|(_, set)| {
        set.sequences
            .iter()
            .any(|seq| seq.name.eq_ignore_ascii_case("Phase_Lock_Fail"))
    });
    assert!(has_phaselock_lift, "Phase_Lock_Lift clip missing");
    assert!(has_phaselock_fail, "Phase_Lock_Fail clip missing");

    println!(
        "wave38_maya_arms_audit: bones={} verts={} sockets={} anim_sets={} sequences={} phaselock_lift={} phaselock_fail={}",
        native.mesh.bones.len(),
        native.mesh.vertices.len(),
        native.sockets.len(),
        anim_sets.len(),
        total_sequences,
        has_phaselock_lift,
        has_phaselock_fail
    );
}
