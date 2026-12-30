//! Wave 10 #3 synthetic unit + headless GPU E2E tests for terrain shading & shadow parity
//! (`crates/ow-host/src/terrain_draw.rs`):
//!   (a) `fs_dynamic_lights` skips `is_static_baked` lights on lightmapped terrain while applying
//!       non-baked dynamic lights (and still applying `is_static_baked` on unlightmapped terrain).
//!   (b) Zero invented matte snow/rock Fresnel specular highlight inflation at grazing angles.
//!   (c) `draw_shadow_pass` / `draw_shadow_pass_into` populates non-trivial shadow depth into a
//!       `Depth32Float` shadow map from a terrain ridge mesh.
//!   (d) `FogParams::disabled()` passes linear HDR radiance cleanly, standalone fog uses
//!       disjoint-slab `1/ln(2)` math, and fallback indoor `sun_occluded` guards `sky_hemi_lm`
//!       against outdoor cobalt-blue bleed.
//!   (e) WGSL shader validation compiles cleanly on `wgpu` with zero validation errors.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only (`AGENTS.md` Rule 9).
//! Live `Borderlands2.exe` parity remains `UNVERIFIED` (`AGENTS.md` Rule 7).

use std::sync::{Arc, Mutex};

use ow_assets::terrain::{
    TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex,
    decode_terrain_mesh,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::lighting::DynamicLight;
use ow_host::render::{DEPTH_FORMAT, FogLayerParams, FogParams};
use ow_host::terrain_draw::{
    TerrainCameraUniform, TerrainLightingUniform, TerrainLightmapInfo, TerrainRenderer,
    pack_frame_uniforms_with_twilight_and_occlusion, pack_layer_params_with_normals_and_lightmap,
    register_terrain_lightmap, terrain_shadow_wgsl_source, terrain_wgsl_source,
};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

fn headless_gpu() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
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
    let (device, queue) =
        block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn solid_tex(name: &str, rgba: [u8; 4]) -> TextureAsset {
    let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_A8R8G8B8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[2]));
    for size in [2u32, 1] {
        let bytes = size * size * 4;
        payload.extend(words(&[0, bytes, bytes, 0]));
        for _ in 0..(size * size) {
            payload.extend_from_slice(&bgra);
        }
        payload.extend(words(&[size, size]));
    }
    b.add_export(class, name, payload);
    let package = Package::from_decoded(Default::default(), "tex".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

fn synthetic_quad_terrain(
    mesh_name: &str,
    positions: [[f32; 3]; 4],
    normal: [f32; 3],
    diffuse_path: &str,
) -> TerrainMesh {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let tref = b.add_export(cls_terrain, mesh_name, Vec::new());
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.none());
    p.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        p.extend(32768u16.to_le_bytes());
    }
    p.extend(4u32.to_le_bytes());
    p.extend_from_slice(&[0u8; 4]);
    b.set_payload(tref, p);
    let pkg = Package::from_decoded(Default::default(), "synth_quad".into(), b.build()).unwrap();
    let mut mesh = decode_terrain_mesh(&pkg, tref).unwrap();
    mesh.name = mesh_name.to_string();

    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let vertices = (0..4)
        .map(|i| TerrainVertex {
            position: positions[i],
            normal,
            uv: uvs[i],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
            layer_indices: [0, 0, 0, 0],
        })
        .collect();
    let mut layer = TerrainLayerInfo::new(0, "SynthLayer", TerrainUvMapping::default());
    layer.diffuse_texture_path = Some(diffuse_path.to_string());
    mesh.vertices = vertices;
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    mesh.layers = vec![layer];
    mesh
}

fn dark_lighting() -> TerrainLightingUniform {
    TerrainLightingUniform {
        sun_direction: [-1.0, 0.0, 0.0],
        sun_color: [0.0, 0.0, 0.0],
        sky_upper: [0.0, 0.0, 0.0],
        sky_lower: [0.0, 0.0, 0.0],
        exposure: 1.0,
        fog_color: [0.0, 0.0, 0.0],
        fog_start: 0.0,
        fog_end: 0.0,
        fog_max_opacity: 0.0,
        fog_height: ow_host::render::DEFAULT_FOG_HEIGHT,
        fog_height_falloff: 0.0,
        fog_density: 0.0,
        fog_inscatter_strength: 0.0,
        fog_is_slab: false,
        fog_extinction_distance: 100_000.0,
        fog_secondary: None,
        rim_color: None,
    }
}

