//! Wave 40 pure-CPU synthetic E2E tests for live `PlayDrawer` wiring of `#1531` VFX HeightFog,
//! persistent surface decal sun/sky/shadow lighting, and weather soft-particle feathering across:
//! - outdoor sunlit snow (`Glacial_P`) vs dense blizzard fog vs dark indoor shadow
//! - `Menumap` and empty/untitled scene clean neutral identity fallbacks
//! - map transition / reload resets
//! - `recommended_weather_soft_particle_params` live scaling across weather modes & shelter
//! - `NaN` / `Inf` / missing `SceneLights` resilience (zero panics, finite clamped outputs).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Status: **UNVERIFIED** host-side VFX lighting wire-up.

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::units::Rotator;
use ow_host::ambient_vfx::{
    AmbientVfxState, AmbientWeatherMode, AmbientWeatherPreset,
    recommended_weather_soft_particle_params,
};
use ow_host::lighting::{HeightFog, SceneLights, SkyLight, Sun};
use ow_host::play::{PlayDrawReport, PlayDrawer};
use ow_host::render::{FogParams, Lighting};
use ow_host::vfx::{
    ImpactDecalKind, VfxAtmosphereFog, VfxDecalLighting, apply_decal_lighting,
    evaluate_decal_lighting, evaluate_vfx_height_fog_transmittance, surface_decal_base_rgb,
};

fn assert_fog_finite(fog: VfxAtmosphereFog, ctx: &str) {
    assert!(
        fog.color_rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
        "{ctx}: non-finite or negative fog color"
    );
    assert!(
        fog.max_opacity.is_finite() && (0.0..=1.0).contains(&fog.max_opacity),
        "{ctx}: bad max_opacity {}",
        fog.max_opacity
    );
    assert!(
        fog.density.is_finite() && fog.density >= 0.0,
        "{ctx}: bad density {}",
        fog.density
    );
    assert!(fog.height_z.is_finite(), "{ctx}: bad height_z");
    assert!(
        fog.height_falloff.is_finite() && fog.height_falloff >= 0.0,
        "{ctx}: bad height_falloff"
    );
    assert!(
        fog.start_distance.is_finite() && fog.start_distance >= 0.0,
        "{ctx}: bad start_distance"
    );
    assert!(
        fog.extinction_distance.is_finite() && fog.extinction_distance >= 0.0,
        "{ctx}: bad extinction_distance"
    );
}

fn assert_decal_finite(decal: VfxDecalLighting, ctx: &str) {
    assert!(
        decal.sun_dir.iter().all(|c| c.is_finite()),
        "{ctx}: non-finite sun_dir"
    );
    assert!(
        decal.sun_color_rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
        "{ctx}: bad sun_color_rgb"
    );
    assert!(
        decal.sky_color_rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
        "{ctx}: bad sky_color_rgb"
    );
    assert!(
        decal.ground_color_rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
        "{ctx}: bad ground_color_rgb"
    );
    assert!(
        decal.shadow_visibility.is_finite() && (0.0..=1.0).contains(&decal.shadow_visibility),
        "{ctx}: bad shadow_visibility {}",
        decal.shadow_visibility
    );
    assert!(
        decal.min_ambient_floor.is_finite() && (0.0..=1.0).contains(&decal.min_ambient_floor),
        "{ctx}: bad min_ambient_floor {}",
        decal.min_ambient_floor
    );
}

fn synthetic_glacial_scene_lights(dense_blizzard: bool) -> SceneLights {
    let mut lights = SceneLights::default();
    let mut sun = Sun::default();
    sun.rotation = Rotator::new(-6500, 12000, 0);
    sun.color = [1.0, 0.94, 0.86];
    sun.brightness = if dense_blizzard { 0.45 } else { 1.4 };
    lights.sun = Some(sun);
    lights.suns = 1;

    let mut sky = SkyLight::default();
    sky.color = [0.46, 0.62, 0.84];
    sky.brightness = if dense_blizzard { 0.55 } else { 0.85 };
    sky.lower_color = [0.30, 0.36, 0.44];
    sky.lower_brightness = 0.45;
    lights.sky = Some(sky);
    lights.skies = 1;

    let mut hf = HeightFog::default();
    hf.path = "TheWorld.PersistentLevel.HeightFog_0".to_string();
    hf.level = "Glacial_P".to_string();
    hf.height = 1800.0;
    hf.color = [0.58, 0.72, 0.90];
    hf.brightness = 1.0;
    hf.density = if dense_blizzard { 0.0014 } else { 0.00025 };
    hf.start_distance = if dense_blizzard { 120.0 } else { 600.0 };
    hf.extinction_distance = if dense_blizzard { 6_000.0 } else { 40_000.0 };
    hf.is_exponential = true;
    hf.height_falloff = Some(0.00025);
    hf.max_opacity = Some(if dense_blizzard { 0.92 } else { 0.65 });
    hf.kismet_activated = false;
    lights.height_fog = Some(hf.clone());
    lights.height_fogs = vec![hf];
    lights
}

