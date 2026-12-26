//! Wave 18C E2E tests: Dual-octave (`1/4` + `1/8` mip) wide Gaussian bloom parity,
//! WGSL validation via `wgpu`/Naga, tiny/odd viewport safety (`width < 8 || height < 8`),
//! energy conservation & snow non-blowout check, `DOF_BlurBloomKernelSize = 200` wide-kernel
//! spread, and bit-identical `1/4`-only / iGPU fallback identity.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::sync::{Arc, Mutex};

use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::lighting::PostProcessSettings;
use ow_host::postprocess::{
    BL2_BLOOM_SCREEN_BLEND_THRESHOLD, BLOOM_WIDE_BLUR_STEP_SCALE, DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT,
    MAX_BLOOM_WIDE_OCTAVE_WEIGHT, PostProcessConfig, PostProcessPass, ResolveParams,
    SCENE_HDR_FORMAT, bloom_mip_sizes, bloom_wide_step_scale_for_kernel,
    dual_octave_bloom_weights, pack_bloom_params, postprocess_wgsl_sources,
};

static GPU_LOCK: Mutex<()> = Mutex::new(());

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
        label: Some("wave18c dual bloom readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave18c dual bloom readback enc"),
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

fn draw_synthetic_hdr_scene(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    scene_color: &wgpu::TextureView,
    scene_depth: &wgpu::TextureView,
    fs_body: &str,
) {
    let wgsl = format!(
        r#"
struct VsOut {{
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {{
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {{
    {fs_body}
}}
"#
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave18c synthetic hdr shader"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave18c synthetic hdr pipeline"),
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
        label: Some("wave18c synthetic hdr pass"),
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
// 1. WGSL Validation via wgpu/Naga + Alignment & Pure Math Invariants
// =================================================================================================

#[test]
fn all_postprocess_wgsl_shaders_validate_cleanly_in_naga() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // ResolveParams stays strictly 352 bytes (16-byte aligned, 22 x vec4<f32>).
    assert_eq!(std::mem::size_of::<ResolveParams>(), 352);
    assert_eq!(std::mem::size_of::<ResolveParams>() % 16, 0);
    assert_eq!(BL2_BLOOM_SCREEN_BLEND_THRESHOLD, 10.0);

    let sources = postprocess_wgsl_sources();
    assert_eq!(sources.len(), 4);
    for (name, src) in &sources {
        assert!(!src.trim().is_empty(), "{name} WGSL source must not be empty");
    }

    let Some((device, _queue)) = request_headless_device() else {
        return;
    };
    for (name, src) in &sources {
        let internal_scope = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(name),
            source: wgpu::ShaderSource::Wgsl(src.as_str().into()),
        });
        let validation_err = block_on(validation_scope.pop());
        let internal_err = block_on(internal_scope.pop());
        assert!(
            validation_err.is_none(),
            "Naga/wgpu WGSL validation failed for {name}: {validation_err:?}"
        );
        assert!(
            internal_err.is_none(),
            "Naga/wgpu internal error for {name}: {internal_err:?}"
        );
    }
}

#[test]
fn dual_octave_weights_conserve_energy_and_kernel_step_scales_for_200() {
    // Energy conservation: quarter + wide == 1.0 for every valid weight.
    for w in [0.0, 0.1, 0.45, 0.75, 1.0, 1.5, 2.0, 10.0] {
        let (q, wide) = dual_octave_bloom_weights(w);
        assert!(q.is_finite() && wide.is_finite());
        assert!(q >= 0.0 && wide >= 0.0);
        assert!(
            ((q + wide) - 1.0).abs() < 1e-6,
            "weights must sum to 1.0 for w={w}: q={q}, wide={wide}"
        );
    }
    // Disabled / zero / negative / non-finite -> exact (1.0, 0.0) 1/4-only identity.
    for w in [0.0, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(dual_octave_bloom_weights(w), (1.0, 0.0));
    }
    // Default weight produces non-trivial wide share while keeping quarter dominant.
    let (q_def, w_def) = dual_octave_bloom_weights(DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT);
    assert!(q_def > 0.65 && w_def > 0.25 && w_def < 0.35);

    // Max weight clamp: values above MAX_BLOOM_WIDE_OCTAVE_WEIGHT clamp identically to max.
    assert_eq!(
        dual_octave_bloom_weights(MAX_BLOOM_WIDE_OCTAVE_WEIGHT),
        dual_octave_bloom_weights(MAX_BLOOM_WIDE_OCTAVE_WEIGHT * 5.0)
    );

    // Kernel step scaling: default 16.0 -> BLOOM_WIDE_BLUR_STEP_SCALE, cooked 200.0 -> wider.
    assert_eq!(bloom_wide_step_scale_for_kernel(16.0), BLOOM_WIDE_BLUR_STEP_SCALE);
    assert_eq!(bloom_wide_step_scale_for_kernel(0.0), BLOOM_WIDE_BLUR_STEP_SCALE);
    assert_eq!(bloom_wide_step_scale_for_kernel(f32::NAN), BLOOM_WIDE_BLUR_STEP_SCALE);
    let step_200 = bloom_wide_step_scale_for_kernel(200.0);
    assert!(
        step_200 > BLOOM_WIDE_BLUR_STEP_SCALE + 0.45 && step_200 <= 2.5,
        "cooked DOF_BlurBloomKernelSize=200 must widen 1/8 blur step: {step_200}"
    );
}

// =================================================================================================
// 2. Odd & Tiny Viewport Safety (width < 8 || height < 8)
// =================================================================================================

#[test]
fn odd_and_tiny_viewports_stay_ge_1x1_and_render_with_zero_errors() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cases = [
        (0u32, 0u32),
        (1, 1),
        (1, 7),
        (2, 3),
        (3, 5),
        (4, 4),
        (7, 4),
        (7, 7),
        (8, 8),
        (9, 15),
        (17, 13),
        (1280, 720),
        (1920, 1080),
    ];
    for &(w, h) in &cases {
        let ((qw, qh), (ew, eh)) = bloom_mip_sizes(w, h);
        assert!(qw >= 1 && qh >= 1 && ew >= 1 && eh >= 1, "({w}x{h}) -> ({qw}x{qh}, {ew}x{eh})");
        // pack_bloom_params must never divide by zero or emit non-finite floats.
        let packed = pack_bloom_params((w, h), 1.0, 0.45, [1.0 / ew as f32, 0.0], 1.0, 12.0);
        for word_idx in 0..(packed.len() / 4) {
            let v = f32::from_le_bytes(packed[word_idx * 4..word_idx * 4 + 4].try_into().unwrap());
            assert!(v.is_finite(), "non-finite bloom param word {word_idx} for ({w}x{h})");
        }
    }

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
    let mut settings = PostProcessSettings::default();
    settings.dof_blur_kernel_size = 200.0;
    *pass.config_mut() = PostProcessConfig::hdr(settings);
    pass.set_render_scale(1.0);
    let vp = Mat4::IDENTITY;

    for &(w, h) in &[(1u32, 1u32), (2, 3), (5, 7), (7, 4), (9, 11), (17, 13)] {
        pass.resize(&device, w, h);
        assert_eq!(pass.bloom_octave_sizes(), Some(bloom_mip_sizes(w, h)));
        let (scene_color, scene_depth) = pass.begin_scene(&device, w, h);
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wave18c tiny viewport out"),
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
            label: Some("wave18c tiny viewport enc"),
        });
        draw_synthetic_hdr_scene(
            &device,
            &mut enc,
            &scene_color,
            &scene_depth,
            "return vec4<f32>(3.0, 2.0, 1.0, 1.0);",
        );
        pass.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
        assert_eq!(pass.last_bloom_pass_count(), 7);
        queue.submit([enc.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    }

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "unexpected wgpu errors on tiny/odd viewports: {errs:?}");
}

