//! Wave 31: `postprocess.rs` Tonemapper / `FLUTBlender` / `ColorGradingLUT` / SSAO Parity E2E Tests.
//! AI-assisted (Antigravity / swarm worker w31-pp-lut-fix).
//!
//! Strict Clean-Room Policy (`AGENTS.md` Rules 1-11):
//! - Uses 100% invented synthetic textures, HDR colours, and geometry only.
//! - Zero Gearbox payloads, zero hardcoded map hacks, zero production panics.
//! - Serializes every headless `wgpu` instance/device creation via a process-wide `GPU_LOCK`
//!   so Windows WARP / D3D12 software adapters never contend concurrently.
//! - Host SSAO calibration constants and host-side GPU pixel assertions are **UNVERIFIED** against
//!   a live running `Borderlands2.exe` session unless noted otherwise.

use std::sync::{Arc, Mutex};

use ow_core::num::pow_f32;
use ow_host::frame::Mat4;
use ow_host::lighting::PostProcessSettings;
use ow_host::postprocess::{
    BL2_TONEMAPPER_DEFAULT_SCALE, BL2_TONEMAPPER_RANGE, BL2_VIGNETTE_BRIGHTNESS,
    BL2_VIGNETTE_COLOR, DEFAULT_SSAO_STRENGTH, LUT_HEIGHT, LUT_WIDTH, PostProcessConfig,
    PostProcessPass, TONEMAP_SHOULDER_A, TONEMAP_SHOULDER_B, TONEMAP_SPLICE_Z,
    compute_bl2_tonemapper_constants, eval_bl2_hdr_vignette_rgb, eval_flut_blender_grade_gamma,
    eval_tonemap_and_grade_rgb, eval_tonemap_customizable_channel_params,
    eval_vignette_gray_analytic, identity_lut_256x16_rgba, pack_resolve_params, pack_ssao_params,
};

/// Process-wide serializer for headless `wgpu` device creation & rendering (Windows WARP safety).
static GPU_LOCK: Mutex<()> = Mutex::new(());

fn read_f32_word(bytes: &[u8], word_idx: usize) -> f32 {
    let off = word_idx * 4;
    f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

fn block_on_simple<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    struct NoopWaker;
    impl Wake for NoopWaker {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWaker));
    let mut cx = Context::from_waker(&waker);
    let mut pinned = Box::pin(fut);
    loop {
        if let Poll::Ready(out) = pinned.as_mut().poll(&mut cx) {
            return out;
        }
        std::thread::yield_now();
    }
}

