//! Wave 11 #4 E2E tests: Dual-octave (`1/4` + `1/8` res) wide Gaussian BL2 bloom and
//! `BL2_BLOOM_SCREEN_BLEND_THRESHOLD = 10.0` (`docs/verification/RENDERDOC_GLACIAL_GROUND_TRUTH.md`
//! §4.1) parity.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::sync::{Arc, Mutex};

use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::lighting::{DEFAULT_BLOOM_SCREEN_BLEND_THRESHOLD, PostProcessSettings};
use ow_host::postprocess::{
    BL2_BLOOM_SCREEN_BLEND_THRESHOLD, DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT,
    MAX_BLOOM_WIDE_OCTAVE_WEIGHT, MIN_BLOOM_SCREEN_BLEND_THRESHOLD, PostProcessConfig,
    PostProcessPass, ResolveParams, SCENE_HDR_FORMAT, pack_resolve_params,
};

fn read_word(bytes: &[u8], idx: usize) -> f32 {
    f32::from_le_bytes(
        bytes[idx * 4..idx * 4 + 4]
            .try_into()
            .expect("4-byte float word"),
    )
}

fn request_headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()
    .or_else(|| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })?;
    block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

fn readback_rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
) -> Vec<u8> {
    let unpadded = w * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave11 dual bloom readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave11 dual bloom readback enc"),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().expect("map recv").expect("map ok");
    let mapped = slice.get_mapped_range().expect("mapped range");
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h as usize {
        let start = row * padded as usize;
        out.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    buf.unmap();
    out
}

/// Renders a dark background with a centered bright HDR point emitter (linear RGB `(10.0, 6.0, 2.0)`)
/// into `scene_color` using a tiny synthetic WGSL shader so bloom gather + dual-octave blur can be
/// measured end-to-end on the GPU.
fn draw_hdr_point_emitter(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    scene_color: &wgpu::TextureView,
    scene_depth: &wgpu::TextureView,
) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave11 hdr point emitter shader"),
        source: wgpu::ShaderSource::Wgsl(
            r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let d = in.uv - vec2<f32>(0.5, 0.5);
    // Compact 4% radius bright HDR point emitter centered on dark backdrop.
    if (dot(d, d) <= 0.0012) {
        return vec4<f32>(10.0, 6.0, 2.0, 1.0);
    }
    return vec4<f32>(0.01, 0.01, 0.015, 1.0);
}
"#
            .into(),
        ),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave11 hdr point emitter pipeline"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: ow_host::render::DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: SCENE_HDR_FORMAT,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("wave11 hdr point emitter pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: scene_color,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: scene_depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0.05),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        ..Default::default()
    });
    pass.set_pipeline(&pipeline);
    pass.draw(0..3, 0..1);
}

// =================================================================================================
// 1. Uniform Size, Default Screen-Blend Threshold (10.0), and Override Invariants
// =================================================================================================

