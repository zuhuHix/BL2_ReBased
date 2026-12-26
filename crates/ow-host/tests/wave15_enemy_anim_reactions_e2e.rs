//! Wave 15 E2E tests for enemy hit-flinch additive pose overlays, death collapse & elemental
//! agony blend curves (`1.1–1.6 s`), and first-hour boss choreography crossfade state hooks.
//!
//! Synthetic fixtures only (`AGENTS.md` Rule 9). All host blend curves and durations are
//! `UNVERIFIED`.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use ow_assets::skeletal::{Bone, BoneTransform, SkeletalMesh, SkinSection};
use ow_host::anim::pawns::{
    AdditiveBoneDelta, BossChoreoAnimState, BossChoreoBlendState, BossChoreoWeights,
    DeathCollapseStyle, ElementalAgonySample, ElementalAgonyState, EnemyHitFlinchSample,
    EnemyHitFlinchState, EnemyHitReactionKind, FirstHourBossKind, apply_additive_flinch_overlay,
    apply_boss_choreo_to_pose, apply_elemental_agony_to_pose, apply_enemy_hit_flinch_to_pose,
};
use ow_host::anim::pose::{Pose, Skeleton};

fn synthetic_biped_skeleton() -> Skeleton {
    let id = [0.0, 0.0, 0.0, 1.0];
    let bones = vec![
        Bone::new("Root", None, BoneTransform::new(id, [0.0, 0.0, 0.0])),
        Bone::new("Pelvis", Some(0), BoneTransform::new(id, [0.0, 0.0, 90.0])),
        Bone::new("Thigh_L", Some(1), BoneTransform::new(id, [0.0, -12.0, -5.0])),
        Bone::new("Calf_L", Some(2), BoneTransform::new(id, [0.0, 0.0, -40.0])),
        Bone::new("Foot_L", Some(3), BoneTransform::new(id, [0.0, 0.0, -45.0])),
        Bone::new("Spine", Some(1), BoneTransform::new(id, [0.0, 0.0, 15.0])),
        Bone::new("Spine2", Some(5), BoneTransform::new(id, [0.0, 0.0, 22.0])),
        Bone::new("Neck", Some(6), BoneTransform::new(id, [0.0, 0.0, 18.0])),
        Bone::new("Head", Some(7), BoneTransform::new(id, [0.0, 0.0, 12.0])),
    ];
    let mesh = SkeletalMesh::new(
        bones,
        Vec::new(),
        Vec::new(),
        vec![SkinSection::new(0, 0, 0)],
        vec!["Mat".into()],
    );
    Skeleton::new(&mesh).unwrap_or_else(|e| panic!("synthetic skeleton failed: {e}"))
}

fn bind_pose(skeleton: &Skeleton) -> Pose {
    skeleton
        .pose_from_locals(skeleton.bind.clone())
        .unwrap_or_else(|e| panic!("bind pose failed: {e}"))
}

fn quat_angle_diff(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dot = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3])
        .abs()
        .clamp(0.0, 1.0);
    2.0 * ow_core::num::acos_f64(dot)
}

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn all_wave15_types_are_send_and_sync() {
    assert_send_sync::<EnemyHitReactionKind>();
    assert_send_sync::<EnemyHitFlinchSample>();
    assert_send_sync::<EnemyHitFlinchState>();
    assert_send_sync::<DeathCollapseStyle>();
    assert_send_sync::<ElementalAgonySample>();
    assert_send_sync::<ElementalAgonyState>();
    assert_send_sync::<FirstHourBossKind>();
    assert_send_sync::<BossChoreoAnimState>();
    assert_send_sync::<BossChoreoWeights>();
    assert_send_sync::<BossChoreoBlendState>();
    assert_send_sync::<AdditiveBoneDelta>();
}

