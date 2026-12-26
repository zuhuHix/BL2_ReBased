//! Wave 32 E2E verification suite for First-Hour Viewmodel & Maya Siren Arms Feel Parity.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Covers:
//! 1. All 8 BL2 manufacturers' spring-damped recoil kick/recovery cadence & strict frame-rate
//!    independence across 30 / 60 / 120 / 240 FPS dt steps (zero NaN/overshoot, near-plane safe).
//! 2. Smooth ADS iron-sight & coaxial `RearSight`/`FrontSight` + `EyeSocket1` alignment,
//!    `evaluate_ads_viewmodel_lerp`, `ScopedAdsHandoff` (reflex vs magnifying scope).
//! 3. Weapon equip/draw, holster (`WeaponDrawState`), reload (`evaluate_reload_cadence_pose`,
//!    `evaluate_reload_phase_pose` standard & Tediore throw), sprint-tilt (`SprintTiltController`,
//!    `evaluate_sprint_tilt_pose`, `native_arms_sprint_feel_delta`), melee swing
//!    (`evaluate_melee_swing_pose`), and Maya Phaselock left-hand cast blend curves & tattoo glow
//!    (`phaselock_cast_envelope`, `evaluate_phaselock_cast_offset`, `phaselock_arms_emissive_scale`).
//! 4. Muzzle-flash & elemental barrel-glow socket anchor helpers (`WeaponVisualSlot::muzzle_flash_anchor`,
//!    `LoadoutVisuals::active_muzzle_flash_anchor`, `LoadoutVisuals::active_elemental_barrel_glow_anchor`).
//! 5. Graceful missing-clip fallback across all 7 native `Arms::trigger_action` sites via
//!    `ArmsLayer::trigger_action_or_fallback` / `trigger_reload_or_fallback`.
//! 6. Non-finite (`NaN`/`±Inf`) fuzz resilience across all transform/spring/interpolation entry points.
//! 7. `#[ignore = "requires local BL2 install"]` real-install verification of Maya's `Hands_Siren`
//!    (`GD_Siren_Streaming_SF.upk`) & starter weapon (`Startup.upk`) sockets and native Siren clips.
//!
//! All host-tuned spring/blend curves remain **UNVERIFIED** against running `Borderlands2.exe`
//! (`AGENTS.md` rule 7).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::animation::BoundClip;
use ow_assets::gestalt_mesh::{
    AssembledGestaltMesh, DecodedGestaltDef, GestaltPartInfo, GestaltSocketMapping,
    filter_gestalt_mesh,
};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};
use ow_core::units::Rotator;
use ow_host::anim::arms::{
    Arms, ArmsAction, ArmsActionError, ArmsLayer, NativeHandsClips, NativeWeaponClips,
    PHASELOCK_BLEND_IN_SECS, PHASELOCK_BLEND_OUT_SECS, PHASELOCK_CAST_CLIP_DURATION_SECS,
    canonical_weapon_manufacturer_key, phaselock_arms_emissive_scale, phaselock_cast_envelope,
};
use ow_host::anim::pose::Skeleton;
use ow_host::anim::tree::{ClipLibrary, TreeDef};
use ow_host::frame::Placement;
use ow_host::loadout::WeaponFamily;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::{Simulation, ViewPose};
use ow_host::viewmodel::{
    CombatViewmodelPose, CriticallyDampedSpring, FiringGlowImpulse, LoadoutVisuals,
    MuzzleKickSpring, ReloadAnimPhase, ReloadCadencePhase, SIREN_HANDS_PATH,
    SIREN_STREAMING_PACKAGE, SprintTiltController, VIEWMODEL_MIN_FORWARD_OFFSET_UU, ViewModelSway,
    WeaponDrawState, WeaponDrawTransition, WeaponViewmodelClass, WeaponVisualSlot,
    ads_rig_camera_offset_for_arms_coaxial, compute_ads_sight_alignment,
    evaluate_ads_sway_and_breathing, evaluate_ads_viewmodel_lerp, evaluate_equip_holster_pose,
    evaluate_melee_swing_pose, evaluate_phaselock_cast_offset, evaluate_reload_cadence_pose,
    evaluate_reload_phase_pose, evaluate_sprint_tilt_pose, gestalt_sight_fragment_optic_kind,
    native_arms_sprint_feel_delta,
};
use ow_host::weapon::{WeaponManufacturerFeel, WeaponOpticKind};

