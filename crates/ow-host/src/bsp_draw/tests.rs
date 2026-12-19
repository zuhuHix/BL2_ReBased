//! Synthetic CPU packing tests and an `#[ignore]` offscreen `wgpu` smoke test for
//! `ow_host::bsp_draw` (AGENTS.md rule 9: invented values only).

use super::*;
use crate::camera::FlyCamera;
use crate::executor::block_on;
use ow_assets::bsp::{
    BspBatchOptions, BspSurfaceBatch, BspVertex, ModelPrefixPolicy, build_surface_batches,
    decode_model_native,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

fn read_f32(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn synthetic_batch(vertices: Vec<BspVertex>, indices: Vec<u32>, two_sided: bool) -> BspSurfaceBatch {
    let mut b = BspSurfaceBatch::from_test_parts(vertices, indices, two_sided);
    b.material_path = Some("Mat.SynthWall".into());
    b
}

trait TestBatchExt {
    fn from_test_parts(vertices: Vec<BspVertex>, indices: Vec<u32>, two_sided: bool) -> Self;
}

impl TestBatchExt for BspSurfaceBatch {
    fn from_test_parts(vertices: Vec<BspVertex>, indices: Vec<u32>, two_sided: bool) -> Self {
        // Construct through the public `ow_assets::bsp` decoder + batch builder for a valid base,
        // then populate synthetic fields for packing tests.
        let model = build_wall_model(false);
        let mut batch = build_surface_batches(&model, &BspBatchOptions::default())
            .unwrap()
            .remove(0);
        batch.vertices = vertices;
        batch.indices = indices;
        batch.two_sided = two_sided;
        batch
    }
}

fn f32s(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn i32s(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn u32s(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn bulk(stride: u32, rows: &[Vec<u8>]) -> Vec<u8> {
    let mut out = u32s(&[stride, rows.len() as u32]);
    for r in rows {
        out.extend_from_slice(r);
    }
    out
}

/// Builds a synthetic vertical BSP wall at `x = 200` facing `-X` (toward a camera at the origin
/// looking along `+X`), or facing `+X` (away from the camera) when `face_away` is true.
fn build_wall_model(face_away: bool) -> ow_assets::bsp::BspModel {
    // Camera at (0,0,0) looks along +X. Wall spans Y in [-150, 150], Z in [-150, 150] at X = 200.
    let (points, plane, normal_vec) = if !face_away {
        // Native BSP order has cross(p1-p0, p2-p0) along -X (same as outward normal (-1,0,0)).
        (
            [
                [200.0f32, -150.0, -150.0],
                [200.0, -150.0, 150.0],
                [200.0, 150.0, 150.0],
                [200.0, 150.0, -150.0],
            ],
            [-1.0f32, 0.0, 0.0, -200.0],
            [-1.0f32, 0.0, 0.0],
        )
    } else {
        // Outward normal (+1,0,0), facing away from camera at origin.
        (
            [
                [200.0f32, -150.0, -150.0],
                [200.0, 150.0, -150.0],
                [200.0, 150.0, 150.0],
                [200.0, -150.0, 150.0],
            ],
            [1.0f32, 0.0, 0.0, 200.0],
            [1.0f32, 0.0, 0.0],
        )
    };

    let mut raw = vec![0u8; 28];
    raw.extend_from_slice(&bulk(
        12,
        &[
            f32s(&normal_vec),
            f32s(&[0.0, 1.0, 0.0]),
            f32s(&[0.0, 0.0, -1.0]),
        ],
    ));
    let pt_rows: Vec<Vec<u8>> = points.iter().map(|p| f32s(p)).collect();
    raw.extend_from_slice(&bulk(12, &pt_rows));

    let mut node = f32s(&plane);
    node.extend_from_slice(&i32s(&[
        0,
        0,
        0,
        0,
        0,
        -1,
        -1,
        -1,
        -1,
        (4u32 << 16) as i32,
        -1,
        -1,
    ]));
    raw.extend_from_slice(&bulk(64, &[node]));
    raw.extend_from_slice(&i32s(&[2]));

    let mut surf = i32s(&[1, 0, 0, 0, 1, 2, 0, 0]);
    surf.extend_from_slice(&f32s(&plane));
    surf.extend_from_slice(&i32s(&[0, 0, 0]));
    raw.extend_from_slice(&u32s(&[1]));
    raw.extend_from_slice(&surf);

    let verts: Vec<Vec<u8>> = (0..4)
        .map(|i| {
            let mut v = i32s(&[i, -1]);
            v.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 0.0]));
            v
        })
        .collect();
    raw.extend_from_slice(&bulk(24, &verts));

    decode_model_native(
        &raw,
        2,
        "Model_Wall".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some("Mat.Wall".into())),
    )
    .unwrap()
}

/// Builds a synthetic `TextureAsset` through `PackageBuilder` + `ow_assets::texture::read_texture`
/// (`PF_A8R8G8B8`, stored BGRA in package and decoded to RGBA).
fn solid_texture(rgba: [u8; 4], sizes: &[u32]) -> TextureAsset {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_A8R8G8B8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[sizes.len() as u32]));
    let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
    for &size in sizes {
        let bytes = size * size * 4;
        payload.extend(words(&[0, bytes, bytes, 0]));
        for _ in 0..(size * size) {
            payload.extend_from_slice(&bgra);
        }
        payload.extend(words(&[size, size]));
    }
    b.add_export(class, "SynthTex", payload);
    let package = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

