//! Wave 9B #3 E2E tests: real-time flickering fire-barrel / furnace / torch & electric-spark /
//! hologram dynamic point lights synthesized from `AmbientVfxState` and merged live through
//! `PlayDrawer::sync_frame_dynamic_lights`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only (`AGENTS.md` rule 9).

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::units::Rotator;
use ow_host::ambient_vfx::{
    AMBIENT_FIRE_LIGHT_CULL_DIST_UU, AMBIENT_SPARK_LIGHT_CULL_DIST_UU, AmbientEmitter,
    AmbientEmitterKind, AmbientVfxState, MAX_AMBIENT_FLICKER_LIGHTS,
};
use ow_host::lighting::{DynamicLight, MAX_DYNAMIC_LIGHTS};
use ow_host::play::{PlayDrawReport, PlayDrawer};
use ow_host::render::Drawer;

fn synthetic_emitter(
    name: &str,
    template: &str,
    location: [f32; 3],
    kind: AmbientEmitterKind,
    seed: u32,
) -> AmbientEmitter {
    AmbientEmitter {
        level: "Wave9FireTest".to_string(),
        path: format!("TheWorld.PersistentLevel.{name}"),
        template: template.to_string(),
        kind,
        location,
        rotation: Rotator::default(),
        scale: 1.0,
        seed,
    }
}

fn create_headless_device_and_queue() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let adapter = ow_host::executor::block_on(instance.request_adapter(
        &wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        },
    ))
    .ok()
    .or_else(|| {
        ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })?;
    ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

#[test]
fn fire_flame_emits_warm_time_varying_flickering_light_and_non_static() {
    let furnace = synthetic_emitter(
        "Emitter_ClaptrapFurnace",
        "FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire",
        [180.0, 40.0, 10.0],
        AmbientEmitterKind::FireFlame,
        0xF1AE_0001,
    );
    let state = AmbientVfxState::from_emitters(vec![furnace], false);
    assert!(state.has_flickering_light_emitters());

    let eye = [0.0, 0.0, 40.0];
    let mut out = Vec::with_capacity(MAX_AMBIENT_FLICKER_LIGHTS);
    let mut min_b = f32::INFINITY;
    let mut max_b = 0.0_f32;

    for step in 0..40 {
        let t = step as f32 * 0.05;
        state.emit_flickering_dynamic_lights(eye, t, &mut out);
        assert_eq!(out.len(), 1, "furnace in range must emit 1 dynamic light at t={t}");
        let l = &out[0];
        assert!(l.is_valid());
        assert!(!l.is_static_baked, "flickering fire light must have is_static_baked == false");
        // Warm orange-amber spectrum: R > G > B.
        assert!(
            l.color[0] > l.color[1] && l.color[1] > l.color[2],
            "expected warm orange-amber color, got {:?}",
            l.color
        );
        min_b = min_b.min(l.brightness);
        max_b = max_b.max(l.brightness);
    }

    assert!(
        max_b > min_b + 0.35,
        "fire flicker brightness must vary noticeably over time (min={min_b}, max={max_b})"
    );
}

#[test]
fn electric_spark_and_hologram_emit_intermittent_cyan_pulses() {
    let spark = synthetic_emitter(
        "Emitter_SparkWire",
        "FX_ENV_Electric.Particles.Part_SparkShowerGenericLoop",
        [150.0, 0.0, 30.0],
        AmbientEmitterKind::ElectricSpark,
        0x5A0C_0007,
    );
    let spark_state = AmbientVfxState::from_emitters(vec![spark], false);

    let eye = [0.0, 0.0, 30.0];
    let mut out = Vec::with_capacity(MAX_AMBIENT_FLICKER_LIGHTS);
    let mut on_samples = 0usize;
    let mut off_samples = 0usize;

    for step in 0..80 {
        let t = step as f32 * 0.05;
        spark_state.emit_flickering_dynamic_lights(eye, t, &mut out);
        if out.is_empty() {
            off_samples += 1;
        } else {
            on_samples += 1;
            let l = &out[0];
            assert!(l.is_valid());
            assert!(!l.is_static_baked);
            // Crisp cyan-blue spectrum: B > G > R.
            assert!(
                l.color[2] > l.color[1] && l.color[1] > l.color[0],
                "expected crisp cyan-blue spark light, got {:?}",
                l.color
            );
        }
    }
    assert!(on_samples > 0, "ElectricSpark must pulse ON during burst windows");
    assert!(off_samples > 0, "ElectricSpark must be OFF between burst windows");

    // HologramBeam (`Part_HyperionAccessScan`, `Part_Loader_EyeGlow`) emits cyan-blue micro-pulses.
    let holo_state = AmbientVfxState::from_emitters(
        vec![
            synthetic_emitter(
                "Emitter_AccessScan",
                "FX_ENV_Hyperion.Particles.Part_HyperionAccessScan",
                [160.0, 20.0, 30.0],
                AmbientEmitterKind::HologramBeam,
                0x4010_0001,
            ),
            synthetic_emitter(
                "Emitter_LoaderEye",
                "FX_ENE_Loader.Particles.Part_Loader_EyeGlow",
                [210.0, -20.0, 30.0],
                AmbientEmitterKind::HologramBeam,
                0x4010_0002,
            ),
        ],
        false,
    );
    holo_state.emit_flickering_dynamic_lights(eye, 0.5, &mut out);
    assert_eq!(out.len(), 2);
    for l in &out {
        assert!(l.is_valid());
        assert!(!l.is_static_baked);
        assert!(l.color[2] > l.color[1] && l.color[1] > l.color[0]);
    }
}