#[test]
fn wave40_outdoor_sunlit_snow_vs_dense_blizzard_vs_indoor_shadow() {
    let cam = [0.0_f32, 0.0, 200.0];
    let target = [2500.0_f32, 0.0, 200.0];

    let clear_lights = synthetic_glacial_scene_lights(false);
    let blizzard_lights = synthetic_glacial_scene_lights(true);
    let clear_lighting = Lighting::from_scene(&clear_lights);
    let blizzard_lighting = Lighting::from_scene(&blizzard_lights);

    // 1. Atmospheric HeightFog: dense blizzard attenuates distant VFX much stronger than clear snow.
    let fog_clear = PlayDrawer::build_live_vfx_atmosphere_fog(
        "Glacial_P",
        &clear_lighting,
        Some(&clear_lights),
        cam,
    );
    let fog_blizzard = PlayDrawer::build_live_vfx_atmosphere_fog(
        "Glacial_P",
        &blizzard_lighting,
        Some(&blizzard_lights),
        cam,
    );
    assert_fog_finite(fog_clear, "clear glacial fog");
    assert_fog_finite(fog_blizzard, "blizzard glacial fog");
    assert!(fog_clear.is_active(), "clear Glacial_P fog must be active");
    assert!(fog_blizzard.is_active(), "blizzard Glacial_P fog must be active");

    let t_clear = evaluate_vfx_height_fog_transmittance(cam, target, &fog_clear);
    let t_blizzard = evaluate_vfx_height_fog_transmittance(cam, target, &fog_blizzard);
    assert!(
        t_blizzard < t_clear && t_clear < 1.0,
        "blizzard fog transmittance must be lower than clear snow fog"
    );

    // 2. Persistent decal lighting: outdoor sunlit snow vs dark indoor shelter shadow.
    let decal_outdoor = PlayDrawer::build_live_vfx_decal_lighting(
        "Glacial_P",
        &clear_lighting,
        Some(&clear_lights),
        1.0,
    );
    let decal_indoor = PlayDrawer::build_live_vfx_decal_lighting(
        "Glacial_P",
        &clear_lighting,
        Some(&clear_lights),
        0.0,
    );
    assert_decal_finite(decal_outdoor, "outdoor sunlit decal");
    assert_decal_finite(decal_indoor, "indoor shadow decal");
    assert!(decal_outdoor.enabled);
    assert!(decal_indoor.enabled);
    assert_eq!(decal_outdoor.shadow_visibility, 1.0);
    assert_eq!(decal_indoor.shadow_visibility, 0.0);

    let footprint_rgb = surface_decal_base_rgb(ImpactDecalKind::SnowFootprint);
    let bullet_rgb = surface_decal_base_rgb(ImpactDecalKind::BulletHole);
    let fp_out = apply_decal_lighting(footprint_rgb, [0.0, 0.0, 1.0], &decal_outdoor);
    let fp_in = apply_decal_lighting(footprint_rgb, [0.0, 0.0, 1.0], &decal_indoor);
    let bh_out = apply_decal_lighting(bullet_rgb, [0.0, 0.0, 1.0], &decal_outdoor);
    let bh_in = apply_decal_lighting(bullet_rgb, [0.0, 0.0, 1.0], &decal_indoor);
    for ch in 0..3 {
        assert!(
            fp_in[ch] < fp_out[ch],
            "indoor snow footprint channel {ch} must be darker than outdoor sunlit snow"
        );
        assert!(
            bh_in[ch] < bh_out[ch],
            "indoor bullet hole channel {ch} must be darker than outdoor sunlit snow"
        );
        assert!(
            fp_in[ch] > 0.0,
            "ambient floor must keep indoor snow footprint non-zero"
        );
    }

    // 3. Fallback to `SceneLights` active HeightFog when `Lighting::viewer()` carries disabled fog.
    let viewer_lighting = Lighting::viewer();
    let fog_from_scene_lights = PlayDrawer::build_live_vfx_atmosphere_fog(
        "Glacial_P",
        &viewer_lighting,
        Some(&blizzard_lights),
        cam,
    );
    assert_fog_finite(fog_from_scene_lights, "scene_lights fallback fog");
    assert!(
        fog_from_scene_lights.is_active(),
        "SceneLights fallback must supply active HeightFog when Lighting::viewer fog is disabled"
    );
}

