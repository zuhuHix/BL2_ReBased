//! Wave 12 #4 E2E tests: Exact UE3 `FLUTBlender` `clamp(c0 - Scene_Shadows, 0.0, 1.0) / Scene_HighLights`
//! upper clamp parity (WGSL + CPU mirror) and `Ice_P` (`Ice_Light.upk`) 200 s Day/Night Matinee
//! activation on map load.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_core::num::pow_f32;
use ow_host::daynight::{
    ICE_INITIAL_CYCLE_FRACTION, PandoraSkyPreset, initial_cycle_fraction_for_map, is_ice_map,
    should_apply_initial_on_load,
};
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::lighting::{PostProcessSettings, SceneLights};
use ow_host::postprocess::{
    BL2_BLOOM_SCREEN_BLEND_THRESHOLD, PostProcessConfig, PostProcessPass, ResolveParams,
    SCENE_HDR_FORMAT, eval_flut_blender_grade_gamma, eval_tonemap_and_grade_rgb,
    srgb_to_linear_exact_f32,
};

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
        label: Some("wave12 pp readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave12 pp readback enc"),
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

fn fill_uniform_hdr_12(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    scene_color: &wgpu::TextureView,
    scene_depth: &wgpu::TextureView,
) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave12 uniform hdr fill"),
        source: wgpu::ShaderSource::Wgsl(
            r#"
@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(pos[idx], 0.5, 1.0);
}