fn init_headless_gpu() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on_simple(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()
    .or_else(|| {
        block_on_simple(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })?;
    let (device, queue) =
        block_on_simple(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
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
        label: Some("w31 pp readback"),
        size: u64::from(padded * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w31 pp copy"),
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
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    assert!(rx.recv().is_ok_and(|r| r.is_ok()), "readback map failed");
    let data = slice.get_mapped_range();
    assert!(data.is_ok(), "mapped range failed");
    let Ok(data) = data else {
        return Vec::new();
    };
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        let src_off = y * padded as usize;
        let dst_off = y * unpadded as usize;
        out[dst_off..dst_off + unpadded as usize]
            .copy_from_slice(&data[src_off..src_off + unpadded as usize]);
    }
    drop(data);
    buf.unmap();
    out
}

fn px(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let off = ((y * w + x) * 4) as usize;
    [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
}

fn render_solid_hdr(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    config: PostProcessConfig,
    lut_rgba: Option<&[u8]>,
    hdr_rgb: [f64; 3],
    depth_clear: f32,
) -> Vec<u8> {
    let (w, h) = (32u32, 32u32);
    let mut pass = PostProcessPass::new(device, queue, format).expect("PostProcessPass::new");
    *pass.config_mut() = config;
    if let Some(lut) = lut_rgba {
        pass.set_lut_rgba(device, queue, lut)
            .expect("set_lut_rgba");
    }

    let out_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w31 solid out"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let out_view = out_tex.create_view(&Default::default());
    let (hdr_color, hdr_depth) = pass.begin_scene(device, w, h);
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w31 solid enc"),
    });
    {
        let _clear = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w31 seed hdr"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr_color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: hdr_rgb[0],
                        g: hdr_rgb[1],
                        b: hdr_rgb[2],
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &hdr_depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(depth_clear),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
    }
    pass.encode_resolve(device, queue, &mut enc, &out_view, (w, h), &Mat4::IDENTITY, 10.0);
    queue.submit([enc.finish()]);
    readback_rgba8(device, queue, &out_tex, w, h)
}

#[test]
fn effective_tonemapper_scale_defaults_to_cooked_1_1_when_unset_or_nonfinite() {
    for raw in [0.0f32, -1.0, 1e-6, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut s = PostProcessSettings::default();
        s.tonemapper_scale = raw;
        let cfg = PostProcessConfig::hdr(s);
        assert!(
            (cfg.effective_tonemapper_scale() - BL2_TONEMAPPER_DEFAULT_SCALE).abs() < 1e-6,
            "unset/non-finite tonemapper_scale {raw:?} must fall back to cooked Startup.upk 1.1, got {}",
            cfg.effective_tonemapper_scale()
        );
        let packed = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        // Row 18 (`tonemap_abz_s`, words 72..75) must carry exact (A, B, Z, 1.1).
        let a = read_f32_word(&packed, 72);
        let b = read_f32_word(&packed, 73);
        let z = read_f32_word(&packed, 74);
        let sc = read_f32_word(&packed, 75);
        assert!((a - TONEMAP_SHOULDER_A).abs() < 1e-5, "A={a}");
        assert!((b - TONEMAP_SHOULDER_B).abs() < 1e-5, "B={b}");
        assert!((z - TONEMAP_SPLICE_Z).abs() < 1e-5, "Z={z}");
        assert!((sc - BL2_TONEMAPPER_DEFAULT_SCALE).abs() < 1e-6, "S={sc}");
    }

    // Explicit overrides stay intact and clamp cleanly to [1e-4, 4.0].
    for (input, expected) in [(0.9f32, 0.9), (1.0, 1.0), (1.5, 1.5), (2.0, 2.0), (9.5, 4.0)] {
        let mut s = PostProcessSettings::default();
        s.tonemapper_scale = input;
        let cfg = PostProcessConfig::hdr(s);
        assert!(
            (cfg.effective_tonemapper_scale() - expected).abs() < 1e-6,
            "explicit tonemapper_scale {input} -> expected {expected}, got {}",
            cfg.effective_tonemapper_scale()
        );
        let (a, b, z) = compute_bl2_tonemapper_constants(expected, BL2_TONEMAPPER_RANGE);
        let packed = pack_resolve_params((1280, 720), 10.0, &cfg, false);
        assert!((read_f32_word(&packed, 72) - a).abs() < 1e-5);
        assert!((read_f32_word(&packed, 73) - b).abs() < 1e-5);
        assert!((read_f32_word(&packed, 74) - z).abs() < 1e-5);
        assert!((read_f32_word(&packed, 75) - expected).abs() < 1e-6);
    }
}

#[test]
fn flut_blender_highlights_ceiling_and_tonemapper_range_preserved() {
    // 1. Exact BL2 HighLights = [1.05, 1.05, 1.0] imposes a strict red ceiling of 1 / 1.05 (~243/255).
    let mut s = PostProcessSettings::default();
    s.shadows = [0.0, 0.0, 0.0];
    s.high_lights = [1.05, 1.05, 1.0];
    s.mid_tones = [1.0, 0.8, 0.6];
    s.desaturation = 0.0;
    let graded_white = eval_flut_blender_grade_gamma([1.0, 1.0, 1.0], &s);
    let expected_r = 1.0 / 1.05;
    assert!(
        (graded_white[0] - expected_r).abs() < 1e-5,
        "HighLights.r = 1.05 must cap white red at 1/1.05 ({expected_r}), got {}",
        graded_white[0]
    );
    assert!(
        (graded_white[0] * 255.0).round() <= 243.0,
        "8-bit LUT red ceiling must not exceed 243/255: {}",
        graded_white[0] * 255.0
    );
    assert!(
        (graded_white[2] - 1.0).abs() < 1e-5,
        "HighLights.b = 1.0 must reach exact 1.0: {}",
        graded_white[2]
    );

    // 2. HighLights < 1.0 boosts unclamped c1 into pow(..., MidTones) before final clamp.
    let mut boost = PostProcessSettings::default();
    boost.high_lights = [0.5, 0.5, 0.5];
    boost.mid_tones = [2.0, 2.0, 2.0];
    let g_mid = eval_flut_blender_grade_gamma([0.4, 0.4, 0.4], &boost);
    assert!(
        (g_mid[0] - 0.64).abs() < 1e-4,
        "(0.4 / 0.5)^2.0 = 0.64, got {}",
        g_mid[0]
    );
    let g_hi = eval_flut_blender_grade_gamma([0.6, 0.6, 0.6], &boost);
    assert!(
        (g_hi[0] - 1.0).abs() < 1e-5,
        "(0.6 / 0.5)^2.0 = 1.44 -> clamped to 1.0, got {}",
        g_hi[0]
    );

    // 3. Tonemapper_Customizable(S=1.1, R=14.0, T=0.0) reaches 1.0 cleanly at c = R = 14.0
    //    while remaining strictly < 0.97 at c = 4.0.
    let tm_4 = eval_tonemap_customizable_channel_params(4.0, 1.1, 14.0, 0.0);
    let tm_14 = eval_tonemap_customizable_channel_params(14.0, 1.1, 14.0, 0.0);
    assert!(tm_4 > 0.95 && tm_4 < 0.975, "tm(4.0)={tm_4}");
    assert!((tm_14 - 1.0).abs() < 1e-5, "tm(14.0)={tm_14}");
}

#[test]
fn ssao_strength_sanitization_and_zero_crush_invariance_gpu() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = init_headless_gpu() else {
        return;
    };

    // 1. Default SSAO strength stays bounded (<= 0.50, UNVERIFIED; dark-recess taper prevents crush) and sanitizes cleanly.
    assert!(
        DEFAULT_SSAO_STRENGTH > 0.0 && DEFAULT_SSAO_STRENGTH <= 0.50,
        "DEFAULT_SSAO_STRENGTH should stay bounded to avoid deep-shadow crush: {DEFAULT_SSAO_STRENGTH}"
    );
    let mut pass = PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb)
        .expect("PostProcessPass::new");
    assert!((pass.ssao_strength() - DEFAULT_SSAO_STRENGTH).abs() < 1e-6);
    pass.set_ssao_strength(-0.5);
    assert_eq!(pass.ssao_strength(), 0.0);
    pass.set_ssao_strength(3.5);
    assert_eq!(pass.ssao_strength(), 1.0);
    pass.set_ssao_strength(f32::NAN);
    assert!((pass.ssao_strength() - DEFAULT_SSAO_STRENGTH).abs() < 1e-6);
    pass.set_ssao_strength(0.0);
    assert_eq!(pass.ssao_strength(), 0.0);
    pass.set_ssao_strength(0.25);
    pass.set_ssao_enabled(false);
    assert_eq!(pass.ssao_strength(), 0.0);
    pass.set_ssao_enabled(true);
    assert!((pass.ssao_strength() - 0.25).abs() < 1e-6);

    // Packed uniform check: ssao_strength = 0.0 writes 0.0 into flags.z (word 6) and pack_ssao_params.
    let mut cfg_zero = PostProcessConfig::hdr(PostProcessSettings::default());
    cfg_zero.ssao_strength = 0.0;
    let resolve_zero = pack_resolve_params((64, 64), 10.0, &cfg_zero, false);
    assert_eq!(read_f32_word(&resolve_zero, 6), 0.0);
    let ssao_zero = pack_ssao_params((64, 64), (32, 32), 10.0, 0.0);
    assert_eq!(read_f32_word(&ssao_zero, 3), 0.0);

    // 2. Render a synthetic concave depth crevice with deep-shadow radiance (`0.004`) AND
    //    midtone radiance (`0.40`), verifying:
    //    (a) `ssao_strength = 0.0` is bit-identical to `ssao_enabled = false`,
    //    (b) deep shadow (`0.004 < 0.010`) suffers ZERO double-crush under DEFAULT_SSAO_STRENGTH,
    //    (c) midtone (`0.40`) still receives genuine concave crevice grounding!
    const CREVICE_SHADER: &str = r#"