#[test]
fn crit_head_snap_vs_torso_flinch_weights_and_decay() {
    let skel = synthetic_biped_skeleton();
    let base = bind_pose(&skel);

    // CritHeadSnap favors Head/Neck over Spine; TorsoFlinch favors Spine2 over Head.
    assert!(
        EnemyHitReactionKind::CritHeadSnap.bone_weight("Head")
            > EnemyHitReactionKind::CritHeadSnap.bone_weight("Spine2")
    );
    assert!(
        EnemyHitReactionKind::TorsoFlinch.bone_weight("Spine2")
            > EnemyHitReactionKind::TorsoFlinch.bone_weight("Head")
    );

    // Lower-body locomotion bones always have exact 0.0 mask weight for every reaction kind.
    for kind in EnemyHitReactionKind::ALL {
        for bone in ["Root", "Pelvis", "Thigh_L", "Calf_L", "Foot_L"] {
            assert_eq!(
                kind.bone_weight(bone),
                0.0,
                "{kind:?} must not touch locomotion bone {bone}"
            );
        }
    }

    let mut crit = EnemyHitFlinchState::new();
    let mut torso = EnemyHitFlinchState::new();
    assert!(crit.trigger(EnemyHitReactionKind::CritHeadSnap, [-1.0, 0.0, 0.0], 1.0));
    assert!(torso.trigger(EnemyHitReactionKind::TorsoFlinch, [-1.0, 0.0, 0.0], 1.0));

    let s_crit_0 = crit.sample();
    let s_torso_0 = torso.sample();
    assert!(s_crit_0.angle_rad > s_torso_0.angle_rad);

    let p_crit = apply_enemy_hit_flinch_to_pose(&skel, &base, &s_crit_0)
        .unwrap_or_else(|e| panic!("crit flinch pose failed: {e}"));
    let p_torso = apply_enemy_hit_flinch_to_pose(&skel, &base, &s_torso_0)
        .unwrap_or_else(|e| panic!("torso flinch pose failed: {e}"));

    // Locomotion bones (indices 0..=4) must be bit-for-bit identical to the base pose.
    for i in 0..=4 {
        assert_eq!(p_crit.locals[i], base.locals[i]);
        assert_eq!(p_torso.locals[i], base.locals[i]);
    }

    // Head (8) rotates more on CritHeadSnap; Spine2 (6) rotates more on TorsoFlinch.
    let head_diff_crit = quat_angle_diff(p_crit.locals[8].rotation, base.locals[8].rotation);
    let head_diff_torso = quat_angle_diff(p_torso.locals[8].rotation, base.locals[8].rotation);
    assert!(head_diff_crit > head_diff_torso);

    // Exponential decay must monotonically decrease and eventually clear.
    let mut prev = s_crit_0.intensity;
    for _ in 0..40 {
        let s = crit.tick(0.016);
        assert!(s.intensity.is_finite());
        assert!(s.intensity <= prev + 1e-6);
        prev = s.intensity;
    }
    assert!(!crit.is_active());
    assert_eq!(crit.sample().intensity, 0.0);
}

#[test]
fn directional_stagger_clamping_and_nan_safety() {
    let mut flinch = EnemyHitFlinchState::new();

    // Non-finite or non-positive strength rejected.
    assert!(!flinch.trigger(EnemyHitReactionKind::StaggerBackward, [-1.0, 0.0, 0.0], f32::NAN));
    assert!(!flinch.trigger(EnemyHitReactionKind::StaggerBackward, [-1.0, 0.0, 0.0], f32::INFINITY));
    assert!(!flinch.trigger(EnemyHitReactionKind::StaggerBackward, [-1.0, 0.0, 0.0], 0.0));
    assert!(!flinch.trigger(EnemyHitReactionKind::StaggerBackward, [-1.0, 0.0, 0.0], -1.0));
    assert!(!flinch.is_active());

    // Over-unity strength clamps cleanly to max angle & recoil.
    assert!(flinch.trigger(EnemyHitReactionKind::StaggerBackward, [f32::NAN, 0.0, 0.0], 99.0));
    let s = flinch.sample();
    assert!(s.intensity <= 1.0);
    assert!(s.angle_rad <= EnemyHitReactionKind::StaggerBackward.max_angle_rad() + 1e-6);
    assert!(s.dir_xy[0].is_finite() && s.dir_xy[1].is_finite());

    // StaggerSide biases sideways when given a purely axial hit vector.
    assert!(flinch.trigger(EnemyHitReactionKind::StaggerSide, [-1.0, 0.0, 0.0], 0.8));
    let side = flinch.sample();
    assert!(side.dir_xy[1].abs() > 0.5);

    // Non-finite / zero / negative dt ignored without corrupting state.
    let before = flinch.sample();
    assert_eq!(flinch.tick(0.0), before);
    assert_eq!(flinch.tick(-0.5), before);
    assert_eq!(flinch.tick(f32::NAN), before);
    assert_eq!(flinch.tick(f32::INFINITY), before);
}

