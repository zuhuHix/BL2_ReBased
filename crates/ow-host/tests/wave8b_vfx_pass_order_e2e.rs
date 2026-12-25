//! Wave 8B #1 end-to-end headless GPU + unit verification for:
//! - Post-fog & post-ink translucent pass (`post_ink_translucent`) executing AFTER Pass 3
//!   (`fullscreen_height_fog`), Pass 5 (`scene_blended`), and `post_fog_edge_apply` (`EdgeApply`)
//!   with read-only reverse-Z scene depth testing (`depth_ops: None`),
//! - Splitting `WorldPickupMeshLayer` opaque pickup static meshes (Pass 2) from translucent
//!   Borderlands rarity loot beams (`post_ink_translucent`),
//! - Moving `VfxRenderer` world VFX + `Part_Snow_Screen` camera-lens splats into
//!   `post_ink_translucent`, and
//! - Optional Pass 0 `shadow_casters` callback inside `directional_shadow_pass`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic geometry & headless GPU only.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::ambient_vfx::{
    AmbientEmitter, AmbientEmitterKind, AmbientVfxState, CookedGlacialWeatherTextures,
    CookedWeatherTexture,
};
use ow_host::camera::FlyCamera;
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::loot::LootWorldState;
use ow_host::loot_meshes::WorldPickupMeshLayer;
use ow_host::postprocess::InventoryBackdropParams;
use ow_host::render::{
    DEPTH_FORMAT, DebugPassMode, FogParams, Lighting, ScenePassHooks, SceneRenderer,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::vfx::{VfxRenderer, VfxState};

type ValidationErrors = Arc<Mutex<Vec<String>>>;

fn headless_gpu() -> Option<(wgpu::Device, wgpu::Queue, ValidationErrors)> {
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
    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features,
        ..Default::default()
    }))
    .ok()?;
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn assert_no_gpu_errors(errors: &ValidationErrors) {
    let list = errors
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|e| e.into_inner().clone());
    assert!(
        list.is_empty(),
        "expected zero wgpu validation/uncaptured errors, got: {list:?}"
    );
}

fn empty_draw_plan() -> DrawPlan {
    let scene = Scene::empty("SynthWave8B_P", SceneAssets::new(PathBuf::new()));
    DrawPlan::build(&scene)
}

/// Minimal synthetic Pass 2 opaque wall/actor quad renderer (writes linear HDR color + reverse-Z
/// `Depth32Float`) used in headless GPU tests to prove occlusion, HeightFog, and EdgeApply ink.
struct SynthOpaqueQuad {
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl SynthOpaqueQuad {
    fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wave8b synth opaque quad shader"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
                struct Params {
                    view_proj: mat4x4<f32>,
                    center_half_y: vec4<f32>,
                    color_half_z: vec4<f32>,
                };
                @group(0) @binding(0) var<uniform> params: Params;

                @vertex
                fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
                    var corners = array<vec2<f32>, 6>(
                        vec2<f32>(-1.0, -1.0),
                        vec2<f32>( 1.0, -1.0),
                        vec2<f32>( 1.0,  1.0),
                        vec2<f32>(-1.0, -1.0),
                        vec2<f32>( 1.0,  1.0),
                        vec2<f32>(-1.0,  1.0),
                    );
                    let c = corners[idx];
                    let pos = vec3<f32>(
                        params.center_half_y.x,
                        params.center_half_y.y + c.x * params.center_half_y.w,
                        params.center_half_y.z + c.y * params.color_half_z.w,
                    );
                    return params.view_proj * vec4<f32>(pos, 1.0);
                }

