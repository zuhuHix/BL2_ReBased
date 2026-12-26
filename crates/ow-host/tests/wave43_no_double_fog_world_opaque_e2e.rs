//! Wave 43 (`w43-fix-double-fog`) pure-CPU synthetic E2E tests for `#1458` Finding #3:
//! preventing live `--play` Pass-2 + Pass-3 double-fogging on world-opaque skinned characters
//! (Claptrap, Knuckle Dragger, Hammerlock, Flynt, Bandits, Bullymongs), pawns, Re-Rez Maya,
//! world skeletal props, dynamic 3D props, and `--play` BSP while preserving:
//! - exact `#1530` standalone inline HeightFog in `anim/gpu.rs` when Pass 3 does NOT run,
//! - exact `SKINNED_GLOBALS_BYTES == 416` 16-byte uniform layout, and
//! - active `#1547` HeightFog, decal lighting, and soft-particle feathering on
//!   `post_ink_translucent` (`vfx` / `ambient_vfx`) drawn AFTER Pass 3.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//! **Status: UNVERIFIED** host pass-coupling rules against running `Borderlands2.exe`
//! (AGENTS.md rules 7 & 9: synthetic fixtures only, zero game payloads, zero `wgpu`).

use ow_core::units::Rotator;
use ow_host::ambient_vfx::{AmbientVfxState, AmbientWeatherPreset};
use ow_host::anim::gpu::{
    SKINNED_GLOBALS_BYTES, SkinnedHeightFogEval, apply_skinned_height_fog_hdr,
    eval_skinned_height_fog, pack_skinned_fog_channels, skinned_shader_wgsl,
};
use ow_host::camera::FlyCamera;
use ow_host::frame::Mat4;
use ow_host::lighting::{HeightFog, SceneLights, SkyLight, Sun};
use ow_host::play::PlayDrawer;
use ow_host::render::{DebugPassMode, FogLayerParams, FogParams, Lighting};
use ow_host::vfx::evaluate_vfx_height_fog_transmittance;

fn assert_near(actual: f32, expected: f32, eps: f32, label: &str) {
    assert!(
        actual.is_finite() && (actual - expected).abs() <= eps,
        "{label}: actual={actual} expected={expected} eps={eps}"
    );
}

fn synthetic_perspective_vp() -> Mat4 {
    FlyCamera::at([0.0, 0.0, 120.0], Rotator::default())
        .view_projection(1280, 720)
        .expect("synthetic perspective VP")
}

fn synthetic_active_scene_lights() -> SceneLights {
    let mut lights = SceneLights::default();
    let mut sun = Sun::default();
    sun.rotation = Rotator::new(-6000, 11000, 0);
    sun.color = [1.0, 0.94, 0.85];
    sun.brightness = 1.35;
    lights.sun = Some(sun);
    lights.suns = 1;

    let mut sky = SkyLight::default();
    sky.color = [0.42, 0.58, 0.82];
    sky.brightness = 0.85;
    sky.lower_color = [0.24, 0.30, 0.38];
    sky.lower_brightness = 0.40;
    lights.sky = Some(sky);
    lights.skies = 1;

    let mut hf = HeightFog::default();
    hf.path = "TheWorld.PersistentLevel.HeightFog_0".to_string();
    hf.level = "Glacial_P".to_string();
    hf.height = 4_000.0;
    hf.color = [0.32, 0.48, 0.72];
    hf.brightness = 1.0;
    hf.density = 0.00035;
    hf.start_distance = 200.0;
    hf.extinction_distance = 18_000.0;
    hf.is_exponential = false;
    hf.max_opacity = Some(0.90);
    hf.kismet_activated = false;
    lights.height_fog = Some(hf.clone());
    lights.height_fogs = vec![hf];
    lights
}