#[test]
fn additive_flinch_overlay_handles_edge_cases() {
    let skel = synthetic_biped_skeleton();
    let base = bind_pose(&skel);
    let mut locals = base.locals.clone();

    // Mismatched slice length does nothing.
    assert_eq!(apply_additive_flinch_overlay(&skel, &mut locals, &[]), 0);

    // Non-finite delta weights & components leave bones untouched.
    let mut deltas = vec![AdditiveBoneDelta::identity(); skel.bone_count()];
    deltas[8] = AdditiveBoneDelta::new([f64::NAN, 0.0, 0.0, 1.0], [f64::INFINITY; 3], 1.0);
    deltas[7] = AdditiveBoneDelta::new([0.0, 0.5, 0.0, 0.866], [0.0; 3], f64::NAN);
    assert_eq!(apply_additive_flinch_overlay(&skel, &mut locals, &deltas), 0);
    assert_eq!(locals, base.locals);
}

#[test]
fn death_collapse_and_elemental_agony_curves_all_styles() {
    let skel = synthetic_biped_skeleton();
    let base = bind_pose(&skel);

    for style in DeathCollapseStyle::ALL {
        let dur = style.duration_s();
        assert!(
            (1.10..=1.60).contains(&dur),
            "{style:?} duration {dur} must stay in 1.10..=1.60 s"
        );

        let mut st = ElementalAgonyState::new();
        assert!(st.trigger(style, [-1.0, 0.2, 0.0]));
        // Duplicate trigger is idempotent so follow-up hits do not stand a corpse back up.
        assert!(!st.trigger(DeathCollapseStyle::NormalSlump, [1.0, 0.0, 0.0]));
        assert_eq!(st.style(), style);

        // NaN/Inf/zero/negative dt safety.
        let s0 = st.sample();
        assert_eq!(st.tick(0.0), s0);
        assert_eq!(st.tick(-0.2), s0);
        assert_eq!(st.tick(f32::NAN), s0);
        assert_eq!(st.tick(f32::INFINITY), s0);

        let mut prev_prog = s0.progress;
        let mut saw_tremor = false;
        let mut max_hunch = 0.0f32;
        let mut max_kb_z = 0.0f32;
        let steps = 120usize;
        let dt = dur / steps as f32;
        for _ in 0..steps {
            let s = st.tick(dt);
            assert!(s.progress >= prev_prog - 1e-6);
            assert!(s.progress <= 1.0);
            prev_prog = s.progress;
            if s.tremor_offset_rad.abs() > 0.01 {
                saw_tremor = true;
            }
            max_hunch = max_hunch.max(s.spine_hunch_rad);
            max_kb_z = max_kb_z.max(s.knockback_offset_local_uu[2]);

            let posed = apply_elemental_agony_to_pose(&skel, &base, &s)
                .unwrap_or_else(|e| panic!("agony pose failed for {style:?}: {e}"));
            let min_z = posed
                .model
                .iter()
                .map(|m| m.translation[2])
                .fold(f64::INFINITY, f64::min);
            assert!(
                min_z.is_finite() && min_z >= -1e-6,
                "{style:?} sank below floor: min_z={min_z}"
            );
        }

        let final_s = st.tick(0.5);
        assert!(final_s.complete);
        assert!((final_s.progress - 1.0).abs() < 1e-5);
        assert_eq!(final_s.tremor_offset_rad, 0.0);

        match style {
            DeathCollapseStyle::ElectrocutionTremor => assert!(saw_tremor),
            DeathCollapseStyle::CorrosiveHunch => assert!(max_hunch > 0.45),
            DeathCollapseStyle::ExplosiveKnockbackTumble => assert!(max_kb_z > 20.0),
            DeathCollapseStyle::NormalSlump => assert!(!saw_tremor && max_kb_z == 0.0),
            _ => panic!("unexpected DeathCollapseStyle: {style:?}"),
        }
    }

    // Frame-rate independence check (60 Hz vs 15 Hz reach same progress at t = 0.60 s).
    let mut fast = ElementalAgonyState::new();
    let mut slow = ElementalAgonyState::new();
    fast.trigger(DeathCollapseStyle::NormalSlump, [-1.0, 0.0, 0.0]);
    slow.trigger(DeathCollapseStyle::NormalSlump, [-1.0, 0.0, 0.0]);
    for _ in 0..36 {
        fast.tick(1.0 / 60.0);
    }
    for _ in 0..9 {
        slow.tick(1.0 / 15.0);
    }
    assert!((fast.sample().progress - slow.sample().progress).abs() < 1e-4);
}