#[test]
fn closest_first_distance_cull_strict_cap_8_and_zero_alloc_with_20_emitters() {
    // Place 20 FireFlame emitters in reverse order (farthest first) plus 2 out-of-range emitters.
    let mut emitters = Vec::new();
    for i in (0..20).rev() {
        let x = 100.0 + (i as f32) * 90.0; // 100..=1810 uu (all inside 2400 uu cull distance)
        emitters.push(synthetic_emitter(
            &format!("FireBarrel_{i:02}"),
            "FX_ENV_Fire.Particles.Part_Fire_Barrel",
            [x, 0.0, 0.0],
            AmbientEmitterKind::FireFlame,
            0xBABA_0000_u32.wrapping_add(i as u32),
        ));
    }
    // Out-of-range fire & spark emitters beyond their respective cull distances.
    emitters.push(synthetic_emitter(
        "FarFire",
        "FX_ENV_Fire.Particles.Part_Fire_Barrel",
        [AMBIENT_FIRE_LIGHT_CULL_DIST_UU + 250.0, 0.0, 0.0],
        AmbientEmitterKind::FireFlame,
        0xDEAD_0001,
    ));
    emitters.push(synthetic_emitter(
        "FarSpark",
        "FX_ENV_Electric.Particles.Part_SparkShowerGenericLoop",
        [AMBIENT_SPARK_LIGHT_CULL_DIST_UU + 250.0, 0.0, 0.0],
        AmbientEmitterKind::ElectricSpark,
        0xDEAD_0002,
    ));

    let state = AmbientVfxState::from_emitters(emitters, false);
    let mut out = Vec::with_capacity(MAX_AMBIENT_FLICKER_LIGHTS);
    let ptr = out.as_ptr();
    let cap = out.capacity();

    state.emit_flickering_dynamic_lights([0.0, 0.0, 0.0], 1.25, &mut out);
    assert_eq!(
        out.len(),
        MAX_AMBIENT_FLICKER_LIGHTS,
        "must strictly cap at {MAX_AMBIENT_FLICKER_LIGHTS} even with 20 nearby emitters"
    );
    assert_eq!(out.as_ptr(), ptr, "caller buffer must not reallocate");
    assert_eq!(out.capacity(), cap);

    // Must select the exact 8 closest emitters (x = 100, 190, 280, ..., 730) in ascending order.
    for (idx, light) in out.iter().enumerate() {
        let expected_x = 100.0 + (idx as f32) * 90.0;
        assert!(
            (light.position[0] - expected_x).abs() < 1e-3,
            "slot {idx}: expected closest emitter at x={expected_x}, got {}",
            light.position[0]
        );
    }

    // Move camera far away so all emitters are beyond cull distance -> 0 lights emitted.
    state.emit_flickering_dynamic_lights([50_000.0, 0.0, 0.0], 1.25, &mut out);
    assert!(out.is_empty());
    assert_eq!(out.as_ptr(), ptr);
}

