//! Wave 29 pure-CPU regression suite: zero-panic, bounded-budget & non-finite hardening across
//! VFX, ambient VFX, animation, viewmodel, ink, postprocess, lighting, and lightmaps.
//!
//! AI-assisted (Antigravity / swarm worker w29-vfx-anim-vm).
//! Zero `wgpu::Instance` / `request_device` calls; zero game payloads (synthetic fixtures only).

use ow_assets::skeletal::{Bone, BoneTransform, SkeletalMesh};
use ow_host::ambient_vfx::{
    AMBIENT_TRANSIENT_RING_CAP, AmbientBlend, AmbientQuadShape, AmbientRingParticle,
    AmbientVfxState, MAX_SCREEN_SNOW_SPLATS, camera_snow_gust_count, camera_snow_streak_count,
    camera_snowflake_count,
};
use ow_host::anim::arms::{ArmsAction, MAX_POSE_STEPS, whole_steps};
use ow_host::anim::math::{affine, nlerp, normalize};
use ow_host::anim::pawns::{ElementalAuraKind, ElementalAuraState};
use ow_host::anim::pose::{Local, Skeleton, Wrap, keys_at};
use ow_host::anim::tree::data::{LookAtAxis, SkelControlLookAtSpec};
use ow_host::anim::tree::eval::{
    AdditiveBoneDelta, apply_additive_flinch_overlay, apply_skel_control_look_at,
};
use ow_host::ink::{
    InkDistanceProfile, InkLiveOverrides, InkParams, eval_willow_ink_grazing_gate,
    eval_willow_ink_pair_convexity,
};
use ow_host::lighting::{DynamicLight, PostProcessSettings};
use ow_host::lightmap::{
    clamp_lightmap_uv, parse_shadow_map_1d_tail, sanitize_lightmap_bias, sanitize_lightmap_scale,
    sanitize_lightmap_scale_clamped, sanitize_lightmap_uv_rect, transform_and_clamp_lightmap_uv,
};
use ow_host::loadout::WeaponFamily;
use ow_host::postprocess::{
    PostProcessConfig, PostProcessVolumeBlender, PostProcessVolumeTarget, bloom_mip_sizes,
    bloom_wide_step_scale_for_kernel, dual_octave_bloom_weights,
    eval_tonemap_customizable_channel_params, eval_vignette_gray_analytic, eval_world_dof_coc,
    scaled_size,
};
use ow_host::vfx::{
    MAX_BURST_RINGS, MAX_CASINGS, MAX_HEALING_ORBS, MAX_MUZZLE_FLASHES, MAX_SPARKS,
    MAX_STATUS_PARTICLES, MAX_TENDRILS, MAX_TRACERS, PhaselockModifiers, VfxElement, VfxState,
};
use ow_host::viewmodel::{
    CombatViewmodelPose, MuzzleKickSpring, SprintTiltController, WeaponDrawState,
    WeaponViewmodelClass, evaluate_ads_sway_and_breathing,
    evaluate_procedural_arms_pose_with_combat,
};
use ow_host::weapon::WeaponManufacturerFeel;

fn synthetic_skeleton() -> Skeleton {
    let id = [0.0, 0.0, 0.0, 1.0];
    let bones = vec![
        Bone::new("Root", None, BoneTransform::new(id, [0.0, 0.0, 0.0])),
        Bone::new("Neck", Some(0), BoneTransform::new(id, [0.0, 0.0, 100.0])),
        Bone::new("Head", Some(1), BoneTransform::new(id, [0.0, 0.0, 15.0])),
    ];
    let mesh = SkeletalMesh::new(bones, Vec::new(), Vec::new(), Vec::new(), Vec::new());
    Skeleton::new(&mesh).expect("synthetic skeleton is valid")
}