#[test]
fn boss_choreo_crossfades_for_all_first_hour_bosses() {
    let skel = synthetic_biped_skeleton();
    let base = bind_pose(&skel);

    for boss in FirstHourBossKind::ALL {
        let mut choreo = BossChoreoBlendState::new(boss);
        assert_eq!(choreo.boss(), boss);
        assert_eq!(choreo.current_target(), BossChoreoAnimState::Idle);
        assert!((choreo.weights().sum() - 1.0).abs() < 1e-5);
        assert_eq!(choreo.weights().dominant(), BossChoreoAnimState::Idle);

        // Idle leaves pose unchanged.
        let idle_pose = apply_boss_choreo_to_pose(&skel, &base, &choreo.weights(), 0.2)
            .unwrap_or_else(|e| panic!("boss idle pose failed: {e}"));
        assert_eq!(idle_pose.locals, base.locals);

        // IntroRoar -> mid-crossfade weights stay normalized & sum to 1.0.
        assert!(choreo.transition_to(BossChoreoAnimState::IntroRoar));
        let mid = choreo.tick(0.07);
        assert!(mid.idle > 0.0 && mid.intro_roar > 0.0);
        assert!((mid.sum() - 1.0).abs() < 1e-5);

        // Non-finite / zero / negative dt leave weights intact.
        assert_eq!(choreo.tick(0.0), mid);
        assert_eq!(choreo.tick(-0.1), mid);
        assert_eq!(choreo.tick(f32::NAN), mid);
        assert_eq!(choreo.tick(f32::INFINITY), mid);

        // Complete blend into IntroRoar.
        let roar = choreo.tick(0.5);
        assert_eq!(roar.dominant(), BossChoreoAnimState::IntroRoar);
        assert!((roar.intro_roar - 1.0).abs() < 1e-5);
        let roar_pose = apply_boss_choreo_to_pose(&skel, &base, &roar, 0.3)
            .unwrap_or_else(|e| panic!("boss roar pose failed: {e}"));
        assert!(quat_angle_diff(roar_pose.locals[8].rotation, base.locals[8].rotation) > 0.05);

        // PhaseTaunt and StaggerRecover transitions work cleanly.
        assert!(choreo.transition_to(BossChoreoAnimState::PhaseTaunt));
        assert_eq!(choreo.tick(0.5).dominant(), BossChoreoAnimState::PhaseTaunt);
        assert!(choreo.transition_to(BossChoreoAnimState::StaggerRecover));
        assert_eq!(choreo.tick(0.5).dominant(), BossChoreoAnimState::StaggerRecover);

        // Defeated is terminal until reset().
        assert!(choreo.transition_to(BossChoreoAnimState::Defeated));
        assert_eq!(choreo.tick(0.5).dominant(), BossChoreoAnimState::Defeated);
        assert!(!choreo.transition_to(BossChoreoAnimState::Idle));

        choreo.reset();
        assert_eq!(choreo.current_target(), BossChoreoAnimState::Idle);
        assert_eq!(choreo.weights(), BossChoreoWeights::one_hot(BossChoreoAnimState::Idle));
    }
}