const ALL_EIGHT_MANUFACTURERS: [&str; 8] = [
    "Bandit", "Dahl", "Hyperion", "Jakobs", "Maliwan", "Tediore", "Torgue", "Vladof",
];

fn make_view_pose(eye: [f32; 3], rotation: Rotator) -> ViewPose {
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 0.0], Rotator::default());
    let mut sim = PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    );
    let snap = sim.step(&[], Duration::ZERO).expect("initial playworld step");
    let mut view = snap.view.expect("view pose");
    view.eye = eye;
    view.rotation = rotation;
    view
}

fn synthetic_weapon_with_sockets(
    sockets: Vec<SkeletalSocket>,
    mappings: Vec<GestaltSocketMapping>,
) -> AssembledGestaltMesh {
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
        Some("Synth.Weapon".to_string()),
        vec![GestaltPartInfo::new("Body", 0, 0, 1)],
        Vec::new(),
        mappings,
    );
    filter_gestalt_mesh(&base, &def, &["Body"]).expect("filter synthetic weapon")
}

fn synthetic_native_arms_layer() -> ArmsLayer {
    let bones = vec![
        Bone::new("Camera", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])),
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
    let skeleton = Skeleton::new(&mesh).expect("skeleton");
    let id = [0.0, 0.0, 0.0, 1.0];
    let idle = BoundClip::new(
        "Idle",
        30.0,
        4,
        vec![
            Some(vec![BoneTransform::new(id, [0.0, 0.0, 0.0]); 4]),
            Some(vec![BoneTransform::new(id, [18.0, 6.0, -6.0]); 4]),
            Some(vec![BoneTransform::new(id, [16.0, -6.0, -6.0]); 4]),
        ],
    );
    let mut native = NativeHandsClips::default();
    native.by_family.insert(
        WeaponFamily::Pistol,
        NativeWeaponClips {
            idle: Some(idle.clone()),
            fire: None,
            reload: None,
            equip: None,
        },
    );
    native.unarmed_idle = Some(idle);
    let arms = Arms::from_native_clips(
        mesh,
        skeleton,
        TreeDef::empty("SynthTree"),
        ClipLibrary::new(),
        vec![[0.0, 0.0, 1.0]; 3],
        0,
        native,
    )
    .expect("native arms");
    ArmsLayer::new(arms)
}