                @fragment
                fn fs_main() -> @location(0) vec4<f32> {
                    return vec4<f32>(params.color_half_z.xyz, 1.0);
                }
                "#
                .into(),
            ),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wave8b synth opaque quad layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wave8b synth opaque quad uniform"),
            size: 96,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wave8b synth opaque quad bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wave8b synth opaque quad pl"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wave8b synth opaque quad pipeline"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            uniform_buf,
            bind_group,
        }
    }

    fn update(
        &self,
        queue: &wgpu::Queue,
        vp: &Mat4,
        center: [f32; 3],
        half_y: f32,
        half_z: f32,
        linear_rgb: [f32; 3],
    ) {
        let mut bytes = [0u8; 96];
        let mut off = 0usize;
        for col in &vp.cols {
            for &v in col {
                bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
                off += 4;
            }
        }
        for v in [
            center[0],
            center[1],
            center[2],
            half_y,
            linear_rgb[0],
            linear_rgb[1],
            linear_rgb[2],
            half_z,
        ] {
            bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
            off += 4;
        }
        queue.write_buffer(&self.uniform_buf, 0, &bytes);
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..6, 0..1);
    }
}

fn dense_fog_lighting() -> Lighting {
    let mut fog = FogParams::disabled();
    fog.color = [0.05, 0.09, 0.16];
    fog.start = 0.0;
    fog.end = 2_000.0;
    fog.max_opacity = 0.92;
    fog.height = 10_000.0;
    fog.height_falloff = 0.0001;
    fog.density = 0.004;
    fog.inscatter_strength = 0.0;
    fog.is_slab = true;
    fog.extinction_distance = 100_000.0;
    let mut lighting = Lighting::viewer().with_fog(fog);
    lighting.sun = [1.0, 0.96, 0.90];
    // `sun_direction` is the unit vector TOWARD the sun (+Z above horizon).
    lighting.sun_direction = [0.35, 0.25, 0.90];
    lighting
}

fn render_to_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut SceneRenderer,
    size: (u32, u32),
    vp: &Mat4,
    eye: [f32; 3],
    hooks: ScenePassHooks<'_>,
) -> Vec<u8> {
    let (width, height) = size;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave8b test target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let row = u64::from(width) * 4;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave8b test readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave8b test enc"),
    });
    renderer.encode_with_hooks(
        device,
        queue,
        &mut encoder,
        &view,
        size,
        vp,
        eye,
        InventoryBackdropParams::disabled(),
        hooks,
    );
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(u32::try_from(padded).expect("padded row fits u32")),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("readback signal")
        .expect("map readback buffer");
    let data = slice.get_mapped_range().expect("mapped readback range");
    let mut out = Vec::with_capacity((row * u64::from(height)) as usize);
    for y in 0..u64::from(height) {
        let start = (y * padded) as usize;
        out.extend_from_slice(&data[start..start + row as usize]);
    }
    drop(data);
    readback.unmap();
    out
}

fn pixel_at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

fn pixel_luma_u32(px: [u8; 4]) -> u32 {
    u32::from(px[0]) + u32::from(px[1]) + u32::from(px[2])
}

fn make_bright_weather_textures() -> CookedGlacialWeatherTextures {
    let solid = |path: &str, w: u32, h: u32, cols: u32, rows: u32| CookedWeatherTexture {
        path: path.into(),
        width: w,
        height: h,
        rgba: vec![255u8; (w * h * 4) as usize],
        subuv_cols: cols,
        subuv_rows: rows,
    };
    CookedGlacialWeatherTextures {
        snow_flakes: Some(solid("Synth.Snow_Flakes_Dif", 16, 16, 4, 4)),
        snow_panner: Some(solid("Synth.Snow_Panner_Dif", 16, 16, 8, 4)),
        snow_screen: Some(solid("Synth.Snow_FlakesScreen_Dif", 16, 16, 4, 4)),
        snow_dissipate_mask: Some(solid("Synth.Snow_Dissipate_Mask", 16, 16, 1, 1)),
    }
}