fn synthetic_rich_fog_lighting() -> Lighting {
    let mut fog = FogParams::height_fog([0.28, 0.44, 0.68], 200.0, 0.00035, 4_000.0, 0.0, 0.90, 0.45);
    fog.is_slab = true;
    fog.extinction_distance = 18_000.0;
    fog.secondary = Some(FogLayerParams {
        color: [0.40, 0.32, 0.24],
        start: 100.0,
        max_opacity: 0.75,
        height: 1_800.0,
        height_falloff: 0.0,
        density: 0.00025,
        extinction_distance: 24_000.0,
        is_slab: true,
    });

    let mut base = Lighting::from_scene(&synthetic_active_scene_lights())
        .with_fog(fog)
        .with_rim_color(Some([0.55, 0.72, 0.95]))
        .with_sky_time_of_day(Some(0.625))
        .with_world_time_sec(42.5);
    base.sun_direction = [0.6, 0.2, 0.7745967];
    base.sun = [1.45, 1.32, 1.15];
    base.sky_upper = [0.46, 0.62, 0.84];
    base.sky_lower = [0.22, 0.28, 0.36];
    base.exposure = 1.0;
    base
}

#[test]
fn wave43_world_opaque_lighting_disables_fog_when_fullscreen_active_and_preserves_metadata() {
    let active = synthetic_rich_fog_lighting();

    // 1. Fullscreen HeightFog active (Pass 3 will run): Pass-2 opaque lighting MUST have fog
    //    disabled while preserving all non-fog lighting / SM3 / sky metadata.
    let opaque = PlayDrawer::world_opaque_lighting_for_fullscreen_fog(&active, true);
    assert_near(opaque.fog.max_opacity, 0.0, 1e-7, "opaque fog max_opacity");
    assert_near(opaque.fog.density, 0.0, 1e-7, "opaque fog density");
    assert_near(opaque.fog.inscatter_strength, 0.0, 1e-7, "opaque fog inscatter");
    assert!(opaque.fog.secondary.is_none(), "opaque secondary fog must be cleared");
    assert!(
        !PlayDrawer::lighting_has_active_height_fog(&opaque),
        "opaque lighting must report zero active HeightFog"
    );

    // Direct/indirect lighting & sky/rim metadata must remain intact.
    assert_eq!(opaque.sun_direction, active.sun_direction);
    assert_eq!(opaque.sun, active.sun);
    assert_eq!(opaque.sky_upper, active.sky_upper);
    assert_eq!(opaque.sky_lower, active.sky_lower);
    assert_eq!(opaque.exposure, active.exposure);
    assert_eq!(opaque.rim_color(), active.rim_color());
    assert_eq!(opaque.sky_time_of_day(), active.sky_time_of_day());
    assert_near(
        opaque.world_time_sec(),
        active.world_time_sec(),
        1e-6,
        "world_time_sec preserved",
    );

    // `--play` BSP uniform built from `opaque` carries zero inline fog opacity/density.
    let bsp_u = opaque.to_bsp_uniform();
    assert_near(bsp_u.fog.density, 0.0, 1e-7, "BSP primary fog max opacity disabled");
    assert_near(bsp_u.fog.exp_density, 0.0, 1e-7, "BSP primary exp_density disabled");
    assert!(bsp_u.fog.secondary.is_none(), "BSP secondary fog disabled");

    // 2. Fullscreen HeightFog OFF (standalone/fallback where Pass 3 does NOT run): active fog
    //    must be preserved verbatim.
    let preserved = PlayDrawer::world_opaque_lighting_for_fullscreen_fog(&active, false);
    assert_near(preserved.fog.max_opacity, active.fog.max_opacity, 1e-7, "preserved fog max");
    assert_near(preserved.fog.density, active.fog.density, 1e-7, "preserved fog density");
    assert!(preserved.fog.secondary.is_some(), "preserved secondary fog intact");
    assert!(
        PlayDrawer::lighting_has_active_height_fog(&preserved),
        "preserved lighting must retain active HeightFog"
    );

    // 3. Cooked `Lighting::from_scene` (`has_scene_fog = true`) clears cleanly when Pass 3 runs.
    let scene_lights = synthetic_active_scene_lights();
    let cooked_lighting = Lighting::from_scene(&scene_lights);
    assert!(
        PlayDrawer::lighting_has_active_height_fog(&cooked_lighting),
        "cooked scene lighting fixture must have active HeightFog"
    );
    let cooked_opaque = PlayDrawer::world_opaque_lighting_for_fullscreen_fog(&cooked_lighting, true);
    assert!(
        !PlayDrawer::lighting_has_active_height_fog(&cooked_opaque),
        "cooked opaque lighting must have zero active HeightFog"
    );
    assert_near(cooked_opaque.fog.max_opacity, 0.0, 1e-7, "cooked opaque fog max_opacity");
    let cooked_packed = pack_skinned_fog_channels(&cooked_opaque.fog, false);
    assert!(
        !cooked_packed.will_apply_inline_fog(),
        "cooked opaque lighting must pack zero inline fog for anim/gpu.rs"
    );
    assert_near(cooked_packed.raw_ue3_exp, 0.0, 1e-7, "cooked opaque raw_ue3_exp cleared");
}