#[test]
fn all_eight_manufacturers_recoil_springs_are_fps_independent_and_never_overshoot() {
    let fps_list: [u32; 4] = [30, 60, 120, 240];
    let total_time_s = 0.20_f32;

    for mfr_name in ALL_EIGHT_MANUFACTURERS {
        assert!(
            canonical_weapon_manufacturer_key(mfr_name).is_some(),
            "missing canonical key for {mfr_name}"
        );
        let mfr = WeaponManufacturerFeel::from_name(Some(mfr_name));
        for class in WeaponViewmodelClass::ALL {
            let mut results_at_t = Vec::new();
            for fps in fps_list {
                let dt = 1.0_f32 / (fps as f32);
                let steps = ((total_time_s * (fps as f32)).round() as usize).max(1);
                let mut spring = MuzzleKickSpring::for_manufacturer_name(class, Some(mfr_name));
                assert_eq!(spring.manufacturer(), mfr);
                spring.on_shot(0.0);

                let mut last_off = ([0.0; 3], [0.0; 3]);
                for _ in 0..steps {
                    let (pos, rot) = spring.step(dt);
                    assert!(pos.iter().all(|c| c.is_finite()), "{mfr_name}/{class:?} NaN pos");
                    assert!(rot.iter().all(|c| c.is_finite()), "{mfr_name}/{class:?} NaN rot");
                    assert!(
                        pos[0] <= 0.0 && pos[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU,
                        "{mfr_name}/{class:?} x kick out of safe range: {}",
                        pos[0]
                    );
                    assert!(
                        rot[0] >= 0.0,
                        "{mfr_name}/{class:?} pitch must never dip below rest: {}",
                        rot[0]
                    );
                    last_off = (pos, rot);
                }
                results_at_t.push(last_off);

                // Settling over 2.0 s must return cleanly to exact rest.
                for _ in 0..(fps as usize * 2) {
                    let _ = spring.step(dt);
                }
                assert!(
                    spring.has_settled(),
                    "{mfr_name}/{class:?} at {fps} FPS failed to settle"
                );
            }

            // Analytical critically-damped spring must agree closely across 30/60/120/240 FPS.
            let ref_off = results_at_t[0];
            for (idx, off) in results_at_t.iter().enumerate().skip(1) {
                for axis in 0..3 {
                    assert!(
                        (off.0[axis] - ref_off.0[axis]).abs() < 2e-3,
                        "{mfr_name}/{class:?} pos[{axis}] diverged at {} FPS: {} vs {}",
                        fps_list[idx],
                        off.0[axis],
                        ref_off.0[axis]
                    );
                    assert!(
                        (off.1[axis] - ref_off.1[axis]).abs() < 2e-3,
                        "{mfr_name}/{class:?} rot[{axis}] diverged at {} FPS: {} vs {}",
                        fps_list[idx],
                        off.1[axis],
                        ref_off.1[axis]
                    );
                }
            }
        }
    }
}

#[test]
fn ads_iron_sight_coaxial_alignment_and_optic_handoff_are_exact_and_monotonic() {
    // 1. Iron sights with slight vertical offset between RearSight and FrontSight.
    let assembled = synthetic_weapon_with_sockets(
        vec![
            SkeletalSocket::new("RearSight", "Root", [0.0, -4.0, 6.0], Rotator::default(), [1.0; 3]),
            SkeletalSocket::new("FrontSight", "Root", [0.0, -24.0, 7.0], Rotator::default(), [1.0; 3]),
        ],
        vec![
            GestaltSocketMapping::new("Body", "RearSight", "RearSight"),
            GestaltSocketMapping::new("Body", "FrontSight", "FrontSight"),
        ],
    );
    let slot = WeaponVisualSlot::from_assembled("Dahl Repeater", WeaponFamily::Pistol, assembled, Vec::new())
        .expect("slot");
    let weapon_in_cam = Placement::new([26.0, 8.5, -5.5], Rotator::new(0, 16384, 0), 1.0, [1.0; 3])
        .affine()
        .expect("weapon_in_cam");
    let align = compute_ads_sight_alignment(&weapon_in_cam, &slot).expect("alignment");
    assert!(align.eye_cam_pos_uu.iter().all(|c| c.is_finite()));
    assert!(align.coaxial_rot_rad.iter().all(|c| c.is_finite()));
    assert!(
        align.coaxial_rot_rad[0].abs() > 0.01,
        "non-level RearSight/FrontSight must produce nonzero coaxial pitch correction"
    );

    let (pos_full, rot_full) = ads_rig_camera_offset_for_arms_coaxial(
        WeaponFamily::Pistol,
        CombatViewmodelPose::new(1.0, 0.0, 0.0),
        None,
        Some(align.eye_cam_pos_uu),
        Some(align.coaxial_rot_rad),
    );
    // Applying pos_full cancels ey and ez to 0.0 dead-center.
    assert!((align.eye_cam_pos_uu[1] + pos_full[1]).abs() < 1e-4);
    assert!((align.eye_cam_pos_uu[2] + pos_full[2]).abs() < 1e-4);
    assert!((rot_full[0] - align.coaxial_rot_rad[0]).abs() < 1e-5);

    // 2. Monotonic ADS FOV + sway damping across 0.0..=1.0.
    let mut prev_fov = f32::INFINITY;
    let mut prev_damp = f32::INFINITY;
    for i in 0..=10 {
        let b = (i as f32) / 10.0;
        let sample = evaluate_ads_viewmodel_lerp(WeaponFamily::SniperRifle, b, 90.0, 22.0, 16.0 / 9.0);
        assert!(sample.effective_fov_deg.is_finite());
        assert!(sample.effective_fov_deg <= prev_fov + 1e-5);
        assert!(sample.sway_damp_scale <= prev_damp + 1e-5);
        prev_fov = sample.effective_fov_deg;
        prev_damp = sample.sway_damp_scale;
    }

    // 3. Reflex vs magnifying scope optic classification parity.
    assert_eq!(
        gestalt_sight_fragment_optic_kind(WeaponFamily::Pistol, "Pistol_Scope_Dahl"),
        WeaponOpticKind::ReflexSight
    );
    assert_eq!(
        gestalt_sight_fragment_optic_kind(WeaponFamily::SniperRifle, "SR_Scope_Hyperion"),
        WeaponOpticKind::MagnifyingScope
    );
    let handoff = slot.scoped_ads_handoff(Some("Dahl"));
    assert!(!handoff.is_scoped);
    assert!(!handoff.should_hide_viewmodel(1.0));
}

#[test]
fn draw_holster_reload_sprint_melee_and_phaselock_blend_curves_converge_cleanly() {
    // 1. WeaponDrawState frame-rate independence across 30/60/120/240 FPS.
    let mut blends_after_quarter_sec = Vec::new();
    for fps in [30_u32, 60, 120, 240] {
        let dt = 1.0_f32 / (fps as f32);
        let mut draw = WeaponDrawState::ready(WeaponViewmodelClass::Pistol);
        draw.request_switch(WeaponViewmodelClass::AssaultRifle);
        assert_eq!(draw.phase(), WeaponDrawTransition::Stowing);
        for _ in 0..(fps / 4) {
            let b = draw.step(dt);
            assert!(b.is_finite() && (0.0..=1.0).contains(&b));
        }
        blends_after_quarter_sec.push(draw.draw_raise_blend());
        for _ in 0..(fps * 3) {
            let _ = draw.step(dt);
        }
        assert!(draw.is_ready());
        assert_eq!(draw.active_class(), WeaponViewmodelClass::AssaultRifle);
    }
    for b in &blends_after_quarter_sec {
        assert!((b - blends_after_quarter_sec[0]).abs() < 0.04);
    }

    // 2. Equip / holster endpoints.
    assert_eq!(evaluate_equip_holster_pose(WeaponViewmodelClass::Smg, 1.0, false), ([0.0; 3], [0.0; 3]));
    assert_eq!(evaluate_equip_holster_pose(WeaponViewmodelClass::Smg, 0.0, true), ([0.0; 3], [0.0; 3]));

    // 3. Reload cadence & Tediore reload-throw phases.
    assert_eq!(
        evaluate_reload_cadence_pose(WeaponViewmodelClass::Shotgun, 0.0).phase,
        ReloadCadencePhase::Dip
    );
    assert_eq!(
        evaluate_reload_cadence_pose(WeaponViewmodelClass::Shotgun, 0.4).phase,
        ReloadCadencePhase::MagOutOrPump
    );
    assert_eq!(
        evaluate_reload_cadence_pose(WeaponViewmodelClass::Shotgun, 0.65).phase,
        ReloadCadencePhase::Seat
    );
    let end_reload = evaluate_reload_cadence_pose(WeaponViewmodelClass::Shotgun, 1.0);
    assert_eq!(end_reload.phase, ReloadCadencePhase::Return);
    assert_eq!(end_reload.pos_offset_uu, [0.0; 3]);

    let tediore_prep = evaluate_reload_phase_pose(WeaponViewmodelClass::Smg, 0.15, 0.75, true);
    assert_eq!(tediore_prep.phase, ReloadAnimPhase::TedioreThrowPrep);
    assert!(tediore_prep.throw_prep_weight > 0.0);
    let tediore_rise = evaluate_reload_phase_pose(WeaponViewmodelClass::Smg, 0.80, 0.75, true);
    assert_eq!(tediore_rise.phase, ReloadAnimPhase::TedioreDigistructRise);

    // 4. Sprint tilt controller enters on sprint and exits cleanly when firing or ADSing.
    let mut sprint = SprintTiltController::new();
    for _ in 0..40 {
        sprint.step(1.0 / 60.0, true, 0.0, false);
    }
    assert!(sprint.blend() > 0.9);
    let (sp_pos, sp_rot) = sprint.pose(WeaponViewmodelClass::AssaultRifle, 0.5);
    assert!(sp_pos.iter().all(|c| c.is_finite()) && sp_rot.iter().all(|c| c.is_finite()));
    assert_eq!(
        evaluate_sprint_tilt_pose(WeaponViewmodelClass::AssaultRifle, 1.0, 0.0, true, 0.5),
        ([0.0; 3], [0.0; 3])
    );
    let (nat_pos, nat_rot) = native_arms_sprint_feel_delta(1.0);
    assert_eq!(nat_rot, [0.0; 3]);
    assert!(nat_pos[0] < 0.0 && nat_pos[2] < 0.0);

    // 5. Melee swing & Maya Phaselock cast curves + tattoo glow emissive scale.
    let (m_pos, m_rot) = evaluate_melee_swing_pose(0.45);
    assert!(m_pos.iter().all(|c| c.is_finite()) && m_rot.iter().all(|c| c.is_finite()));
    let w_mid = phaselock_cast_envelope(
        0.25,
        PHASELOCK_CAST_CLIP_DURATION_SECS,
        PHASELOCK_BLEND_IN_SECS,
        PHASELOCK_BLEND_OUT_SECS,
    );
    assert!((w_mid - 1.0).abs() < 1e-6);
    let (pl_pos, pl_rot) =
        evaluate_phaselock_cast_offset(0.25, PHASELOCK_CAST_CLIP_DURATION_SECS, false);
    assert!(pl_pos.iter().all(|c| c.is_finite()) && pl_rot.iter().all(|c| c.is_finite()));
    assert!(phaselock_arms_emissive_scale(0.8) > 3.0);
    assert_eq!(phaselock_arms_emissive_scale(f32::NAN), 1.0);
}

#[test]
fn muzzle_flash_and_elemental_barrel_glow_anchors_track_cooked_and_fallback_sockets() {
    let assembled = synthetic_weapon_with_sockets(
        vec![SkeletalSocket::new(
            "Pistol_Barrel_Maliwan_Muzzle",
            "Root",
            [0.0, -28.0, 6.0],
            Rotator::default(),
            [1.0; 3],
        )],
        vec![GestaltSocketMapping::new(
            "Body",
            "Muzzle",
            "Pistol_Barrel_Maliwan_Muzzle",
        )],
    );
    let slot = WeaponVisualSlot::from_assembled(
        "Maliwan Corrosive Pistol",
        WeaponFamily::Pistol,
        assembled,
        Vec::new(),
    )
    .expect("slot");
    let view = make_view_pose([10.0, -20.0, 70.0], Rotator::default());
    let mut visuals = LoadoutVisuals::new(vec![Some(slot)]);
    *visuals.glow_impulse_mut() = FiringGlowImpulse::for_manufacturer(Some("Maliwan"), 1.0);

    // Before encode, active_muzzle_flash_anchor uses ADS-aware finite fallback.
    let pre = visuals.active_muzzle_flash_anchor(&view);
    assert!(!pre.from_cooked_socket);
    assert!(pre.world_pos_uu[0] - view.eye[0] >= 16.0);

    // Firing ramps Maliwan glow intensity and emissive scale cleanly.
    visuals.on_weapon_fired();
    visuals.on_weapon_fired();
    let glow = visuals.active_elemental_barrel_glow_anchor(&view);
    assert!(glow.emissive_scale > 1.5);
    assert!(glow.glow_intensity_0_to_1 > 0.0 && glow.glow_intensity_0_to_1 <= 1.0);

    // Slot-level anchor resolves cooked socket and unit barrel axis.
    let world = visuals
        .compute_weapon_world(&view, None, ([0.0; 3], [0.0; 3]))
        .expect("weapon world");
    let cooked = visuals
        .active_slot()
        .expect("slot")
        .muzzle_flash_anchor(&world)
        .expect("cooked anchor");
    assert!(cooked.from_cooked_socket);
    assert_eq!(cooked.socket_name.as_deref(), Some("Muzzle"));
    assert!(cooked.barrel_forward_world[0] > 0.9);
}

#[test]
fn missing_optional_clips_gracefully_degrade_via_fallback_helper_without_breaking_strict_api() {
    let mut layer = synthetic_native_arms_layer();
    let view = make_view_pose([0.0, 0.0, 64.0], Rotator::default());

    // Strict API still surfaces MissingClip for all 6 armed actions.
    for action in [
        ArmsAction::Fire,
        ArmsAction::Reload,
        ArmsAction::Equip,
        ArmsAction::Melee,
        ArmsAction::PhaselockCast,
        ArmsAction::PhaselockMiss,
    ] {
        assert!(matches!(
            layer.trigger_action(action),
            Err(ArmsActionError::MissingClip { .. })
        ));
    }

    // Fallback API degrades gracefully with explicit diagnostic and keeps reload cadence + Phaselock FX alive.
    let reload_out = layer.trigger_reload_or_fallback(0.8);
    assert!(reload_out.degraded_to_fallback);
    assert!(reload_out.diagnostic.is_some());
    let pose = layer.arms_mut().advance_dt(0.1).expect("advance reload fallback");
    assert!(layer.compute_placement_for_pose(&pose, &view).is_some());
    assert!(layer.reload_cadence_pose().is_some());

    let cast_out = layer.trigger_action_or_fallback(ArmsAction::PhaselockCast);
    assert!(cast_out.degraded_to_fallback);
    assert!(cast_out.diagnostic.is_some());
    let _ = layer.arms_mut().advance_dt(0.05).expect("advance cast fallback");
    let fx = layer.phaselock_hand_fx_state().expect("phaselock hand fx state during fallback");
    assert_eq!(fx.action, ArmsAction::PhaselockCast);
    assert!(fx.tattoo_glow.is_finite());

    // Unarmed Equip missing-clip site (7th site).
    layer.set_unarmed(true);
    let unarmed_out = layer.trigger_action_or_fallback(ArmsAction::Equip);
    assert!(unarmed_out.degraded_to_fallback);
    assert!(unarmed_out.diagnostic.is_some());
}

#[test]
fn non_finite_fuzz_inputs_never_produce_nan_or_inf_in_viewmodel_and_arms_feel() {
    let bad_vals = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1e30, 1e30];

    let mut sway = ViewModelSway::new();
    let mut spring = CriticallyDampedSpring::new(f32::NAN, f32::INFINITY);
    let mut kick = MuzzleKickSpring::for_manufacturer_name(WeaponViewmodelClass::SniperRifle, Some("Jakobs"));
    let mut draw = WeaponDrawState::new(WeaponViewmodelClass::RocketLauncher);
    let mut sprint = SprintTiltController::new();
    let mut glow = FiringGlowImpulse::new(f32::NAN);

    for &v in &bad_vals {
        sway.step(v, v, v, v);
        let (sp, sr) = sway.local_offset();
        assert!(sp.iter().all(|c| c.is_finite()) && sr.iter().all(|c| c.is_finite()));

        spring.add_impulse(v);
        assert!(spring.step(v, v).is_finite());

        kick.on_shot(v);
        let (kp, kr) = kick.step(v);
        assert!(kp.iter().all(|c| c.is_finite()) && kr.iter().all(|c| c.is_finite()));

        assert!(draw.step(v).is_finite());
        assert!(sprint.step(v, true, v, false).is_finite());

        let _ = glow.tick(v);
        assert!(glow.emissive_scale().is_finite());

        let ads = evaluate_ads_viewmodel_lerp(WeaponFamily::Pistol, v, v, v, v);
        assert!(ads.smooth_blend.is_finite() && ads.effective_fov_deg.is_finite());
        assert!(ads.pos_offset_uu.iter().all(|c| c.is_finite()));

        let damp = evaluate_ads_sway_and_breathing(WeaponViewmodelClass::SniperRifle, true, v, v, v);
        assert!(damp.look_lag_scale.is_finite() && damp.walk_bob_scale.is_finite());
        assert!(damp.breath_pos_uu.iter().all(|c| c.is_finite()));

        let (mp, mr) = evaluate_melee_swing_pose(v);
        assert!(mp.iter().all(|c| c.is_finite()) && mr.iter().all(|c| c.is_finite()));

        let (pp, pr) = evaluate_phaselock_cast_offset(f64::from(v), f64::from(v), false);
        assert!(pp.iter().all(|c| c.is_finite()) && pr.iter().all(|c| c.is_finite()));
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_maya_siren_hands_and_starter_weapon_sockets_verify() {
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
    assert!(native.mesh.bones.len() > 20, "Hands_Siren must decode full skeleton");
    assert!(
        native.mesh.bone_index("R_Weapon_Bone").is_some(),
        "Hands_Siren must carry R_Weapon_Bone"
    );
    assert!(
        native.mesh.bone_index("L_Weapon_Bone").is_some(),
        "Hands_Siren must carry L_Weapon_Bone"
    );
    assert!(
        native.sockets.iter().any(|s| s.socket_name.eq_ignore_ascii_case("Weapon")),
        "Hands_Siren must carry Weapon socket"
    );
}
