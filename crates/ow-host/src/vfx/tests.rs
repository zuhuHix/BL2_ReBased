//! Synthetic CPU unit tests and `#[ignore]` offscreen `wgpu` GPU smoke tests for `ow_host::vfx`
//! (AGENTS.md rule 9: invented values only).

use ow_core::num::sqrt_f64;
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
    // Phaselock is rendered via the dedicated 3D mesh pipeline, so quad count is 1 muzzle + 1 tracer + 8 sparks = 10.
    let va = build_vfx_vertices([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &a).unwrap();
    let vb = build_vfx_vertices([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &b).unwrap();
    assert_eq!(va, vb);
    assert_eq!(va.1, 10);
    assert_eq!(va.0.len(), 10 * 4 * VFX_VERTEX_BYTES);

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
fn vfx_quad_builder_enforces_max_quad_cap_and_prioritizes_muzzle_and_tracers() {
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

    // First quad is SHAPE_MUZZLE (1.0) and second quad is SHAPE_TRACER (0.0); Phaselock uses the 3D mesh pipeline.
    let read_f32 = |off: usize| -> f32 {
        f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    };
    let shape0 = read_f32(36);
    let shape1 = read_f32(4 * VFX_VERTEX_BYTES + 36);
    assert!((shape0 - SHAPE_MUZZLE).abs() < 1e-6, "shape0={shape0}");
    assert!((shape1 - SHAPE_TRACER).abs() < 1e-6, "shape1={shape1}");
}

#[test]
fn phaselock_3d_vortex_mesh_has_valid_geometry_normals_indices_and_four_layers() {
    let mesh = build_phaselock_vortex_mesh();
    assert!(mesh.vertex_count > 1500);
    assert_eq!(mesh.vertices.len(), mesh.vertex_count * PHASELOCK_VERTEX_BYTES);
    assert_eq!(mesh.indices.len(), mesh.index_count);
    assert_eq!(mesh.index_count % 3, 0);
    assert!(mesh.index_count > 6000);

    for &idx in &mesh.indices {
        assert!(
            (idx as usize) < mesh.vertex_count,
            "index {idx} out of vertex bounds {}",
            mesh.vertex_count
        );
    }

    let mut part_counts = [0usize; 4];
    let mut part_max_r = [0.0f64; 4];
    let mut ring_max_abs_z = [0.0f64; 2];

    for v in mesh.vertices.chunks_exact(PHASELOCK_VERTEX_BYTES) {
        let f = |i: usize| -> f32 {
            f32::from_le_bytes([v[i * 4], v[i * 4 + 1], v[i * 4 + 2], v[i * 4 + 3]])
        };
        let pos = [f(0), f(1), f(2)];
        let nrm = [f(3), f(4), f(5)];
        let uv = [f(6), f(7)];
        let part = f(8);
        assert!(is_finite_3(pos), "non-finite position {pos:?}");
        assert!(is_finite_3(nrm), "non-finite normal {nrm:?}");
        assert!(uv[0].is_finite() && uv[1].is_finite(), "non-finite uv {uv:?}");
        assert!((0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]));

        let n_len = sqrt_f64(
            f64::from(nrm[0]) * f64::from(nrm[0])
                + f64::from(nrm[1]) * f64::from(nrm[1])
                + f64::from(nrm[2]) * f64::from(nrm[2]),
        );
        assert!(
            (n_len - 1.0).abs() < 1e-4,
            "non-unit normal length {n_len} for part {part}"
        );

        let r = sqrt_f64(
            f64::from(pos[0]) * f64::from(pos[0])
                + f64::from(pos[1]) * f64::from(pos[1])
                + f64::from(pos[2]) * f64::from(pos[2]),
        );
        let p_idx = part.round() as usize;
        assert!(p_idx < 4 && (part - p_idx as f32).abs() < 1e-6);
        part_counts[p_idx] += 1;
        part_max_r[p_idx] = part_max_r[p_idx].max(r);
        if p_idx == 1 || p_idx == 2 {
            ring_max_abs_z[p_idx - 1] = ring_max_abs_z[p_idx - 1].max(f64::from(pos[2]).abs());
        }
    }

    assert!(part_counts.iter().all(|&c| c > 300), "all 4 mesh parts must be populated: {part_counts:?}");
    assert!((part_max_r[0] - 0.62).abs() < 1e-3, "core radius={}", part_max_r[0]);
    assert!(part_max_r[1] > 1.10 && part_max_r[1] < 1.25, "ring A r={}", part_max_r[1]);
    assert!(part_max_r[2] > 1.20 && part_max_r[2] < 1.35, "ring B r={}", part_max_r[2]);
    assert!((part_max_r[3] - 1.48).abs() < 1e-3, "outer bubble radius={}", part_max_r[3]);
    assert!(
        ring_max_abs_z[0] > 0.4 && ring_max_abs_z[1] > 0.5,
        "rings must be tilted in 3D: {ring_max_abs_z:?}"
    );
}

#[test]
fn phaselock_anim_phases_scale_in_sustain_and_collapse_cleanly() {
    let mut orb = PhaselockOrb::new([100.0, 0.0, 20.0], 30.0, 4.0).unwrap();

    // At cast start (age = 0.0): alpha == 0, radius is small seed.
    let at_cast = evaluate_phaselock_anim(&orb, 0.0);
    assert_eq!(at_cast.scale_in, 0.0);
    assert_eq!(at_cast.alpha, 0.0);
    assert!(at_cast.effective_radius < 10.0);

    // Mid-scale-in (age = 0.09): growing smoothly.
    orb.remaining = 3.91;
    let mid_in = evaluate_phaselock_anim(&orb, 0.09);
    assert!(mid_in.scale_in > 0.5 && mid_in.scale_in < 1.0);
    assert!(mid_in.alpha > 0.5);
    assert!(mid_in.effective_radius > at_cast.effective_radius);

    // Sustained phase (age = 1.5, remaining = 2.5): full alpha, pulsing gently with sim_time.
    orb.remaining = 2.5;
    let sus_a = evaluate_phaselock_anim(&orb, 1.5);
    let sus_b = evaluate_phaselock_anim(&orb, 1.8);
    assert!((sus_a.alpha - 1.0).abs() < 1e-6);
    assert!((sus_b.alpha - 1.0).abs() < 1e-6);
    assert!((sus_a.effective_radius - sus_b.effective_radius).abs() > 0.1);

    // Collapse fade-out (remaining = 0.07): shrinking and fading smoothly.
    orb.remaining = 0.07;
    let collapse = evaluate_phaselock_anim(&orb, 3.93);
    assert!(collapse.fade_out < 0.25 && collapse.fade_out > 0.0);
    assert!(collapse.alpha < 0.25 && collapse.alpha > 0.0);
    assert!(collapse.effective_radius < orb.radius * 0.6);

    // Non-finite sim_time handled without NaN.
    let safe = evaluate_phaselock_anim(&orb, f32::NAN);
    assert!(safe.effective_radius.is_finite() && safe.alpha.is_finite() && safe.sim_time == 0.0);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn offscreen_wgpu_vfx_renders_tracer_muzzle_sparks_and_phaselock_orb() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = VfxRenderer::new(&device, format).unwrap();
    let (v_cnt, i_cnt) = renderer.phaselock_mesh_counts();
    assert!(v_cnt > 1500 && i_cnt > 6000);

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

    let render_state =
        |renderer: &mut VfxRenderer, state: &VfxState, depth_clear: f32| -> (usize, Vec<u8>) {
            let depth_view = make_depth();
            let staged = renderer
                .update(&queue, &vp, cam_pos, cam_right, cam_up, state)
                .unwrap();
            let rgba = capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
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
            .unwrap();
            (staged, rgba)
        };

    // 1. Empty state draws cleanly with zero panics and black output.
    let empty = VfxState::new();
    let (empty_staged, black) = render_state(&mut renderer, &empty, 0.0);
    assert_eq!(empty_staged, 0);
    assert_eq!(renderer.active_quad_count(), 0);
    assert!(!renderer.has_active_phaselock());
    assert!(black.chunks_exact(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0));

    // 2. Tracer + muzzle flash + impact sparks render bright warm pixels.
    let mut combat = VfxState::new();
    combat.spawn_muzzle_flash([50.0, -14.0, 0.0], 10.0);
    combat.spawn_tracer_default([50.0, -14.0, 0.0], [90.0, 22.0, 6.0]);
    combat.spawn_impact([70.0, 14.0, 4.0], [-1.0, 0.0, 0.0]);
    combat.step(0.01);
    let (combat_staged, combat_rgba) = render_state(&mut renderer, &combat, 0.0);
    assert!(combat_staged >= 10);
    assert!(renderer.active_quad_count() >= 10);
    assert!(!renderer.has_active_phaselock());
    let warm_pixels = combat_rgba
        .chunks_exact(4)
        .filter(|p| p[0] > 80 && p[0] > p[2])
        .count();
    assert!(
        warm_pixels > 20,
        "expected bright warm pixels from muzzle/tracer/sparks, found {warm_pixels}"
    );

    // 3. Maya's 3D Phaselock vortex renders glowing magenta/violet/cyan 3D geometry without white blowout.
    let mut pl = VfxState::new();
    pl.set_phaselock_orb(PhaselockOrb::new([80.0, 0.0, 0.0], 20.0, 4.0));
    pl.step(0.25); // past scale-in
    let (pl_staged, pl_rgba_t0) = render_state(&mut renderer, &pl, 0.0);
    assert_eq!(pl_staged, 1, "3D Phaselock alone must return staged > 0 for play.rs draw gate");
    assert_eq!(renderer.active_quad_count(), 0, "Phaselock must use the 3D mesh pipeline, not 2D quads");
    assert!(renderer.has_active_phaselock());

    let purple_pixels = pl_rgba_t0
        .chunks_exact(4)
        .filter(|p| p[0] > 60 && p[2] > 80 && p[2] > p[1])
        .count();
    let blown_white_pixels = pl_rgba_t0
        .chunks_exact(4)
        .filter(|p| p[0] >= 252 && p[1] >= 252 && p[2] >= 252)
        .count();
    assert!(
        purple_pixels > 100,
        "expected rich 3D glowing purple/magenta Phaselock pixels, found {purple_pixels}"
    );
    assert!(
        blown_white_pixels * 10 < purple_pixels,
        "3D Phaselock should stay chromatic without white blowout (white={blown_white_pixels}, purple={purple_pixels})"
    );

    // 4. Live 3D counter-rotation & shader animation: advancing sim_time changes rendered pixels.
    pl.step(0.65);
    let (_, pl_rgba_t1) = render_state(&mut renderer, &pl, 0.0);
    let changed_pixels = pl_rgba_t0
        .chunks_exact(4)
        .zip(pl_rgba_t1.chunks_exact(4))
        .filter(|(a, b)| {
            a[0].abs_diff(b[0]) > 4 || a[1].abs_diff(b[1]) > 4 || a[2].abs_diff(b[2]) > 4
        })
        .count();
    assert!(
        changed_pixels > 40,
        "expected animated 3D rings/plasma to change rendered pixels over sim_time, changed={changed_pixels}"
    );

    // 5. Reverse-Z depth test: clearing depth to 0.9 (closer than vortex at X = 80) occludes it cleanly.
    let (_, occluded) = render_state(&mut renderer, &pl, 0.9);
    assert!(
        occluded
            .chunks_exact(4)
            .all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0),
        "reverse-Z depth test must occlude 3D Phaselock behind closer scene geometry"
    );

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn loot_beams_emit_deterministic_vertical_pillar_and_gem_quads_and_reject_invalid() {
    use crate::loot::LootBeamVisual;

    let mut state = VfxState::new();
    assert!(state.is_empty());

    let valid_beam = LootBeamVisual {
        position: [160.0, 20.0, 12.0],
        color_rgb: [0.95, 0.65, 0.12],
        height: 118.0,
        radius: 6.5,
        rarity_label: "Legendary".to_string(),
    };
    let invalid_nan = LootBeamVisual {
        position: [f32::NAN, 0.0, 0.0],
        color_rgb: [1.0, 1.0, 1.0],
        height: 80.0,
        radius: 5.0,
        rarity_label: "Common".to_string(),
    };
    let invalid_zero_h = LootBeamVisual {
        position: [180.0, 0.0, 0.0],
        color_rgb: [0.2, 0.9, 0.3],
        height: 0.0,
        radius: 5.0,
        rarity_label: "Uncommon".to_string(),
    };

    state.set_loot_beams(&[valid_beam, invalid_nan, invalid_zero_h]);
    assert_eq!(state.loot_beam_count(), 1);
    assert!(!state.is_empty());

    let (bytes_a, quads_a) =
        build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state).unwrap();
    let (bytes_b, quads_b) =
        build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state).unwrap();
    assert_eq!(quads_a, 1, "each valid loot beam emits 1 vertical tapered spire with no floating gem");
    assert_eq!(quads_a, quads_b);
    assert_eq!(bytes_a, bytes_b, "loot beam vertices must be byte-deterministic");
    assert_eq!(bytes_a.len(), 4 * VFX_VERTEX_BYTES);

    // Clearing loot beams returns VfxState to empty.
    state.set_loot_beams(&[]);
    assert_eq!(state.loot_beam_count(), 0);
    assert!(state.is_empty());
}