#[test]
fn wave43_fullscreen_fog_pass_predicate_matches_renderer_modes_and_vp_invertibility() {
    let vp = synthetic_perspective_vp();
    let active = synthetic_rich_fog_lighting();

    // Active fog + invertible VP in fog-enabled pass modes -> Pass 3 runs.
    for mode in [
        DebugPassMode::Final,
        DebugPassMode::NoOutline,
        DebugPassMode::NoPost,
    ] {
        assert!(
            PlayDrawer::fullscreen_height_fog_active_for_pass(&active, mode, &vp),
            "Pass 3 fullscreen HeightFog must be active for {mode:?}"
        );
    }

    // Fog-disabled debug pass modes -> Pass 3 does NOT run.
    for mode in [
        DebugPassMode::NoFogNoPost,
        DebugPassMode::NoDShadowNoFogNoPost,
    ] {
        assert!(
            !PlayDrawer::fullscreen_height_fog_active_for_pass(&active, mode, &vp),
            "Pass 3 fullscreen HeightFog must be inactive for {mode:?}"
        );
    }

    // Disabled fog -> Pass 3 does NOT run.
    let no_fog = active.with_fog(FogParams::disabled());
    assert!(!PlayDrawer::fullscreen_height_fog_active_for_pass(
        &no_fog,
        DebugPassMode::Final,
        &vp,
    ));

    // Secondary-only fog (primary max_opacity = 0, secondary max_opacity > 0) -> Pass 3 runs.
    let mut sec_only_fog = FogParams::disabled();
    sec_only_fog.secondary = Some(FogLayerParams {
        color: [0.30, 0.42, 0.58],
        start: 150.0,
        max_opacity: 0.65,
        height: 2_000.0,
        height_falloff: 0.0,
        density: 0.0003,
        extinction_distance: 20_000.0,
        is_slab: true,
    });
    let sec_only = no_fog.with_fog(sec_only_fog);
    assert!(PlayDrawer::fullscreen_height_fog_active_for_pass(
        &sec_only,
        DebugPassMode::Final,
        &vp,
    ));

    // Singular or non-finite VP cannot be inverted -> Pass 3 cannot run, so inline fallback stays on.
    let singular_vp = Mat4 {
        cols: [[0.0; 4]; 4],
    };
    let nan_vp = Mat4 {
        cols: [[f32::NAN; 4]; 4],
    };
    assert!(!PlayDrawer::fullscreen_height_fog_active_for_pass(
        &active,
        DebugPassMode::Final,
        &singular_vp,
    ));
    assert!(!PlayDrawer::fullscreen_height_fog_active_for_pass(
        &active,
        DebugPassMode::Final,
        &nan_vp,
    ));

    // Non-finite fog inputs are sanitized cleanly with zero panics.
    let mut bad_fog = FogParams::disabled();
    bad_fog.max_opacity = f32::NAN;
    bad_fog.density = f32::INFINITY;
    let bad_lighting = no_fog.with_fog(bad_fog);
    assert!(!PlayDrawer::lighting_has_active_height_fog(&bad_lighting));
    assert!(!PlayDrawer::fullscreen_height_fog_active_for_pass(
        &bad_lighting,
        DebugPassMode::Final,
        &vp,
    ));
}