#[test]
fn packs_valid_bsp_batch_and_rejects_corrupt_inputs() {
    let model = build_wall_model(false);
    let batch = build_surface_batches(&model, &BspBatchOptions::default())
        .unwrap()
        .remove(0);

    let packed = pack_batch_buffers(0, &batch).unwrap();
    assert_eq!(packed.vertex_count, 4);
    assert_eq!(packed.index_count, 6);
    assert_eq!(packed.vertex_bytes.len(), 4 * BSP_VERTEX_BYTES);
    assert_eq!(packed.index_bytes.len(), 6 * 4);
    assert_eq!(read_f32(&packed.vertex_bytes, 0), 200.0);
    assert_eq!(read_f32(&packed.vertex_bytes, 4), -150.0);
    assert_eq!(read_f32(&packed.vertex_bytes, 8), -150.0);
    assert_eq!(read_f32(&packed.vertex_bytes, 12), -1.0);

    // Non-triangle index count rejected.
    let bad_len = synthetic_batch(batch.vertices.clone(), vec![0, 1], false);
    assert_eq!(
        pack_batch_buffers(3, &bad_len),
        Err(BspDrawError::NonTriangleIndices {
            batch: 3,
            index_count: 2
        })
    );

    // Out-of-range index rejected.
    let bad_idx = synthetic_batch(batch.vertices.clone(), vec![0, 1, 9], false);
    assert_eq!(
        pack_batch_buffers(1, &bad_idx),
        Err(BspDrawError::IndexOutOfRange {
            batch: 1,
            index: 9,
            vertex_count: 4
        })
    );

    // Non-finite vertex rejected.
    let mut bad_verts = batch.vertices.clone();
    bad_verts[2].uv[0] = f32::NAN;
    let bad_nan = synthetic_batch(bad_verts, batch.indices.clone(), false);
    assert_eq!(
        pack_batch_buffers(0, &bad_nan),
        Err(BspDrawError::NonFiniteVertex {
            batch: 0,
            vertex: 2
        })
    );
}

#[test]
fn packs_camera_lighting_and_material_uniforms_with_validation() {
    let cam = BspCameraUniform::new(Mat4::IDENTITY, [10.0, -20.0, 30.0]);
    let cam_bytes = pack_camera_uniform(&cam).unwrap();
    assert_eq!(cam_bytes.len(), CAMERA_UNIFORM_BYTES);
    assert_eq!(read_f32(&cam_bytes, 0), 1.0);
    assert_eq!(read_f32(&cam_bytes, 64), 10.0);
    assert_eq!(read_f32(&cam_bytes, 68), -20.0);
    assert_eq!(read_f32(&cam_bytes, 72), 30.0);

    let bad_cam = BspCameraUniform::new(Mat4::IDENTITY, [f32::INFINITY, 0.0, 0.0]);
    assert_eq!(pack_camera_uniform(&bad_cam), Err(BspDrawError::NonFiniteCamera));

    let fog = BspFogParams::linear([0.2, 0.3, 0.4], 100.0, 500.0, 0.75);
    let light = BspLightingUniform::from_scene_lighting(&Lighting::viewer(), fog);
    let light_bytes = pack_lighting_uniform(&light).unwrap();
    assert_eq!(light_bytes.len(), LIGHTING_UNIFORM_BYTES);
    assert_eq!(read_f32(&light_bytes, 64), 0.2);
    assert_eq!(read_f32(&light_bytes, 76), 0.75);
    assert_eq!(read_f32(&light_bytes, 80), 1.0);
    assert_eq!(read_f32(&light_bytes, 84), 100.0);
    assert_eq!(read_f32(&light_bytes, 88), 500.0);

    let mut bad_fog = light;
    bad_fog.fog.density = 1.5;
    assert!(matches!(
        pack_lighting_uniform(&bad_fog),
        Err(BspDrawError::InvalidLighting(_))
    ));
    let mut inverted_fog = light;
    inverted_fog.fog.start = 600.0;
    inverted_fog.fog.end = 200.0;
    assert!(matches!(
        pack_lighting_uniform(&inverted_fog),
        Err(BspDrawError::InvalidLighting(_))
    ));
    let mut bad_exp = light;
    bad_exp.exposure = -0.1;
    assert!(matches!(
        pack_lighting_uniform(&bad_exp),
        Err(BspDrawError::InvalidLighting(_))
    ));

    let mat_bytes = pack_material_uniform([0.5, 0.75, 1.0], 0.8).unwrap();
    assert_eq!(mat_bytes.len(), MATERIAL_UNIFORM_BYTES);
    assert_eq!(read_f32(&mat_bytes, 0), 0.5);
    assert_eq!(read_f32(&mat_bytes, 12), 0.8);
    assert!(matches!(
        pack_material_uniform([-1.0, 1.0, 1.0], 1.0),
        Err(BspDrawError::InvalidMaterial(_))
    ));
    assert!(matches!(
        pack_material_uniform([1.0, 1.0, 1.0], f32::NAN),
        Err(BspDrawError::InvalidMaterial(_))
    ));
}

#[test]
fn usable_mip_chain_filters_oversized_and_corrupt_mips() {
    let tex = solid_texture([255, 255, 255, 255], &[4, 2, 1]);
    assert_eq!(usable_mip_chain(&tex, 4), vec![0, 1, 2]);
    assert_eq!(usable_mip_chain(&tex, 2), vec![1, 2]);

    // Mismatched byte length stops cleanly instead of panicking on upload.
    let mut bad = solid_texture([255, 255, 255, 255], &[2]);
    bad.mips[0].rgba.truncate(4);
    assert!(usable_mip_chain(&bad, 256).is_empty());
}

type Errors = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