#[test]
fn non_finite_elapsed_and_camera_eye_degrade_cleanly_without_panics() {
    let state = AmbientVfxState::from_emitters(
        vec![
            synthetic_emitter(
                "Furnace",
                "FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire",
                [120.0, 0.0, 0.0],
                AmbientEmitterKind::FireFlame,
                0x1111_0001,
            ),
            synthetic_emitter(
                "Spark",
                "FX_ENV_Electric.Particles.Part_SparkShowerGenericLoop",
                [140.0, 0.0, 0.0],
                AmbientEmitterKind::ElectricSpark,
                0x1111_0002,
            ),
        ],
        false,
    );
    let mut out = Vec::with_capacity(MAX_AMBIENT_FLICKER_LIGHTS);

    for bad_eye in [
        [f32::NAN, 0.0, 0.0],
        [0.0, f32::INFINITY, 0.0],
        [0.0, 0.0, f32::NEG_INFINITY],
    ] {
        state.emit_flickering_dynamic_lights(bad_eye, 1.0, &mut out);
        assert!(out.is_empty(), "non-finite eye {bad_eye:?} must emit 0 lights");
        assert!(!state.has_flickering_light_emitters_near(bad_eye));
    }

    for bad_t in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        state.emit_flickering_dynamic_lights([0.0, 0.0, 0.0], bad_t, &mut out);
        assert!(!out.is_empty(), "non-finite elapsed {bad_t} must degrade to finite baseline");
        assert!(out.iter().all(|l| l.is_valid() && !l.is_static_baked));
    }
}

#[test]
fn live_merge_through_play_drawer_preserves_static_and_combat_transient_lights() {
    let ambient = AmbientVfxState::from_emitters(
        vec![
            synthetic_emitter(
                "ClaptrapFurnace",
                "FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire",
                [180.0, 25.0, 15.0],
                AmbientEmitterKind::FireFlame,
                0xF001_0001,
            ),
            synthetic_emitter(
                "FireBarrel",
                "FX_ENV_Fire.Particles.Part_Fire_Barrel",
                [260.0, -30.0, 15.0],
                AmbientEmitterKind::FireFlame,
                0xF001_0002,
            ),
        ],
        false,
    );

    let mut static_lamp = DynamicLight::point(
        "Map.StaticLamp_0",
        [300.0, 0.0, 120.0],
        [0.95, 0.90, 0.80],
        3.0,
        600.0,
    );
    static_lamp.is_static_baked = true;

    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut drawer = PlayDrawer::new_headless(report)
        .with_dynamic_lights(vec![static_lamp.clone()])
        .with_ambient_vfx(ambient);

    assert!(
        drawer
            .transient_lights_mut()
            .spawn_muzzle_flash([40.0, 0.0, 10.0], [1.0, 0.85, 0.45], 320.0, 0.15)
    );

    let eye = [0.0, 0.0, 40.0];
    let merged = drawer.collect_frame_dynamic_lights(eye, MAX_DYNAMIC_LIGHTS);
    // Expected: 1 combat muzzle flash + 2 flickering fire lights + 1 static map lamp = 4 lights.
    assert_eq!(merged.len(), 4, "merged lights: {merged:?}");
    // Combat muzzle flash stays first (never crowded out by fire barrels or map lamps).
    assert_eq!(merged[0].position, [40.0, 0.0, 10.0]);
    assert!(!merged[0].is_static_baked);
    // Two ambient flickering lights immediately follow (`is_static_baked == false`).
    assert!(!merged[1].is_static_baked);
    assert!(!merged[2].is_static_baked);
    // Static map lamp is preserved.
    assert!(
        merged.iter().any(|l| l.path == "Map.StaticLamp_0" && l.is_static_baked),
        "static map lamp must be preserved in merged frame dynamic lights"
    );

    // Also exercise live GPU upload through `PlayDrawer::sync_frame_dynamic_lights` when an adapter is available.
    let Some((device, queue)) = create_headless_device_and_queue() else {
        return;
    };
    let gpu_report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let gpu_ambient = AmbientVfxState::from_emitters(
        vec![synthetic_emitter(
            "ClaptrapFurnace",
            "FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire",
            [180.0, 25.0, 15.0],
            AmbientEmitterKind::FireFlame,
            0xF001_0001,
        )],
        false,
    );
    let mut gpu_drawer = PlayDrawer::new_headless(gpu_report)
        .with_dynamic_lights(vec![static_lamp])
        .with_ambient_vfx(gpu_ambient);
    assert!(
        gpu_drawer
            .transient_lights_mut()
            .spawn_muzzle_flash([40.0, 0.0, 10.0], [1.0, 0.85, 0.45], 320.0, 0.15)
    );
    gpu_drawer
        .attach(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb)
        .expect("attach headless PlayDrawer");

    // First sync uploads static + combat muzzle flash + flickering furnace light (3 lights).
    assert!(gpu_drawer.sync_frame_dynamic_lights(&queue, eye));
    assert_eq!(gpu_drawer.last_light_upload_count(), 3);

    // Even with a stationary camera, nearby flickering furnace keeps re-uploading live intensity.
    assert!(gpu_drawer.sync_frame_dynamic_lights(&queue, eye));
    assert_eq!(gpu_drawer.last_light_upload_count(), 3);
}