#[test]
fn vfx_rejects_non_finite_inputs_and_caps_all_pools() {
    let mut vfx = VfxState::new();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        vfx.step(bad);
        vfx.step_clamped(bad);
    }
    assert!(!vfx.spawn_muzzle_flash([f32::NAN, 0.0, 0.0], 1.0));
    assert!(!vfx.spawn_muzzle_flash([0.0, 0.0, 0.0], f32::INFINITY));
    assert!(!vfx.spawn_tracer([f32::INFINITY, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0; 3]));
    assert!(!vfx.spawn_impact([0.0, f32::NAN, 0.0], [0.0, 0.0, 1.0]));
    assert!(!vfx.begin_phaselock_timeline(
        [0.0; 3],
        [100.0, 0.0, 0.0],
        f32::NAN,
        PhaselockModifiers::default(),
    ));
    assert!(!vfx.begin_phaselock_timeline(
        [0.0; 3],
        [100.0, 0.0, 0.0],
        0.0,
        PhaselockModifiers::default(),
    ));

    // Hammer spawns far beyond pool caps and verify counts never exceed bounds.
    for i in 0..(MAX_SPARKS + 200) {
        let p = [i as f32 * 0.1, 0.0, 10.0];
        let _ = vfx.spawn_muzzle_flash(p, 1.0);
        let _ = vfx.spawn_tracer(p, [p[0] + 10.0, 0.0, 10.0], [1.0, 0.8, 0.5]);
        let _ = vfx.spawn_impact(p, [0.0, 0.0, 1.0]);
    }
    for i in 0..40 {
        let p = [i as f32, 0.0, 20.0];
        let _ = vfx.spawn_sweet_release_orbs(p, [0.0, 0.0, 50.0], 8);
        let _ = vfx.spawn_elemental_dot_aura(p, 40.0, VfxElement::Fire);
        let _ = vfx.spawn_phaselock_cast_fx(p, 45.0);
        let _ = vfx.spawn_shell_casing(p, [10.0, 0.0, 0.0], WeaponFamily::Pistol);
    }

    assert!(vfx.muzzle_flash_count() <= MAX_MUZZLE_FLASHES);
    assert!(vfx.tracer_count() <= MAX_TRACERS);
    assert!(vfx.spark_count() <= MAX_SPARKS);
    assert!(vfx.casing_count() <= MAX_CASINGS);
    assert!(vfx.burst_ring_count() <= MAX_BURST_RINGS);
    assert!(vfx.tendril_count() <= MAX_TENDRILS);
    assert!(vfx.healing_orb_count() <= MAX_HEALING_ORBS);
    assert!(vfx.status_particle_count() <= MAX_STATUS_PARTICLES);

    // Stepping with huge finite dt cleanly drains all active effects without NaN/Inf.
    vfx.step(1000.0);
    assert_eq!(vfx.muzzle_flash_count(), 0);
    assert_eq!(vfx.tracer_count(), 0);
    assert_eq!(vfx.spark_count(), 0);
    assert_eq!(vfx.casing_count(), 0);
    assert_eq!(vfx.healing_orb_count(), 0);
    assert_eq!(vfx.status_particle_count(), 0);
}

#[test]
fn ambient_vfx_guards_non_finite_dt_splats_and_transient_ring() {
    let mut amb = AmbientVfxState::empty()
        .with_snowfall_intensity(1.0)
        .with_outdoor_density(1.0);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5, 0.0] {
        amb.step(bad);
        amb.step_with_camera_velocity(bad, [f32::NAN, f32::INFINITY, -f32::INFINITY]);
        amb.set_outdoor_density(bad);
        amb.set_shelter(bad);
        amb.set_ads_blend(bad);
        amb.set_screen_splat_viewport_aspect(bad);
    }
    assert_eq!(amb.camera_velocity(), [0.0; 3]);
    assert!(amb.outdoor_density().is_finite());
    assert!(amb.shelter_01().is_finite());
    assert!(amb.ads_blend().is_finite());

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        assert_eq!(camera_snowflake_count(bad), 0);
        assert_eq!(camera_snow_streak_count(bad), 0);
        assert_eq!(camera_snow_gust_count(bad), 0);
    }

    // Repeated large finite steps keep snow splats strictly bounded.
    for _ in 0..64 {
        amb.step(100.0);
        assert!(amb.collect_screen_snow_splats().len() <= MAX_SCREEN_SNOW_SPLATS);
    }

    // Reject invalid transient ring particles; cap valid ones.
    let bad_p = AmbientRingParticle {
        position: [f32::NAN, 0.0, 0.0],
        velocity: [0.0; 3],
        half_size: 4.0,
        roll_rad: 0.0,
        angular_vel: 0.0,
        color: [1.0; 4],
        shape: AmbientQuadShape::SmokeWisp,
        blend: AmbientBlend::Alpha,
        age: 0.0,
        duration: 1.0,
    };
    assert!(!amb.push_transient_particle(bad_p));
    let mut good_p = bad_p;
    good_p.position = [0.0; 3];
    for _ in 0..(AMBIENT_TRANSIENT_RING_CAP + 16) {
        assert!(amb.push_transient_particle(good_p));
    }
    assert!(amb.transient_ring_len() <= AMBIENT_TRANSIENT_RING_CAP);
    // AmbientVfxState::step clamps each step to MAX_AMBIENT_STEP_DT_S (0.25 s), so 5 steps expire a 1.0 s particle.
    for _ in 0..5 {
        amb.step(f32::MAX);
    }
    assert_eq!(amb.transient_ring_len(), 0);
}