struct Params {
    radiance_and_unused: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Params;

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
struct FsOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};
@fragment
fn fs_main(in: VsOut) -> FsOut {
    // Narrow recessed vertical slot in the center (z = 220 -> reverse-Z d = 10/220, ~2 px half-width
    // at 64x64 so radius_px = 3.5 px opposing SSAO taps reach both flanking walls at z = 185).
    let in_slot = abs(in.uv.x - 0.5) < 0.032;
    let z = select(185.0, 220.0, in_slot);
    var out: FsOut;
    out.color = vec4<f32>(u.radiance_and_unused.rgb, 1.0);
    out.depth = 10.0 / z;
    return out;
}
"#;
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w31 crevice shader"),
        source: wgpu::ShaderSource::Wgsl(CREVICE_SHADER.into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("w31 crevice bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("w31 crevice pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("w31 crevice pipe"),
        layout: Some(&pl),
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
                format: ow_host::postprocess::SCENE_HDR_FORMAT,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w31 crevice uniform"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("w31 crevice bg"),
        layout: &bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: ubuf.as_entire_binding(),
        }],
    });

    let (w, h) = (64u32, 64u32);
    let out_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w31 crevice out"),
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

    let mut run_crevice = |radiance: f32, ssao_enabled: bool, ssao_strength: f32| -> Vec<u8> {
        let mut bytes = [0u8; 16];
        for i in 0..3 {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&radiance.to_le_bytes());
        }
        queue.write_buffer(&ubuf, 0, &bytes);

        let mut pp = PostProcessSettings::default();
        pp.enable_bloom = false;
        pp.shadows = [0.025, 0.025, 0.025];
        pp.tonemapper_scale = 1.5;
        let mut cfg = PostProcessConfig::hdr(pp);
        cfg.ink_strength = 0.0;
        cfg.vignette_enabled = false;
        cfg.ssao_enabled = ssao_enabled;
        cfg.ssao_strength = ssao_strength;
        *pass.config_mut() = cfg;

        let (hdr_color, hdr_depth) = pass.begin_scene(&device, w, h);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("w31 crevice enc"),
        });
        {
            let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w31 crevice draw"),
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
            rpass.set_pipeline(&pipe);
            rpass.set_bind_group(0, &bg, &[]);
            rpass.draw(0..3, 0..1);
        }
        pass.encode_resolve(
            &device,
            &queue,
            &mut enc,
            &out_view,
            (w, h),
            &Mat4::IDENTITY,
            10.0,
        );
        queue.submit([enc.finish()]);
        readback_rgba8(&device, &queue, &out_tex, w, h)
    };

    // (a) ssao_strength == 0.0 must be bit-identical to ssao_enabled == false.
    let img_zero_str = run_crevice(0.40, true, 0.0);
    let img_disabled = run_crevice(0.40, false, DEFAULT_SSAO_STRENGTH);
    assert_eq!(
        img_zero_str, img_disabled,
        "ssao_strength = 0.0 must be bit-identical to ssao_enabled = false"
    );

    // (b) Deep shadow (radiance = 0.004 < 0.010) suffers ZERO extra shadow crush under default SSAO.
    let shadow_off = run_crevice(0.004, false, 0.0);
    let shadow_default = run_crevice(0.004, true, DEFAULT_SSAO_STRENGTH);
    let shd_slot_off = px(&shadow_off, w, 32, 32);
    let shd_slot_def = px(&shadow_default, w, 32, 32);
    assert!(
        shd_slot_off[0].abs_diff(shd_slot_def[0]) <= 1,
        "deep shadow crevice must not be double-crushed by host SSAO: off={shd_slot_off:?}, default={shd_slot_def:?}"
    );

    // (c) Midtone (radiance = 0.40) retains clear concave crevice grounding while flat wings stay clean.
    let mid_default = run_crevice(0.40, true, DEFAULT_SSAO_STRENGTH);
    let slot_off = px(&img_disabled, w, 32, 32);
    let slot_def = px(&mid_default, w, 32, 32);
    let wing_off = px(&img_disabled, w, 10, 32);
    let wing_def = px(&mid_default, w, 10, 32);
    assert!(
        slot_def[0] + 3 < slot_off[0],
        "midtone concave crevice must remain visibly grounded: off={slot_off:?}, default={slot_def:?}"
    );
    assert!(
        wing_off[0].abs_diff(wing_def[0]) <= 2,
        "flat wing must stay free of SSAO self-occlusion: off={wing_off:?}, default={wing_def:?}"
    );

    let errs = errors.lock().unwrap_or_else(|e| e.into_inner());
    assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
}