#[test]
fn additive_vfx_and_lens_splat_in_front_of_dense_height_fog_sky_keep_full_hdr_and_zero_ink() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };

    let size = (96u32, 96u32);
    let camera = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = camera.view_projection(size.0, size.1).expect("valid vp");
    let mut none_tex = |_: &str| -> Result<TextureAsset, String> { Err("no tex".into()) };

    // Pure sky background with dense HeightFog (`max_opacity = 0.92`) + `EdgeApply` ink active,
    // and `hdr_post_process = false` so linear HDR scene radiance transfers directly without
    // tonemap compression for exact luminance verification.
    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &empty_draw_plan(),
        dense_fog_lighting(),
        &mut none_tex,
    )
    .expect("create SceneRenderer");
    renderer.set_hdr_post_process(false);
    renderer.set_ink_outlines(true);

    let mut vfx = VfxRenderer::new(&device, renderer.scene_color_format()).expect("VfxRenderer");
    let mut vfx_state = VfxState::default();
    vfx_state.spawn_muzzle_flash([120.0, 0.0, 0.0], 40.0);
    let staged = vfx
        .update(
            &queue,
            &vp,
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &vfx_state,
        )
        .expect("stage muzzle flash");
    assert!(staged > 0);
    assert!(vfx.has_active_draws());

    // 1. Baseline sky-only (fogged).
    let sky_only = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks::default(),
    );

    // 2. Legacy bug: drawing VFX in Pass 2 (`world_opaque`) BEFORE `fullscreen_height_fog`.
    let mut pass2_cb = |pass: &mut wgpu::RenderPass<'_>| vfx.draw(pass);
    let pass2_bug = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut pass2_cb),
            ..ScenePassHooks::default()
        },
    );

    // 3. Wave 8B #1 fix: drawing VFX in Pass 7 (`post_ink_translucent`) AFTER fog & EdgeApply.
    let mut post_ink_cb = |pass: &mut wgpu::RenderPass<'_>| vfx.draw(pass);
    let post_ink = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            post_ink_translucent: Some(&mut post_ink_cb),
            ..ScenePassHooks::default()
        },
    );

    let cx = size.0 / 2;
    let cy = size.1 / 2;
    let sky_px = pixel_at(&sky_only, size.0, cx, cy);
    let bug_px = pixel_at(&pass2_bug, size.0, cx, cy);
    let fix_px = pixel_at(&post_ink, size.0, cx, cy);

    // In Pass 2, `fullscreen_height_fog` crushes the additive muzzle flash by ~92% against sky depth!
    // In `post_ink_translucent`, the muzzle flash retains full un-fogged HDR luminance.
    let bug_gain = pixel_luma_u32(bug_px).saturating_sub(pixel_luma_u32(sky_px));
    let fix_gain = pixel_luma_u32(fix_px).saturating_sub(pixel_luma_u32(sky_px));
    assert!(
        fix_px[0] >= 245 && fix_px[1] >= 220,
        "post-ink additive muzzle flash must retain full HDR brightness against dense fog sky: sky={sky_px:?}, pass2={bug_px:?}, post_ink={fix_px:?}"
    );
    assert!(
        fix_gain > bug_gain * 2,
        "post-ink VFX gain ({fix_gain}) must vastly exceed fog-crushed Pass 2 gain ({bug_gain}): sky={sky_px:?}, pass2={bug_px:?}, post_ink={fix_px:?}"
    );

    // Verify 0 `#000000` black EdgeApply ink pixels inside the central VFX quad patch.
    let mut black_ink_pixels = 0usize;
    for y in (cy - 10)..=(cy + 10) {
        for x in (cx - 10)..=(cx + 10) {
            let p = pixel_at(&post_ink, size.0, x, y);
            if p[0] <= 4 && p[1] <= 4 && p[2] <= 4 {
                black_ink_pixels += 1;
            }
        }
    }
    assert_eq!(
        black_ink_pixels, 0,
        "post-ink VFX must receive 0 black EdgeApply ink pixels"
    );

    // 4. Camera-lens snow splat (`Part_Snow_Screen`) in `post_ink_translucent`:
    //    test in front of dense HeightFog sky AND a close opaque wall (`x = 55 uu`) so we prove
    //    lens splats never clip into walls, retain un-fogged frost luminance, and get 0 black ink.
    let close_wall = SynthOpaqueQuad::new(&device, renderer.scene_color_format());
    close_wall.update(&queue, &vp, [55.0, 0.0, 0.0], 200.0, 200.0, [0.12, 0.14, 0.18]);

    let mut splat_vfx =
        VfxRenderer::new(&device, renderer.scene_color_format()).expect("splat VfxRenderer");
    let uploaded =
        splat_vfx.upload_cooked_weather_textures(&device, &queue, &make_bright_weather_textures());
    assert_eq!(uploaded, 4);

    let mut amb = AmbientVfxState::from_emitters(
        vec![AmbientEmitter {
            level: "SynthGlacial_P".into(),
            path: "TheWorld.PersistentLevel.Emitter_Snow".into(),
            template: "FX_ENV_Weather.Particles.Snow.WeatherSystem_Snow_IceP".into(),
            kind: AmbientEmitterKind::Snowfall,
            location: [120.0, 0.0, 40.0],
            rotation: Rotator::default(),
            scale: 1.0,
            seed: 42,
        }],
        true,
    );
    amb.set_outdoor_density(1.0);
    for _ in 0..25 {
        amb.step_with_camera_velocity(0.1, [500.0, 0.0, 0.0]);
    }
    let empty_vfx_state = VfxState::default();
    let _ = splat_vfx
        .update_with_ambient(
            &queue,
            &vp,
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &empty_vfx_state,
            Some(&amb),
        )
        .expect("stage screen snow splats");
    assert!(
        splat_vfx.active_screen_splat_quad_count() > 0,
        "expected active Part_Snow_Screen lens splats"
    );

    // Compare lens splats over dense fog sky: Pass 2 (bug) vs post_ink_translucent (fix).
    let mut splat_pass2 = |pass: &mut wgpu::RenderPass<'_>| splat_vfx.draw_screen_splats(pass);
    let splat_sky_pass2 = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut splat_pass2),
            ..ScenePassHooks::default()
        },
    );
    let mut splat_post_ink = |pass: &mut wgpu::RenderPass<'_>| splat_vfx.draw_screen_splats(pass);
    let splat_sky_post_ink = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            post_ink_translucent: Some(&mut splat_post_ink),
            ..ScenePassHooks::default()
        },
    );

    let max_delta = |a: &[u8], b: &[u8]| -> u32 {
        a.chunks_exact(4)
            .zip(b.chunks_exact(4))
            .map(|(pa, pb)| {
                (i32::from(pa[0]) - i32::from(pb[0])).unsigned_abs()
                    + (i32::from(pa[1]) - i32::from(pb[1])).unsigned_abs()
                    + (i32::from(pa[2]) - i32::from(pb[2])).unsigned_abs()
            })
            .max()
            .unwrap_or(0)
    };
    let splat_pass2_delta = max_delta(&splat_sky_pass2, &sky_only);
    let splat_post_ink_delta = max_delta(&splat_sky_post_ink, &sky_only);
    assert!(
        splat_post_ink_delta >= 30,
        "post-ink Part_Snow_Screen lens splat must remain clearly visible over dense fog sky (delta={splat_post_ink_delta})"
    );
    assert!(
        splat_post_ink_delta > splat_pass2_delta * 2,
        "post-ink lens splat contrast ({splat_post_ink_delta}) must vastly exceed fog-crushed Pass 2 contrast ({splat_pass2_delta})"
    );

    // Verify lens splats ALSO render cleanly in front of a close opaque wall (never depth-clipped!).
    let mut wall_only_cb = |pass: &mut wgpu::RenderPass<'_>| close_wall.draw(pass);
    let wall_only = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut wall_only_cb),
            ..ScenePassHooks::default()
        },
    );
    let mut wall_with_splat_opaque = |pass: &mut wgpu::RenderPass<'_>| close_wall.draw(pass);
    let mut splat_wall_post_ink =
        |pass: &mut wgpu::RenderPass<'_>| splat_vfx.draw_screen_splats(pass);
    let wall_with_splat = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut wall_with_splat_opaque),
            post_ink_translucent: Some(&mut splat_wall_post_ink),
            ..ScenePassHooks::default()
        },
    );
    let wall_splat_delta = max_delta(&wall_with_splat, &wall_only);
    assert!(
        wall_splat_delta >= 12,
        "Part_Snow_Screen lens splats must bypass world depth and never clip into close walls (delta={wall_splat_delta})"
    );

    // Zero black EdgeApply ink pixels introduced by lens splats.
    let newly_black = splat_sky_post_ink
        .chunks_exact(4)
        .zip(sky_only.chunks_exact(4))
        .filter(|(p, base)| {
            (p[0] <= 4 && p[1] <= 4 && p[2] <= 4) && !(base[0] <= 4 && base[1] <= 4 && base[2] <= 4)
        })
        .count();
    assert_eq!(newly_black, 0, "lens splats must receive 0 black ink pixels");
    assert_no_gpu_errors(&errors);
}