#[test]
fn anim_keys_at_whole_steps_math_and_aura_overflow_safety() {
    // keys_at must return None for n == 0 or non-finite frame position without panicking.
    assert_eq!(keys_at(0.0, 0, Wrap::Loop), None);
    assert_eq!(keys_at(0.0, 0, Wrap::Clamp), None);
    assert_eq!(keys_at(f64::NAN, 4, Wrap::Loop), None);
    assert_eq!(keys_at(f64::INFINITY, 4, Wrap::Clamp), None);
    assert_eq!(keys_at(0.5, 2, Wrap::Clamp), Some((0, 1, 0.5)));

    // math guards
    assert_eq!(normalize([0.0; 4]), None);
    assert_eq!(normalize([f64::NAN, 0.0, 0.0, 1.0]), None);
    assert_eq!(normalize([1e200, 0.0, 0.0, 0.0]), None);
    assert_eq!(nlerp([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], f64::NAN), None);
    assert_eq!(affine([0.0; 4], [0.0; 3]), None);

    // whole_steps must reset NaN/Inf/negative carry and reject bad step sizes.
    let mut carry = f64::NAN;
    assert_eq!(whole_steps(&mut carry, 0.05, 1.0 / 60.0), 3);
    assert!(carry.is_finite() && carry >= 0.0 && carry < 1.0 / 60.0);

    let mut inf_carry = f64::INFINITY;
    assert_eq!(whole_steps(&mut inf_carry, 0.0, 1.0 / 60.0), 0);
    assert_eq!(inf_carry, 0.0);

    let mut huge_carry = 1.0;
    assert_eq!(whole_steps(&mut huge_carry, f64::MAX, 1.0 / 60.0), MAX_POSE_STEPS);
    assert!(huge_carry.is_finite() && huge_carry >= 0.0);

    assert_eq!(whole_steps(&mut huge_carry, 1.0, f64::NAN), 0);
    assert_eq!(whole_steps(&mut huge_carry, 1.0, 0.0), 0);
    assert_eq!(whole_steps(&mut huge_carry, 1.0, f64::INFINITY), 0);

    // ElementalAuraState must not latch NaN on huge finite dt_sec.
    let mut aura = ElementalAuraState::new();
    aura.apply(ElementalAuraKind::Burn, f32::MAX);
    let _ = aura.tick(0.1);
    let s1 = aura.tick(f32::MAX);
    assert!(s1.emissive_strength.is_finite());
    assert!(s1.emissive_tint_rgb.iter().all(|c| c.is_finite()));
    let s2 = aura.tick(0.5);
    assert!(s2.emissive_strength.is_finite());
}

#[test]
fn anim_tree_look_at_and_flinch_reject_non_finite_and_preserve_finiteness() {
    let skel = synthetic_skeleton();
    let mut locals = skel.bind.clone();

    let mut ctrl = SkelControlLookAtSpec::new("Head", "SkelControlLookAt", "Synth.Head");
    ctrl.look_at_axis = LookAtAxis::X;
    ctrl.invert_look_at_axis = false;
    ctrl.control_strength = 1.0;
    ctrl.enable_limit = true;
    ctrl.dead_zone_angle_deg = 0.0;
    ctrl.max_angle_deg = 60.0;
    ctrl.outer_max_angle_deg = 90.0;

    assert_eq!(
        apply_skel_control_look_at(&skel, &mut locals, &[ctrl.clone()], [f32::NAN; 3], 1.0),
        0
    );
    assert_eq!(
        apply_skel_control_look_at(&skel, &mut locals, &[ctrl.clone()], [100.0, 0.0, 100.0], f32::NAN),
        0
    );
    let modified = apply_skel_control_look_at(&skel, &mut locals, &[ctrl], [200.0, 80.0, 120.0], 1.0);
    assert_eq!(modified, 1);
    assert!(locals.iter().all(|l| l.rotation.iter().all(|c| c.is_finite())));

    // Additive flinch overlay with extreme existing translation must not produce Inf/NaN.
    locals[2].translation = [f64::MAX * 0.99, 0.0, 0.0];
    let deltas = vec![
        AdditiveBoneDelta::identity(),
        AdditiveBoneDelta::new([f64::NAN, 0.0, 0.0, 1.0], [f64::INFINITY; 3], 1.0),
        AdditiveBoneDelta::new([0.0, 0.0, 0.0, 1.0], [f64::MAX * 0.5, 0.0, 0.0], 1.0),
    ];
    let _ = apply_additive_flinch_overlay(&skel, &mut locals, &deltas);
    assert!(locals[2].translation.iter().all(|c| c.is_finite()));
    assert!(locals[1].rotation.iter().all(|c| c.is_finite()));

    // Mismatched slice lengths return 0 without panicking.
    let mut short_locals: Vec<Local> = skel.bind[..1].to_vec();
    assert_eq!(apply_additive_flinch_overlay(&skel, &mut short_locals, &deltas), 0);
}