fn headless() -> Option<(wgpu::Device, wgpu::Queue, Errors)> {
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
    let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&errors);
    device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn render_offscreen(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &BspRenderer,
    camera: &BspCameraUniform,
    lighting: &BspLightingUniform,
    size: (u32, u32),
) -> Vec<u8> {
    let (width, height) = size;
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("bsp smoke color"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: renderer.format(),
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("bsp smoke depth"),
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
    let color_view = color.create_view(&Default::default());
    let depth_view = depth.create_view(&Default::default());

    let row = u64::from(width) * 4;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("bsp smoke readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("bsp smoke"),
    });
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bsp smoke pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.05,
                        g: 0.10,
                        b: 0.80,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        renderer.draw(&mut pass, camera, lighting).unwrap();
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &color,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(u32::try_from(padded).unwrap()),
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
    let done = std::sync::Arc::new(std::sync::Mutex::new(None));
    let done_cb = std::sync::Arc::clone(&done);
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

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn offscreen_wgpu_smoke_draws_front_wall_culls_back_and_applies_fog() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no GPU adapter, not even the software fallback");
    };

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(32, 32).unwrap();
    let cam_uniform = BspCameraUniform::new(vp, cam.position);

    // 1. Front-facing wall at x = 200 with a red diffuse + flat normal map renders red at center.
    let front_batches = build_surface_batches(&build_wall_model(false), &BspBatchOptions::default())
        .unwrap();
    let renderer = BspRenderer::from_batches(&device, &queue, format, &front_batches, |_| {
        BspMaterialInput::new(
            Some(solid_texture([230, 30, 30, 255], &[2, 1])),
            Some(solid_texture(FLAT_NORMAL, &[2, 1])),
            [1.0, 1.0, 1.0],
        )
    })
    .unwrap();
    assert_eq!(renderer.batch_count(), 1);
    assert_eq!(renderer.triangle_count(), 2);
    assert_eq!(renderer.stats().diffuse_textures, 1);
    assert_eq!(renderer.stats().normal_maps, 1);

    let mut lighting = BspLightingUniform::viewer();
    lighting.sun_direction = [-1.0, 0.0, 0.0]; // shining directly onto the -X wall
    let rgba = render_offscreen(&device, &queue, &renderer, &cam_uniform, &lighting, (32, 32));
    let center = &rgba[(16 * 32 + 16) * 4..][..4];
    assert!(
        center[0] > 150 && center[2] < 80,
        "front-facing BSP wall should draw red at center, got {center:?}"
    );

    // 2. Enabling strong green fog at distance 200 uu shifts the center pixel toward green.
    let mut foggy = lighting;
    foggy.fog = BspFogParams::linear([0.05, 0.85, 0.05], 50.0, 150.0, 1.0);
    let rgba_fog = render_offscreen(&device, &queue, &renderer, &cam_uniform, &foggy, (32, 32));
    let center_fog = &rgba_fog[(16 * 32 + 16) * 4..][..4];
    assert!(
        center_fog[1] > 180 && center_fog[0] < 100,
        "full green fog should dominate at 200 uu, got {center_fog:?}"
    );

    // 3. Back-facing one-sided wall is culled (blue clear remains); two-sided draws fallback grey.
    let mut back_batches =
        build_surface_batches(&build_wall_model(true), &BspBatchOptions::default()).unwrap();
    let culled_renderer =
        BspRenderer::from_batches(&device, &queue, format, &back_batches, |_| {
            BspMaterialInput::fallback_neutral()
        })
        .unwrap();
    let rgba_culled = render_offscreen(
        &device,
        &queue,
        &culled_renderer,
        &cam_uniform,
        &lighting,
        (32, 32),
    );
    let center_culled = &rgba_culled[(16 * 32 + 16) * 4..][..4];
    assert!(
        center_culled[2] > 180 && center_culled[0] < 100,
        "back-facing one-sided BSP wall should be culled to blue clear, got {center_culled:?}"
    );

    back_batches[0].two_sided = true;
    let two_sided_renderer =
        BspRenderer::from_batches(&device, &queue, format, &back_batches, |_| {
            BspMaterialInput::fallback_neutral()
        })
        .unwrap();
    assert_eq!(two_sided_renderer.stats().fallback_diffuse_batches, 1);
    let rgba_two = render_offscreen(
        &device,
        &queue,
        &two_sided_renderer,
        &cam_uniform,
        &lighting,
        (32, 32),
    );
    let center_two = &rgba_two[(16 * 32 + 16) * 4..][..4];
    assert!(
        (i32::from(center_two[0]) - i32::from(center_two[2])).abs() < 8,
        "two-sided fallback BSP wall should render neutral grey, got {center_two:?}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}

#[test]
fn bsp_uniforms_pack_shared_fog_params_and_rim_color() {
    let fog = crate::render::FogParams::height_fog(
        [0.60, 0.80, 1.05],
        1_200.0,
        1.35e-4,
        9_836.0,
        0.000_15,
        0.86,
        0.45,
    );
    let bsp_fog = BspFogParams::from_fog_params(&fog);
    assert_eq!(bsp_fog.color, fog.color);
    assert_eq!(bsp_fog.exp_density, fog.density);
    assert_eq!(bsp_fog.density, fog.max_opacity);

    let light = BspLightingUniform::from_scene_lighting(&Lighting::viewer(), bsp_fog)
        .with_rim_color(Some([0.47, 0.586, 0.828]));
    let bytes = pack_lighting_uniform(&light).unwrap();
    assert_eq!(bytes.len(), LIGHTING_UNIFORM_BYTES);
    assert!((read_f32(&bytes, 112) - 0.47).abs() < 1e-6);
    assert!((read_f32(&bytes, 116) - 0.586).abs() < 1e-6);
    assert!((read_f32(&bytes, 120) - 0.828).abs() < 1e-6);
    assert!((read_f32(&bytes, 124) - crate::render::DEFAULT_RIM_COLOR_BLEND).abs() < 1e-6);

    let bad = light.with_rim_color(Some([0.5, f32::INFINITY, 0.5]));
    assert!(matches!(
        pack_lighting_uniform(&bad),
        Err(BspDrawError::InvalidLighting(_))
    ));
}

/// Builds a synthetic `PF_DXT1` or `PF_DXT5` `GpuTexture` through `PackageBuilder` +
/// `ow_assets::texture::read_texture_for_gpu`.
fn synthetic_bc_gpu_texture(
    name: &str,
    format_name: &str,
    mips: &[(&[u8], u32, u32)],
) -> GpuTexture {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname(format_name, 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[mips.len() as u32]));
    for &(data, w, h) in mips {
        let len = data.len() as u32;
        payload.extend(words(&[0, len, len, 0]));
        payload.extend_from_slice(data);
        payload.extend(words(&[w, h]));
    }
    b.add_export(class, name, payload);
    let package = Package::from_decoded(Default::default(), "synth_bc".into(), b.build()).unwrap();
    ow_assets::texture::read_texture_for_gpu(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

fn headless_with_bc() -> Option<(wgpu::Device, wgpu::Queue, Errors)> {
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
    if !adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        return None;
    }
    let desc = wgpu::DeviceDescriptor {
        required_features: wgpu::Features::TEXTURE_COMPRESSION_BC,
        ..Default::default()
    };
    let (device, queue) = block_on(adapter.request_device(&desc)).ok()?;
    let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&errors);
    device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn make_quad_batch(
    positions: [[f32; 3]; 4],
    normal: [f32; 3],
    uvs: [[f32; 2]; 4],
    two_sided: bool,
) -> BspSurfaceBatch {
    let base = build_surface_batches(&build_wall_model(false), &BspBatchOptions::default())
        .unwrap()
        .remove(0);
    let mut b = base;
    b.vertices = (0..4)
        .map(|i| {
            let mut v = b.vertices[0];
            v.position = positions[i];
            v.normal = normal;
            v.uv = uvs[i];
            v
        })
        .collect();
    // Reverse-UE3 CCW winding facing normal.
    b.indices = vec![0, 2, 1, 0, 3, 2];
    b.two_sided = two_sided;
    b.node_indices = vec![0];
    b
}

#[test]
fn bsp_frustum_extraction_reverse_z_infinite_and_finite_culls_without_false_culls() {
    use crate::frame::{perspective_reverse_z, view_matrix};

    // Infinite reverse-Z camera at origin looking along +X (Y right, Z up).
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp_inf = cam.view_projection(1280, 720).unwrap();
    let f_inf = extract_frustum(&vp_inf);

    // In-frustum AABB passes.
    let in_front = BspAabb {
        min: [200.0, -50.0, -50.0],
        max: [300.0, 50.0, 50.0],
    };
    assert!(in_front.intersects_frustum(&f_inf));

    // Very distant AABB MUST NOT false-cull under infinite reverse-Z!
    let very_far = BspAabb {
        min: [80_000.0, -200.0, -200.0],
        max: [82_000.0, 200.0, 200.0],
    };
    assert!(
        very_far.intersects_frustum(&f_inf),
        "infinite reverse-Z frustum must never false-cull distant geometry"
    );

    // Behind-camera AABB culls.
    let behind = BspAabb {
        min: [-500.0, -50.0, -50.0],
        max: [-200.0, 50.0, 50.0],
    };
    assert!(!behind.intersects_frustum(&f_inf));

    // Strictly off-left (-Y), off-right (+Y), off-bottom (-Z), off-top (+Z) cull.
    let off_left = BspAabb {
        min: [200.0, -2_000.0, -50.0],
        max: [300.0, -1_000.0, 50.0],
    };
    let off_right = BspAabb {
        min: [200.0, 1_000.0, -50.0],
        max: [300.0, 2_000.0, 50.0],
    };
    let off_bottom = BspAabb {
        min: [200.0, -50.0, -2_000.0],
        max: [300.0, 50.0, -1_000.0],
    };
    let off_top = BspAabb {
        min: [200.0, -50.0, 1_000.0],
        max: [300.0, 50.0, 2_000.0],
    };
    assert!(!off_left.intersects_frustum(&f_inf));
    assert!(!off_right.intersects_frustum(&f_inf));
    assert!(!off_bottom.intersects_frustum(&f_inf));
    assert!(!off_top.intersects_frustum(&f_inf));

    // Partially overlapping AABB straddling the left frustum edge passes.
    let overlapping = BspAabb {
        min: [200.0, -2_000.0, -50.0],
        max: [300.0, 0.0, 50.0],
    };
    assert!(overlapping.intersects_frustum(&f_inf));

    // Finite reverse-Z frustum (near = 10, far = 5_000) culls both before near and past far,
    // while passing AABBs inside or straddling the near/far planes.
    let view = view_matrix([0.0, 0.0, 0.0], Rotator::default()).unwrap();
    let proj_fin = perspective_reverse_z(90.0, 16.0 / 9.0, 10.0, 5_000.0).unwrap();
    let vp_fin = proj_fin.mul(&view);
    let f_fin = extract_frustum(&vp_fin);

    assert!(in_front.intersects_frustum(&f_fin));
    let before_near = BspAabb {
        min: [-50.0, -10.0, -10.0],
        max: [5.0, 10.0, 10.0],
    };
    assert!(!before_near.intersects_frustum(&f_fin));
    let straddling_near = BspAabb {
        min: [-50.0, -10.0, -10.0],
        max: [50.0, 10.0, 10.0],
    };
    assert!(straddling_near.intersects_frustum(&f_fin));
    let past_far = BspAabb {
        min: [6_000.0, -50.0, -50.0],
        max: [7_000.0, 50.0, 50.0],
    };
    assert!(!past_far.intersects_frustum(&f_fin));

    // Non-finite view_proj degrades conservatively (never false-culls).
    let mut bad_vp = vp_inf;
    bad_vp.cols[0][0] = f32::NAN;
    let f_bad = extract_frustum(&bad_vp);
    assert!(behind.intersects_frustum(&f_bad));
}

#[test]
fn bsp_spatial_clustering_splits_large_multi_polygon_batch_with_tight_aabbs() {
    let template = build_surface_batches(&build_wall_model(false), &BspBatchOptions::default())
        .unwrap()
        .remove(0);

    // 1. Small batch (< 4096 uu) stays a single cluster.
    let small_clusters = build_spatial_clusters(0, &template, None, None).unwrap();
    assert_eq!(small_clusters.len(), 1);
    assert_eq!(small_clusters[0].packed.index_count, 6);

    // 2. Large multi-polygon batch spanning 10_000 uu along X across 10 quads (20 triangles)
    //    splits into tight spatial clusters with exact triangle conservation.
    let mut large = template.clone();
    large.vertices.clear();
    large.indices.clear();
    large.node_indices.clear();
    for q in 0..10u32 {
        let x = (q as f32) * 1_100.0;
        let base = large.vertices.len() as u32;
        let pts = [
            [x, -100.0, 0.0],
            [x + 200.0, -100.0, 0.0],
            [x + 200.0, 100.0, 0.0],
            [x, 100.0, 0.0],
        ];
        for p in pts {
            let mut v = template.vertices[0];
            v.position = p;
            v.normal = [0.0, 0.0, 1.0];
            v.uv = [0.0, 0.0];
            large.vertices.push(v);
        }
        large.indices.extend_from_slice(&[
            base,
            base + 2,
            base + 1,
            base,
            base + 3,
            base + 2,
        ]);
        large.node_indices.push(q as usize);
    }

    let clusters = build_spatial_clusters(0, &large, None, None).unwrap();
    assert!(
        clusters.len() >= 4,
        "expected oversized 10_000 uu batch to split into >=4 spatial clusters, got {}",
        clusters.len()
    );
    let total_tris: u32 = clusters.iter().map(|c| c.packed.index_count / 3).sum();
    assert_eq!(total_tris, 20, "clustering must preserve every triangle");
    for c in &clusters {
        assert!(c.bounds.is_valid());
        assert!(
            c.bounds.max_extent() < 3_000.0,
            "each spatial cluster AABB must be tight, got extent {:?}",
            c.bounds.extent()
        );
    }

    // Camera at x = 5000 looking +X culls clusters strictly behind x = 5000 and keeps ones ahead.
    let cam = FlyCamera::at([5_000.0, 0.0, 100.0], Rotator::default());
    let f = extract_frustum(&cam.view_projection(1280, 720).unwrap());
    let visible = clusters.iter().filter(|c| c.bounds.intersects_frustum(&f)).count();
    let culled = clusters.len() - visible;
    assert!(visible > 0 && culled > 0, "expected partial culling: visible={visible} culled={culled}");
}

#[test]
fn bsp_texture_dedup_keys_and_bc_mip_chain_validate_format_and_alignment() {
    let red_a = solid_texture([220, 40, 40, 255], &[4, 2, 1]);
    let red_b = solid_texture([220, 40, 40, 255], &[4, 2, 1]);
    let blue = solid_texture([40, 40, 220, 255], &[4, 2, 1]);

    let key_a_srgb = rgba_texture_cache_key(&red_a, 1024, true).unwrap();
    let key_b_srgb = rgba_texture_cache_key(&red_b, 1024, true).unwrap();
    let key_a_lin = rgba_texture_cache_key(&red_a, 1024, false).unwrap();
    let key_blue = rgba_texture_cache_key(&blue, 1024, true).unwrap();

    assert_eq!(key_a_srgb, key_b_srgb, "identical textures must share 1 cache key");
    assert_ne!(key_a_srgb, key_a_lin, "sRGB and linear views must not collide");
    assert_ne!(key_a_srgb, key_blue, "distinct pixel payloads must not collide");

    // BC1 (PF_DXT1) and BC3 (PF_DXT5) cache keys & alignment validation.
    let red_bc1: [u8; 8] = [0x00, 0xf8, 0, 0, 0, 0, 0, 0];
    let red_bc1_8 = red_bc1.repeat(4);
    let GpuTexture::Compressed(bc1_a) = synthetic_bc_gpu_texture(
        "SynthBc1A",
        "PF_DXT1",
        &[(&red_bc1_8, 8, 8), (&red_bc1, 4, 4), (&red_bc1, 2, 2), (&red_bc1, 1, 1)],
    ) else {
        panic!("expected Compressed BC1");
    };
    let GpuTexture::Compressed(bc1_b) = synthetic_bc_gpu_texture(
        "SynthBc1B",
        "PF_DXT1",
        &[(&red_bc1_8, 8, 8), (&red_bc1, 4, 4), (&red_bc1, 2, 2), (&red_bc1, 1, 1)],
    ) else {
        panic!("expected Compressed BC1");
    };
    assert_eq!(usable_bc_mip_chain(&bc1_a, 4096), vec![0, 1, 2, 3]);
    assert!(
        usable_bc_mip_chain(&bc1_a, 2).is_empty(),
        "non-4x4-aligned base mip must return empty chain for RGBA fallback"
    );
    let k_bc1_a = bc_texture_cache_key(&bc1_a, 4096, true).unwrap();
    let k_bc1_b = bc_texture_cache_key(&bc1_b, 4096, true).unwrap();
    assert_eq!(k_bc1_a, k_bc1_b);
    assert_eq!(k_bc1_a.compressed_format, Some(1));
    assert_eq!(k_bc1_a.total_bytes, (32 + 8 + 8 + 8) as u64);

    let green_bc3: [u8; 16] = [0xff, 0xff, 0, 0, 0, 0, 0, 0, 0xe0, 0x07, 0, 0, 0, 0, 0, 0];
    let green_bc3_8 = green_bc3.repeat(4);
    let GpuTexture::Compressed(bc3) = synthetic_bc_gpu_texture(
        "SynthBc3",
        "PF_DXT5",
        &[(&green_bc3_8, 8, 8), (&green_bc3, 4, 4)],
    ) else {
        panic!("expected Compressed BC3");
    };
    let k_bc3 = bc_texture_cache_key(&bc3, 4096, true).unwrap();
    assert_eq!(k_bc3.compressed_format, Some(3));
    assert_ne!(k_bc1_a, k_bc3);
}

#[test]
fn bsp_lightmap_shadowmap_ao_uniform_sanitization_and_geometric_vertex_ao() {
    // 1. Lightmap & shadowmap uniform packing & validation.
    let lm = BspLightmapInput::from_rgba(
        Some(solid_texture([128, 200, 64, 255], &[2, 1])),
        None,
        [1.5, 1.2, 0.8],
        [0.4, 0.4, 0.4],
        [0.5, 0.25],
        [0.125, 0.375],
    );
    let sm_df = BspShadowmapInput::from_rgba(
        solid_texture([200, 200, 200, 255], &[2, 1]),
        [0.75, 0.5],
        [0.05, 0.10],
        false,
    );
    let lm_bytes = pack_lightmap_uniform(Some(&lm), Some(&sm_df), true, true).unwrap();
    assert_eq!(lm_bytes.len(), LIGHTMAP_UNIFORM_BYTES);
    assert_eq!(read_f32(&lm_bytes, 0), 0.5);
    assert_eq!(read_f32(&lm_bytes, 4), 0.25);
    assert_eq!(read_f32(&lm_bytes, 8), 0.125);
    assert_eq!(read_f32(&lm_bytes, 12), 0.375);
    assert_eq!(read_f32(&lm_bytes, 16), 0.75);
    assert_eq!(read_f32(&lm_bytes, 44), 2.0); // light_mode = texture lightmap
    assert_eq!(read_f32(&lm_bytes, 60), 2.0); // shadow_mode = distance field

    // Direct shadow factor sets shadow_mode = 1.0; missing textures cleanly disable modes.
    let sm_factor = BspShadowmapInput::from_rgba(
        solid_texture([200, 200, 200, 255], &[2, 1]),
        [1.0, 1.0],
        [0.0, 0.0],
        true,
    );
    let factor_bytes = pack_lightmap_uniform(Some(&lm), Some(&sm_factor), false, true).unwrap();
    assert_eq!(read_f32(&factor_bytes, 44), 0.0);
    assert_eq!(read_f32(&factor_bytes, 60), 1.0);

    // Reject negative / NaN lightmap scale and non-finite UV transform.
    let mut bad_lm = lm.clone();
    bad_lm.scale_0[0] = -0.25;
    assert!(matches!(
        pack_lightmap_uniform(Some(&bad_lm), None, true, false),
        Err(BspDrawError::InvalidLightmap(_))
    ));
    let mut bad_sm = sm_df.clone();
    bad_sm.uv_bias[1] = f32::NAN;
    assert!(matches!(
        pack_lightmap_uniform(None, Some(&bad_sm), false, true),
        Err(BspDrawError::InvalidLightmap(_))
    ));

    // Material AO strength validation & packing.
    let mat_ao = pack_material_uniform_full([1.0, 1.0, 1.0], 0.5, true, 0.65).unwrap();
    assert_eq!(read_f32(&mat_ao, 16), 1.0);
    assert!((read_f32(&mat_ao, 20) - 0.65).abs() < 1e-6);
    assert!(matches!(
        pack_material_uniform_full([1.0, 1.0, 1.0], 0.5, false, 1.5),
        Err(BspDrawError::InvalidMaterial(_))
    ));
    assert!(matches!(
        pack_material_uniform_full([1.0, 1.0, 1.0], 0.5, false, f32::NAN),
        Err(BspDrawError::InvalidMaterial(_))
    ));

    // Vertex packing with custom lightmap UVs and AO (44-byte stride).
    assert_eq!(BSP_VERTEX_BYTES, 44);
    let wall = build_surface_batches(&build_wall_model(false), &BspBatchOptions::default())
        .unwrap()
        .remove(0);
    let custom_uvs = [[0.1, 0.2], [0.3, 0.4], [0.5, 0.6], [0.7, 0.8]];
    let custom_ao = [0.6, 0.7, 0.8, 1.0];
    let packed = pack_batch_buffers_with_lighting(0, &wall, Some(&custom_uvs), Some(&custom_ao))
        .unwrap();
    assert_eq!(packed.vertex_bytes.len(), 4 * BSP_VERTEX_BYTES);
    assert!((read_f32(&packed.vertex_bytes, 32) - 0.1).abs() < 1e-6);
    assert!((read_f32(&packed.vertex_bytes, 36) - 0.2).abs() < 1e-6);
    assert!((read_f32(&packed.vertex_bytes, 40) - 0.6).abs() < 1e-6);
    assert!(matches!(
        pack_batch_buffers_with_lighting(0, &wall, Some(&[[0.0, 0.0]]), None),
        Err(BspDrawError::InvalidLightmap(_))
    ));

    // 2. Geometric vertex AO: isolated wall = 1.0, concave indoor room corner + ceiling < 0.85.
    let isolated_ao = compute_bsp_vertex_ao(&[&wall]);
    assert_eq!(isolated_ao[0], vec![1.0; 4]);

    let floor = make_quad_batch(
        [
            [0.0, 0.0, 0.0],
            [400.0, 0.0, 0.0],
            [400.0, 400.0, 0.0],
            [0.0, 400.0, 0.0],
        ],
        [0.0, 0.0, 1.0],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        false,
    );
    let back_wall = make_quad_batch(
        [
            [0.0, 0.0, 0.0],
            [0.0, 400.0, 0.0],
            [0.0, 400.0, 256.0],
            [0.0, 0.0, 256.0],
        ],
        [1.0, 0.0, 0.0],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        false,
    );
    let ceiling = make_quad_batch(
        [
            [0.0, 0.0, 256.0],
            [0.0, 400.0, 256.0],
            [400.0, 400.0, 256.0],
            [400.0, 0.0, 256.0],
        ],
        [0.0, 0.0, -1.0],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        false,
    );
    let room_ao = compute_bsp_vertex_ao(&[&floor, &back_wall, &ceiling]);
    // Floor vertex 0 touches the perpendicular back_wall AND sits under the ceiling.
    assert!(
        room_ao[0][0] < 0.80 && room_ao[0][0] >= MIN_VERTEX_AO,
        "concave indoor floor-wall corner under ceiling should be grounded: {:?}",
        room_ao[0]
    );
    // Floor vertex 1 is away from back_wall (x=400) so it has higher AO than crease vertex 0,
    // yet still darkened below 1.0 by the overhead ceiling!
    assert!(
        room_ao[0][1] > room_ao[0][0] && room_ao[0][1] < 0.95,
        "open center under ceiling should be lighter than corner crease yet darker than open sky: {:?}",
        room_ao[0]
    );

    // 3. WGSL shader layout invariants for baked lightmap/shadowmap bindings.
    assert!(SHADER.contains("@group(2) @binding(0) var lm_coeff_0: texture_2d<f32>;"));
    assert!(SHADER.contains("@group(2) @binding(1) var lm_coeff_1: texture_2d<f32>;"));
    assert!(SHADER.contains("@group(2) @binding(2) var shadow_map: texture_2d<f32>;"));
    assert!(SHADER.contains("@group(2) @binding(4) var<uniform> bsp_lightmap: BspLightmapUniform;"));
    assert!(SHADER.contains("if (has_lm && is_static_baked)"));
    assert!(SHADER.contains("const DISTANCE_FIELD_HALF_WIDTH: f32 = 0.05;"));
    assert_eq!(BSP_DISTANCE_FIELD_HALF_WIDTH, crate::render::DISTANCE_FIELD_HALF_WIDTH);
}

#[test]
fn bsp_gpu_lightmap_shadowmap_texture_dedup_bc_and_frustum_culling() {
    let Some((device, queue, errors)) = headless() else {
        return;
    };

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(32, 32).unwrap();
    let cam_u = BspCameraUniform::new(vp, cam.position);
    let dark_light = BspLightingUniform {
        sun_direction: [-1.0, 0.0, 0.0],
        sun_color: [0.0, 0.0, 0.0],
        sky_upper: [0.0, 0.0, 0.0],
        sky_lower: [0.0, 0.0, 0.0],
        exposure: 1.0,
        fog: BspFogParams::disabled(),
        rim_color: None,
    };

    // 1. Baked lightmap illuminates wall in pitch-dark sky/sun, skips baked static lights,
    //    and accepts runtime dynamic lights.
    let wall_batches =
        build_surface_batches(&build_wall_model(false), &BspBatchOptions::default()).unwrap();
    let lm_tex = solid_texture([40, 220, 40, 255], &[2, 1]);
    let mut lm_renderer = BspRenderer::from_batches(&device, &queue, format, &wall_batches, |_| {
        BspMaterialInput::new(Some(solid_texture([255, 255, 255, 255], &[2, 1])), None, [1.0; 3])
            .with_lightmap(BspLightmapInput::from_rgba(
                Some(lm_tex.clone()),
                None,
                [0.45, 0.45, 0.45],
                [0.0; 3],
                [1.0, 1.0],
                [0.0, 0.0],
            ))
            .with_lightmap_uvs(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])
    })
    .unwrap();
    assert_eq!(lm_renderer.stats().lightmap_textures, 1);

    let rgba_lm = render_offscreen(&device, &queue, &lm_renderer, &cam_u, &dark_light, (32, 32));
    let px_lm = &rgba_lm[(16 * 32 + 16) * 4..][..4];
    assert!(
        px_lm[1] > 140 && px_lm[1] > px_lm[0].saturating_add(60),
        "baked green lightmap must illuminate BSP wall cleanly: got {px_lm:?}"
    );

    // Baked static point light must NOT double-light a lightmapped BSP surface.
    let mut static_lamp = crate::lighting::DynamicLight::point(
        "SynthStaticBspLamp",
        [120.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        4.0,
        500.0,
    );
    static_lamp.is_static_baked = true;
    lm_renderer.set_dynamic_lights(&queue, &[static_lamp]);
    let rgba_static = render_offscreen(&device, &queue, &lm_renderer, &cam_u, &dark_light, (32, 32));
    assert_eq!(
        rgba_lm, rgba_static,
        "baked static dynamic light must skip lightmapped BSP surfaces"
    );

    // True runtime dynamic light still illuminates the lightmapped BSP surface.
    let dyn_lamp = crate::lighting::DynamicLight::point(
        "SynthRuntimeBspLamp",
        [120.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        4.0,
        500.0,
    );
    lm_renderer.set_dynamic_lights(&queue, &[dyn_lamp]);
    let rgba_dyn = render_offscreen(&device, &queue, &lm_renderer, &cam_u, &dark_light, (32, 32));
    let px_dyn = &rgba_dyn[(16 * 32 + 16) * 4..][..4];
    assert!(
        px_dyn[0] > px_lm[0].saturating_add(40),
        "runtime dynamic light must illuminate lightmapped BSP: lm={px_lm:?} dyn={px_dyn:?}"
    );

    // 2. Baked shadowmap (distance-field smoothstep & direct factor) gates direct sunlight.
    let mut sun_only = dark_light;
    sun_only.sun_color = [1.0, 1.0, 1.0];
    let mk_shadow_renderer = |shadow_val: u8, shadow_factor: bool| {
        BspRenderer::from_batches(&device, &queue, format, &wall_batches, |_| {
            BspMaterialInput::new(Some(solid_texture([255, 255, 255, 255], &[2, 1])), None, [1.0; 3])
                .with_shadowmap(BspShadowmapInput::from_rgba(
                    solid_texture([shadow_val, shadow_val, shadow_val, 255], &[2, 1]),
                    [1.0, 1.0],
                    [0.0, 0.0],
                    shadow_factor,
                ))
        })
        .unwrap()
    };
    let r_lit = mk_shadow_renderer(255, false);
    let r_dark = mk_shadow_renderer(0, false);
    let r_mid = mk_shadow_renderer(128, false);
    assert_eq!(r_lit.stats().shadowmap_textures, 1);
    let px_lit = render_offscreen(&device, &queue, &r_lit, &cam_u, &sun_only, (32, 32))
        [(16 * 32 + 16) * 4..][..4]
        .to_vec();
    let px_dark = render_offscreen(&device, &queue, &r_dark, &cam_u, &sun_only, (32, 32))
        [(16 * 32 + 16) * 4..][..4]
        .to_vec();
    let px_mid = render_offscreen(&device, &queue, &r_mid, &cam_u, &sun_only, (32, 32))
        [(16 * 32 + 16) * 4..][..4]
        .to_vec();
    assert!(px_lit[0] > 150, "lit shadowmap should pass direct sun: {px_lit:?}");
    assert_eq!(&px_dark[..3], &[0, 0, 0], "shadowed shadowmap must block direct sun: {px_dark:?}");
    assert!(
        px_mid[0] > 80 && px_mid[0] < px_lit[0],
        "distance-field shadowmap mid-value should produce smooth penumbra: mid={px_mid:?} lit={px_lit:?}"
    );

    // 3. GPU Texture deduplication across 4 BSP batches sharing identical diffuse & normal maps.
    let shared_batches = vec![
        wall_batches[0].clone(),
        wall_batches[0].clone(),
        wall_batches[0].clone(),
        wall_batches[0].clone(),
    ];
    let shared_dif = solid_texture([220, 60, 60, 255], &[2, 1]);
    let shared_nrm = solid_texture(FLAT_NORMAL, &[2, 1]);
    let dedup_renderer =
        BspRenderer::from_batches(&device, &queue, format, &shared_batches, |_| {
            BspMaterialInput::new(Some(shared_dif.clone()), Some(shared_nrm.clone()), [1.0; 3])
        })
        .unwrap();
    assert_eq!(dedup_renderer.stats().diffuse_textures, 1);
    assert_eq!(dedup_renderer.stats().normal_maps, 1);
    assert_eq!(dedup_renderer.stats().textures_deduplicated, 6);
    assert_eq!(dedup_renderer.texture_cache_len(), 2);

    // 4. Automatic frustum culling in `draw(...)`: front wall drawn, behind-camera wall culled.
    let mut behind_wall = wall_batches[0].clone();
    for v in &mut behind_wall.vertices {
        v.position[0] = -400.0;
    }
    let cull_batches = vec![wall_batches[0].clone(), behind_wall];
    let cull_renderer = BspRenderer::from_batches(&device, &queue, format, &cull_batches, |_| {
        BspMaterialInput::new(Some(shared_dif.clone()), None, [1.0; 3])
    })
    .unwrap();
    let rgba_cull =
        render_offscreen(&device, &queue, &cull_renderer, &cam_u, &sun_only, (32, 32));
    let stats_fwd = cull_renderer.last_cull_stats();
    assert_eq!(stats_fwd.total_batches, 2);
    assert_eq!(stats_fwd.drawn_batches, 1);
    assert_eq!(stats_fwd.culled_batches, 1);
    assert_eq!(stats_fwd.drawn_triangles, 2);
    assert_eq!(stats_fwd.culled_triangles, 2);
    let px_cull = &rgba_cull[(16 * 32 + 16) * 4..][..4];
    assert!(px_cull[0] > 120, "visible front wall must still render red: {px_cull:?}");

    // Flip camera 180 deg (-X): behind wall is now visible, front wall (+200) is culled.
    let cam_back = FlyCamera::at([0.0, 0.0, 0.0], Rotator::new(0, 32768, 0));
    let cam_back_u = BspCameraUniform::new(cam_back.view_projection(32, 32).unwrap(), cam_back.position);
    let _ = render_offscreen(&device, &queue, &cull_renderer, &cam_back_u, &sun_only, (32, 32));
    let stats_back = cull_renderer.last_cull_stats();
    assert_eq!(stats_back.drawn_batches, 1);
    assert_eq!(stats_back.culled_batches, 1);

    // 5. BC1/BC3 upload: CPU RGBA8 fallback on default device, native BC upload when BC feature is enabled.
    let red_bc1: [u8; 8] = [0x00, 0xf8, 0, 0, 0, 0, 0, 0];
    let red_bc1_8 = red_bc1.repeat(4);
    let bc1_gpu = synthetic_bc_gpu_texture(
        "SynthBspBc1",
        "PF_DXT1",
        &[(&red_bc1_8, 8, 8), (&red_bc1, 4, 4), (&red_bc1, 2, 2), (&red_bc1, 1, 1)],
    );
    let fallback_bc_renderer =
        BspRenderer::from_batches(&device, &queue, format, &wall_batches, |_| {
            BspMaterialInput::from_gpu_textures(Some(bc1_gpu.clone()), None, [1.0; 3])
        })
        .unwrap();
    assert_eq!(fallback_bc_renderer.stats().bc_textures_uploaded, 0);
    let rgba_bc_fb =
        render_offscreen(&device, &queue, &fallback_bc_renderer, &cam_u, &sun_only, (32, 32));
    let px_bc_fb = &rgba_bc_fb[(16 * 32 + 16) * 4..][..4];
    assert!(
        px_bc_fb[0] > 140 && px_bc_fb[1] < 20,
        "BC1 CPU RGBA8 fallback must render pure red: {px_bc_fb:?}"
    );

    if let Some((bc_device, bc_queue, bc_errors)) = headless_with_bc() {
        let native_bc_renderer =
            BspRenderer::from_batches(&bc_device, &bc_queue, format, &wall_batches, |_| {
                BspMaterialInput::from_gpu_textures(Some(bc1_gpu.clone()), None, [1.0; 3])
            })
            .unwrap();
        assert_eq!(native_bc_renderer.stats().bc_textures_uploaded, 1);
        assert!(
            native_bc_renderer.stats().texture_bytes * 4 < fallback_bc_renderer.stats().texture_bytes,
            "native BC1 upload must use < 1/4 VRAM of RGBA8: bc={} rgba={}",
            native_bc_renderer.stats().texture_bytes,
            fallback_bc_renderer.stats().texture_bytes
        );
        let rgba_bc_native = render_offscreen(
            &bc_device,
            &bc_queue,
            &native_bc_renderer,
            &cam_u,
            &sun_only,
            (32, 32),
        );
        let px_bc_native = &rgba_bc_native[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_bc_native[0] > 140 && px_bc_native[1] < 20,
            "native BC1 GPU texture must render pure red: {px_bc_native:?}"
        );
        let errs_bc = bc_errors.lock().unwrap();
        assert!(errs_bc.is_empty(), "BC device wgpu validation errors: {:?}", *errs_bc);
    }

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}