// =================================================================================================
// 3. Energy Conservation (Snow Non-Blowout) + Wide Soft Halo + Cooked Kernel=200 Spread
// =================================================================================================

#[test]
fn headless_gpu_dual_octave_conserves_snow_energy_and_widens_emitter_halos() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    settings.bloom_threshold = 0.85;
    settings.bloom_tint = [1.0, 1.0, 1.0];
    settings.dof_blur_kernel_size = 200.0;
    *pass.config_mut() = PostProcessConfig::hdr(settings);
    pass.config_mut().ink_strength = 0.0;
    pass.set_ssao_enabled(false);
    pass.set_vignette_enabled(false);

    let out_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave18c snow and halo out"),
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

    let render_scene = |p: &mut PostProcessPass, fs_body: &str| -> Vec<u8> {
        let (scene_color, scene_depth) = p.begin_scene(&device, w, h);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave18c render enc"),
        });
        draw_synthetic_hdr_scene(&device, &mut enc, &scene_color, &scene_depth, fs_body);
        p.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
        queue.submit([enc.finish()]);
        readback_rgba8(&device, &queue, &out_tex, w, h)
    };

    // (a) Uniform bright snow field (Glacial_Light / Ice_P sunlit snow HDR ~ 1.85):
    // Dual-octave energy conservation must NOT blow out snow highlights compared to 1/4-only.
    let snow_fs = "return vec4<f32>(1.80, 1.85, 1.95, 1.0);";
    pass.set_wide_bloom_enabled(false);
    let snow_single = render_scene(&mut pass, snow_fs);
    assert_eq!(pass.last_bloom_pass_count(), 3);

    pass.set_wide_bloom_enabled(true);
    pass.set_wide_bloom_weight(DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT);
    let snow_dual_default = render_scene(&mut pass, snow_fs);
    assert_eq!(pass.last_bloom_pass_count(), 7);

    pass.set_wide_bloom_weight(1.5);
    let snow_dual_heavy = render_scene(&mut pass, snow_fs);
    assert_eq!(pass.last_bloom_pass_count(), 7);

    let center_mean_rgb = |img: &[u8]| -> f64 {
        let mut sum = 0u64;
        let mut n = 0u64;
        for y in 64..192u32 {
            for x in 64..192u32 {
                let off = ((y * w + x) * 4) as usize;
                sum += u64::from(img[off]) + u64::from(img[off + 1]) + u64::from(img[off + 2]);
                n += 3;
            }
        }
        sum as f64 / n as f64
    };
    let m_single = center_mean_rgb(&snow_single);
    let m_dual_def = center_mean_rgb(&snow_dual_default);
    let m_dual_heavy = center_mean_rgb(&snow_dual_heavy);
    assert!(
        (m_dual_def - m_single).abs() <= 2.0,
        "dual-octave (default weight) must conserve uniform snow energy without blowout: \
         single={m_single}, dual_default={m_dual_def}"
    );
    assert!(
        (m_dual_heavy - m_single).abs() <= 2.0,
        "dual-octave (heavy weight=1.5) must still conserve uniform snow energy without blowout: \
         single={m_single}, dual_heavy={m_dual_heavy}"
    );

    // (b) Localized bright emitter (Sanctuary neon / Moxxi's light / muzzle flash) on dark backdrop:
    // Dual-octave at DOF_BlurBloomKernelSize=200 must spread significantly more outer halo energy
    // than 1/4-only AND more far-ring energy than default kernel=16.
    let emitter_fs = r#"
        let d = in.uv - vec2<f32>(0.5, 0.5);
        if (dot(d, d) <= 0.0012) {
            return vec4<f32>(10.0, 5.5, 2.0, 1.0);
        }
        return vec4<f32>(0.01, 0.01, 0.015, 1.0);
    "#;
    pass.set_wide_bloom_weight(DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT);
    pass.set_wide_bloom_enabled(false);
    let halo_single = render_scene(&mut pass, emitter_fs);

    pass.set_wide_bloom_enabled(true);
    pass.config_mut().settings.dof_blur_kernel_size = 16.0;
    let halo_dual_16 = render_scene(&mut pass, emitter_fs);

    pass.config_mut().settings.dof_blur_kernel_size = 200.0;
    let halo_dual_200 = render_scene(&mut pass, emitter_fs);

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

    let single_outer = ring_energy(&halo_single, 30, 62);
    let dual_16_outer = ring_energy(&halo_dual_16, 30, 62);
    let dual_200_outer = ring_energy(&halo_dual_200, 30, 62);
    assert!(
        dual_16_outer > single_outer + 3_000,
        "dual-octave (kernel=16) must extend soft halo farther than 1/4-only: \
         dual_16={dual_16_outer}, single={single_outer}"
    );
    assert!(
        dual_200_outer > dual_16_outer,
        "cooked DOF_BlurBloomKernelSize=200 must spread wider outer halo than default kernel=16: \
         dual_200={dual_200_outer}, dual_16={dual_16_outer}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
}