#[test]
fn wave43_skinned_gpu_zero_inline_fog_when_disabled_and_wave38_standalone_parity() {
    // 1. Preserve exact 416-byte, 16-byte-aligned `Globals` uniform layout & WGSL guards.
    assert_eq!(SKINNED_GLOBALS_BYTES, 416);
    assert_eq!(SKINNED_GLOBALS_BYTES % 16, 0);
    let wgsl = skinned_shader_wgsl();
    assert!(wgsl.contains("let skip_inline_fog = globals.fog2_extra.w > 0.5;"));
    assert!(wgsl.contains(
        "if (!skip_inline_fog && has_eye && (fog_max > 0.0 || fog2_max > 0.0) && eye_dist > 140.0)"
    ));

    let active_lighting = synthetic_rich_fog_lighting();
    let opaque_lighting = PlayDrawer::world_opaque_lighting_for_fullscreen_fog(&active_lighting, true);
    let standalone_lighting =
        PlayDrawer::world_opaque_lighting_for_fullscreen_fog(&active_lighting, false);

    // 2. When `FogParams::disabled()` (via `opaque_lighting`) is passed to `anim/gpu.rs`:
    //    zero inline fog is packed and zero attenuation/inscatter is applied at ANY actor distance
    //    (Claptrap, Knuckle Dragger, Hammerlock, Flynt, Bandits, Bullymongs).
    let packed_disabled = pack_skinned_fog_channels(&opaque_lighting.fog, false);
    assert_near(packed_disabled.primary_max_opacity, 0.0, 1e-7, "packed disabled primary_max");
    assert!(packed_disabled.secondary.is_none(), "packed disabled secondary is None");
    assert!(
        !packed_disabled.will_apply_inline_fog(),
        "FogParams::disabled() must report will_apply_inline_fog() == false"
    );

    let eye = [0.0, 0.0, 900.0];
    let sun_dir = active_lighting.sun_direction;
    let actor_albedo_hdr = [0.85, 0.62, 0.14]; // Claptrap warm yellow-amber HDR sample
    for dist_uu in [250.0_f32, 1_200.0, 3_500.0, 12_000.0] {
        let frag = [dist_uu, 0.0, 900.0];
        let pass2_eval = eval_skinned_height_fog(&opaque_lighting.fog, eye, frag, sun_dir, false);
        assert_eq!(
            pass2_eval,
            SkinnedHeightFogEval::IDENTITY,
            "Pass-2 skinned actor at {dist_uu} uu must receive ZERO inline fog"
        );
        let pass2_rgb = apply_skinned_height_fog_hdr(actor_albedo_hdr, pass2_eval);
        assert_eq!(
            pass2_rgb, actor_albedo_hdr,
            "Pass-2 skinned actor radiance at {dist_uu} uu must be untouched prior to Pass 3"
        );
    }

    // 3. Demonstrate exact elimination of Pass-2 + Pass-3 double-fogging vs single-pass Pass-3 fog.
    let far_frag = [3_500.0_f32, 0.0, 900.0];
    let single_pass_fog = eval_skinned_height_fog(&active_lighting.fog, eye, far_frag, sun_dir, false);
    assert!(
        single_pass_fog.transmittance < 0.45 && single_pass_fog.inscatter[2] > 0.20,
        "fixture must exert strong fog at 3500 uu: {single_pass_fog:?}"
    );
    let pass2_clean = apply_skinned_height_fog_hdr(
        actor_albedo_hdr,
        eval_skinned_height_fog(&opaque_lighting.fog, eye, far_frag, sun_dir, false),
    );
    let fixed_final = apply_skinned_height_fog_hdr(pass2_clean, single_pass_fog);
    let buggy_pass2 = apply_skinned_height_fog_hdr(actor_albedo_hdr, single_pass_fog);
    let buggy_double_fogged = apply_skinned_height_fog_hdr(buggy_pass2, single_pass_fog);

    // Double-fogging over-attenuates Claptrap's warm red/amber channel (`T^2` instead of `T`) and
    // piles a second layer of blue inscattering on top!
    assert!(
        fixed_final[0] > buggy_double_fogged[0] + 0.04
            && buggy_double_fogged[2] > fixed_final[2] + 0.04,
        "fixing double-fogging must preserve warm actor signal and eliminate excess blue washout: fixed={fixed_final:?} buggy={buggy_double_fogged:?}"
    );

    // 4. Standalone callers (`fullscreen_fog_active == false`) retain exact `#1530` HeightFog parity.
    let packed_standalone = pack_skinned_fog_channels(&standalone_lighting.fog, false);
    assert!(
        packed_standalone.will_apply_inline_fog(),
        "standalone active FogParams must enable inline fog"
    );
    let mut no_sun_scatter = standalone_lighting.fog;
    no_sun_scatter.inscatter_strength = 0.0;
    let standalone_eval =
        eval_skinned_height_fog(&no_sun_scatter, eye, far_frag, [0.0, 0.0, 1.0], false);
    let (ref_t, ref_insc) =
        no_sun_scatter.eval_height_fog_transmittance_and_inscatter(eye[2], far_frag[2], 3_500.0);
    assert_near(standalone_eval.transmittance, ref_t, 1e-5, "standalone #1530 T parity");
    for k in 0..3 {
        assert_near(
            standalone_eval.inscatter[k],
            ref_insc[k],
            1e-4,
            "standalone #1530 inscatter parity",
        );
    }

    // Explicit `skip_inline_fog = true` still suppresses inline fog even on active `FogParams`.
    let packed_skipped = pack_skinned_fog_channels(&active_lighting.fog, true);
    assert!(!packed_skipped.will_apply_inline_fog());
    assert_eq!(
        eval_skinned_height_fog(&active_lighting.fog, eye, far_frag, sun_dir, true),
        SkinnedHeightFogEval::IDENTITY
    );
}