fn read_f32_le(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// Captures `TerrainRenderer::draw_dynamic_lights_pass` over a pre-populated reverse-Z depth
/// buffer into a cleared black `Rgba8UnormSrgb` target so we directly observe `fs_dynamic_lights`.
fn capture_dynamic_lights_pass(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &TerrainRenderer,
    size: (u32, u32),
    cam: &TerrainCameraUniform,
    lighting: &TerrainLightingUniform,
) -> Vec<u8> {
    let (width, height) = size;
    renderer.update_uniforms(queue, cam, lighting).unwrap();

    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w10 dynlights color"),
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
    let color_view = color_tex.create_view(&Default::default());

    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w10 dynlights depth"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_view = depth_tex.create_view(&Default::default());

    let row = u64::from(width) * 4;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w10 dynlights readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w10 dynlights encoder"),
    });
    // Pass 1: reverse-Z depth prepass.
    {
        let mut dpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w10 depth prepass"),
            color_attachments: &[],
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
        renderer.draw_depth_prepass(&mut dpass);
    }
    // Pass 2: additive `fs_dynamic_lights` pass with `Equal` depth compare against prepass depth.
    {
        let mut cpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w10 dynlights pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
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
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        renderer.draw_dynamic_lights_pass(&mut cpass);
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &color_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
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
    let done = Arc::new(Mutex::new(None));
    let done_cb = Arc::clone(&done);
    slice.map_async(wgpu::MapMode::Read, move |r| {
        if let Ok(mut slot) = done_cb.lock() {
            *slot = Some(r);
        }
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    done.lock().unwrap().take().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((row * u64::from(height)) as usize);
    for y in 0..u64::from(height) {
        let start = (y * padded) as usize;
        out.extend_from_slice(&data[start..start + row as usize]);
    }
    drop(data);
    readback.unmap();
    out
}

/// Reads back a `Depth32Float` shadow map texture as `width * height` `f32` depth texels.
fn readback_depth_f32(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    depth_tex: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<f32> {
    let row = u64::from(width) * 4;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w10 shadow depth readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w10 shadow depth copy"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: depth_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::DepthOnly,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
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
    let done = Arc::new(Mutex::new(None));
    let done_cb = Arc::clone(&done);
    slice.map_async(wgpu::MapMode::Read, move |r| {
        if let Ok(mut slot) = done_cb.lock() {
            *slot = Some(r);
        }
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    done.lock().unwrap().take().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut depths = Vec::with_capacity((width * height) as usize);
    for y in 0..u64::from(height) {
        let start = (y * padded) as usize;
        for px in data[start..start + row as usize].chunks_exact(4) {
            depths.push(f32::from_le_bytes([px[0], px[1], px[2], px[3]]));
        }
    }
    drop(data);
    readback.unmap();
    depths
}

#[test]
fn wave10_terrain_wgsl_validation_and_uniform_packing_parity() {
    // Pure CPU layout verification for new `has_lightmap` (`uv_rot[0].w`, offset 76)
    // and `sun_occluded` (`fog2_extra.w`, offset 236) flags.
    let layers = [TerrainLayerInfo::new(0, "Snow", TerrainUvMapping::default())];
    let no_lm = pack_layer_params_with_normals_and_lightmap(&layers, [0.0; 4], false).unwrap();
    let with_lm = pack_layer_params_with_normals_and_lightmap(&layers, [0.0; 4], true).unwrap();
    assert_eq!(read_f32_le(&no_lm, 76), 0.0);
    assert_eq!(read_f32_le(&with_lm, 76), 1.0);

    let cam = TerrainCameraUniform {
        view_proj: Mat4::IDENTITY,
        camera_pos: [0.0, 0.0, 0.0],
    };
    let lighting = TerrainLightingUniform::viewer();
    let outdoor = pack_frame_uniforms_with_twilight_and_occlusion(&cam, &lighting, 0.0, false)
        .unwrap();
    let indoor =
        pack_frame_uniforms_with_twilight_and_occlusion(&cam, &lighting, 0.0, true).unwrap();
    assert_eq!(read_f32_le(&outdoor, 236), 0.0);
    assert_eq!(read_f32_le(&indoor, 236), 1.0);

    // Shader source assertions: disjoint-slab 1/ln(2) fog, Pass-0 shadow caster, is_static_baked
    // skip on lightmapped terrain, indoor sky guard, and zero invented Fresnel matte specular.
    let main_wgsl = terrain_wgsl_source();
    let shadow_wgsl = terrain_shadow_wgsl_source();
    assert!(main_wgsl.contains("const INV_LN2: f32 = 1.44269504;"));
    assert!(main_wgsl.contains("if (has_lm && is_static_baked)"));
    assert!(main_wgsl.contains("let sun_occluded = frame.fog2_extra.w > 0.5;"));
    assert!(!main_wgsl.contains("fresnel_schlick"));
    assert!(!main_wgsl.contains("SLAB_TAPER_RATE"));
    assert!(shadow_wgsl.contains("fn vs_shadow_terrain("));

    // (e) Compile both WGSL shader modules cleanly on wgpu with zero validation errors.
    let Some((device, _queue, errors)) = headless_gpu() else {
        return;
    };
    let _main_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w10 validate terrain main wgsl"),
        source: wgpu::ShaderSource::Wgsl(main_wgsl.into()),
    });
    let _shadow_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w10 validate terrain shadow wgsl"),
        source: wgpu::ShaderSource::Wgsl(shadow_wgsl.into()),
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let errs = errors.lock().unwrap();
    assert!(
        errs.is_empty(),
        "WGSL shader validation errors: {:?}",
        *errs
    );
}

#[test]
fn wave10_fs_dynamic_lights_skips_static_baked_on_lightmapped_terrain() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let positions = [
        [200.0, -150.0, -150.0],
        [200.0, 150.0, -150.0],
        [200.0, 150.0, 150.0],
        [200.0, -150.0, 150.0],
    ];
    let lm_mesh = synthetic_quad_terrain(
        "Terrain_Wave10_Lightmapped",
        positions,
        [-1.0, 0.0, 0.0],
        "W10Snow_Dif",
    );
    let nolm_mesh = synthetic_quad_terrain(
        "Terrain_Wave10_Unlightmapped",
        positions,
        [-1.0, 0.0, 0.0],
        "W10Snow_Dif",
    );

    register_terrain_lightmap(
        &lm_mesh.name,
        lm_mesh.vertices.len(),
        TerrainLightmapInfo {
            lm0_path: "W10_LM0".to_string(),
            lm1_path: "W10_LM1".to_string(),
            shadow_path: None,
            shadow_factor: true,
            lm_scale_0: [1.0, 1.0, 1.0],
            lm_scale_1: [1.0, 1.0, 1.0],
            lm_uv_scale_bias: [1.0, 1.0, 0.0, 0.0],
            sh_uv_scale_bias: [1.0, 1.0, 0.0, 0.0],
        },
    );

    let mut tex_loader = |path: &str| -> Result<TextureAsset, String> {
        match path {
            "W10Snow_Dif" => Ok(solid_tex(path, [240, 240, 240, 255])),
            "W10_LM0" | "W10_LM1" => Ok(solid_tex(path, [128, 128, 128, 255])),
            other => Err(format!("absent {other}")),
        }
    };

    let mut lm_renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        std::slice::from_ref(&lm_mesh),
        &mut tex_loader,
    )
    .unwrap();
    let mut nolm_renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        std::slice::from_ref(&nolm_mesh),
        &mut tex_loader,
    )
    .unwrap();

    assert!(lm_renderer.mesh_has_lightmap(0));
    assert!(!nolm_renderer.mesh_has_lightmap(0));

    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let cam_u = TerrainCameraUniform {
        view_proj: cam.view_projection(32, 32).unwrap(),
        camera_pos: [0.0, 0.0, 0.0],
    };
    let dark = dark_lighting();

    let baked_lamp = DynamicLight::point(
        "W10BakedStaticLamp",
        [120.0, 0.0, 0.0],
        [1.0, 0.6, 0.2],
        4.0,
        500.0,
    )
    .with_static_baked(true);
    let runtime_muzzle = DynamicLight::point(
        "W10RuntimeDynamicLight",
        [120.0, 0.0, 0.0],
        [0.2, 0.9, 0.4],
        2.5,
        500.0,
    )
    .with_static_baked(false);

    // 1. Lightmapped terrain with ONLY `is_static_baked` light -> must produce ZERO additive light.
    assert_eq!(
        lm_renderer.set_dynamic_lights(&queue, std::slice::from_ref(&baked_lamp)),
        1
    );
    let lm_baked_rgba =
        capture_dynamic_lights_pass(&device, &queue, &lm_renderer, (32, 32), &cam_u, &dark);
    let lm_baked_px = &lm_baked_rgba[(16 * 32 + 16) * 4..][..4];
    assert_eq!(
        &lm_baked_px[..3],
        &[0, 0, 0],
        "fs_dynamic_lights must skip is_static_baked lights on lightmapped terrain, got {lm_baked_px:?}"
    );

    // 2. Lightmapped terrain with BOTH baked + non-baked dynamic light -> only green runtime light applies.
    assert_eq!(
        lm_renderer.set_dynamic_lights(&queue, &[baked_lamp.clone(), runtime_muzzle]),
        2
    );
    let lm_mixed_rgba =
        capture_dynamic_lights_pass(&device, &queue, &lm_renderer, (32, 32), &cam_u, &dark);
    let lm_mixed_px = &lm_mixed_rgba[(16 * 32 + 16) * 4..][..4];
    assert!(
        lm_mixed_px[1] > 140 && lm_mixed_px[1] > lm_mixed_px[0].saturating_add(50),
        "non-baked green dynamic light must still illuminate lightmapped terrain cleanly, got {lm_mixed_px:?}"
    );

    // 3. Unlightmapped terrain with `is_static_baked` light -> still receives fallback baked light.
    assert_eq!(nolm_renderer.set_dynamic_lights(&queue, &[baked_lamp]), 1);
    let nolm_baked_rgba =
        capture_dynamic_lights_pass(&device, &queue, &nolm_renderer, (32, 32), &cam_u, &dark);
    let nolm_baked_px = &nolm_baked_rgba[(16 * 32 + 16) * 4..][..4];
    assert!(
        nolm_baked_px[0] > 90 && nolm_baked_px[0] > nolm_baked_px[2].saturating_add(30),
        "unlightmapped terrain must still receive is_static_baked fallback light, got {nolm_baked_px:?}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}

#[test]
fn wave10_matte_terrain_zero_fresnel_specular_at_grazing_angles() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    // Horizontal matte snow/rock quad at Z = 0, normal = +Z, CCW front-facing from above
    // (UE3 Z-up left-handed: -Y left, +Y right, +X forward -> near-left, near-right, far-right, far-left).
    let ground_positions = [
        [-500.0, -500.0, 0.0],
        [-500.0, 500.0, 0.0],
        [500.0, 500.0, 0.0],
        [500.0, -500.0, 0.0],
    ];
    let black_ground = synthetic_quad_terrain(
        "Terrain_Wave10_BlackMatte",
        ground_positions,
        [0.0, 0.0, 1.0],
        "W10Black_Dif",
    );
    let white_ground = synthetic_quad_terrain(
        "Terrain_Wave10_WhiteMatte",
        ground_positions,
        [0.0, 0.0, 1.0],
        "W10White_Dif",
    );
    let mut tex_loader = |path: &str| -> Result<TextureAsset, String> {
        match path {
            "W10Black_Dif" => Ok(solid_tex(path, [0, 0, 0, 255])),
            "W10White_Dif" => Ok(solid_tex(path, [255, 255, 255, 255])),
            other => Err(format!("absent {other}")),
        }
    };
    let mut renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        std::slice::from_ref(&black_ground),
        &mut tex_loader,
    )
    .unwrap();
    let white_renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        std::slice::from_ref(&white_ground),
        &mut tex_loader,
    )
    .unwrap();

    // Grazing camera looking forward-and-slightly-down across the horizontal quad at low angle,
    // with bright grazing sun directly along the reflection vector (`+X, +Z`) + bright point light.
    let cam = FlyCamera::at([-250.0, 0.0, 45.0], Rotator::new(-3_200, 0, 0));
    let cam_u = TerrainCameraUniform {
        view_proj: cam.view_projection(32, 32).unwrap(),
        camera_pos: [-250.0, 0.0, 45.0],
    };
    let mut grazing_sun = dark_lighting();
    grazing_sun.sun_direction = [0.96, 0.0, 0.28];
    grazing_sun.sun_color = [8.0, 8.0, 8.0];
    let grazing_lamp = DynamicLight::point(
        "W10GrazingLamp",
        [100.0, 0.0, 40.0],
        [4.0, 4.0, 4.0],
        3.0,
        800.0,
    );
    renderer.set_dynamic_lights(&queue, &[grazing_lamp]);

    // Sanity check: white diffuse on the exact same pixel hits the quad and renders bright white
    // (proving pixel (20, 16) is on the terrain surface, not sky CLEAR).
    let rgba_white = white_renderer
        .capture(&device, &queue, (32, 32), &cam_u, &grazing_sun)
        .unwrap();
    let px_white = &rgba_white[(20 * 32 + 16) * 4..][..4];
    assert!(
        px_white[0] > 200 && px_white[1] > 200 && px_white[2] > 200,
        "sanity check: grazing pixel must hit the terrain quad, got {px_white:?}"
    );

    let rgba_main = renderer
        .capture(&device, &queue, (32, 32), &cam_u, &grazing_sun)
        .unwrap();
    let px_main = &rgba_main[(20 * 32 + 16) * 4..][..4];
    assert_eq!(
        &px_main[..3],
        &[0, 0, 0],
        "fs_main matte terrain must have zero grazing Fresnel specular on black albedo, got {px_main:?}"
    );

    let rgba_dyn =
        capture_dynamic_lights_pass(&device, &queue, &renderer, (32, 32), &cam_u, &grazing_sun);
    let px_dyn = &rgba_dyn[(20 * 32 + 16) * 4..][..4];
    assert_eq!(
        &px_dyn[..3],
        &[0, 0, 0],
        "fs_dynamic_lights matte terrain must have zero grazing Fresnel specular on black albedo, got {px_dyn:?}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}

#[test]
fn wave10_draw_shadow_pass_writes_ridge_depth_into_depth32float_shadow_map() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    // Synthetic terrain ridge mesh:
    //   - Left half (X in [-200, 0], Y in [-200, 200]): elevated ridge at Z = +200
    //   - Right half (X in [0, 200], Y in [-200, 200]): lower valley at Z = 0
    // Background outside [-200, 200] stays at clear depth 1.0.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let tref = b.add_export(cls_terrain, "Terrain_Wave10_Ridge", Vec::new());
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.none());
    p.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        p.extend(32768u16.to_le_bytes());
    }
    p.extend(4u32.to_le_bytes());
    p.extend_from_slice(&[0u8; 4]);
    b.set_payload(tref, p);
    let pkg = Package::from_decoded(Default::default(), "synth_ridge".into(), b.build()).unwrap();
    let mut ridge_mesh = decode_terrain_mesh(&pkg, tref).unwrap();

    let mk_v = |pos: [f32; 3]| TerrainVertex {
        position: pos,
        normal: [0.0, 0.0, 1.0],
        uv: [0.0, 0.0],
        layer_weights: [1.0, 0.0, 0.0, 0.0],
        layer_indices: [0, 0, 0, 0],
    };
    ridge_mesh.vertices = vec![
        // Ridge quad (Z = +200, X in [-200, 0])
        mk_v([-200.0, -200.0, 200.0]),
        mk_v([0.0, -200.0, 200.0]),
        mk_v([0.0, 200.0, 200.0]),
        mk_v([-200.0, 200.0, 200.0]),
        // Valley quad (Z = 0, X in [0, 200])
        mk_v([0.0, -200.0, 0.0]),
        mk_v([200.0, -200.0, 0.0]),
        mk_v([200.0, 200.0, 0.0]),
        mk_v([0.0, 200.0, 0.0]),
    ];
    ridge_mesh.indices = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
    ridge_mesh.layers = vec![TerrainLayerInfo::new(
        0,
        "RidgeSnow",
        TerrainUvMapping::default(),
    )];

    let mut no_tex = |path: &str| -> Result<TextureAsset, String> { Err(format!("absent {path}")) };
    let renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        std::slice::from_ref(&ridge_mesh),
        &mut no_tex,
    )
    .unwrap();

    // Orthographic light-space projection looking straight down from Z = +400 to Z = -100:
    //   ndc.x = x / 400.0  (maps [-400, 400] -> [-1, 1], so ridge is in left-center, valley right-center, border empty)
    //   ndc.y = y / 400.0
    //   ndc.z = (400.0 - z) / 500.0  (Z=+200 -> depth 0.4, Z=0 -> depth 0.8, clear = 1.0)
    let light_vp = Mat4 {
        cols: [
            [1.0 / 400.0, 0.0, 0.0, 0.0],
            [0.0, 1.0 / 400.0, 0.0, 0.0],
            [0.0, 0.0, -1.0 / 500.0, 0.0],
            [0.0, 0.0, 400.0 / 500.0, 1.0],
        ],
    };

    let dim = 64u32;
    let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w10 terrain shadow map"),
        size: wgpu::Extent3d {
            width: dim,
            height: dim,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let shadow_view = shadow_tex.create_view(&Default::default());

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w10 terrain shadow pass encoder"),
    });
    renderer.draw_shadow_pass_into(&queue, &mut encoder, &shadow_view, &light_vp, true);
    queue.submit([encoder.finish()]);

    let depths = readback_depth_f32(&device, &queue, &shadow_tex, dim, dim);
    let bg_depth = depths[2 * dim as usize + 2]; // outside [-200, 200]
    let ridge_depth = depths[32 * dim as usize + 24]; // X = -100 (ridge at Z = +200 -> ~0.4)
    let valley_depth = depths[32 * dim as usize + 40]; // X = +100 (valley at Z = 0 -> ~0.8)

    assert!(
        (bg_depth - 1.0).abs() < 1e-4,
        "background outside terrain shadow footprint must stay at clear depth 1.0, got {bg_depth}"
    );
    assert!(
        (0.35..0.46).contains(&ridge_depth),
        "ridge texel (Z=+200) must write ~0.40 depth into shadow map, got {ridge_depth}"
    );
    assert!(
        (0.75..0.86).contains(&valley_depth),
        "valley texel (Z=0) must write ~0.80 depth into shadow map, got {valley_depth}"
    );
    assert!(
        ridge_depth + 0.30 < valley_depth,
        "elevated terrain ridge must be strictly closer to the sun than the valley: ridge={ridge_depth} valley={valley_depth}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}

#[test]
fn wave10_fog_disabled_passthrough_disjoint_slab_inv_ln2_and_indoor_sky_guard() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let wall_mesh = synthetic_quad_terrain(
        "Terrain_Wave10_FogAndSky",
        [
            [200.0, -150.0, -150.0],
            [200.0, 150.0, -150.0],
            [200.0, 150.0, 150.0],
            [200.0, -150.0, 150.0],
        ],
        [-1.0, 0.0, 0.0],
        "W10White_Dif",
    );
    let mut white_tex = |path: &str| -> Result<TextureAsset, String> {
        match path {
            "W10White_Dif" => Ok(solid_tex(path, [255, 255, 255, 255])),
            other => Err(format!("absent {other}")),
        }
    };
    let mut renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        std::slice::from_ref(&wall_mesh),
        &mut white_tex,
    )
    .unwrap();

    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let cam_u = TerrainCameraUniform {
        view_proj: cam.view_projection(32, 32).unwrap(),
        camera_pos: [0.0, 0.0, 0.0],
    };

    // 1. `FogParams::disabled()` passes linear HDR radiance cleanly (bit-exact with clear lighting).
    let mut sky_base = dark_lighting();
    sky_base.sky_upper = [0.05, 0.25, 0.90];
    sky_base.sky_lower = [0.04, 0.12, 0.40];
    let clear_rgba = renderer
        .capture(&device, &queue, (32, 32), &cam_u, &sky_base)
        .unwrap();
    let disabled_rgba = renderer
        .capture(
            &device,
            &queue,
            (32, 32),
            &cam_u,
            &sky_base.with_fog_params(&FogParams::disabled()),
        )
        .unwrap();
    assert_eq!(
        clear_rgba, disabled_rgba,
        "FogParams::disabled() must be a zero-cost bit-exact passthrough"
    );

    // 2. Standalone classic slab fog uses disjoint-slab `1/ln(2)` inscattering and sharp ceiling:
    //    - With `fog_height = -1000.0` (both eye Z=0 and center frag Z=0 strictly above ceiling),
    //      disjoint slab transmittance is exact 1.0 (bit-identical to clear!).
    //    - With `fog_height = +500.0` (both eye and frag inside slab), inscattering scales by
    //      `INV_LN2 * (1 - T) * fog_color` (brighter than unscaled `(1 - T) * fog_color`).
    let mut above_ceiling = dark_lighting();
    above_ceiling.fog_color = [0.25, 0.45, 0.70];
    above_ceiling.fog_start = 0.0;
    above_ceiling.fog_end = 1000.0;
    above_ceiling.fog_max_opacity = 1.0;
    above_ceiling.fog_height = -1000.0;
    above_ceiling.fog_density = 0.005;
    above_ceiling.fog_is_slab = true;
    above_ceiling.fog_extinction_distance = 10_000.0;
    let above_rgba = renderer
        .capture(&device, &queue, (32, 32), &cam_u, &above_ceiling)
        .unwrap();
    let above_px = &above_rgba[(16 * 32 + 16) * 4..][..4];
    assert_eq!(
        &above_px[..3],
        &[0, 0, 0],
        "classic slab fog above ceiling must have sharp cutoff (T = 1.0, zero taper), got {above_px:?}"
    );

    let mut inside_slab = above_ceiling;
    inside_slab.fog_height = 500.0;
    // Also attach a second disjoint slab below Z = -200 to verify two-slab dispatch compiles & runs cleanly.
    inside_slab.fog_secondary = Some(FogLayerParams {
        color: [0.10, 0.20, 0.40],
        start: 0.0,
        max_opacity: 1.0,
        height: -200.0,
        height_falloff: 0.0,
        density: 0.004,
        is_slab: true,
        extinction_distance: 10_000.0,
    });
    let inside_rgba = renderer
        .capture(&device, &queue, (32, 32), &cam_u, &inside_slab)
        .unwrap();
    let inside_px = &inside_rgba[(16 * 32 + 16) * 4..][..4];
    // For dist=200, density=0.005: T = (1 - 0.005)^200 ~= 0.36696.
    // INV_LN2 * (1 - T) * [0.25, 0.45, 0.70] ~= [0.228, 0.411, 0.639] linear -> sRGB ~[131, 172, 209].
    assert!(
        inside_px[2] >= 195 && inside_px[0] >= 115,
        "classic slab fog inside slab must apply INV_LN2 inscattering (~[131,172,209] sRGB), got {inside_px:?}"
    );

    // 3. Fallback indoor `sun_occluded` `sky_hemi_lm` guard tames outdoor cobalt-blue bleed.
    let outdoor_px = &clear_rgba[(16 * 32 + 16) * 4..][..4];
    assert!(
        outdoor_px[2] > outdoor_px[0].saturating_add(90),
        "outdoor cobalt-blue SkyLight should strongly dominate blue channel, got {outdoor_px:?}"
    );
    renderer.set_sun_occluded(true);
    assert!(renderer.sun_occluded());
    let indoor_rgba = renderer
        .capture(&device, &queue, (32, 32), &cam_u, &sky_base)
        .unwrap();
    let indoor_px = &indoor_rgba[(16 * 32 + 16) * 4..][..4];
    let outdoor_blue_excess = outdoor_px[2].saturating_sub(outdoor_px[0]);
    let indoor_blue_excess = indoor_px[2].saturating_sub(indoor_px[0]);
    assert!(
        indoor_px[2] < outdoor_px[2] && indoor_blue_excess * 2 < outdoor_blue_excess,
        "sun_occluded indoor SkyLight guard must tame outdoor cobalt-blue bleed: outdoor={outdoor_px:?} indoor={indoor_px:?}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}
