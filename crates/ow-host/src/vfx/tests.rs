//! Synthetic CPU unit tests and `#[ignore]` offscreen `wgpu` GPU smoke tests for `ow_host::vfx`
//! (AGENTS.md rule 9: invented values only).

use ow_core::units::Rotator;

use super::*;
use crate::anim::arms::capture_with;
use crate::anim::gpu::tests::headless;
use crate::camera::FlyCamera;
use crate::render::DEPTH_FORMAT;

#[test]
fn empty_vfx_state_produces_zero_quads() {
    let state = VfxState::new();
    assert!(state.is_empty());
    let (bytes, quads) = build_vfx_vertices([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state)
        .expect("empty state succeeds");
    assert!(bytes.is_empty());
    assert_eq!(quads, 0);
}

#[test]
fn vfx_state_spawns_steps_and_expires_deterministically() {
    let mut a = VfxState::new();
    let mut b = VfxState::new();

    for s in [&mut a, &mut b] {
        assert!(s.spawn_muzzle_flash([20.0, 0.0, 0.0], 6.0));
        assert!(s.spawn_tracer([20.0, 0.0, 0.0], [200.0, 5.0, 2.0], DEFAULT_TRACER_COLOR));
        assert!(s.spawn_impact([200.0, 5.0, 2.0], [-1.0, 0.0, 0.0]));
        s.set_phaselock_orb(PhaselockOrb::new([120.0, 0.0, 10.0], 36.0, 0.50));
    }

    assert_eq!(a.muzzle_flash_count(), 1);
    assert_eq!(a.tracer_count(), 1);
    assert_eq!(a.spark_count(), 8);
    assert!(a.phaselock_orb().is_some());

    // Deterministic vertex output across identical states.
    let va = build_vfx_vertices([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &a).unwrap();
    let vb = build_vfx_vertices([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &b).unwrap();
    assert_eq!(va, vb);
    // 2 (orb + halo) + 1 muzzle + 1 tracer + 8 sparks = 12 quads.
    assert_eq!(va.1, 12);
    assert_eq!(va.0.len(), 12 * 4 * VFX_VERTEX_BYTES);

    // Step past muzzle flash (~0.042 s) while tracer/sparks/orb remain active.
    a.step(0.05);
    assert_eq!(a.muzzle_flash_count(), 0);
    assert_eq!(a.tracer_count(), 1);
    assert_eq!(a.spark_count(), 8);
    assert!(a.phaselock_orb().is_some());

    // Step past tracer (~0.11 s).
    a.step(0.08);
    assert_eq!(a.tracer_count(), 0);
    assert!(a.spark_count() > 0);
    assert!(a.phaselock_orb().is_some());

    // Step past sparks (~0.22 s max).
    a.step(0.15);
    assert_eq!(a.spark_count(), 0);
    assert!(a.phaselock_orb().is_some());

    // Step past Phaselock duration (0.50 s total).
    a.step(0.30);
    assert!(a.is_empty());
}

#[test]
fn vfx_state_rejects_non_finite_and_invalid_inputs() {
    let mut state = VfxState::new();
    assert!(!state.spawn_muzzle_flash([f32::NAN, 0.0, 0.0], 5.0));
    assert!(!state.spawn_muzzle_flash([10.0, 0.0, 0.0], 0.0));
    assert!(!state.spawn_muzzle_flash([10.0, 0.0, 0.0], -2.0));
    assert!(!state.spawn_tracer([0.0; 3], [0.0; 3], DEFAULT_TRACER_COLOR));
    assert!(!state.spawn_tracer([0.0; 3], [10.0, f32::INFINITY, 0.0], DEFAULT_TRACER_COLOR));
    assert!(!state.spawn_tracer([0.0; 3], [10.0, 0.0, 0.0], [-1.0, 0.5, 0.5]));
    assert!(!state.spawn_impact([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0]));
    assert!(!state.spawn_impact([10.0, 0.0, 0.0], [0.0, f32::NEG_INFINITY, 0.0]));
    assert!(PhaselockOrb::new([0.0, 0.0, f32::NAN], 30.0, 3.0).is_none());
    assert!(PhaselockOrb::new([0.0; 3], -5.0, 3.0).is_none());
    assert!(PhaselockOrb::new([0.0; 3], 30.0, 0.0).is_none());
    assert!(state.is_empty());

    // Non-finite or non-positive dt is safely ignored.
    state.step(f32::NAN);
    state.step(-1.0);
    state.step(0.0);
    assert_eq!(state.elapsed(), 0.0);

    // Invalid camera vectors rejected cleanly.
    assert!(build_vfx_vertices([f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state).is_err());
    assert!(build_vfx_vertices([0.0; 3], [0.0; 3], [0.0, 0.0, 1.0], &state).is_err());
    assert!(build_vfx_vertices([0.0; 3], [0.0, 1.0, 0.0], [0.0; 3], &state).is_err());
}

#[test]
fn vfx_quad_builder_enforces_max_quad_cap_and_prioritizes_phaselock() {
    let mut state = VfxState::new();
    for i in 0..200 {
        state.spawn_impact([100.0 + i as f32, 0.0, 0.0], [0.0, 0.0, 1.0]);
    }
    state.set_phaselock_orb(PhaselockOrb::new([120.0, 0.0, 0.0], 35.0, 5.0));
    state.spawn_muzzle_flash([30.0, 0.0, 0.0], 5.0);
    state.spawn_tracer_default([30.0, 0.0, 0.0], [200.0, 0.0, 0.0]);
    state.step(0.01);

    let (bytes, quads) =
        build_vfx_vertices([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state).unwrap();
    assert_eq!(quads, MAX_VFX_QUADS);
    assert_eq!(bytes.len(), MAX_VFX_QUADS * 4 * VFX_VERTEX_BYTES);

    // Verify first quad is SHAPE_PHASELOCK_ORB (3.0) and second quad is SHAPE_PHASELOCK_HALO (4.0).
    let read_f32 = |off: usize| -> f32 {
        f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    };
    let shape0 = read_f32(36);
    let shape1 = read_f32(4 * VFX_VERTEX_BYTES + 36);
    assert!((shape0 - SHAPE_PHASELOCK_ORB).abs() < 1e-6, "shape0={shape0}");
    assert!((shape1 - SHAPE_PHASELOCK_HALO).abs() < 1e-6, "shape1={shape1}");
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn offscreen_wgpu_vfx_renders_tracer_muzzle_sparks_and_phaselock_orb() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = VfxRenderer::new(&device, format).unwrap();

    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();
    let cam_pos = [0.0, 0.0, 0.0];
    let cam_right = [0.0, 1.0, 0.0];
    let cam_up = [0.0, 0.0, 1.0];

    let make_depth = || {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("vfx test depth"),
                size: wgpu::Extent3d {
                    width: 64,
                    height: 64,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };

    let render_state = |renderer: &mut VfxRenderer, state: &VfxState, depth_clear: f32| -> Vec<u8> {
        let depth_view = make_depth();
        renderer
            .update(&queue, &vp, cam_pos, cam_right, cam_up, state)
            .unwrap();
        capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vfx test pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(depth_clear),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            renderer.draw(&mut pass);
            Ok(())
        })
        .unwrap()
    };

    // 1. Empty state draws cleanly with zero panics and black output.
    let empty = VfxState::new();
    let black = render_state(&mut renderer, &empty, 0.0);
    assert_eq!(renderer.active_quad_count(), 0);
    assert!(black.chunks_exact(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0));

    // 2. Tracer + muzzle flash + impact sparks render bright warm pixels.
    let mut combat = VfxState::new();
    combat.spawn_muzzle_flash([50.0, -14.0, 0.0], 10.0);
    combat.spawn_tracer_default([50.0, -14.0, 0.0], [90.0, 22.0, 6.0]);
    combat.spawn_impact([70.0, 14.0, 4.0], [-1.0, 0.0, 0.0]);
    combat.step(0.01);
    let combat_rgba = render_state(&mut renderer, &combat, 0.0);
    assert!(renderer.active_quad_count() >= 10);
    let warm_pixels = combat_rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 80 && p[0] > p[2])
        .count();
    assert!(
        warm_pixels > 20,
        "expected bright warm pixels from muzzle/tracer/sparks, found {warm_pixels}"
    );

    // 3. Maya's Phaselock orb renders glowing purple/magenta pixels (R > G and B > G).
    let mut pl = VfxState::new();
    pl.set_phaselock_orb(PhaselockOrb::new([80.0, 0.0, 0.0], 22.0, 4.0));
    pl.step(0.20); // past fade-in
    let pl_rgba = render_state(&mut renderer, &pl, 0.0);
    assert_eq!(renderer.active_quad_count(), 2);
    let purple_pixels = pl_rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 60 && p[2] > 80 && p[2] > p[1])
        .count();
    assert!(
        purple_pixels > 40,
        "expected glowing purple/magenta Phaselock orb + halo pixels, found {purple_pixels}"
    );

    // 4. Reverse-Z depth test: clearing depth to 0.9 (closer than orb at X = 80) occludes the orb cleanly.
    let occluded = render_state(&mut renderer, &pl, 0.9);
    assert!(
        occluded
            .chunks_exact(4)
            .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0),
        "reverse-Z depth test must occlude VFX behind closer scene geometry"
    );

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}