#[test]
fn vfx_quad_and_loot_beam_behind_opaque_wall_are_depth_occluded_and_in_front_stay_bright() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };

    let size = (96u32, 96u32);
    let camera = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = camera.view_projection(size.0, size.1).expect("valid vp");
    let mut none_tex = |_: &str| -> Result<TextureAsset, String> { Err("no tex".into()) };

    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &empty_draw_plan(),
        dense_fog_lighting(),
        &mut none_tex,
    )
    .expect("create SceneRenderer");
    renderer.set_hdr_post_process(false);
    renderer.set_ink_outlines(true);

    let scene_fmt = renderer.scene_color_format();
    // Large opaque Pass 2 wall at x = 140 uu covering the full viewport.
    let wall = SynthOpaqueQuad::new(&device, scene_fmt);
    wall.update(&queue, &vp, [140.0, 0.0, 0.0], 260.0, 260.0, [0.18, 0.20, 0.24]);

    let mut wall_only_cb = |pass: &mut wgpu::RenderPass<'_>| wall.draw(pass);
    let wall_only = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut wall_only_cb),
            ..ScenePassHooks::default()
        },
    );

    // Case 1: VFX muzzle flash AND Eridium rarity loot beam BEHIND the wall (`x = 260 uu`).
    let mut vfx = VfxRenderer::new(&device, scene_fmt).expect("VfxRenderer");
    let mut vfx_state = VfxState::default();
    vfx_state.spawn_muzzle_flash([260.0, 0.0, 0.0], 55.0);
    let _ = vfx
        .update(
            &queue,
            &vp,
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &vfx_state,
        )
        .expect("stage occluded muzzle flash");

    let mut occluded_world = LootWorldState::empty();
    occluded_world.spawn_eridium_pickup([260.0, 0.0, -45.0], [260.0, 0.0, -45.0], 1, false, None);
    let occluded_visuals = occluded_world.pickup_3d_visuals();
    assert_eq!(occluded_visuals.len(), 1);

    let mut pickups = WorldPickupMeshLayer::new();
    let mut prep_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    pickups.prepare_nonblocking(
        &device,
        &queue,
        &mut prep_enc,
        scene_fmt,
        None,
        &vp,
        [0.0; 3],
        &dense_fog_lighting(),
        &occluded_visuals,
    );
    queue.submit([prep_enc.finish()]);
    assert!(pickups.has_ready_opaque_draws());
    assert!(pickups.has_ready_beam_draws());

    let mut occluded_opaque_cb = |pass: &mut wgpu::RenderPass<'_>| {
        wall.draw(pass);
        pickups.draw_opaque_meshes(pass);
    };
    let mut occluded_post_ink_cb = |pass: &mut wgpu::RenderPass<'_>| {
        pickups.draw_loot_beams(pass);
        vfx.draw(pass);
    };
    let with_occluded = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut occluded_opaque_cb),
            post_ink_translucent: Some(&mut occluded_post_ink_cb),
            ..ScenePassHooks::default()
        },
    );
    assert_eq!(
        with_occluded, wall_only,
        "VFX quad and loot beam behind an opaque wall must be 100% depth-occluded"
    );

    // Case 2: Eridium rarity loot beam IN FRONT of the wall (`x = 95 uu`) renders brightly in
    // `post_ink_translucent` without sky-fog crush or black EdgeApply ink.
    let mut front_world = LootWorldState::empty();
    front_world.spawn_eridium_pickup([95.0, 0.0, -25.0], [95.0, 0.0, -25.0], 1, false, None);
    let front_visuals = front_world.pickup_3d_visuals();
    assert_eq!(front_visuals.len(), 1);

    let mut prep_enc2 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    pickups.prepare_nonblocking(
        &device,
        &queue,
        &mut prep_enc2,
        scene_fmt,
        None,
        &vp,
        [0.0; 3],
        &dense_fog_lighting(),
        &front_visuals,
    );
    queue.submit([prep_enc2.finish()]);
    assert!(pickups.has_ready_beam_draws());

    let mut front_opaque_cb = |pass: &mut wgpu::RenderPass<'_>| {
        wall.draw(pass);
        pickups.draw_opaque_meshes(pass);
    };
    let mut front_beam_cb = |pass: &mut wgpu::RenderPass<'_>| pickups.draw_loot_beams(pass);
    let with_front_beam = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut front_opaque_cb),
            post_ink_translucent: Some(&mut front_beam_cb),
            ..ScenePassHooks::default()
        },
    );

    // Sample a narrow vertical strip around screen center above the pickup where the purple
    // Eridium loot beam rises (even-width viewport centers the 1-2 px beam between cx-1 and cx).
    let cx = size.0 / 2;
    let max_beam_boost = ((cx - 2)..=(cx + 2))
        .flat_map(|x| (10..(size.1 / 2 + 12)).map(move |y| (x, y)))
        .map(|(x, y)| {
            let p = pixel_at(&with_front_beam, size.0, x, y);
            let b = pixel_at(&wall_only, size.0, x, y);
            (i32::from(p[0]) - i32::from(b[0]))
                .max(i32::from(p[1]) - i32::from(b[1]))
                .max(i32::from(p[2]) - i32::from(b[2]))
        })
        .max()
        .unwrap_or(0);
    assert!(
        max_beam_boost >= 30,
        "in-front Eridium loot beam must render brightly in post_ink_translucent (max channel boost={max_beam_boost})"
    );

    // Also prove the loot beam over dense HeightFog sky retains dramatically more brightness in
    // `post_ink_translucent` than in legacy Pass 2 (`world_opaque`), where sky-depth fog crushes it.
    let sky_only = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks::default(),
    );
    let mut beam_pass2_cb = |pass: &mut wgpu::RenderPass<'_>| pickups.draw_loot_beams(pass);
    let beam_in_pass2 = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut beam_pass2_cb),
            ..ScenePassHooks::default()
        },
    );
    let mut beam_post_ink_cb = |pass: &mut wgpu::RenderPass<'_>| pickups.draw_loot_beams(pass);
    let beam_in_post_ink = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            post_ink_translucent: Some(&mut beam_post_ink_cb),
            ..ScenePassHooks::default()
        },
    );
    let beam_sky_boost = |img: &[u8]| -> i32 {
        ((cx - 4)..=(cx + 4))
            .flat_map(|x| (0..size.1).map(move |y| (x, y)))
            .map(|(x, y)| {
                let p = pixel_at(img, size.0, x, y);
                let s = pixel_at(&sky_only, size.0, x, y);
                (i32::from(p[0]) - i32::from(s[0])).max(0)
                    + (i32::from(p[1]) - i32::from(s[1])).max(0)
                    + (i32::from(p[2]) - i32::from(s[2])).max(0)
            })
            .max()
            .unwrap_or(0)
    };
    let pass2_beam_sky_boost = beam_sky_boost(&beam_in_pass2);
    let post_ink_beam_sky_boost = beam_sky_boost(&beam_in_post_ink);
    assert!(
        post_ink_beam_sky_boost >= 60 && post_ink_beam_sky_boost > pass2_beam_sky_boost * 4,
        "post-ink loot beam RGB boost over dense fog sky ({post_ink_beam_sky_boost}) must vastly beat fog-crushed Pass 2 ({pass2_beam_sky_boost})"
    );
    assert_no_gpu_errors(&errors);
}