#[test]
fn wave40_menumap_and_untitled_scenes_stay_strict_identity_defaults() {
    let lights = synthetic_glacial_scene_lights(true);
    let lighting = Lighting::from_scene(&lights);
    let cam = [100.0_f32, -200.0, 150.0];
    let ambient = AmbientVfxState::empty()
        .with_weather_preset(AmbientWeatherPreset::for_map("Glacial_P"))
        .with_outdoor_density(1.0);

    for map_name in ["Menumap", "menumap", "MENUMAP_P", "", "   "] {
        let fog = PlayDrawer::build_live_vfx_atmosphere_fog(map_name, &lighting, Some(&lights), cam);
        let decal = PlayDrawer::build_live_vfx_decal_lighting(map_name, &lighting, Some(&lights), 1.0);
        let soft = PlayDrawer::build_live_vfx_soft_particle_params(map_name, Some(&ambient));

        assert_eq!(fog, VfxAtmosphereFog::default(), "{map_name}: fog must be identity default");
        assert!(!fog.is_active());
        assert_eq!(decal, VfxDecalLighting::default(), "{map_name}: decal must be identity default");
        assert!(!decal.enabled);
        assert_eq!(
            evaluate_decal_lighting(&decal, [0.0, 0.0, 1.0]),
            [1.0, 1.0, 1.0],
            "{map_name}: disabled decal lighting must evaluate to exact unit identity"
        );
        assert_eq!(soft, (0.0, 0.0), "{map_name}: soft particles must be disabled");
    }
}

#[test]
fn wave40_soft_particle_params_and_headless_play_drawer_live_resolution_and_reset() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let lights = synthetic_glacial_scene_lights(true);
    let lighting = Lighting::from_scene(&lights);
    let cam = [0.0_f32, 0.0, 120.0];

    let ambient_outdoor = AmbientVfxState::empty()
        .with_weather_preset(AmbientWeatherPreset::for_map("Glacial_P"))
        .with_outdoor_density(1.0)
        .with_shelter(0.0);
    let expected_blizzard_soft =
        recommended_weather_soft_particle_params(AmbientWeatherMode::SnowBlizzard, 1.0);
    assert!(expected_blizzard_soft.0 > 0.0 && expected_blizzard_soft.1 > 0.0);

    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_ambient_vfx(ambient_outdoor);

    let (fog_out, decal_out, soft_out) = drawer.sync_live_vfx_renderer_atmosphere(&lighting, cam);
    assert!(fog_out.is_active());
    assert!(decal_out.enabled);
    assert_eq!(decal_out.shadow_visibility, 1.0);
    assert_eq!(soft_out, expected_blizzard_soft);

    // Sheltering indoors attenuates soft particles to `(0.0, 0.0)` and drops decal shadow visibility to `0.0`.
    let ambient_indoor = AmbientVfxState::empty()
        .with_weather_preset(AmbientWeatherPreset::for_map("Glacial_P"))
        .with_outdoor_density(1.0)
        .with_shelter(1.0);
    let mut indoor_drawer = drawer.with_ambient_vfx(ambient_indoor);
    let (_, decal_in, soft_in) = indoor_drawer.resolve_live_vfx_frame_params(&lighting, cam);
    assert_eq!(decal_in.shadow_visibility, 0.0);
    assert_eq!(soft_in, (0.0, 0.0));

    // Map transition to `Menumap` cleanly resets live VFX fog, decal lighting, and soft particles to identity.
    let _ = indoor_drawer.reset_for_map_transition("Menumap", None, None, false);
    indoor_drawer.reset_vfx_atmosphere_and_decal_lighting();
    let (fog_menu, decal_menu, soft_menu) =
        indoor_drawer.resolve_live_vfx_frame_params(&lighting, cam);
    assert_eq!(fog_menu, VfxAtmosphereFog::default());
    assert_eq!(decal_menu, VfxDecalLighting::default());
    assert_eq!(soft_menu, (0.0, 0.0));
}