// =================================================================================================
// 4. Bit-Identical 1/4-Only Path & iGPU Fallback Identity
// =================================================================================================

#[test]
fn headless_gpu_quarter_only_and_igpu_fallback_are_bit_identical() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue)) = request_headless_device() else {
        return;
    };
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let errs_cb = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |err| {
        errs_cb.lock().unwrap().push(err.to_string());
    }));

    let (w, h) = (128u32, 128u32);
    let mut pass = PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb)
        .expect("create PostProcessPass");
    let mut settings = PostProcessSettings::default();
    settings.enable_bloom = true;
    settings.bloom_scale = 1.1;
    settings.bloom_threshold = 0.9;
    settings.dof_blur_kernel_size = 200.0;
    *pass.config_mut() = PostProcessConfig::hdr(settings);
    pass.set_ssao_enabled(false);

    let out_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave18c fallback out"),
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
    let emitter_fs = r#"
        let d = in.uv - vec2<f32>(0.5, 0.5);
        if (dot(d, d) <= 0.002) {
            return vec4<f32>(9.0, 4.0, 1.5, 1.0);
        }
        return vec4<f32>(0.02, 0.03, 0.04, 1.0);
    "#;

    let render_once = |p: &mut PostProcessPass| -> Vec<u8> {
        let (scene_color, scene_depth) = p.begin_scene(&device, w, h);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave18c fallback enc"),
        });
        draw_synthetic_hdr_scene(&device, &mut enc, &scene_color, &scene_depth, emitter_fs);
        p.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &vp, 10.0);
        queue.submit([enc.finish()]);
        readback_rgba8(&device, &queue, &out_tex, w, h)
    };

    // 1. All ways of disabling the 1/8 wide octave must be bit-identical to each other (3 passes).
    pass.set_wide_bloom_enabled(false);
    let q_via_disable = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 3);

    pass.set_wide_bloom_enabled(true);
    pass.set_fast_bloom(true);
    let q_via_fast = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 3);
    assert_eq!(
        q_via_disable, q_via_fast,
        "set_wide_bloom_enabled(false) and set_fast_bloom(true) must be bit-identical"
    );

    pass.set_fast_bloom(false);
    pass.set_wide_bloom_weight(0.0);
    let q_via_zero_weight = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 3);
    assert_eq!(
        q_via_disable, q_via_zero_weight,
        "wide_bloom_weight=0.0 must be bit-identical to wide_bloom_enabled=false"
    );

    // 2. iGPU profile gates wide bloom and bloom OFF (0 passes) and matches explicit manual flags
    //    bit-for-bit at the same render scale.
    pass.set_wide_bloom_weight(DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT);
    pass.set_integrated_gpu_profile(true);
    assert!(!pass.wide_bloom_enabled());
    assert!(!pass.bloom_enabled());
    let igpu_scale = pass.render_scale();
    let igpu_img = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 0);

    pass.set_integrated_gpu_profile(false);
    pass.set_render_scale(igpu_scale);
    pass.set_ssao_enabled(false);
    pass.set_bloom_enabled(false);
    pass.set_wide_bloom_enabled(false);
    pass.set_world_dof_enabled(false);
    pass.set_light_shafts_enabled(false);
    pass.set_fast_ink_4tap(true);
    let manual_igpu_img = render_once(&mut pass);
    assert_eq!(pass.last_bloom_pass_count(), 0);
    assert_eq!(
        igpu_img, manual_igpu_img,
        "iGPU profile output must be bit-identical to explicit disabled bloom/wide-bloom/SSAO/DOF/light-shafts + 4-tap ink"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
}