@fragment
fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(12.0, 12.0, 12.0, 1.0);
}
"#
            .into(),
        ),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wave12 uniform hdr layout"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave12 uniform hdr pipe"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState {
                format: SCENE_HDR_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("wave12 uniform hdr pass"),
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
                load: wgpu::LoadOp::Clear(0.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(&pipe);
    pass.draw(0..3, 0..1);
}

#[test]
fn resolve_params_is_352_bytes_and_bloom_screen_blend_threshold_is_10() {
    assert_eq!(
        std::mem::size_of::<ResolveParams>(),
        352,
        "ResolveParams uniform layout must remain strictly 352 bytes"
    );
    assert_eq!(
        BL2_BLOOM_SCREEN_BLEND_THRESHOLD, 10.0,
        "BL2_BLOOM_SCREEN_BLEND_THRESHOLD must remain 10.0"
    );
}

#[test]
fn flut_blender_cpu_clamps_c0_minus_shadows_before_highlights_and_keeps_uninverted_midtones() {
    // 1. Negative Scene_Shadows (e.g. -0.02 on G and -0.05 on B) must saturate `c0 - shadows`
    //    to `[0.0, 1.0]` BEFORE dividing by `highlights`, preventing highlight overshoot.
    let mut s = PostProcessSettings::default();
    s.shadows = [0.01, -0.02, -0.05];
    s.high_lights = [1.0, 1.1, 1.2];
    s.mid_tones = [1.0, 1.0, 1.0];
    s.desaturation = 0.0;
    s.colorize = [1.0, 1.0, 1.0];

    let c0 = [0.99, 0.99, 0.98];
    let out = eval_flut_blender_grade_gamma(c0, &s);
    // R: clamp(0.99 - 0.01, 0, 1) / 1.0 = 0.98
    assert!((out[0] - 0.98).abs() < 1e-6, "R mismatch: {out:?}");
    // G: clamp(0.99 - (-0.02), 0, 1) = 1.0 -> 1.0 / 1.1 (NOT 1.01 / 1.1 = 0.91818)
    let expected_g = 1.0 / 1.1;
    let unclamped_g = (0.99 - (-0.02)) / 1.1;
    assert!(
        (out[1] - expected_g).abs() < 1e-6 && out[1] < unclamped_g - 0.005,
        "G must clamp c0 - shadows to 1.0 before / highlights: expected {expected_g}, got {out:?}"
    );
    // B: clamp(0.98 - (-0.05), 0, 1) = 1.0 -> 1.0 / 1.2 (NOT 1.03 / 1.2 = 0.85833)
    let expected_b = 1.0 / 1.2;
    let unclamped_b = (0.98 - (-0.05)) / 1.2;
    assert!(
        (out[2] - expected_b).abs() < 1e-6 && out[2] < unclamped_b - 0.02,
        "B must clamp c0 - shadows to 1.0 before / highlights: expected {expected_b}, got {out:?}"
    );

    // 2. Dividing by `highlights < 1.0` still leaves `c1` unclamped into `pow(c1, MidTones)`,
    //    while negative `shadows` cannot push `c0 - shadows` above `1.0` prior to division.
    let mut boost = PostProcessSettings::default();
    boost.shadows = [0.0, -0.02, -0.05];
    boost.high_lights = [0.8, 0.8, 0.8];
    boost.mid_tones = [2.0, 2.0, 2.0];
    boost.colorize = [0.5, 0.5, 0.5];
    let boost_out = eval_flut_blender_grade_gamma([0.9, 0.99, 0.98], &boost);
    let exp_r = pow_f32(0.9 / 0.8, 2.0) * 0.5;
    let exp_gb = pow_f32(1.0 / 0.8, 2.0) * 0.5;
    assert!((boost_out[0] - exp_r).abs() < 1e-5, "boost R: {boost_out:?}");
    assert!((boost_out[1] - exp_gb).abs() < 1e-5, "boost G: {boost_out:?}");
    assert!((boost_out[2] - exp_gb).abs() < 1e-5, "boost B: {boost_out:?}");

    // 3. `pow(c1, Scene_MidTones)` stays uninverted (higher MidTones darkens midtones, lower lifts).
    let mut mid = PostProcessSettings::default();
    mid.mid_tones = [1.2, 1.0, 0.8];
    let mid_out = eval_flut_blender_grade_gamma([0.5, 0.5, 0.5], &mid);
    assert!((mid_out[0] - pow_f32(0.5, 1.2)).abs() < 1e-6 && mid_out[0] < 0.5);
    assert!((mid_out[1] - 0.5).abs() < 1e-6);
    assert!((mid_out[2] - pow_f32(0.5, 0.8)).abs() < 1e-6 && mid_out[2] > 0.5);
}

#[test]
fn flut_blender_gpu_resolve_matches_cpu_mirror_with_negative_shadows() {
    let Some((device, queue)) = request_headless_device() else {
        return;
    };
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let err_clone = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e| {
        if let Ok(mut guard) = err_clone.lock() {
            guard.push(format!("{e:?}"));
        }
    }));

    let (w, h) = (32u32, 32u32);
    let mut pp = PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm)
        .expect("create PostProcessPass");

    // Disable bloom, SSAO, vignette darkening, and comic ink so the resolve output
    // isolates `Tonemapper_Customizable` + `FLUTBlender`.
    let mut settings = PostProcessSettings::default();
    settings.enable_bloom = false;
    settings.bloom_scale = 0.0;
    settings.tonemapper_scale = 1.0;
    settings.shadows = [0.01, -0.02, -0.05];
    settings.high_lights = [1.0, 1.15, 1.25];
    settings.mid_tones = [1.2, 1.0, 0.8];
    settings.desaturation = 0.0;
    settings.colorize = [1.0, 1.0, 1.0];

    *pp.config_mut() = PostProcessConfig::hdr(settings);
    pp.config_mut().bloom_enabled = false;
    pp.config_mut().ink_strength = 0.0;
    pp.set_ssao_enabled(false);
    pp.set_vignette_enabled(false);

    // Bright linear HDR input so tonemapper output `c0` sits near 0.99 (~0.991), where
    // negative `Scene_Shadows` (-0.02, -0.05) would overshoot 1.0 without the upper clamp.
    let hdr_input = [12.0f32, 12.0, 12.0];
    let cpu_expected = eval_tonemap_and_grade_rgb(hdr_input, pp.config());

    let out_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave12 pp out"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let (scene_color, scene_depth) = pp.begin_scene(&device, w, h);
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave12 pp enc"),
    });
    fill_uniform_hdr_12(&device, &mut enc, &scene_color, &scene_depth);
    pp.encode_resolve(&device, &queue, &mut enc, &out_view, (w, h), &Mat4::IDENTITY, 10.0);
    queue.submit([enc.finish()]);

    let pixels = readback_rgba8(&device, &queue, &out_tex, w, h);
    let cx = (w / 2) as usize;
    let cy = (h / 2) as usize;
    let off = (cy * w as usize + cx) * 4;
    let gpu_rgb = [
        f32::from(pixels[off]) / 255.0,
        f32::from(pixels[off + 1]) / 255.0,
        f32::from(pixels[off + 2]) / 255.0,
    ];

    for ch in 0..3 {
        let gpu_linear = srgb_to_linear_exact_f32(gpu_rgb[ch]);
        let diff = (gpu_linear - cpu_expected[ch]).abs();
        assert!(
            diff <= 3.0 / 255.0,
            "GPU/CPU FLUTBlender mismatch on ch {ch}: gpu_gamma={gpu_rgb:?} gpu_linear={gpu_linear} cpu_linear={cpu_expected:?} diff={diff}"
        );
    }

    // Confirm G and B channels specifically match the clamped values (`1.0 / 1.15 = 0.8696` and
    // `pow(1.0 / 1.25, 0.8) = 0.8365`) rather than overshooting with negative `Scene_Shadows`.
    let clamped_g = 1.0 / 1.15;
    let clamped_b = pow_f32(1.0 / 1.25, 0.8);
    assert!(
        (gpu_rgb[1] - clamped_g).abs() <= 2.0 / 255.0,
        "GPU G channel must reflect clamped (c0 - shadows) / 1.15: expected ~{clamped_g}, got {:?}",
        gpu_rgb
    );
    assert!(
        (gpu_rgb[2] - clamped_b).abs() <= 2.0 / 255.0,
        "GPU B channel must reflect clamped (c0 - shadows) / 1.25: expected ~{clamped_b}, got {:?}",
        gpu_rgb
    );

    let captured = errors.lock().expect("errors lock");
    assert!(
        captured.is_empty(),
        "unexpected wgpu validation errors: {:?}",
        *captured
    );
}