#[test]
fn wave43_vfx_and_ambient_vfx_preserve_active_height_fog_after_pass3() {
    let vp = synthetic_perspective_vp();
    let scene_lights = synthetic_active_scene_lights();
    let active_lighting = synthetic_rich_fog_lighting();
    let eye = [0.0_f32, 0.0, 900.0];

    // Pass 3 is active -> Pass 2 opaque actors/BSP strip inline fog.
    assert!(PlayDrawer::fullscreen_height_fog_active_for_pass(
        &active_lighting,
        DebugPassMode::Final,
        &vp,
    ));
    let opaque_lighting =
        PlayDrawer::world_opaque_lighting_for_fullscreen_fog(&active_lighting, true);
    assert!(!PlayDrawer::lighting_has_active_height_fog(&opaque_lighting));

    // Meanwhile, `post_ink_translucent` (`vfx` / `ambient_vfx`) draws AFTER Pass 3 and MUST still
    // receive active `#1547` HeightFog, decal lighting, and weather soft-particle parameters from
    // the original `active_lighting`!
    let vfx_fog = PlayDrawer::build_live_vfx_atmosphere_fog(
        "Glacial_P",
        &active_lighting,
        Some(&scene_lights),
        eye,
    );
    assert!(
        vfx_fog.max_opacity > 0.5 && vfx_fog.density > 0.0,
        "VFX fog must remain active for Glacial_P post_ink_translucent pass: {vfx_fog:?}"
    );
    let vfx_t_far = evaluate_vfx_height_fog_transmittance(eye, [3_500.0, 0.0, 900.0], &vfx_fog);
    assert!(
        vfx_t_far < 0.65,
        "distant VFX particle must still attenuate with active HeightFog: T={vfx_t_far}"
    );

    let vfx_decal = PlayDrawer::build_live_vfx_decal_lighting(
        "Glacial_P",
        &active_lighting,
        Some(&scene_lights),
        1.0,
    );
    assert!(vfx_decal.enabled, "VFX decal lighting must remain active on Glacial_P");

    let ambient = AmbientVfxState::empty()
        .with_weather_preset(AmbientWeatherPreset::for_map("Glacial_P"))
        .with_outdoor_density(1.0)
        .with_shelter(0.0);
    let (soft_range, near_fade) =
        PlayDrawer::build_live_vfx_soft_particle_params("Glacial_P", Some(&ambient));
    assert!(
        soft_range > 0.0 && near_fade > 0.0,
        "ambient weather soft-particle feathering must remain active: ({soft_range}, {near_fade})"
    );

    // Front-end `Menumap` stays clean identity for VFX (`#1547` invariant preserved).
    let menu_fog = PlayDrawer::build_live_vfx_atmosphere_fog(
        "Menumap",
        &active_lighting,
        Some(&scene_lights),
        eye,
    );
    assert_near(menu_fog.max_opacity, 0.0, 1e-7, "Menumap VFX fog remains neutral");
}