#[test]
fn wave40_nan_inf_and_missing_scene_lights_resilience() {
    let mut dirty_fog = FogParams::disabled();
    dirty_fog.color = [f32::NAN, f32::INFINITY, -4.0];
    dirty_fog.max_opacity = f32::NAN;
    dirty_fog.density = f32::INFINITY;
    dirty_fog.height = f32::NEG_INFINITY;
    dirty_fog.height_falloff = f32::NAN;
    dirty_fog.start = -50.0;
    dirty_fog.extinction_distance = f32::NAN;
    dirty_fog.is_slab = true;

    let mut dirty_lighting = Lighting::viewer().with_fog(dirty_fog);
    dirty_lighting.sun_direction = [f32::NAN, f32::INFINITY, 0.0];
    dirty_lighting.sun = [f32::NAN, -2.0, f32::INFINITY];
    dirty_lighting.sky_upper = [f32::NEG_INFINITY, f32::NAN, 0.5];
    dirty_lighting.sky_lower = [0.25, f32::NAN, f32::INFINITY];
    dirty_lighting.exposure = f32::NAN;

    // Non-finite camera eye returns identity default fog.
    let fog_bad_cam = PlayDrawer::build_live_vfx_atmosphere_fog(
        "Glacial_P",
        &dirty_lighting,
        None,
        [f32::NAN, 0.0, f32::INFINITY],
    );
    assert_eq!(fog_bad_cam, VfxAtmosphereFog::default());

    // Finite camera eye with dirty lighting & missing SceneLights stays finite and safe.
    let fog_dirty = PlayDrawer::build_live_vfx_atmosphere_fog(
        "Glacial_P",
        &dirty_lighting,
        None,
        [0.0, 0.0, 100.0],
    );
    assert_fog_finite(fog_dirty, "dirty lighting fog");
    assert!(!fog_dirty.is_active(), "NaN max_opacity must not activate fog");

    for bad_exposure in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 0.0, 1.0, 9.0] {
        let decal = PlayDrawer::build_live_vfx_decal_lighting(
            "Glacial_P",
            &dirty_lighting,
            None,
            bad_exposure,
        );
        assert_decal_finite(decal, "dirty lighting decal");
        let lit = evaluate_decal_lighting(&decal, [0.0, 0.0, 1.0]);
        assert!(
            lit.iter().all(|c| c.is_finite() && *c >= 0.0),
            "evaluated decal lighting must stay finite and non-negative"
        );
    }

    // Missing AmbientVfxState disables soft particles cleanly.
    assert_eq!(
        PlayDrawer::build_live_vfx_soft_particle_params("Glacial_P", None),
        (0.0, 0.0)
    );

    // Classic slab HeightFog via SceneLights with NaN brightness still produces finite slab fog.
    let mut slab_lights = SceneLights::default();
    let mut slab = HeightFog::default();
    slab.height = 1200.0;
    slab.color = [0.45, 0.60, 0.78];
    slab.brightness = f32::NAN;
    slab.density = 0.0005;
    slab.start_distance = 100.0;
    slab.extinction_distance = 12_000.0;
    slab.is_exponential = false;
    slab.kismet_activated = false;
    slab_lights.height_fogs = vec![slab];

    let slab_fog = PlayDrawer::build_live_vfx_atmosphere_fog(
        "Sanctuary_P",
        &Lighting::viewer(),
        Some(&slab_lights),
        [0.0, 0.0, 100.0],
    );
    assert_fog_finite(slab_fog, "classic slab fallback");
    assert!(slab_fog.is_active());
    assert!(slab_fog.is_slab);
    assert_eq!(slab_fog.extinction_distance, 12_000.0);
}