#[test]
fn color_grading_lut_rgba8_unorm_zero_double_gamma_and_channel_order_gpu() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = init_headless_gpu() else {
        return;
    };

    let identity = identity_lut_256x16_rgba();
    let mut swap_lut = vec![0u8; (LUT_WIDTH * LUT_HEIGHT * 4) as usize];
    for g in 0..16u32 {
        let gb = ((g * 255 + 7) / 15) as u8;
        for b in 0..16u32 {
            let bb = ((b * 255 + 7) / 15) as u8;
            for r in 0..16u32 {
                let rb = ((r * 255 + 7) / 15) as u8;
                let x = b * 16 + r;
                let off = ((g * LUT_WIDTH + x) * 4) as usize;
                // Deterministic channel permutation: (R, G, B) -> (B, R, G).
                swap_lut[off] = bb;
                swap_lut[off + 1] = rb;
                swap_lut[off + 2] = gb;
                swap_lut[off + 3] = 255;
            }
        }
    }

    let mut pp = PostProcessSettings::default();
    pp.enable_bloom = false;
    pp.tonemapper_scale = 0.0; // exercises cooked Startup.upk 1.1 default
    let mut cfg = PostProcessConfig::hdr(pp);
    cfg.ink_strength = 0.0;
    cfg.ssao_enabled = false;
    cfg.vignette_enabled = false;

    let sample_hdr = [0.60, 0.25, 0.08];
    let no_lut_srgb = render_solid_hdr(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        cfg.clone(),
        None,
        sample_hdr,
        0.0,
    );
    let id_lut_srgb = render_solid_hdr(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        cfg.clone(),
        Some(&identity),
        sample_hdr,
        0.0,
    );
    let swap_srgb = render_solid_hdr(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        cfg.clone(),
        Some(&swap_lut),
        sample_hdr,
        0.0,
    );
    let swap_unorm = render_solid_hdr(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        cfg,
        Some(&swap_lut),
        sample_hdr,
        0.0,
    );

    let p_no = px(&no_lut_srgb, 32, 16, 16);
    let p_id = px(&id_lut_srgb, 32, 16, 16);
    let p_sw_srgb = px(&swap_srgb, 32, 16, 16);
    let p_sw_unorm = px(&swap_unorm, 32, 16, 16);

    for ch in 0..3 {
        assert!(
            p_no[ch].abs_diff(p_id[ch]) <= 2,
            "identity 256x16 Rgba8Unorm LUT must match bypass with zero double-gamma on ch {ch}: no_lut={p_no:?}, id_lut={p_id:?}"
        );
        assert!(
            p_sw_srgb[ch].abs_diff(p_sw_unorm[ch]) <= 1,
            "Rgba8UnormSrgb ({p_sw_srgb:?}) and Rgba8Unorm ({p_sw_unorm:?}) must match within 1 LSB (zero double-gamma)"
        );
    }
    // Verify exact (R, G, B) -> (B, R, G) permutation across 16x16x16 slices.
    assert!(
        p_sw_srgb[0].abs_diff(p_no[2]) <= 3
            && p_sw_srgb[1].abs_diff(p_no[0]) <= 3
            && p_sw_srgb[2].abs_diff(p_no[1]) <= 3,
        "channel-swap LUT must map (R,G,B)={p_no:?} -> (B,R,G), got {p_sw_srgb:?}"
    );

    let errs = errors.lock().unwrap_or_else(|e| e.into_inner());
    assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
}