#[test]
fn opaque_pass2_actor_still_receives_height_fog_and_edge_apply_comic_ink() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };

    let size = (96u32, 96u32);
    let camera = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = camera.view_projection(size.0, size.1).expect("valid vp");
    let mut none_tex = |_: &str| -> Result<TextureAsset, String> { Err("no tex".into()) };

    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &empty_draw_plan(),
        dense_fog_lighting(),
        &mut none_tex,
    )
    .expect("create SceneRenderer");
    renderer.set_hdr_post_process(false);
    renderer.set_ink_outlines(true);

    // Bright mid-distance opaque actor quad (`x = 260 uu`) against open sky so it has crisp depth
    // silhouette edges AND sits deep inside HeightFog.
    let actor = SynthOpaqueQuad::new(&device, renderer.scene_color_format());
    actor.update(&queue, &vp, [260.0, 0.0, 0.0], 70.0, 70.0, [0.85, 0.85, 0.85]);

    // Final mode: HeightFog + EdgeApply comic ink both ON.
    renderer.set_debug_pass_mode(DebugPassMode::Final);
    let mut cb_final = |pass: &mut wgpu::RenderPass<'_>| actor.draw(pass);
    let final_img = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut cb_final),
            ..ScenePassHooks::default()
        },
    );

    // NoOutline mode: HeightFog ON, EdgeApply OFF.
    renderer.set_debug_pass_mode(DebugPassMode::NoOutline);
    let mut cb_no_outline = |pass: &mut wgpu::RenderPass<'_>| actor.draw(pass);
    let no_outline_img = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut cb_no_outline),
            ..ScenePassHooks::default()
        },
    );

    // NoDShadowNoFogNoPost mode: HeightFog OFF, EdgeApply OFF.
    renderer.set_debug_pass_mode(DebugPassMode::NoDShadowNoFogNoPost);
    let mut cb_unfogged = |pass: &mut wgpu::RenderPass<'_>| actor.draw(pass);
    let unfogged_img = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            world_opaque: Some(&mut cb_unfogged),
            ..ScenePassHooks::default()
        },
    );

    // 1. Center of the opaque Pass 2 actor must be shifted toward dark fog relative to unfogged.
    let cx = size.0 / 2;
    let cy = size.1 / 2;
    let fogged_center = pixel_at(&no_outline_img, size.0, cx, cy);
    let unfogged_center = pixel_at(&unfogged_img, size.0, cx, cy);
    assert_ne!(
        fogged_center, unfogged_center,
        "Pass 2 opaque actor must still receive HeightFog: fogged={fogged_center:?}, unfogged={unfogged_center:?}"
    );
    assert!(
        pixel_luma_u32(fogged_center) < pixel_luma_u32(unfogged_center),
        "dark HeightFog must attenuate Pass 2 opaque actor center: fogged={fogged_center:?}, unfogged={unfogged_center:?}"
    );

    // 2. EdgeApply (`post_fog_edge_apply`) must darken silhouette boundary pixels between `NoOutline` and `Final`.
    let ink_darkened_pixels = final_img
        .chunks_exact(4)
        .zip(no_outline_img.chunks_exact(4))
        .filter(|(f, n)| {
            pixel_luma_u32([n[0], n[1], n[2], n[3]]) >= pixel_luma_u32([f[0], f[1], f[2], f[3]]) + 40
        })
        .count();
    assert!(
        ink_darkened_pixels >= 16,
        "opaque Pass 2 silhouette must still receive EdgeApply comic ink lines (darkened pixels={ink_darkened_pixels})"
    );
    assert_no_gpu_errors(&errors);
}