#[test]
fn resolve_params_is_strictly_352_bytes_and_default_screen_blend_threshold_is_10() {
    // (a) ResolveParams stays strictly 352 bytes (22 x vec4<f32>).
    assert_eq!(std::mem::size_of::<ResolveParams>(), 352);

    // (b) Default BL2_BLOOM_SCREEN_BLEND_THRESHOLD == 10.0 (`RENDERDOC_GLACIAL_GROUND_TRUTH.md` §4.1).
    assert_eq!(BL2_BLOOM_SCREEN_BLEND_THRESHOLD, 10.0);
    assert_eq!(DEFAULT_BLOOM_SCREEN_BLEND_THRESHOLD, 10.0);
    let default_settings = PostProcessSettings::default();
    assert_eq!(default_settings.bloom_screen_blend_threshold, 10.0);

    let cfg = PostProcessConfig::hdr(default_settings.clone());
    assert_eq!(cfg.effective_bloom_screen_blend_threshold(), 10.0);
    assert!(cfg.wide_bloom_enabled);
    assert_eq!(cfg.effective_wide_bloom_weight(), DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT);

    let bytes = pack_resolve_params((1280, 720), 10.0, &cfg, false);
    assert_eq!(bytes.len(), 352);
    for idx in 0..(bytes.len() / 4) {
        assert!(
            read_word(&bytes, idx).is_finite(),
            "ResolveParams word {idx} must be finite"
        );
    }
    // Row 16 w (word 67) = bloom_screen_blend_threshold.
    assert!((read_word(&bytes, 67) - 10.0).abs() < 1e-5);

    // Cooked volume overrides (e.g. Glacial_Light.PostProcessVolume_0 = 2.0) override default 10.0.
    let mut cooked_settings = PostProcessSettings::default();
    cooked_settings.bloom_screen_blend_threshold = 2.0;
    let cooked_cfg = PostProcessConfig::hdr(cooked_settings);
    assert!((cooked_cfg.effective_bloom_screen_blend_threshold() - 2.0).abs() < 1e-5);
    let cooked_bytes = pack_resolve_params((1280, 720), 10.0, &cooked_cfg, false);
    assert!((read_word(&cooked_bytes, 67) - 2.0).abs() < 1e-5);

    // Explicit config override works cleanly when settings are default.
    let mut explicit_cfg = PostProcessConfig::hdr(PostProcessSettings::default());
    explicit_cfg.bloom_screen_blend_threshold = 4.5;
    assert!((explicit_cfg.effective_bloom_screen_blend_threshold() - 4.5).abs() < 1e-5);

    // Non-finite and out-of-range wide bloom weights clamp safely.
    let mut clamped_cfg = PostProcessConfig::default();
    clamped_cfg.wide_bloom_weight = f32::NAN;
    assert_eq!(clamped_cfg.effective_wide_bloom_weight(), DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT);
    clamped_cfg.wide_bloom_weight = -5.0;
    assert_eq!(clamped_cfg.effective_wide_bloom_weight(), 0.0);
    clamped_cfg.wide_bloom_weight = 99.0;
    assert_eq!(clamped_cfg.effective_wide_bloom_weight(), MAX_BLOOM_WIDE_OCTAVE_WEIGHT);
    clamped_cfg.wide_bloom_enabled = false;
    assert_eq!(clamped_cfg.effective_wide_bloom_weight(), 0.0);

    // Negative screen-blend threshold clamps strictly >= MIN_BLOOM_SCREEN_BLEND_THRESHOLD.
    let mut bad = PostProcessSettings::default();
    bad.bloom_screen_blend_threshold = -2.0;
    assert!(bad.sanitized().bloom_screen_blend_threshold >= MIN_BLOOM_SCREEN_BLEND_THRESHOLD);
}

// =================================================================================================
// 2. Headless GPU E2E: Dual-Octave Wide Bloom Halo Spread & Fast/iGPU Gating
// =================================================================================================