#[test]
fn vignette_tonemap_flut_gpu_matches_cpu_mirror_with_warm_corner_tint() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = init_headless_gpu() else {
        return;
    };

    let mut pp = PostProcessSettings::default();
    pp.enable_bloom = false;
    pp.tonemapper_scale = 1.5;
    pp.shadows = [0.025, 0.025, 0.025];
    pp.mid_tones = [1.1, 1.0, 1.0];
    pp.high_lights = [1.0, 1.0, 1.0];
    let mut cfg = PostProcessConfig::hdr(pp.clone());
    cfg.ink_strength = 0.0;
    cfg.ssao_enabled = false;
    cfg.vignette_enabled = true;

    let img = render_solid_hdr(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        cfg.clone(),
        None,
        [0.45, 0.45, 0.45],
        0.0,
    );

    // Center pixel has Vignette_Gray = 1.0 (unattenuated) and must match CPU mirror closely.
    let center = px(&img, 32, 16, 16);
    let expected_lin = eval_tonemap_and_grade_rgb([0.45, 0.45, 0.45], &cfg);
    let lin_to_srgb_u8 = |v: f32| -> u8 {
        let s = if v <= 0.0031308 {
            v * 12.92
        } else {
            1.055 * pow_f32(v, 1.0 / 2.4) - 0.055
        };
        (s.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    for ch in 0..3 {
        let exp_b = lin_to_srgb_u8(expected_lin[ch]);
        assert!(
            center[ch].abs_diff(exp_b) <= 2,
            "center pixel ch {ch} mismatch: gpu={center:?}, expected_u8={exp_b}"
        );
    }

    // Top-left corner (0, 0) applies pre-tonemap warm amber VignetteColor quadratic darkening.
    let corner = px(&img, 32, 0, 0);
    let vig_tl = eval_vignette_gray_analytic([0.5 / 32.0, 0.5 / 32.0]);
    let hdr_tl = eval_bl2_hdr_vignette_rgb(
        [0.45, 0.45, 0.45],
        [0.5 / 32.0, 0.5 / 32.0],
        vig_tl,
        BL2_VIGNETTE_COLOR,
        BL2_VIGNETTE_BRIGHTNESS,
    );
    assert!(
        hdr_tl[0] > hdr_tl[2],
        "VignetteColor=(1.396,0.567,0.239) must preserve warmer R > B at top-left: {hdr_tl:?}"
    );
    assert!(
        corner[2] + 15 < center[2] && corner[0] > corner[2],
        "top-left corner must show warm amber Vignette_Gray darkening vs center: corner={corner:?}, center={center:?}"
    );

    let errs = errors.lock().unwrap_or_else(|e| e.into_inner());
    assert!(errs.is_empty(), "unexpected wgpu errors: {errs:?}");
}