#[test]
fn ambient_vfx_vertices_pack_alpha_and_additive_streams_deterministically() {
    use crate::ambient_vfx::{AmbientEmitter, AmbientEmitterKind, AmbientVfxState, MAX_AMBIENT_QUADS};

    let emitters = vec![
        AmbientEmitter {
            level: "Test".into(),
            path: "TheWorld.PersistentLevel.Emitter_0".into(),
            template: "FX_ENV_Smoke.Particles.Sanctuary.Part_SewerSteam".into(),
            kind: AmbientEmitterKind::SteamVent,
            location: [280.0, 0.0, 10.0],
            rotation: Rotator::default(),
            scale: 1.0,
            seed: 42,
        },
        AmbientEmitter {
            level: "Test".into(),
            path: "TheWorld.PersistentLevel.Emitter_1".into(),
            template: "FX_ENV_Sanctuary.Particles.Part_DomeTop".into(),
            kind: AmbientEmitterKind::HologramBeam,
            location: [320.0, 20.0, 30.0],
            rotation: Rotator::default(),
            scale: 1.0,
            seed: 99,
        },
    ];
    let mut ambient = AmbientVfxState::from_emitters(emitters, true);
    ambient.step(0.35);

    let (alpha_a, alpha_n_a, add_a, add_n_a) = build_ambient_vfx_vertices(
        [0.0, 0.0, 40.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        &ambient,
    )
    .unwrap();
    let (alpha_b, alpha_n_b, add_b, add_n_b) = build_ambient_vfx_vertices(
        [0.0, 0.0, 40.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        &ambient,
    )
    .unwrap();

    assert_eq!((alpha_n_a, add_n_a), (alpha_n_b, add_n_b));
    assert_eq!(alpha_a, alpha_b);
    assert_eq!(add_a, add_b);
    assert!(alpha_n_a > 0, "expected steam wisps in alpha stream");
    assert!(add_n_a > 0, "expected hologram wisps + dust motes in additive stream");
    assert!(alpha_n_a + add_n_a <= MAX_AMBIENT_QUADS);
    assert_eq!(alpha_a.len(), alpha_n_a * 4 * VFX_VERTEX_BYTES);
    assert_eq!(add_a.len(), add_n_a * 4 * VFX_VERTEX_BYTES);
}

#[test]
fn ambient_vfx_vertices_pack_snow_gust_and_flame_shapes_deterministically() {
    use crate::ambient_vfx::{AmbientEmitter, AmbientEmitterKind, AmbientVfxState, MAX_AMBIENT_QUADS};

    let emitters = vec![
        AmbientEmitter {
            level: "Glacial_P".into(),
            path: "TheWorld.PersistentLevel.Emitter_Snow".into(),
            template: "FX_ENV_Weather.Particles.Snow.WeatherSystem_Snow_IceP".into(),
            kind: AmbientEmitterKind::Snowfall,
            location: [340.0, 0.0, 60.0],
            rotation: Rotator::default(),
            scale: 1.0,
            seed: 101,
        },
        AmbientEmitter {
            level: "Glacial_FX".into(),
            path: "TheWorld.PersistentLevel.Emitter_Gust".into(),
            template: "FX_MysteryMeat.Particles.Props.Part_World_Blowing_Snow_LightBlue".into(),
            kind: AmbientEmitterKind::BlowingSnow,
            location: [400.0, -30.0, 20.0],
            rotation: Rotator::default(),
            scale: 1.0,
            seed: 202,
        },
        AmbientEmitter {
            level: "Glacial_P".into(),
            path: "TheWorld.PersistentLevel.Emitter_Furnace".into(),
            template: "FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire".into(),
            kind: AmbientEmitterKind::FireFlame,
            location: [260.0, 25.0, 25.0],
            rotation: Rotator::default(),
            scale: 1.2,
            seed: 303,
        },
    ];
    let mut ambient = AmbientVfxState::from_emitters(emitters, true);
    ambient.step(0.40);

    let (alpha_a, alpha_n_a, add_a, add_n_a) = build_ambient_vfx_vertices(
        [0.0, 0.0, 60.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        &ambient,
    )
    .unwrap();
    let (alpha_b, alpha_n_b, add_b, add_n_b) = build_ambient_vfx_vertices(
        [0.0, 0.0, 60.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        &ambient,
    )
    .unwrap();

    assert_eq!((alpha_n_a, add_n_a), (alpha_n_b, add_n_b));
    assert_eq!(alpha_a, alpha_b);
    assert_eq!(add_a, add_b);
    assert!(alpha_n_a > 0, "expected snowflakes + snow gusts in alpha stream");
    assert!(add_n_a > 0, "expected furnace flames + embers in additive stream");
    assert!(alpha_n_a + add_n_a <= MAX_AMBIENT_QUADS);
    assert_eq!(alpha_a.len(), alpha_n_a * 4 * VFX_VERTEX_BYTES);
    assert_eq!(add_a.len(), add_n_a * 4 * VFX_VERTEX_BYTES);

    let extract_shapes = |bytes: &[u8]| -> Vec<f32> {
        let mut shapes = Vec::new();
        for vertex in bytes.chunks_exact(VFX_VERTEX_BYTES) {
            for fchunk in vertex.chunks_exact(4) {
                let val = f32::from_le_bytes([fchunk[0], fchunk[1], fchunk[2], fchunk[3]]);
                assert!(val.is_finite(), "packed ambient VFX vertex float must be finite");
            }
            let shape = f32::from_le_bytes([vertex[36], vertex[37], vertex[38], vertex[39]]);
            shapes.push(shape);
        }
        shapes
    };

    let alpha_shapes = extract_shapes(&alpha_a);
    let add_shapes = extract_shapes(&add_a);
    assert!(
        alpha_shapes.iter().any(|&s| (s - SHAPE_SNOWFLAKE).abs() < 1e-5),
        "expected SHAPE_SNOWFLAKE in packed alpha stream"
    );
    assert!(
        alpha_shapes.iter().any(|&s| (s - SHAPE_SNOW_GUST).abs() < 1e-5),
        "expected SHAPE_SNOW_GUST in packed alpha stream"
    );
    assert!(
        add_shapes.iter().any(|&s| (s - SHAPE_FLAME_WISP).abs() < 1e-5),
        "expected SHAPE_FLAME_WISP in packed additive stream"
    );
    assert!(
        add_shapes.iter().all(|&s| (s - SHAPE_DUST_MOTE).abs() > 0.1),
        "warm sunlit dust motes must not be packed in snow weather mode"
    );
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn offscreen_wgpu_vfx_renders_snow_weather_and_furnace_fire_shapes() {
    use crate::ambient_vfx::{AmbientEmitter, AmbientEmitterKind, AmbientVfxState};
    use crate::render::SCENE_HDR_FORMAT;

    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };

    let mut hdr_renderer = VfxRenderer::new(&device, SCENE_HDR_FORMAT).unwrap();
    let mut srgb_renderer = VfxRenderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
    let camera = FlyCamera::at([0.0, 0.0, 60.0], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();
    let cam_pos = [0.0, 0.0, 60.0];
    let cam_right = [0.0, 1.0, 0.0];
    let cam_up = [0.0, 0.0, 1.0];

    let emitters = vec![
        AmbientEmitter {
            level: "Glacial_P".into(),
            path: "TheWorld.PersistentLevel.Emitter_Snow".into(),
            template: "FX_ENV_Weather.Particles.Snow.WeatherSystem_Snow_IceP".into(),
            kind: AmbientEmitterKind::Snowfall,
            location: [240.0, 0.0, 50.0],
            rotation: Rotator::default(),
            scale: 1.2,
            seed: 11,
        },
        AmbientEmitter {
            level: "Glacial_FX".into(),
            path: "TheWorld.PersistentLevel.Emitter_Gust".into(),
            template: "FX_MysteryMeat.Particles.Props.Part_World_Blowing_Snow_LightBlue".into(),
            kind: AmbientEmitterKind::BlowingSnow,
            location: [280.0, 0.0, 30.0],
            rotation: Rotator::default(),
            scale: 1.2,
            seed: 22,
        },
        AmbientEmitter {
            level: "Glacial_P".into(),
            path: "TheWorld.PersistentLevel.Emitter_Furnace".into(),
            template: "FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire".into(),
            kind: AmbientEmitterKind::FireFlame,
            location: [210.0, 0.0, 35.0],
            rotation: Rotator::default(),
            scale: 1.4,
            seed: 33,
        },
    ];
    let mut ambient = AmbientVfxState::from_emitters(emitters, true);
    ambient.step(0.45);
    let empty_combat = VfxState::new();

    let hdr_staged = hdr_renderer
        .update_with_ambient(&queue, &vp, cam_pos, cam_right, cam_up, &empty_combat, Some(&ambient))
        .unwrap();
    assert!(hdr_staged > 0);
    assert!(hdr_renderer.active_ambient_alpha_quad_count() > 0);
    assert!(hdr_renderer.active_ambient_additive_quad_count() > 0);

    let srgb_staged = srgb_renderer
        .update_with_ambient(&queue, &vp, cam_pos, cam_right, cam_up, &empty_combat, Some(&ambient))
        .unwrap();
    assert_eq!(srgb_staged, hdr_staged);

    let depth_view = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("snow weather vfx depth"),
            size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default());

    let rgba = capture_with(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        (64, 64),
        &mut |encoder, view| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("snow weather vfx pass"),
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
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            srgb_renderer.draw(&mut pass);
            Ok(())
        },
    )
    .unwrap();

    let lit_pixels = rgba.chunks_exact(4).filter(|p| p[0] > 10 || p[1] > 10 || p[2] > 10).count();
    assert!(lit_pixels > 20, "expected visible snow/fire ambient VFX pixels, found {lit_pixels}");
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn offscreen_wgpu_vfx_renders_ambient_alpha_steam_and_hdr_additive_particles() {
    use crate::ambient_vfx::{AmbientEmitter, AmbientEmitterKind, AmbientVfxState};
    use crate::render::SCENE_HDR_FORMAT;

    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };

    // 1. Validate pipeline creation and draw on the real HDR Rgba16Float scene format with zero validation errors.
    let mut hdr_renderer = VfxRenderer::new(&device, SCENE_HDR_FORMAT).unwrap();
    let camera = FlyCamera::at([0.0, 0.0, 40.0], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();
    let cam_pos = [0.0, 0.0, 40.0];
    let cam_right = [0.0, 1.0, 0.0];
    let cam_up = [0.0, 0.0, 1.0];

    let emitters = vec![
        AmbientEmitter {
            level: "Test".into(),
            path: "TheWorld.PersistentLevel.Emitter_Steam".into(),
            template: "FX_ENV_Smoke.Particles.Sanctuary.Part_SewerSteam".into(),
            kind: AmbientEmitterKind::SteamVent,
            location: [260.0, 0.0, -10.0],
            rotation: Rotator::default(),
            scale: 1.5,
            seed: 7,
        },
        AmbientEmitter {
            level: "Test".into(),
            path: "TheWorld.PersistentLevel.Emitter_Holo".into(),
            template: "FX_ENV_Sanctuary.Particles.Part_DomeTop".into(),
            kind: AmbientEmitterKind::HologramBeam,
            location: [240.0, 18.0, 20.0],
            rotation: Rotator::default(),
            scale: 1.0,
            seed: 13,
        },
    ];
    let mut ambient = AmbientVfxState::from_emitters(emitters, true);
    ambient.step(0.5);
    let empty_combat = VfxState::new();

    let hdr_staged = hdr_renderer
        .update_with_ambient(&queue, &vp, cam_pos, cam_right, cam_up, &empty_combat, Some(&ambient))
        .unwrap();
    assert!(hdr_staged > 0);
    assert!(hdr_renderer.active_ambient_alpha_quad_count() > 0);
    assert!(hdr_renderer.active_ambient_additive_quad_count() > 0);

    let hdr_color = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("ambient vfx hdr color"),
            size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default());
    let hdr_depth = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("ambient vfx hdr depth"),
            size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("ambient vfx hdr test"),
    });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ambient vfx hdr pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr_color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &hdr_depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        hdr_renderer.draw(&mut pass);
    }
    queue.submit([encoder.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());

    // 2. Validate visible rendered pixels on capturable Rgba8UnormSrgb target + reverse-Z occlusion.
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = VfxRenderer::new(&device, format).unwrap();
    renderer
        .update_with_ambient(&queue, &vp, cam_pos, cam_right, cam_up, &empty_combat, Some(&ambient))
        .unwrap();

    let render_once = |depth_clear: f32| -> Vec<u8> {
        let depth_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("ambient vfx depth"),
                size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        capture_with(&device, &queue, format, (64, 64), &mut |enc, view| {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ambient vfx pass"),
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

    let lit = render_once(0.0);
    let non_black = lit.chunks_exact(4).filter(|p| p[0] > 5 || p[1] > 5 || p[2] > 5).count();
    assert!(
        non_black > 40,
        "expected visible soft steam/holo/dust pixels, found {non_black}"
    );

    // Reverse-Z occlusion: depth=0.95 (closer than 200+ uu emitters) occludes all ambient quads cleanly.
    let occluded = render_once(0.95);
    assert!(
        occluded.chunks_exact(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0),
        "reverse-Z depth test must occlude ambient particles behind closer geometry"
    );

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn vfx_element_palettes_are_distinct_hdr_and_parse_from_names() {
    let all = [
        VfxElement::Kinetic,
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Explosive,
        VfxElement::Slag,
    ];
    for (i, &a) in all.iter().enumerate() {
        let ca = element_color_rgb(a);
        assert_eq!(ca, a.element_color_rgb());
        assert!(is_non_negative_3(ca), "palette for {a:?} must be finite non-negative: {ca:?}");
        assert!(
            ca.iter().any(|&ch| ch > 1.0),
            "palette for {a:?} should be HDR linear (> 1.0): {ca:?}"
        );
        assert!(is_non_negative_3(a.muzzle_color_rgb()));
        for &b in &all[(i + 1)..] {
            assert_ne!(ca, b.element_color_rgb(), "{a:?} and {b:?} must have distinct palettes");
        }
    }

    let fire = VfxElement::Fire.element_color_rgb();
    let shock = VfxElement::Shock.element_color_rgb();
    let corrosive = VfxElement::Corrosive.element_color_rgb();
    let explosive = VfxElement::Explosive.element_color_rgb();
    let slag = VfxElement::Slag.element_color_rgb();
    assert!(fire[0] > fire[1] && fire[1] > fire[2], "Fire should be amber-orange: {fire:?}");
    assert!(shock[2] > shock[1] && shock[1] > shock[0], "Shock should be electric cyan-blue: {shock:?}");
    assert!(corrosive[1] > corrosive[0] && corrosive[1] > corrosive[2], "Corrosive should be neon-green: {corrosive:?}");
    assert!(explosive[0] > explosive[2] && explosive[1] > explosive[2], "Explosive should be bright orange-yellow: {explosive:?}");
    assert!(slag[2] > slag[1] && slag[0] > slag[1], "Slag should be vivid violet-purple: {slag:?}");

    assert_eq!(VfxElement::from_name("fire"), VfxElement::Fire);
    assert_eq!(VfxElement::from_name("INCENDIARY"), VfxElement::Fire);
    assert_eq!(VfxElement::from_name("Shock"), VfxElement::Shock);
    assert_eq!(VfxElement::from_name("corrosive"), VfxElement::Corrosive);
    assert_eq!(VfxElement::from_name("Explosive"), VfxElement::Explosive);
    assert_eq!(VfxElement::from_name("slag"), VfxElement::Slag);
    assert_eq!(VfxElement::from_name("unknown"), VfxElement::Kinetic);
}

#[test]
fn elemental_shot_fx_spawns_tinted_quads_and_ballistic_shell_casing_with_decay() {
    let mut a = VfxState::new();
    let mut b = VfxState::new();
    for s in [&mut a, &mut b] {
        assert!(s.spawn_elemental_shot_fx(
            [20.0, 0.0, 40.0],
            [240.0, 12.0, 38.0],
            VfxElement::Shock,
            true,
        ));
    }

    assert_eq!(a.muzzle_flash_count(), 1);
    assert_eq!(a.tracer_count(), 1);
    assert_eq!(a.spark_count(), 8);
    assert_eq!(a.casing_count(), 1);

    let (bytes_a, quads_a) =
        build_vfx_vertices([0.0, 0.0, 40.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &a).unwrap();
    let (bytes_b, quads_b) =
        build_vfx_vertices([0.0, 0.0, 40.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &b).unwrap();
    assert_eq!(quads_a, 11, "1 muzzle + 1 tracer + 1 casing + 8 sparks = 11 quads");
    assert_eq!((bytes_a.as_slice(), quads_a), (bytes_b.as_slice(), quads_b));

    let read_f32 = |off: usize| -> f32 {
        f32::from_le_bytes([bytes_a[off], bytes_a[off + 1], bytes_a[off + 2], bytes_a[off + 3]])
    };
    // Quad 1 (index 1) is the Shock tracer; colour starts at byte offset 20 (pos 12 + uv 8).
    let tracer_off = 4 * VFX_VERTEX_BYTES;
    let tracer_rgb = [
        read_f32(tracer_off + 20),
        read_f32(tracer_off + 24),
        read_f32(tracer_off + 28),
    ];
    assert_eq!(tracer_rgb, VfxElement::Shock.element_color_rgb());

    // Quad 2 (index 2) is the brass shell casing (SHAPE_CASING = 8.0), ejected to the +Y right of a +X shot.
    let casing_off = 2 * 4 * VFX_VERTEX_BYTES;
    let casing_y_t0 = read_f32(casing_off + 4);
    let casing_shape = read_f32(casing_off + 36);
    let casing_roll_t0 = read_f32(casing_off + 40);
    assert!((casing_shape - SHAPE_CASING).abs() < 1e-6, "expected SHAPE_CASING, got {casing_shape}");
    assert!(
        casing_y_t0 > 0.0,
        "UE3 +X shot must eject casing to the +Y right of breech, got y={casing_y_t0}"
    );

    // Stepping advances ballistic spin and expires muzzle/tracer/sparks before the 0.55 s casing.
    a.step(0.25);
    assert_eq!(a.muzzle_flash_count(), 0);
    assert_eq!(a.tracer_count(), 0);
    assert_eq!(a.spark_count(), 0);
    let (bytes_step, quads_step) =
        build_vfx_vertices([0.0, 0.0, 40.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &a).unwrap();
    assert_eq!(quads_step, 1);
    let casing_y_step = f32::from_le_bytes([bytes_step[4], bytes_step[5], bytes_step[6], bytes_step[7]]);
    assert!(
        casing_y_step > casing_y_t0 + 10.0,
        "shell casing must travel further +Y right after stepping: t0={casing_y_t0} step={casing_y_step}"
    );
    assert_eq!(a.casing_count(), 1, "casing must survive past 0.25 s (lifetime 0.55 s)");
    let (bytes_mid, quads_mid) =
        build_vfx_vertices([0.0, 0.0, 40.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &a).unwrap();
    assert_eq!(quads_mid, 1);
    let casing_roll_t1 = f32::from_le_bytes([
        bytes_mid[40],
        bytes_mid[41],
        bytes_mid[42],
        bytes_mid[43],
    ]);
    assert!(
        (casing_roll_t1 - casing_roll_t0).abs() > 1.0,
        "shell casing should tumble rapidly in flight ({casing_roll_t0} -> {casing_roll_t1})"
    );

    // Stepping past 0.55 s decays casing cleanly to 0.
    a.step(0.35);
    assert_eq!(a.casing_count(), 0);
    assert!(a.is_empty());

    // Spawning with spawn_casing = false spawns zero casings.
    assert!(a.spawn_elemental_shot_fx(
        [20.0, 0.0, 40.0],
        [200.0, 0.0, 40.0],
        VfxElement::Corrosive,
        false,
    ));
    assert_eq!(a.casing_count(), 0);
    assert_eq!(a.tracer_count(), 1);
    assert_eq!(a.muzzle_flash_count(), 1);
    assert_eq!(a.spark_count(), 8);
}

#[test]
fn elemental_burst_and_status_tick_fx_spawn_step_and_decay_deterministically() {
    let mut a = VfxState::new();
    let mut b = VfxState::new();
    for s in [&mut a, &mut b] {
        // Helios fire nova + Ruin slag burst.
        assert!(s.spawn_elemental_burst([180.0, 20.0, 50.0], VfxElement::Fire, 160.0));
        assert!(s.spawn_elemental_burst([210.0, -15.0, 50.0], VfxElement::Slag, 140.0));
        // Status ticks for all 4 core BL2 DoT/debuff elements.
        assert!(s.spawn_status_tick_fx([180.0, 20.0, 50.0], VfxElement::Fire));
        assert!(s.spawn_status_tick_fx([180.0, 20.0, 50.0], VfxElement::Shock));
        assert!(s.spawn_status_tick_fx([180.0, 20.0, 50.0], VfxElement::Corrosive));
        assert!(s.spawn_status_tick_fx([180.0, 20.0, 50.0], VfxElement::Slag));
    }

    assert_eq!(a.burst_ring_count(), 2);
    assert_eq!(a.spark_count(), 32);
    assert_eq!(a.status_particle_count(), 16);

    let va = build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &a).unwrap();
    let vb = build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &b).unwrap();
    assert_eq!(va, vb);
    // 2 burst rings * 2 quads + 16 status particles + 32 burst sparks = 52 quads.
    assert_eq!(va.1, 52);
    assert_eq!(va.0.len(), 52 * 4 * VFX_VERTEX_BYTES);

    // Step past burst ring duration (0.34 s) -> rings clear, status ticks still active.
    a.step(0.36);
    assert_eq!(a.burst_ring_count(), 0);
    assert!(a.status_particle_count() > 0);

    // Step past max lifetime (~0.90 s total) -> everything decays cleanly to 0.
    a.step(0.60);
    assert_eq!(a.spark_count(), 0);
    assert_eq!(a.status_particle_count(), 0);
    assert!(a.is_empty());
}

#[test]
fn elemental_vfx_rejects_nan_inf_invalid_inputs_and_enforces_max_quad_cap() {
    let mut state = VfxState::new();
    assert!(!state.spawn_elemental_shot_fx([f32::NAN, 0.0, 0.0], [100.0, 0.0, 0.0], VfxElement::Fire, true));
    assert!(!state.spawn_elemental_shot_fx([0.0; 3], [f32::INFINITY, 0.0, 0.0], VfxElement::Shock, true));
    assert!(!state.spawn_elemental_shot_fx([10.0, 20.0, 30.0], [10.0, 20.0, 30.0], VfxElement::Slag, true));
    assert!(!state.spawn_elemental_burst([f32::NAN, 0.0, 0.0], VfxElement::Explosive, 120.0));
    assert!(!state.spawn_elemental_burst([50.0, 0.0, 0.0], VfxElement::Explosive, 0.0));
    assert!(!state.spawn_elemental_burst([50.0, 0.0, 0.0], VfxElement::Explosive, -25.0));
    assert!(!state.spawn_elemental_burst([50.0, 0.0, 0.0], VfxElement::Explosive, f32::INFINITY));
    assert!(!state.spawn_status_tick_fx([0.0, f32::NEG_INFINITY, 0.0], VfxElement::Corrosive));
    assert!(state.is_empty());

    // Saturate every effect category well past MAX_VFX_QUADS and verify hard cap + finite vertices.
    for i in 0..160 {
        let x = 80.0 + i as f32 * 2.0;
        assert!(state.spawn_elemental_shot_fx([20.0, 0.0, 40.0], [x, 10.0, 40.0], VfxElement::Fire, true));
        assert!(state.spawn_elemental_burst([x, -10.0, 40.0], VfxElement::Explosive, 140.0));
        assert!(state.spawn_status_tick_fx([x, 5.0, 40.0], VfxElement::Slag));
    }
    state.step(0.02);

    let (bytes, quads) =
        build_vfx_vertices([0.0, 0.0, 50.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state).unwrap();
    assert_eq!(quads, MAX_VFX_QUADS);
    assert_eq!(bytes.len(), MAX_VFX_QUADS * 4 * VFX_VERTEX_BYTES);
    for chunk in bytes.chunks_exact(4) {
        let f = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        assert!(f.is_finite(), "all packed VFX vertex floats must be finite, found {f}");
    }
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn offscreen_wgpu_vfx_renders_elemental_burst_casings_and_status_ticks() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = VfxRenderer::new(&device, format).unwrap();
    let camera = FlyCamera::at([0.0, 0.0, 40.0], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();

    let mut state = VfxState::new();
    state.spawn_elemental_shot_fx([40.0, -10.0, 40.0], [110.0, 16.0, 42.0], VfxElement::Shock, true);
    state.spawn_elemental_burst([90.0, 0.0, 40.0], VfxElement::Fire, 32.0);
    state.spawn_status_tick_fx([85.0, -8.0, 40.0], VfxElement::Slag);
    state.step(0.03);

    let staged = renderer
        .update(&queue, &vp, [0.0, 0.0, 40.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state)
        .unwrap();
    assert!(staged > 20);

    let depth_view = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("elemental vfx test depth"),
            size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default());

    let rgba = capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("elemental vfx test pass"),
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
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        renderer.draw(&mut pass);
        Ok(())
    })
    .unwrap();

    let lit_pixels = rgba.chunks_exact(4).filter(|p| p[0] > 20 || p[1] > 20 || p[2] > 20).count();
    assert!(lit_pixels > 40, "expected visible elemental VFX pixels, found {lit_pixels}");
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn surface_impact_spawns_distinct_surface_typed_particles_without_nan() {
    let read_f32 = |bytes: &[u8], off: usize| -> f32 {
        f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    };
    let assert_all_finite = |bytes: &[u8], label: &str| {
        for chunk in bytes.chunks_exact(4) {
            let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            assert!(v.is_finite(), "{label}: non-finite vertex float {v}");
        }
    };

    // Invalid inputs rejected cleanly; zero-length normal falls back cleanly to +Z.
    let mut guard = VfxState::new();
    assert!(!guard.spawn_surface_impact([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], ImpactSurfaceKind::Flesh, None));
    assert!(!guard.spawn_surface_impact([0.0; 3], [0.0, f32::INFINITY, 0.0], ImpactSurfaceKind::Metal, None));
    assert!(!guard.spawn_surface_impact(
        [0.0; 3],
        [0.0, 0.0, 1.0],
        ImpactSurfaceKind::Armor,
        Some([-0.2, 1.0, 0.5]),
    ));
    assert!(!guard.spawn_surface_impact(
        [0.0; 3],
        [0.0, 0.0, 1.0],
        ImpactSurfaceKind::Shield,
        Some([f32::NAN, 1.0, 1.0]),
    ));
    assert!(guard.is_empty());
    assert!(guard.spawn_surface_impact([10.0, 0.0, 20.0], [0.0, 0.0, 0.0], ImpactSurfaceKind::Snow, None));
    assert!(guard.combat_alpha_particle_count() > 0);
    guard.clear();
    assert!(guard.is_empty());

    // Verify default_decal_kind surface mapping.
    assert_eq!(ImpactSurfaceKind::Flesh.default_decal_kind(), Some(ImpactDecalKind::BloodSplat));
    assert_eq!(ImpactSurfaceKind::Snow.default_decal_kind(), Some(ImpactDecalKind::IceCrack));
    assert_eq!(ImpactSurfaceKind::Ice.default_decal_kind(), Some(ImpactDecalKind::IceCrack));
    assert_eq!(ImpactSurfaceKind::Metal.default_decal_kind(), Some(ImpactDecalKind::BulletHole));
    assert_eq!(ImpactSurfaceKind::Stone.default_decal_kind(), Some(ImpactDecalKind::BulletHole));
    assert_eq!(ImpactSurfaceKind::Wood.default_decal_kind(), Some(ImpactDecalKind::BulletHole));
    assert_eq!(ImpactSurfaceKind::Armor.default_decal_kind(), Some(ImpactDecalKind::BulletHole));
    assert_eq!(ImpactSurfaceKind::Shield.default_decal_kind(), None);

    let cam = ([0.0, 0.0, 50.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);

    // 1. Flesh: crimson/dark-red SHAPE_BLOOD_SPLATTER droplets & mist arcing with gravity, 0 yellow sparks.
    let mut flesh = VfxState::new();
    assert!(flesh.spawn_surface_impact([100.0, 0.0, 40.0], [-1.0, 0.0, 0.2], ImpactSurfaceKind::Flesh, None));
    assert_eq!(flesh.spark_count(), 0, "kinetic Flesh hit must not emit yellow metallic sparks");
    assert_eq!(flesh.combat_alpha_particle_count(), 10);
    let vz_before = flesh.combat_alpha_particles[0].velocity[2];
    flesh.step(0.08);
    let vz_after = flesh.combat_alpha_particles[0].velocity[2];
    assert!(vz_after < vz_before - 20.0, "Flesh blood droplets must arc downward under gravity");
    let (flesh_bytes, flesh_quads) =
        build_combat_alpha_vfx_vertices(cam.0, cam.1, cam.2, &flesh).unwrap();
    assert_eq!(flesh_quads, 10);
    assert_all_finite(&flesh_bytes, "flesh");
    for q in 0..flesh_quads {
        let base = q * 4 * VFX_VERTEX_BYTES;
        let r = read_f32(&flesh_bytes, base + 20);
        let g = read_f32(&flesh_bytes, base + 24);
        let b = read_f32(&flesh_bytes, base + 28);
        let shape = read_f32(&flesh_bytes, base + 36);
        assert!(
            (shape - SHAPE_BLOOD_SPLATTER).abs() < 1e-5,
            "Flesh must emit SHAPE_BLOOD_SPLATTER, got {shape}"
        );
        assert!(r > 0.35 && r > g * 5.0 && r > b * 5.0, "Flesh blood must be crimson: [{r},{g},{b}]");
    }
    // Optional elemental hit on Flesh adds elemental sparks while preserving blood splatter.
    assert!(flesh.spawn_surface_impact(
        [100.0, 0.0, 40.0],
        [-1.0, 0.0, 0.0],
        ImpactSurfaceKind::Flesh,
        Some(VfxElement::Shock.element_color_rgb()),
    ));
    assert_eq!(flesh.spark_count(), 3);

    // 2. Snow: powdery white-cyan snow puffs + crystalline snowflake chips, zero yellow metallic sparks.
    let mut snow = VfxState::new();
    assert!(snow.spawn_surface_impact([120.0, 0.0, 10.0], [0.0, 0.0, 1.0], ImpactSurfaceKind::Snow, None));
    assert_eq!(snow.spark_count(), 0, "Snow hit without element must not emit yellow metallic sparks");
    assert_eq!(snow.combat_alpha_particle_count(), 10);
    snow.step(0.05);
    let (snow_bytes, snow_quads) =
        build_combat_alpha_vfx_vertices(cam.0, cam.1, cam.2, &snow).unwrap();
    assert_eq!(snow_quads, 10);
    assert_all_finite(&snow_bytes, "snow");
    let mut saw_snow_wisp = false;
    let mut saw_snow_chip = false;
    for q in 0..snow_quads {
        let base = q * 4 * VFX_VERTEX_BYTES;
        let r = read_f32(&snow_bytes, base + 20);
        let g = read_f32(&snow_bytes, base + 24);
        let b = read_f32(&snow_bytes, base + 28);
        let shape = read_f32(&snow_bytes, base + 36);
        assert!(b >= g && g >= r && b > 0.90, "Snow puffs/chips must be cool white-cyan: [{r},{g},{b}]");
        if (shape - SHAPE_SMOKE_WISP).abs() < 1e-5 {
            saw_snow_wisp = true;
        } else if (shape - SHAPE_SNOWFLAKE).abs() < 1e-5 {
            saw_snow_chip = true;
        }
    }
    assert!(saw_snow_wisp && saw_snow_chip, "Snow must emit both snow puff plumes and crystalline chips");

    // 3. Ice: crystalline chips + frosted puffs + glacial cyan glint sparks (not yellow).
    let mut ice = VfxState::new();
    assert!(ice.spawn_surface_impact([120.0, 15.0, 10.0], [0.0, 0.0, 1.0], ImpactSurfaceKind::Ice, None));
    assert_eq!(ice.combat_alpha_particle_count(), 10);
    assert_eq!(ice.spark_count(), 3);
    ice.step(0.04);
    let (ice_alpha, ice_alpha_q) = build_combat_alpha_vfx_vertices(cam.0, cam.1, cam.2, &ice).unwrap();
    let (ice_add, ice_add_q) = build_vfx_vertices(cam.0, cam.1, cam.2, &ice).unwrap();
    assert_eq!(ice_alpha_q, 10);
    assert_eq!(ice_add_q, 3);
    assert_all_finite(&ice_alpha, "ice alpha");
    assert_all_finite(&ice_add, "ice add");
    let glint_r = read_f32(&ice_add, 20);
    let glint_b = read_f32(&ice_add, 28);
    assert!(glint_b > glint_r * 2.0, "Ice glints must be cyan, not yellow: r={glint_r} b={glint_b}");

    // 4. Shield: crackling electric-cyan hexagonal ring (SHAPE_SHIELD_RING) + cyan sparks.
    let mut shield = VfxState::new();
    assert!(shield.spawn_surface_impact([130.0, 0.0, 50.0], [-1.0, 0.0, 0.0], ImpactSurfaceKind::Shield, None));
    assert_eq!(shield.burst_ring_count(), 1);
    assert_eq!(shield.spark_count(), 8);
    shield.step(0.03);
    let (shield_bytes, shield_quads) = build_vfx_vertices(cam.0, cam.1, cam.2, &shield).unwrap();
    assert_eq!(shield_quads, 10, "1 surface-aligned + 1 billboard shield ring + 8 sparks");
    assert_all_finite(&shield_bytes, "shield");
    let ring_shape = read_f32(&shield_bytes, 36);
    let ring_r = read_f32(&shield_bytes, 20);
    let ring_b = read_f32(&shield_bytes, 28);
    assert!((ring_shape - SHAPE_SHIELD_RING).abs() < 1e-5, "expected SHAPE_SHIELD_RING, got {ring_shape}");
    assert!(ring_b > ring_r * 4.0, "Shield ring must be electric cyan: r={ring_r} b={ring_b}");

    // 5. Armor: bright orange-white high-energy ricochet sparks + dark scorch wisps.
    let mut armor = VfxState::new();
    assert!(armor.spawn_surface_impact([140.0, 0.0, 50.0], [-1.0, 0.0, 0.0], ImpactSurfaceKind::Armor, None));
    assert_eq!(armor.spark_count(), 10);
    assert_eq!(armor.combat_alpha_particle_count(), 2);
    armor.step(0.03);
    let (armor_add, armor_add_q) = build_vfx_vertices(cam.0, cam.1, cam.2, &armor).unwrap();
    let (armor_alpha, armor_alpha_q) = build_combat_alpha_vfx_vertices(cam.0, cam.1, cam.2, &armor).unwrap();
    assert_eq!(armor_add_q, 10);
    assert_eq!(armor_alpha_q, 2);
    assert_all_finite(&armor_add, "armor add");
    assert_all_finite(&armor_alpha, "armor alpha");
    let armor_r = read_f32(&armor_add, 20);
    let armor_g = read_f32(&armor_add, 24);
    assert!(armor_r > 3.5 && armor_g > 1.5, "Armor ricochets must be hot orange-white HDR: r={armor_r} g={armor_g}");

    // 6. Metal, Stone, Wood: distinct surface-appropriate dust & spark bursts + full expiry.
    for (surface, expected_sparks, expected_alpha) in [
        (ImpactSurfaceKind::Metal, 8usize, 2usize),
        (ImpactSurfaceKind::Stone, 4usize, 5usize),
        (ImpactSurfaceKind::Wood, 3usize, 5usize),
    ] {
        let mut s_a = VfxState::new();
        let mut s_b = VfxState::new();
        for s in [&mut s_a, &mut s_b] {
            assert!(s.spawn_surface_impact([150.0, 0.0, 40.0], [0.0, 0.0, 1.0], surface, None));
        }
        assert_eq!(s_a.spark_count(), expected_sparks, "unexpected spark count for {surface:?}");
        assert_eq!(
            s_a.combat_alpha_particle_count(),
            expected_alpha,
            "unexpected dust/smoke count for {surface:?}"
        );
        s_a.step(0.04);
        s_b.step(0.04);
        let va = build_vfx_vertices(cam.0, cam.1, cam.2, &s_a).unwrap();
        let vb = build_vfx_vertices(cam.0, cam.1, cam.2, &s_b).unwrap();
        let aa = build_combat_alpha_vfx_vertices(cam.0, cam.1, cam.2, &s_a).unwrap();
        let ab = build_combat_alpha_vfx_vertices(cam.0, cam.1, cam.2, &s_b).unwrap();
        assert_eq!(va, vb, "deterministic additive vertices for {surface:?}");
        assert_eq!(aa, ab, "deterministic alpha vertices for {surface:?}");
        assert_all_finite(&va.0, "surface add");
        assert_all_finite(&aa.0, "surface alpha");
        s_a.step(1.0);
        assert!(s_a.is_empty(), "{surface:?} impact particles must expire cleanly after 1.0 s");
    }
}

#[test]
fn impact_decal_ring_buffer_caps_at_64_handles_vertical_and_horizontal_normals_and_expires() {
    assert_eq!(MAX_IMPACT_DECALS, 64);
    assert_eq!(DECAY_LIFETIME_SEC, 18.0);
    assert_eq!(IMPACT_DECAL_FADE_OUT_SEC, 3.0);
    assert_eq!(IMPACT_DECAL_NORMAL_BIAS_UU, 1.5);

    let read_f32 = |bytes: &[u8], off: usize| -> f32 {
        f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    };

    // 1. Reject non-finite and non-positive inputs cleanly.
    let mut bad = VfxState::new();
    assert!(!bad.spawn_impact_decal([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], 8.0, ImpactDecalKind::BulletHole));
    assert!(!bad.spawn_impact_decal([0.0; 3], [0.0, f32::NEG_INFINITY, 0.0], 8.0, ImpactDecalKind::ScorchRing));
    assert!(!bad.spawn_impact_decal([0.0; 3], [0.0, 0.0, 1.0], 0.0, ImpactDecalKind::BloodSplat));
    assert!(!bad.spawn_impact_decal([0.0; 3], [0.0, 0.0, 1.0], -5.0, ImpactDecalKind::IceCrack));
    assert!(!bad.spawn_impact_decal([0.0; 3], [0.0, 0.0, 1.0], f32::NAN, ImpactDecalKind::BulletHole));
    assert!(bad.is_empty());

    // 2. Vertical (+Z, -Z), horizontal (+X, -X, +Y, -Y), diagonal, and zero-fallback normals produce finite
    //    surface-aligned quads biased exactly +1.5 uu along the unit surface normal.
    let cases: [([f32; 3], [f32; 3], [f64; 3], ImpactDecalKind, f32); 8] = [
        ([10.0, 20.0, 30.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], ImpactDecalKind::BulletHole, SHAPE_DECAL_BULLET_HOLE),
        ([15.0, 25.0, 35.0], [0.0, 0.0, -1.0], [0.0, 0.0, -1.0], ImpactDecalKind::ScorchRing, SHAPE_DECAL_SCORCH_RING),
        ([20.0, 30.0, 40.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0], ImpactDecalKind::BloodSplat, SHAPE_DECAL_BLOOD_SPLAT),
        ([25.0, 35.0, 45.0], [-1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], ImpactDecalKind::IceCrack, SHAPE_DECAL_ICE_CRACK),
        ([30.0, 40.0, 50.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], ImpactDecalKind::BulletHole, SHAPE_DECAL_BULLET_HOLE),
        ([35.0, 45.0, 55.0], [0.0, -1.0, 0.0], [0.0, -1.0, 0.0], ImpactDecalKind::ScorchRing, SHAPE_DECAL_SCORCH_RING),
        (
            [40.0, 50.0, 60.0],
            [1.0, 1.0, 1.0],
            [1.0 / sqrt_f64(3.0), 1.0 / sqrt_f64(3.0), 1.0 / sqrt_f64(3.0)],
            ImpactDecalKind::BloodSplat,
            SHAPE_DECAL_BLOOD_SPLAT,
        ),
        ([45.0, 55.0, 65.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], ImpactDecalKind::IceCrack, SHAPE_DECAL_ICE_CRACK),
    ];

    let mut orient = VfxState::new();
    for &(pos, normal, _, kind, _) in &cases {
        assert!(orient.spawn_impact_decal(pos, normal, 12.0, kind));
    }
    assert_eq!(orient.impact_decal_count(), cases.len());
    let (bytes, quads) = build_impact_decal_vertices(&orient);
    assert_eq!(quads, cases.len());
    assert_eq!(bytes.len(), cases.len() * 4 * VFX_VERTEX_BYTES);

    for (i, &(pos, _, unit_n, _, expected_shape)) in cases.iter().enumerate() {
        let quad_base = i * 4 * VFX_VERTEX_BYTES;
        for v in 0..4usize {
            let vbase = quad_base + v * VFX_VERTEX_BYTES;
            for f_i in 0..(VFX_VERTEX_BYTES / 4) {
                assert!(read_f32(&bytes, vbase + f_i * 4).is_finite(), "non-finite decal vertex float");
            }
            let vx = f64::from(read_f32(&bytes, vbase));
            let vy = f64::from(read_f32(&bytes, vbase + 4));
            let vz = f64::from(read_f32(&bytes, vbase + 8));
            let shape = read_f32(&bytes, vbase + 36);
            assert!((shape - expected_shape).abs() < 1e-5, "expected shape {expected_shape}, got {shape}");
            // Every corner must sit on the plane dot(corner - pos, unit_n) == +1.5 uu.
            let signed_dist = (vx - f64::from(pos[0])) * unit_n[0]
                + (vy - f64::from(pos[1])) * unit_n[1]
                + (vz - f64::from(pos[2])) * unit_n[2];
            assert!(
                (signed_dist - f64::from(IMPACT_DECAL_NORMAL_BIAS_UU)).abs() < 1e-3,
                "decal {i} corner {v} plane offset {signed_dist} != 1.5 uu"
            );
        }
    }

    // 3. Smooth fade-out over final 3.0 s and full expiration at 18.0 s.
    let alpha_t0 = read_f32(&bytes, 32);
    orient.step(15.0);
    assert_eq!(orient.impact_decal_count(), cases.len());
    let (bytes_15, _) = build_impact_decal_vertices(&orient);
    let alpha_t15 = read_f32(&bytes_15, 32);
    assert!((alpha_t15 - alpha_t0).abs() < 1e-5, "decal should stay full alpha until final 3.0 s");

    orient.step(1.5); // age = 16.5 s -> remaining = 1.5 s (halfway through 3.0 s smoothstep tail)
    assert_eq!(orient.impact_decal_count(), cases.len());
    let (bytes_16_5, _) = build_impact_decal_vertices(&orient);
    let alpha_t16_5 = read_f32(&bytes_16_5, 32);
    assert!(
        (alpha_t16_5 - alpha_t0 * 0.5).abs() < 1e-4,
        "decal alpha at remaining=1.5s should be 50% ({alpha_t16_5} vs {})",
        alpha_t0 * 0.5
    );

    orient.step(1.2); // age = 17.7 s -> remaining = 0.3 s
    let (bytes_17_7, _) = build_impact_decal_vertices(&orient);
    let alpha_t17_7 = read_f32(&bytes_17_7, 32);
    assert!(alpha_t17_7 > 0.0 && alpha_t17_7 < alpha_t16_5 * 0.25);

    orient.step(0.35); // age = 18.05 s >= 18.0 s
    assert_eq!(orient.impact_decal_count(), 0);
    assert!(orient.is_empty());

    // 4. Ring buffer wraps cleanly at MAX_IMPACT_DECALS (64), evicting oldest entries FIFO.
    let mut ring = VfxState::new();
    for i in 0..100usize {
        let kind = match i % 4 {
            0 => ImpactDecalKind::BulletHole,
            1 => ImpactDecalKind::ScorchRing,
            2 => ImpactDecalKind::BloodSplat,
            _ => ImpactDecalKind::IceCrack,
        };
        assert!(ring.spawn_impact_decal([i as f32 * 10.0, 0.0, 0.0], [0.0, 0.0, 1.0], 6.0, kind));
    }
    assert_eq!(ring.impact_decal_count(), MAX_IMPACT_DECALS);
    let (ring_bytes, ring_quads) = build_impact_decal_vertices(&ring);
    assert_eq!(ring_quads, MAX_IMPACT_DECALS);
    assert_eq!(ring_bytes.len(), MAX_IMPACT_DECALS * 4 * VFX_VERTEX_BYTES);

    // Oldest retained decal is index 36 (x ~ 360.0), newest is index 99 (x ~ 990.0).
    let quad_center_x = |q: usize| -> f32 {
        let base = q * 4 * VFX_VERTEX_BYTES;
        (0..4).map(|v| read_f32(&ring_bytes, base + v * VFX_VERTEX_BYTES)).sum::<f32>() * 0.25
    };
    assert!(
        (quad_center_x(0) - 360.0).abs() < 1e-2,
        "oldest retained ring decal should be #36 (x=360), got {}",
        quad_center_x(0)
    );
    assert!(
        (quad_center_x(MAX_IMPACT_DECALS - 1) - 990.0).abs() < 1e-2,
        "newest retained ring decal should be #99 (x=990), got {}",
        quad_center_x(MAX_IMPACT_DECALS - 1)
    );
}

#[test]
fn rocket_smoke_puff_emits_exhaust_core_and_expanding_buoyant_smoke_and_expires() {
    let read_f32 = |bytes: &[u8], off: usize| -> f32 {
        f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    };

    let mut bad = VfxState::new();
    assert!(!bad.spawn_rocket_smoke_puff([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [3.4, 1.8, 0.3]));
    assert!(!bad.spawn_rocket_smoke_puff([0.0; 3], [0.0, f32::INFINITY, 0.0], [3.4, 1.8, 0.3]));
    assert!(!bad.spawn_rocket_smoke_puff([0.0; 3], [1.0, 0.0, 0.0], [-0.5, 1.0, 0.2]));
    assert!(bad.is_empty());

    // Valid Torgue gyrojet trail sample + zero vel_dir / zero flame_rgb safe fallback.
    let mut state = VfxState::new();
    let flame = [3.60, 1.85, 0.32];
    assert!(state.spawn_rocket_smoke_puff([200.0, 0.0, 60.0], [1.0, 0.0, 0.0], flame));
    assert_eq!(state.spark_count(), 2, "expected glowing exhaust core + trailing ember spark");
    assert_eq!(state.combat_alpha_particle_count(), 2, "expected 2 expanding smoky-grey drift puffs");

    let cam = ([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let (add_t0, add_q0) = build_vfx_vertices(cam.0, cam.1, cam.2, &state).unwrap();
    let (alpha_t0, alpha_q0) = build_combat_alpha_vfx_vertices(cam.0, cam.1, cam.2, &state).unwrap();
    assert_eq!(add_q0, 2);
    assert_eq!(alpha_q0, 2);
    assert_eq!(
        [read_f32(&add_t0, 20), read_f32(&add_t0, 24), read_f32(&add_t0, 28)],
        flame
    );
    assert!((read_f32(&alpha_t0, 36) - SHAPE_SMOKE_WISP).abs() < 1e-5);

    let quad_half_height = |bytes: &[u8]| -> f32 {
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        for v in 0..4usize {
            let z = read_f32(bytes, v * VFX_VERTEX_BYTES + 8);
            min_z = min_z.min(z);
            max_z = max_z.max(z);
        }
        0.5 * (max_z - min_z)
    };
    let z0 = state.combat_alpha_particles[0].position[2];
    let size0 = quad_half_height(&alpha_t0);

    // Stepping advances exhaust expiry while smoke puffs expand and drift gently upward.
    state.step(0.28);
    assert_eq!(state.spark_count(), 0, "short-lived exhaust core & ember should expire by 0.28 s");
    assert_eq!(state.combat_alpha_particle_count(), 2, "smoke puffs should linger past 0.28 s");
    let (alpha_t1, _) = build_combat_alpha_vfx_vertices(cam.0, cam.1, cam.2, &state).unwrap();
    let z1 = state.combat_alpha_particles[0].position[2];
    let size1 = quad_half_height(&alpha_t1);
    assert!(z1 > z0, "rocket smoke puff should rise gently: z0={z0} z1={z1}");
    assert!(size1 > size0 * 1.25, "rocket smoke puff should expand cleanly: size0={size0} size1={size1}");

    // Zero velocity direction & zero flame color fall back cleanly without NaN.
    assert!(state.spawn_rocket_smoke_puff([150.0, 10.0, 50.0], [0.0; 3], [0.0; 3]));
    let (fallback_add, fallback_q) = build_vfx_vertices(cam.0, cam.1, cam.2, &state).unwrap();
    assert_eq!(fallback_q, 2);
    assert!(read_f32(&fallback_add, 20) > 1.0, "zero flame_rgb must default to warm HDR amber");

    // Everything expires cleanly after 1.5 s.
    state.step(1.5);
    assert!(state.is_empty());
}

#[test]
fn surface_impacts_decals_and_rocket_smoke_wgsl_compiles_and_smoke_renders_without_wgpu_errors() {
    use crate::render::SCENE_HDR_FORMAT;

    let Some((device, queue, errors)) = headless() else {
        return;
    };
    let mut hdr_renderer = VfxRenderer::new(&device, SCENE_HDR_FORMAT).unwrap();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut srgb_renderer = VfxRenderer::new(&device, format).unwrap();

    let camera = FlyCamera::at([0.0, 0.0, 50.0], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();
    let cam_pos = [0.0, 0.0, 50.0];
    let cam_right = [0.0, 1.0, 0.0];
    let cam_up = [0.0, 0.0, 1.0];

    let make_depth = || {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("wb8 surface vfx depth"),
                size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };

    // 1. Render all surface impacts + rocket smoke + all 4 persistent decal kinds together.
    let mut state = VfxState::new();
    state.spawn_surface_impact([95.0, -18.0, 52.0], [-1.0, 0.0, 0.0], ImpactSurfaceKind::Flesh, None);
    state.spawn_surface_impact([95.0, 0.0, 52.0], [-1.0, 0.0, 0.0], ImpactSurfaceKind::Snow, None);
    state.spawn_surface_impact([95.0, 18.0, 52.0], [-1.0, 0.0, 0.0], ImpactSurfaceKind::Ice, None);
    state.spawn_surface_impact([95.0, -12.0, 38.0], [-1.0, 0.0, 0.0], ImpactSurfaceKind::Shield, None);
    state.spawn_surface_impact([95.0, 12.0, 38.0], [-1.0, 0.0, 0.0], ImpactSurfaceKind::Armor, None);
    state.spawn_surface_impact([95.0, 0.0, 62.0], [-1.0, 0.0, 0.0], ImpactSurfaceKind::Metal, None);
    state.spawn_rocket_smoke_puff([85.0, 4.0, 48.0], [1.0, 0.0, 0.0], [3.5, 1.8, 0.35]);
    state.spawn_impact_decal([110.0, -24.0, 50.0], [-1.0, 0.0, 0.0], 14.0, ImpactDecalKind::BulletHole);
    state.spawn_impact_decal([110.0, -8.0, 50.0], [-1.0, 0.0, 0.0], 16.0, ImpactDecalKind::ScorchRing);
    state.spawn_impact_decal([110.0, 8.0, 50.0], [-1.0, 0.0, 0.0], 16.0, ImpactDecalKind::BloodSplat);
    state.spawn_impact_decal([110.0, 24.0, 50.0], [-1.0, 0.0, 0.0], 16.0, ImpactDecalKind::IceCrack);
    state.step(0.05);

    let hdr_staged = hdr_renderer
        .update(&queue, &vp, cam_pos, cam_right, cam_up, &state)
        .unwrap();
    let srgb_staged = srgb_renderer
        .update(&queue, &vp, cam_pos, cam_right, cam_up, &state)
        .unwrap();
    assert_eq!(hdr_staged, srgb_staged);
    assert!(srgb_renderer.active_quad_count() > 20);
    assert!(srgb_renderer.active_combat_alpha_quad_count() > 20);
    assert_eq!(srgb_renderer.active_impact_decal_count(), 4);
    assert_eq!(
        srgb_staged,
        srgb_renderer.active_quad_count()
            + srgb_renderer.active_combat_alpha_quad_count()
            + srgb_renderer.active_impact_decal_count()
    );

    let depth_view = make_depth();
    let rgba = capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wb8 combined smoke pass"),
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
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        srgb_renderer.draw(&mut pass);
        Ok(())
    })
    .unwrap();
    let lit_pixels = rgba.chunks_exact(4).filter(|p| p[0] > 20 || p[1] > 20 || p[2] > 20).count();
    assert!(lit_pixels > 100, "expected visible WB-8 surface VFX pixels, found {lit_pixels}");

    // 2. Render decals-only over a bright grey wall clear to confirm alpha-blended dark BulletHole/ScorchRing
    //    and crimson BloodSplat decals visibly darken/tint surfaces (and IceCrack brightens with frost).
    let mut decals_only = VfxState::new();
    decals_only.spawn_impact_decal([80.0, -18.0, 50.0], [-1.0, 0.0, 0.0], 16.0, ImpactDecalKind::BulletHole);
    decals_only.spawn_impact_decal([80.0, 0.0, 50.0], [-1.0, 0.0, 0.0], 18.0, ImpactDecalKind::ScorchRing);
    decals_only.spawn_impact_decal([80.0, 18.0, 50.0], [-1.0, 0.0, 0.0], 18.0, ImpactDecalKind::BloodSplat);
    decals_only.spawn_impact_decal([80.0, 0.0, 68.0], [-1.0, 0.0, 0.0], 16.0, ImpactDecalKind::IceCrack);
    let decal_staged = srgb_renderer
        .update(&queue, &vp, cam_pos, cam_right, cam_up, &decals_only)
        .unwrap();
    assert_eq!(decal_staged, 4);
    assert_eq!(srgb_renderer.active_impact_decal_count(), 4);

    let depth_view2 = make_depth();
    let wall_rgba = capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wb8 decals wall pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view2,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        srgb_renderer.draw(&mut pass);
        Ok(())
    })
    .unwrap();
    // Linear 0.5 in Rgba8UnormSrgb encodes to ~188; BulletHole & ScorchRing must visibly darken pixels below 140.
    let darkened = wall_rgba
        .chunks_exact(4)
        .filter(|p| p[0] < 140 && p[1] < 140 && p[2] < 140)
        .count();
    let reddened = wall_rgba
        .chunks_exact(4)
        .filter(|p| p[0] > p[1].saturating_add(30) && p[0] > p[2].saturating_add(30))
        .count();
    let frosted = wall_rgba
        .chunks_exact(4)
        .filter(|p| p[2] > 205 && p[2] > p[0].saturating_add(5))
        .count();
    assert!(darkened > 40, "BulletHole/ScorchRing decals must visibly darken bright surface, got {darkened}");
    assert!(reddened > 20, "BloodSplat decal must visibly paint crimson onto surface, got {reddened}");
    assert!(frosted > 15, "IceCrack decal must visibly frost bright surface, got {frosted}");
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}