#[test]
fn viewmodel_recoil_draw_sprint_and_procedural_pose_bounds_safety() {
    let mut recoil = MuzzleKickSpring::new(WeaponViewmodelClass::Shotgun, WeaponManufacturerFeel::Jakobs);
    recoil.on_shot(f32::NAN);
    recoil.on_shot(f32::INFINITY);
    let (pos, rot) = recoil.step(f32::NAN);
    assert!(pos.iter().chain(rot.iter()).all(|v| v.is_finite()));
    let (pos2, rot2) = recoil.step(100.0);
    assert!(pos2.iter().chain(rot2.iter()).all(|v| v.is_finite()));

    let mut draw = WeaponDrawState::new(WeaponViewmodelClass::Pistol);
    draw.request_switch(WeaponViewmodelClass::RocketLauncher);
    assert!(draw.step(f32::NAN).is_finite());
    assert!(draw.step(f32::INFINITY).is_finite());

    let mut sprint = SprintTiltController::default();
    assert!(sprint.step(f32::NAN, true, f32::NAN, false).is_finite());
    assert!(sprint.step(0.5, true, 0.0, false).is_finite());

    let sway = evaluate_ads_sway_and_breathing(
        WeaponViewmodelClass::SniperRifle,
        true,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    );
    assert!(sway.look_lag_scale.is_finite());
    assert!(sway.walk_bob_scale.is_finite());
    assert!(sway.breath_pos_uu.iter().chain(sway.breath_rot_rad.iter()).all(|v| v.is_finite()));

    // Out-of-range camera_bone on procedural pose must return Ok(bind) or safe pose, never panic.
    let skel = synthetic_skeleton();
    let res = evaluate_procedural_arms_pose_with_combat(
        &skel,
        999,
        f64::NAN,
        ArmsAction::Fire,
        f64::INFINITY,
        WeaponFamily::Pistol,
        CombatViewmodelPose::default(),
    );
    assert!(res.is_ok());
}