#[test]
fn pass0_shadow_casters_callback_invoked_during_directional_shadow_rendering() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };

    let size = (64u32, 64u32);
    let camera = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = camera.view_projection(size.0, size.1).expect("valid vp");
    let mut none_tex = |_: &str| -> Result<TextureAsset, String> { Err("no tex".into()) };

    // Build a minimal Depth32Float shadow-caster pipeline reusing `shadow_globals_bind_group_layout()`
    // to prove Wave 8B #3 can bind and issue real GPU draws inside Pass 0 with zero validation errors.
    let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave8b test shadow caster"),
        source: wgpu::ShaderSource::Wgsl(
            r#"
            struct ShadowGlobals { light_vp: mat4x4<f32> };
            @group(0) @binding(0) var<uniform> sg: ShadowGlobals;
            @vertex
            fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
                var pts = array<vec3<f32>, 3>(
                    vec3<f32>(180.0, -30.0, 0.0),
                    vec3<f32>(180.0,  30.0, 0.0),
                    vec3<f32>(180.0,   0.0, 60.0),
                );
                return sg.light_vp * vec4<f32>(pts[idx], 1.0);
            }
            "#
            .into(),
        ),
    });

    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &empty_draw_plan(),
        dense_fog_lighting(),
        &mut none_tex,
    )
    .expect("create SceneRenderer");
    let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wave8b shadow caster layout"),
        bind_group_layouts: &[Some(renderer.shadow_globals_bind_group_layout())],
        immediate_size: 0,
    });
    let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave8b shadow caster pipeline"),
        layout: Some(&shadow_layout),
        vertex: wgpu::VertexState {
            module: &shadow_shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    });
    let shadow_bg = renderer.shadow_globals_bind_group().clone();

    let mut calls = 0usize;
    let mut seen_vp = Mat4::IDENTITY;
    let mut caster_cb = |pass: &mut wgpu::RenderPass<'_>, shadow_vp: &Mat4| {
        calls += 1;
        seen_vp = *shadow_vp;
        pass.set_pipeline(&shadow_pipeline);
        pass.set_bind_group(0, &shadow_bg, &[]);
        pass.draw(0..3, 0..1);
    };
    let _ = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            shadow_casters: Some(&mut caster_cb),
            ..ScenePassHooks::default()
        },
    );
    assert_eq!(calls, 1, "Pass 0 shadow_casters must be invoked once per frame");
    assert!(seen_vp.is_finite(), "Pass 0 shadow_vp must be finite");
    assert_ne!(
        seen_vp.cols,
        Mat4::IDENTITY.cols,
        "Pass 0 shadow_vp must be a real directional light projection matrix"
    );

    // When directional shadows are disabled via DebugPassMode, shadow_casters is NOT invoked.
    renderer.set_debug_pass_mode(DebugPassMode::NoDShadowNoFogNoPost);
    let mut disabled_calls = 0usize;
    let mut disabled_cb = |_pass: &mut wgpu::RenderPass<'_>, _shadow_vp: &Mat4| {
        disabled_calls += 1;
    };
    let _ = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks {
            shadow_casters: Some(&mut disabled_cb),
            ..ScenePassHooks::default()
        },
    );
    assert_eq!(
        disabled_calls, 0,
        "shadow_casters must not run when directional shadow pass is disabled"
    );
    assert_no_gpu_errors(&errors);
}

#[test]
fn empty_post_ink_and_shadow_hooks_match_encode_with_bit_identically() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };

    let size = (64u32, 64u32);
    let camera = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = camera.view_projection(size.0, size.1).expect("valid vp");
    let mut none_tex = |_: &str| -> Result<TextureAsset, String> { Err("no tex".into()) };

    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &empty_draw_plan(),
        dense_fog_lighting(),
        &mut none_tex,
    )
    .expect("create SceneRenderer");
    renderer.set_ink_outlines(true);

    // Baseline via legacy `capture` (`encode` -> `encode_with`).
    let baseline = renderer
        .capture(&device, &queue, size, &vp, [0.0; 3])
        .expect("capture baseline");

    // Identical frame via `encode_with_hooks` with default no-op hooks.
    let via_hooks = render_to_rgba(
        &device,
        &queue,
        &mut renderer,
        size,
        &vp,
        [0.0; 3],
        ScenePassHooks::default(),
    );

    assert_eq!(
        via_hooks, baseline,
        "encode_with_hooks with None shadow_casters/post_ink_translucent must stay 100% bit-identical to baseline"
    );
    assert_no_gpu_errors(&errors);
}