#[test]
fn headless_gpu_dual_octave_bloom_spreads_halo_farther_than_single_octave() {
    let Some((device, queue)) = request_headless_device() else {
        return;
    };
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let errs_cb = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |err| {
        errs_cb.lock().unwrap().push(err.to_string());
    }));

    let (w, h) = (256u32, 256u32);
    let mut pass = PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb)
        .expect("create PostProcessPass");
    let mut settings = PostProcessSettings::default();
    settings.enable_bloom = true;
    settings.bloom_scale = 1.2;
    settings.bloom_threshold = 1.0;
    settings.bloom_tint = [1.0, 1.0, 1.0];
    *pass.config_mut() = PostProcessConfig::hdr(settings);
    pass.config_mut().ink_strength = 0.0;
    pass.set_ssao_enabled(false);
    pass.set_vignette_enabled(false);

    let out_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave11 dual bloom out"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let out_view = out_tex.create_view(&Default::default());
    let vp = Mat4::IDENTITY;

    let render_once = |p: &mut PostProcessPass| -> Vec<u8> {
        let (scene_color, scene_depth) = p.begin_scene(&device, w, h);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave11 dual bloom enc"),
        });
        draw_hdr_point_emitter(&device, &mut enc, &scene_color, &scene_depth);
        p.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
        queue.submit([enc.finish()]);
        readback_rgba8(&device, &queue, &out_tex, w, h)
    };

    // 1. Dual-octave (1/4 + 1/8) mode (default desktop).
    assert!(pass.wide_bloom_enabled());
    assert!(!pass.fast_bloom());
    let dual_img = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 7);
    assert_eq!(pass.bloom_octave_sizes(), Some(((64, 64), (32, 32))));

    // 2. Single-octave (1/4 only) mode via set_wide_bloom_enabled(false) / fast_bloom.
    pass.set_wide_bloom_enabled(false);
    assert!(!pass.wide_bloom_enabled());
    assert!(pass.fast_bloom());
    let single_img = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 3);

    // 3. Measure soft halo energy at outer ring radii (28..56 px from center (128, 128)),
    // where the 1/4-res 7-tap blur has decayed sharply while the 1/8-res wide octave extends glow.
    let ring_energy = |img: &[u8], r_min: i32, r_max: i32| -> u64 {
        let cx = (w / 2) as i32;
        let cy = (h / 2) as i32;
        let mut sum = 0u64;
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let dx = x - cx;
                let dy = y - cy;
                let d2 = dx * dx + dy * dy;
                if d2 >= r_min * r_min && d2 <= r_max * r_max {
                    let off = ((y as u32 * w + x as u32) * 4) as usize;
                    sum += u64::from(img[off]) + u64::from(img[off + 1]) + u64::from(img[off + 2]);
                }
            }
        }
        sum
    };

    let dual_outer = ring_energy(&dual_img, 28, 56);
    let single_outer = ring_energy(&single_img, 28, 56);
    assert!(
        dual_outer > single_outer + 5_000,
        "dual-octave wide bloom must spread significantly more soft halo energy into outer ring \
         (r=28..56 px) than single-octave mode: dual={dual_outer}, single={single_outer}"
    );

    // Verify no pixels collapsed to 0 due to NaN/Inf artifacts and center remains bright.
    let center_off = (((h / 2) * w + (w / 2)) * 4) as usize;
    assert!(
        dual_img[center_off] > 180 && dual_img[center_off + 1] > 150,
        "dual-octave center pixel must remain bright and finite: {:?}",
        &dual_img[center_off..center_off + 4]
    );

    // 4. Verify iGPU profile gates wide bloom off and discrete GPU profile re-enables it.
    pass.set_integrated_gpu_profile(true);
    assert!(!pass.wide_bloom_enabled());
    assert!(!pass.bloom_enabled());
    let _ = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 0);

    pass.set_integrated_gpu_profile(false);
    assert!(pass.wide_bloom_enabled());
    assert!(pass.bloom_enabled());
    pass.set_fast_bloom(true);
    assert!(!pass.wide_bloom_enabled());
    let _ = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 3);
    pass.set_fast_bloom(false);
    assert!(pass.wide_bloom_enabled());
    let _ = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 7);

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
}

// =================================================================================================
// 3. Headless GPU E2E: resize() Across Small & Non-Power-of-Two Sizes
// =================================================================================================

#[test]
fn headless_gpu_resize_small_and_non_power_of_two_surfaces_zero_errors() {
    let Some((device, queue)) = request_headless_device() else {
        return;
    };
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let errs_cb = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |err| {
        errs_cb.lock().unwrap().push(err.to_string());
    }));

    let mut pass = PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb)
        .expect("create PostProcessPass");
    *pass.config_mut() = PostProcessConfig::hdr(PostProcessSettings::default());
    pass.set_render_scale(1.0);
    let vp = Mat4::IDENTITY;

    for &(w, h) in &[(1u32, 1u32), (3, 5), (17, 13), (1280, 720), (1920, 1080)] {
        pass.resize(&device, w, h);
        assert_eq!(pass.scene_size(), Some((w, h)));
        let Some(((bw, bh), (ww, wh))) = pass.bloom_octave_sizes() else {
            panic!("bloom_octave_sizes must be Some after resize({w}, {h})");
        };
        assert_eq!((bw, bh), ((w / 4).max(1), (h / 4).max(1)));
        assert_eq!((ww, wh), ((bw / 2).max(1), (bh / 2).max(1)));
        assert!(bw >= 1 && bh >= 1 && ww >= 1 && wh >= 1);

        let (scene_color, scene_depth) = pass.begin_scene(&device, w, h);
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wave11 resize out"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave11 resize enc"),
        });
        draw_hdr_point_emitter(&device, &mut enc, &scene_color, &scene_depth);
        pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
        assert_eq!(pass.last_bloom_pass_count(), 7);
        queue.submit([enc.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    }

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "unexpected wgpu errors during resize: {errs:?}");
}