#[test]
fn ink_postprocess_lighting_and_lightmap_non_finite_and_divzero_safety() {
    // Ink sanitization & evaluation.
    let mut bad_ink = InkParams::with_default_fov(1280, 720, f32::NAN, f32::NAN);
    bad_ink.normal_weight = f32::INFINITY;
    bad_ink.detail_weight = -5.0;
    let bad_ink = bad_ink.sanitized();
    assert!(
        bad_ink.near_plane.is_finite()
            && bad_ink.strength.is_finite()
            && bad_ink.normal_weight.is_finite()
            && bad_ink.detail_weight.is_finite()
    );

    let bad_overrides = InkLiveOverrides {
        ink_strength: Some(f32::NAN),
        depth_threshold_scale: Some(f32::INFINITY),
        normal_threshold_scale: Some(f32::NEG_INFINITY),
        far_fade_start_uu: Some(f32::NAN),
        far_fade_end_uu: Some(-10.0),
    }
    .sanitized();
    assert!(bad_overrides.ink_strength.is_none());
    assert!(bad_overrides.depth_threshold_scale.is_none());
    assert!(bad_overrides.normal_threshold_scale.is_none());
    assert!(bad_overrides.far_fade_start_uu.is_none());
    assert_eq!(bad_overrides.far_fade_end_uu, Some(2.0));

    let prof = InkDistanceProfile::new(f32::NAN, -50.0, f32::INFINITY).sanitized();
    assert!(prof.near_fade_start_uu < prof.far_fade_end_uu);
    for d in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0, 0.0, 5000.0] {
        assert!(prof.evaluate_ink_distance_weight(d).is_finite());
        assert!(prof.attenuate_edge(f32::NAN, d) == 0.0);
    }
    assert_eq!(eval_willow_ink_pair_convexity(f32::NAN, 0.5, 0.5, 10.0), 0.0);
    assert_eq!(eval_willow_ink_grazing_gate(f32::NAN, 1.0), 0.0);

    // PostProcess sanitization, div-by-zero & volume blender.
    assert_eq!(bloom_mip_sizes(0, 0), ((1, 1), (1, 1)));
    assert_eq!(scaled_size(0, 0, f32::NAN), (1, 1));
    assert_eq!(dual_octave_bloom_weights(f32::NAN), (1.0, 0.0));
    assert_eq!(dual_octave_bloom_weights(-1.0), (1.0, 0.0));
    assert!(bloom_wide_step_scale_for_kernel(f32::INFINITY).is_finite());
    for c in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 10.0, f32::MAX] {
        let tm = eval_tonemap_customizable_channel_params(c, f32::NAN, 0.0, f32::INFINITY);
        assert!(tm.is_finite() && (0.0..=1.0).contains(&tm));
    }
    assert!(eval_vignette_gray_analytic([f32::NAN, f32::INFINITY]).is_finite());

    let mut bad_pp_settings = PostProcessSettings::default();
    bad_pp_settings.bloom_scale = f32::NAN;
    bad_pp_settings.bloom_threshold = -1.0;
    bad_pp_settings.bloom_screen_blend_threshold = f32::NEG_INFINITY;
    bad_pp_settings.dof_focus_distance = f32::INFINITY;
    bad_pp_settings.dof_focus_inner_radius = f32::NAN;
    bad_pp_settings.dof_falloff_exponent = 0.0;
    bad_pp_settings.dof_max_far_blur_amount = 5.0;
    bad_pp_settings.tonemapper_scale = f32::NAN;
    let bad_pp_settings = bad_pp_settings.sanitized();

    let cfg = PostProcessConfig::hdr(bad_pp_settings.clone());
    assert!(cfg.effective_bloom_scale().is_finite());
    assert!(cfg.effective_bloom_threshold() > 0.0);
    assert!(cfg.effective_bloom_screen_blend_threshold() > 0.0);
    assert!(eval_world_dof_coc(f32::NAN, &bad_pp_settings) == 0.0);

    let mut blender = PostProcessVolumeBlender::with_blend_duration(
        PostProcessVolumeTarget::default(),
        f32::NAN,
    );
    blender.set_target(PostProcessVolumeTarget::from_post_process_settings(&bad_pp_settings));
    let cur = blender.update(f32::NAN);
    assert!(cur.bloom_scale.is_finite());
    assert!(blender.update(f32::INFINITY).bloom_scale.is_finite());

    // Lighting: DynamicLight::score must never return NaN/Inf/negative.
    let mut bad_light = DynamicLight::point("bad", [0.0; 3], [1.0; 3], 1.0, 100.0);
    bad_light.brightness = f32::NAN;
    assert_eq!(bad_light.score(), 0.0);
    bad_light.brightness = -5.0;
    assert_eq!(bad_light.score(), 0.0);
    bad_light.brightness = f32::INFINITY;
    assert_eq!(bad_light.score(), 0.0);

    // Lightmap sanitization & malformed ShadowMap1D tail rejection.
    assert_eq!(sanitize_lightmap_scale([f32::NAN, -1.0, f32::INFINITY]), [0.0; 3]);
    assert_eq!(sanitize_lightmap_scale_clamped([99999.0, 1.0, 0.0])[0], 1024.0);
    assert_eq!(sanitize_lightmap_bias([f32::NAN, f32::INFINITY, -0.25]), [0.0, 0.0, -0.25]);
    assert_eq!(sanitize_lightmap_uv_rect([0.0, 1.0], [0.0, 0.0]), None);
    assert_eq!(clamp_lightmap_uv([f32::NAN, 2.5]), [0.0, 1.0]);
    // f64 arithmetic keeps finite f32::MAX inputs finite and clamps into [0.0, 1.0].
    assert_eq!(
        transform_and_clamp_lightmap_uv([0.5, 0.5], [f32::MAX, 1.0], [f32::MAX, 0.0]),
        [1.0, 0.5]
    );
    assert_eq!(
        transform_and_clamp_lightmap_uv([f32::NAN, 0.5], [1.0, 1.0], [0.0, f32::INFINITY]),
        [0.0, 0.0]
    );
    // Negative count / truncated / trailing-byte ShadowMap1D tails must fail cleanly.
    assert!(parse_shadow_map_1d_tail(&[]).is_err());
    assert!(parse_shadow_map_1d_tail(&(-1i32).to_le_bytes()).is_err());
    assert!(parse_shadow_map_1d_tail(&[0, 0, 0, 0]).is_err());
}