#[test]
fn daynight_ice_p_initial_on_load_and_token_safety() {
    for matching in ["Ice_P", "ice_p", "ICE_P.UPK", "Ice", "  ice_p.upk  "] {
        assert!(is_ice_map(matching), "expected is_ice_map({matching:?}) == true");
        assert!(
            should_apply_initial_on_load(matching),
            "expected should_apply_initial_on_load({matching:?}) == true"
        );
        assert_eq!(
            initial_cycle_fraction_for_map(matching),
            ICE_INITIAL_CYCLE_FRACTION
        );
        assert_eq!(
            PandoraSkyPreset::for_map(matching),
            PandoraSkyPreset::ArcticGlacial
        );
    }

    // Existing initial-on-load First-Hour maps stay enabled.
    for existing in [
        "Glacial_P",
        "SouthernShelf_P",
        "Sanctuary_P",
        "Menumap",
        "menumap.upk",
    ] {
        assert!(
            should_apply_initial_on_load(existing),
            "expected should_apply_initial_on_load({existing:?}) == true"
        );
        assert!(
            !is_ice_map(existing),
            "expected is_ice_map({existing:?}) == false"
        );
    }

    // Token safety: unrelated maps and prefix/suffix ice variants must not match `is_ice_map`
    // or accidentally opt into `should_apply_initial_on_load`.
    for non_matching in [
        "SanctuaryAir_P",
        "IceEast_P",
        "IceCanyon_P",
        "Cove_P_Ice",
        "Frost_P",
        "TundraExpress_P",
        "Cove_P",
        "",
    ] {
        assert!(
            !is_ice_map(non_matching),
            "expected is_ice_map({non_matching:?}) == false"
        );
        assert!(
            !should_apply_initial_on_load(non_matching),
            "expected should_apply_initial_on_load({non_matching:?}) == false"
        );
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn installed_ice_p_decodes_and_applies_200s_daynight_matinee_on_load() {
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_host::scene::{Scene, SceneAssets};
    use ow_object::heap::ObjectSpace;

    let root = std::env::var_os("OW_BL2_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = ow_host::find_install(&root).expect("BL2 install");
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore");
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());
    let name = PackageName::parse("Ice_P").expect("Ice_P package name");
    let scene = Scene::load(&mut defs, &mut space, &assets, &name).expect("Ice_P scene");

    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    assert!(
        lights.day_night_applied,
        "Ice_P must apply its Day/Night Matinee automatically on load"
    );
    let cycle = lights
        .day_night
        .as_ref()
        .expect("Ice_P must decode DayNightCycle from Ice_Light.upk");
    assert!(
        (cycle.duration - 200.0).abs() < 1.0,
        "expected ~200 s Ice_Light Day/Night cycle, got {}",
        cycle.duration
    );
    assert!(
        cycle.track_count() > 0,
        "expected decoded tracks from Ice_Light.upk"
    );
    let t0 = cycle.initial_time_for_map(&scene.map);
    let sample = cycle.sample_at(t0);
    assert!(sample.sun_color.is_some(), "Ice_P initial sample missing sun_color");
    assert!(sample.sky_upper_color.is_some(), "Ice_P initial sample missing sky_upper_color");
    eprintln!(
        "Ice_P DayNightCycle: duration={}s tracks={} extended={} t0={}s sun_color={:?} sun_b={:?}",
        cycle.duration,
        cycle.track_count(),
        lights.day_night_extended.as_ref().map_or(0, |e| e.track_count()),
        t0,
        sample.sun_color,
        sample.sun_brightness,
    );
}
