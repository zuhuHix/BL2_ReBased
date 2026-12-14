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
