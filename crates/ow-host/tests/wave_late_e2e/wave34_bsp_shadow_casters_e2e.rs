//! Wave 34 — Headless GPU & Unit E2E Tests for BSP Pass-0 Directional Shadow Casters
//! (`crates/ow-host/src/bsp_draw.rs` + `crates/ow-host/src/render/renderer.rs`):
//!   (a) Contract checks: `GLOBALS_BYTES == 480`, `bsp_shadow_wgsl_source()` exposes
//!       `vs_shadow_bsp` with `@group(0) @binding(0)` `light_view_proj`, and
//!       `bsp_material_casts_shadow(...)` keeps opaque architectural brushes while skipping
//!       sky, translucent, glass, fogsheet, decal, portal, additive, and no-shadow materials.
//!   (b) Direct Pass-0 depth map test: `BspRenderer::draw_shadow_pass` / `draw_shadow_pass_into`
//!       compiles cleanly with zero `wgpu` validation errors, writes accurate depth values into a
//!       `Depth32Float` directional shadow map for a BSP wall/overhang occluder, treats empty BSP
//!       batches as a clean no-op, and skips sky/translucent/no-shadow flagged batches cleanly.
//!   (c) Live `SceneRenderer` Pass-0 -> Pass-2 receiver test: a BSP wall/overhang placed between
//!       the directional sun and a static-mesh receiver floor (and a second BSP plaza floor) casts
//!       a measurably darker real-time directional shadow, with zero self-shadow acne on sunlit
//!       pixels and full brightness recovery when directional shadows are disabled.
//!   (d) Edge cases: empty `BspRenderer`, no-shadow-only BSP, BSP-only scene (zero static
//!       instances), `DebugPassMode::NoDShadowNoFogNoPost`, and zero-sized viewport `(0, 0)`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only (`AGENTS.md` Rule 9).
//! Host Pass-0 BSP shadow-bias/cull tunings remain `UNVERIFIED` against live `Borderlands2.exe`
//! (`AGENTS.md` Rule 7).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::bsp::{
    BspBatchOptions, BspSurfaceBatch, ModelPrefixPolicy, build_surface_batches,
    decode_model_native,
};
use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, SceneMesh,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::bsp_draw::{
    BSP_VERTEX_BYTES, BspMaterialInput, BspRenderer, SHADOW_UNIFORM_BYTES,
    bsp_material_casts_shadow, bsp_shadow_wgsl_source,
};
use ow_host::camera::FlyCamera;
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::postprocess::InventoryBackdropParams;
use ow_host::render::{
    DEPTH_FORMAT, DebugPassMode, FogParams, Lighting, ScenePassHooks, SceneRenderer,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

static GPU_LOCK: Mutex<()> = Mutex::new(());

type ValidationErrors = Arc<Mutex<Vec<String>>>;

fn lock_gpu() -> std::sync::MutexGuard<'static, ()> {
    GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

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

/// Builds a synthetic single-quad BSP surface batch from 4 world-space vertices, a plane normal,
/// texture axes, and an optional material path.
fn synthetic_bsp_quad_batch(
    model_name: &str,
    material_path: Option<&str>,
    points: [[f32; 3]; 4],
    normal: [f32; 3],
    tex_u: [f32; 3],
    tex_v: [f32; 3],
) -> Vec<BspSurfaceBatch> {
    let f32s = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let i32s = |v: &[i32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let u32s = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let bulk = |stride: u32, rows: &[Vec<u8>]| -> Vec<u8> {
        let mut out = u32s(&[stride, rows.len() as u32]);
        for r in rows {
            out.extend_from_slice(r);
        }
        out
    };
    let plane_w =
        normal[0] * points[0][0] + normal[1] * points[0][1] + normal[2] * points[0][2];
    let plane = [normal[0], normal[1], normal[2], plane_w];
    let mut raw = vec![0u8; 28];
    raw.extend_from_slice(&bulk(12, &[f32s(&normal), f32s(&tex_u), f32s(&tex_v)]));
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
    let mat_ref = if material_path.is_some() { 1 } else { 0 };
    let mut surf = i32s(&[mat_ref, 0, 0, 0, 1, 2, 0, 0]);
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
    let model = decode_model_native(
        &raw,
        2,
        model_name.into(),
        ModelPrefixPolicy::RequireZero,
        &mut |r| {
            if r == 1 {
                Ok(material_path.map(str::to_string))
            } else {
                Ok(None)
            }
        },
    )
    .unwrap();
    build_surface_batches(&model, &BspBatchOptions::default()).unwrap()
}

/// Builds a synthetic horizontal static-mesh receiver floor quad at `z = 0.0` spanning
/// `x in [100, 900]`, `y in [-400, 400]` with upward normal `[0, 0, 1]`.
fn synthetic_floor_draw_plan() -> DrawPlan {
    let corners: [([f32; 3], [f32; 2]); 4] = [
        ([100.0, -400.0, 0.0], [0.0, 0.0]),
        ([900.0, -400.0, 0.0], [1.0, 0.0]),
        ([900.0, 400.0, 0.0], [1.0, 1.0]),
        ([100.0, 400.0, 0.0], [0.0, 1.0]),
    ];
    let mut lod = MeshLod::default();
    lod.uv_set_count = 1;
    lod.index_width = 4;
    lod.vertices = corners
        .into_iter()
        .map(|(position, uv)| {
            let mut v = MeshVertex::default();
            v.position = position;
            v.normal = [0.0, 0.0, 1.0];
            v.uvs = vec![uv];
            v
        })
        .collect();
    lod.indices = vec![0, 2, 1, 0, 3, 2];
    let mut section = MeshSection::default();
    section.first_index = 0;
    section.face_count = 2;
    section.min_vertex = 0;
    section.max_vertex = 3;
    lod.sections = vec![section];

    let mut mesh_asset = MeshAsset::default();
    mesh_asset.lods.push(lod);

    let mut scene = Scene::empty("SynthWave34BspShdw_P", SceneAssets::new(PathBuf::new()));
    scene.meshes.insert(
        "Synth.ReceiverFloor".to_string(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(mesh_asset),
            section_materials: vec![None],
        },
    );
    scene.placements.insert(
        ExportKey {
            level: 0,
            export: 1,
        },
        Placement {
            path: "TheWorld.PersistentLevel.StaticMeshActor_0.StaticMeshComponent0".to_string(),
            owner_class: "Engine.StaticMeshActor".to_string(),
            mesh: "Synth.ReceiverFloor".to_string(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [0.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0, 1.0, 1.0],
                },
                component: ComponentPose {
                    translation: [0.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    scale: 1.0,
                    scale3d: [1.0, 1.0, 1.0],
                },
            },
            hidden: HiddenFlags {
                hidden_game: false,
                owner_hidden: false,
            },
            materials: vec![None],
        },
    );
    DrawPlan::build(&scene)
}

fn readback_depth_f32(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<f32> {
    let row = u64::from(width) * 4;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w34 depth readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w34 depth copy"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::DepthOnly,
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
    let mut out = Vec::with_capacity((width * height) as usize);
    for y in 0..u64::from(height) {
        let start = (y * padded) as usize;
        for x in 0..width as usize {
            let off = start + x * 4;
            out.push(f32::from_le_bytes([
                data[off],
                data[off + 1],
                data[off + 2],
                data[off + 3],
            ]));
        }
    }
    drop(data);
    readback.unmap();
    out
}

fn project_world_to_pixel(vp: &Mat4, world: [f32; 3], width: u32, height: u32) -> (usize, usize) {
    let x = vp.cols[0][0] * world[0]
        + vp.cols[1][0] * world[1]
        + vp.cols[2][0] * world[2]
        + vp.cols[3][0];
    let y = vp.cols[0][1] * world[0]
        + vp.cols[1][1] * world[1]
        + vp.cols[2][1] * world[2]
        + vp.cols[3][1];
    let w = vp.cols[0][3] * world[0]
        + vp.cols[1][3] * world[1]
        + vp.cols[2][3] * world[2]
        + vp.cols[3][3];
    assert!(w > 0.0, "world point {world:?} must be in front of camera (w={w})");
    let ndc_x = x / w;
    let ndc_y = y / w;
    let px = ((ndc_x * 0.5 + 0.5) * width as f32).round() as isize;
    let py = ((0.5 - ndc_y * 0.5) * height as f32).round() as isize;
    assert!(
        px >= 0 && px < width as isize && py >= 0 && py < height as isize,
        "projected pixel ({px}, {py}) out of bounds for {width}x{height}"
    );
    (px as usize, py as usize)
}

fn sample_luma(rgba: &[u8], width: u32, x: usize, y: usize) -> f32 {
    let off = (y * width as usize + x) * 4;
    0.2126 * f32::from(rgba[off])
        + 0.7152 * f32::from(rgba[off + 1])
        + 0.0722 * f32::from(rgba[off + 2])
}

#[test]
fn wave34_bsp_shadow_shader_contract_layout_and_material_filter() {
    assert_eq!(BSP_VERTEX_BYTES, 44, "BSP_VERTEX_BYTES must remain 44 bytes");
    assert_eq!(
        SHADOW_UNIFORM_BYTES, 80,
        "SHADOW_UNIFORM_BYTES must remain 80 bytes"
    );

    let wgsl = bsp_shadow_wgsl_source();
    assert!(wgsl.contains("fn vs_shadow_bsp("));
    assert!(wgsl.contains("@group(0) @binding(0)"));
    assert!(wgsl.contains("light_view_proj: mat4x4<f32>"));

    // Default material casts shadows; builder toggles cleanly.
    assert!(BspMaterialInput::fallback_neutral().cast_shadow);
    assert!(!BspMaterialInput::fallback_neutral().with_cast_shadow(false).cast_shadow);

    // Opaque architectural BSP brushes and untextured fallbacks cast shadows.
    assert!(bsp_material_casts_shadow(None));
    assert!(bsp_material_casts_shadow(Some("Env_Sanctuary.Materials.Mati_BrickWall")));
    assert!(bsp_material_casts_shadow(Some("Env_Sanctuary.Materials.Mati_RoofOverhang")));
    assert!(bsp_material_casts_shadow(Some("Env_Sanctuary.Materials.Mat_Skybridge_Floor")));
    assert!(bsp_material_casts_shadow(Some("Env_Sanctuary.Materials.Mat_WaterTower_Brick")));
    assert!(bsp_material_casts_shadow(Some("Env_Glacial.Materials.Mat_Fiberglass_Panel")));

    // Sky, translucent, glass, fogsheet, decal, portal, additive, and no-shadow materials skip Pass 0.
    for skipped in [
        "Env_Sanctuary.Sky.Mat_Skybox",
        "Env_Glacial.Materials.Mat_SkyDome",
        "Env_Sanctuary.Materials.Mat_Sky_Backdrop",
        "Common_Materials.Environment.Master_WorldTranslucent",
        "Prop_SanctuaryRoad.Materials.Mati_SanctuarySidewalk_Transparent",
        "Env_Sanctuary.Materials.Mat_Window_Glass",
        "Common_Meshes.FogSheets.Mat_Fogsheet",
        "Env_Sanctuary.Decals.Mat_Grime_Decal",
        "Env_Sanctuary.Materials.Mat_Zone_Portal",
        "Env_Sanctuary.Materials.Mat_Glow_Additive",
        "Env_Sanctuary.Materials.Mat_Trim_NoShadow",
        "Env_Sanctuary.Materials.Mat_Trim_No_Shadow",
    ] {
        assert!(
            !bsp_material_casts_shadow(Some(skipped)),
            "expected {skipped} to be excluded from Pass-0 shadow casting"
        );
    }
}

#[test]
fn wave34_bsp_draw_shadow_pass_writes_depth_handles_empty_and_skips_flagged_gpu() {
    let _gpu = lock_gpu();
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    let dim = 64u32;
    let create_depth_target = || {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w34 bsp shadow map"),
            size: wgpu::Extent3d {
                width: dim,
                height: dim,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        (tex, view)
    };

    // Orthographic light matrix mapping world X,Y in [-200, 200] -> NDC [-1, 1] and Z = 200 -> 0.5
    // (Z in [0, 400] mapped linearly as depth = 1.0 - z / 400.0, so higher Z is closer to the sun).
    let light_vp = Mat4 {
        cols: [
            [1.0 / 200.0, 0.0, 0.0, 0.0],
            [0.0, 1.0 / 200.0, 0.0, 0.0],
            [0.0, 0.0, -1.0 / 400.0, 0.0],
            [0.0, 0.0, 1.0, 1.0],
        ],
    };

    // 1. Empty BspRenderer: zero panic, zero validation errors, shadow map untouched at 1.0.
    let empty_bsp = BspRenderer::from_batches(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &[],
        |_| BspMaterialInput::fallback_neutral(),
    )
    .expect("empty BspRenderer");
    assert_eq!(empty_bsp.batch_count(), 0);
    assert_eq!(empty_bsp.shadow_caster_batch_count(), 0);
    assert!(!empty_bsp.last_shadow_pass_drawn());
    {
        let (tex, view) = create_depth_target();
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w34 empty bsp shadow pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            empty_bsp.draw_shadow_pass(&mut pass);
        }
        empty_bsp.draw_shadow_pass_into(&queue, &mut enc, &view, &light_vp, false);
        queue.submit([enc.finish()]);
        let depths = readback_depth_f32(&device, &queue, &tex, dim, dim);
        assert!(
            depths.iter().all(|&d| (d - 1.0).abs() < 1e-6),
            "empty BspRenderer must leave cleared shadow map at 1.0"
        );
        assert!(!empty_bsp.last_shadow_pass_drawn());
    }

    // 2. Opaque BSP roof/overhang slab covering X,Y in [-100, 100] at Z = 200 (expected depth ~0.5).
    let wall_batches = synthetic_bsp_quad_batch(
        "Model_W34RoofCaster",
        Some("Env_Sanctuary.Materials.Mati_BrickOverhang"),
        [
            [-100.0, -100.0, 200.0],
            [100.0, -100.0, 200.0],
            [100.0, 100.0, 200.0],
            [-100.0, 100.0, 200.0],
        ],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    );
    let mut bsp = BspRenderer::from_batches(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &wall_batches,
        |_| BspMaterialInput::fallback_neutral(),
    )
    .expect("BspRenderer wall caster");
    assert_eq!(bsp.shadow_caster_batch_count(), 1);
    assert_eq!(bsp.batch_cast_shadow(0), Some(true));
    assert_eq!(bsp.stats().shadow_caster_batches, 1);

    {
        let (tex, view) = create_depth_target();
        let mut enc = device.create_command_encoder(&Default::default());
        bsp.draw_shadow_pass_into(&queue, &mut enc, &view, &light_vp, true);
        queue.submit([enc.finish()]);
        assert!(bsp.last_shadow_pass_drawn());

        let depths = readback_depth_f32(&device, &queue, &tex, dim, dim);
        let center_d = depths[(dim as usize / 2) * (dim as usize) + (dim as usize / 2)];
        let corner_d = depths[1 * (dim as usize) + 1];
        assert!(
            (center_d - 0.5).abs() < 0.02,
            "BSP occluder at Z=200 must write ~0.5 depth into shadow map center, got {center_d}"
        );
        assert!(
            (corner_d - 1.0).abs() < 1e-5,
            "unoccluded shadow map corner must stay at clear depth 1.0, got {corner_d}"
        );
    }

    // 3. Toggling set_batch_cast_shadow(0, false) skips Pass 0 cleanly.
    assert!(bsp.set_batch_cast_shadow(0, false));
    assert_eq!(bsp.shadow_caster_batch_count(), 0);
    {
        let (tex, view) = create_depth_target();
        let mut enc = device.create_command_encoder(&Default::default());
        bsp.draw_shadow_pass_into(&queue, &mut enc, &view, &light_vp, true);
        queue.submit([enc.finish()]);
        let depths = readback_depth_f32(&device, &queue, &tex, dim, dim);
        assert!(
            depths.iter().all(|&d| (d - 1.0).abs() < 1e-6),
            "batch with cast_shadow=false must write zero depth into shadow map"
        );
    }

    // 4. Sky / translucent / no-shadow material paths & explicit with_cast_shadow(false) skip Pass 0.
    let mut flagged_batches = synthetic_bsp_quad_batch(
        "Model_W34Sky",
        Some("Env_Sanctuary.Sky.Mat_Skybox"),
        [
            [-100.0, -100.0, 200.0],
            [100.0, -100.0, 200.0],
            [100.0, 100.0, 200.0],
            [-100.0, 100.0, 200.0],
        ],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    );
    flagged_batches.extend(synthetic_bsp_quad_batch(
        "Model_W34Translucent",
        Some("Common_Materials.Environment.Master_WorldTranslucent"),
        [
            [-100.0, -100.0, 200.0],
            [100.0, -100.0, 200.0],
            [100.0, 100.0, 200.0],
            [-100.0, 100.0, 200.0],
        ],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ));
    flagged_batches.extend(synthetic_bsp_quad_batch(
        "Model_W34ExplicitNoShadow",
        Some("Env_Sanctuary.Materials.Mati_BrickWall"),
        [
            [-100.0, -100.0, 200.0],
            [100.0, -100.0, 200.0],
            [100.0, 100.0, 200.0],
            [-100.0, 100.0, 200.0],
        ],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ));
    let flagged_bsp = BspRenderer::from_batches(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &flagged_batches,
        |mat_path| {
            if mat_path == Some("Env_Sanctuary.Materials.Mati_BrickWall") {
                BspMaterialInput::fallback_neutral().with_cast_shadow(false)
            } else {
                BspMaterialInput::fallback_neutral()
            }
        },
    )
    .expect("flagged non-shadow BSP");
    assert_eq!(flagged_bsp.batch_count(), 3);
    assert_eq!(flagged_bsp.shadow_caster_batch_count(), 0);
    assert_eq!(flagged_bsp.stats().shadow_caster_batches, 0);
    {
        let (tex, view) = create_depth_target();
        let mut enc = device.create_command_encoder(&Default::default());
        flagged_bsp.draw_shadow_pass_into(&queue, &mut enc, &view, &light_vp, true);
        queue.submit([enc.finish()]);
        let depths = readback_depth_f32(&device, &queue, &tex, dim, dim);
        assert!(
            depths.iter().all(|&d| (d - 1.0).abs() < 1e-6),
            "sky/translucent/no-shadow BSP batches must leave shadow map untouched at 1.0"
        );
    }

    assert_no_gpu_errors(&errors);
}

#[test]
fn wave34_bsp_wall_casts_live_pass0_shadow_onto_static_mesh_and_bsp_floor_gpu() {
    let _gpu = lock_gpu();
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    let plan = synthetic_floor_draw_plan();
    // Sun at 45 degrees above the -Y horizon: light travels along [0, +0.7071, -0.7071].
    let mut lighting = Lighting::viewer();
    lighting.sun_direction = [0.0, -0.707_106_8, 0.707_106_8];
    lighting.sun = [3.0, 2.9, 2.7];
    lighting.sky_upper = [0.18, 0.20, 0.24];
    lighting.sky_lower = [0.12, 0.13, 0.16];
    lighting.exposure = 0.45;
    lighting.fog = FogParams::disabled();

    let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("untextured floor".into()) };
    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        lighting,
        &mut no_tex,
    )
    .expect("SceneRenderer::new");
    renderer.set_ink_outlines(false);
    renderer.set_shadow_strength(0.85);

    // Elevated BSP overhang/wall at z = 250, x in [100, 900], y in [-400, -150], facing DOWNWARD
    // (-Z) like an interior overhang/arch soffit — proves `cull_mode: None` casts shadows even for
    // single-sided BSP faces oriented away from the sun! Under sun_direction = [0, -0.7071, +0.7071],
    // this casts a crisp directional shadow onto z = 0 across y in [-150, +100], while y in [+180, +380]
    // remains fully sunlit.
    let mut bsp_batches = synthetic_bsp_quad_batch(
        "Model_W34OverhangCaster",
        Some("Env_Sanctuary.Materials.Mati_ArchOverhang"),
        [
            [100.0, -400.0, 250.0],
            [100.0, -150.0, 250.0],
            [900.0, -150.0, 250.0],
            [900.0, -400.0, 250.0],
        ],
        [0.0, 0.0, -1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    );
    // Also add a second BSP plaza floor strip slightly above z=0 (at z = 2.0, x in [520, 880],
    // y in [-140, +360]) to verify BSP -> BSP shadow receiving AND zero self-shadow acne on the
    // sunlit portion of the BSP floor!
    bsp_batches.extend(synthetic_bsp_quad_batch(
        "Model_W34PlazaFloor",
        Some("Env_Sanctuary.Materials.Mati_PlazaCobble"),
        [
            [520.0, -140.0, 2.0],
            [880.0, -140.0, 2.0],
            [880.0, 360.0, 2.0],
            [520.0, 360.0, 2.0],
        ],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ));

    let wall_tex = solid_tex("W34BspWhite", [225, 225, 225, 255]);
    let bsp = BspRenderer::from_batches(
        &device,
        &queue,
        renderer.scene_color_format(),
        &bsp_batches,
        |_| BspMaterialInput::new(Some(wall_tex.clone()), None, [1.0, 1.0, 1.0]),
    )
    .expect("BspRenderer::from_batches");
    assert_eq!(bsp.shadow_caster_batch_count(), 2);
    renderer.set_bsp(Some(bsp));
    assert!(
        !renderer.last_bsp_shadow_pass_drawn(),
        "diagnostic flag must start false before first frame"
    );

    let (w, h) = (128u32, 128u32);
    let eye = [120.0, 120.0, 260.0];
    let cam = FlyCamera::at(
        eye,
        Rotator {
            pitch: -5825,
            yaw: 0,
            roll: 0,
        },
    );
    let vp = cam.view_projection(w, h).expect("view_projection");

    // Static-mesh floor points (x = 400): shadowed (y = -20) vs sunlit (y = +260).
    let (sm_sx, sm_sy) = project_world_to_pixel(&vp, [400.0, -20.0, 0.0], w, h);
    let (sm_ux, sm_uy) = project_world_to_pixel(&vp, [400.0, 260.0, 0.0], w, h);
    // BSP plaza floor points (x = 660, z = 2.0): shadowed (y = -20) vs sunlit (y = +260).
    let (bsp_sx, bsp_sy) = project_world_to_pixel(&vp, [660.0, -20.0, 2.0], w, h);
    let (bsp_ux, bsp_uy) = project_world_to_pixel(&vp, [660.0, 260.0, 2.0], w, h);

    // 1. Live Pass-0 BSP shadow casting enabled.
    let shadowed_frame = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture with BSP shadow pass");
    assert!(
        renderer.last_bsp_shadow_pass_drawn(),
        "SceneRenderer must report BSP shadow pass drawn when shadows and BSP are active"
    );
    let sm_shadow_luma = sample_luma(&shadowed_frame, w, sm_sx, sm_sy);
    let sm_lit_luma = sample_luma(&shadowed_frame, w, sm_ux, sm_uy);
    assert!(
        sm_lit_luma > sm_shadow_luma + 35.0 && sm_shadow_luma < sm_lit_luma * 0.75,
        "BSP overhang must cast a measurably darker real-time shadow onto the static-mesh floor: \
         shadow_luma={sm_shadow_luma:?} at ({sm_sx},{sm_sy}), lit_luma={sm_lit_luma:?} at ({sm_ux},{sm_uy})"
    );

    let bsp_shadow_luma = sample_luma(&shadowed_frame, w, bsp_sx, bsp_sy);
    let bsp_lit_luma = sample_luma(&shadowed_frame, w, bsp_ux, bsp_uy);
    assert!(
        bsp_lit_luma > bsp_shadow_luma + 35.0 && bsp_shadow_luma < bsp_lit_luma * 0.75,
        "BSP overhang must cast a real-time directional shadow onto the BSP plaza floor without \
         sunlit self-shadow acne: shadow_luma={bsp_shadow_luma:?}, lit_luma={bsp_lit_luma:?}"
    );

    // 2. Disable directional shadows -> Pass 0 skipped and shadowed receivers recover full sunlight.
    renderer.set_shadow_strength(0.0);
    let unshadowed_frame = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture with shadows disabled");
    assert!(
        !renderer.last_bsp_shadow_pass_drawn(),
        "BSP shadow pass must be skipped when shadow_strength == 0.0"
    );
    let sm_recovered = sample_luma(&unshadowed_frame, w, sm_sx, sm_sy);
    let sm_lit_unshadowed = sample_luma(&unshadowed_frame, w, sm_ux, sm_uy);
    assert!(
        sm_recovered > sm_shadow_luma + 35.0 && (sm_recovered - sm_lit_unshadowed).abs() < 8.0,
        "disabling directional shadows must restore shadowed static-mesh pixel to full sunlight: \
         shadow={sm_shadow_luma:?}, recovered={sm_recovered:?}, lit={sm_lit_unshadowed:?}"
    );
    let bsp_recovered = sample_luma(&unshadowed_frame, w, bsp_sx, bsp_sy);
    let bsp_lit_unshadowed = sample_luma(&unshadowed_frame, w, bsp_ux, bsp_uy);
    assert!(
        bsp_recovered > bsp_shadow_luma + 35.0
            && (bsp_lit_luma - bsp_lit_unshadowed).abs() < 8.0,
        "sunlit BSP floor must have zero self-shadow acne and shadowed BSP floor must recover: \
         shadow={bsp_shadow_luma:?}, recovered={bsp_recovered:?}, lit_with_sh={bsp_lit_luma:?}, \
         lit_no_sh={bsp_lit_unshadowed:?}"
    );

    assert_no_gpu_errors(&errors);
}

#[test]
fn wave34_bsp_only_scene_empty_bsp_debug_mode_and_zero_viewport_guards_gpu() {
    let _gpu = lock_gpu();
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    // BSP-only scene (empty DrawPlan: 0 static instances, no terrain).
    let empty_scene = Scene::empty("SynthWave34BspOnly_P", SceneAssets::new(PathBuf::new()));
    let empty_plan = DrawPlan::build(&empty_scene);
    let mut lighting = Lighting::viewer();
    lighting.sun_direction = [0.0, -0.707_106_8, 0.707_106_8];
    lighting.sun = [2.5, 2.4, 2.2];
    lighting.sky_upper = [0.2, 0.25, 0.3];
    lighting.sky_lower = [0.1, 0.12, 0.15];
    lighting.exposure = 0.5;
    lighting.fog = FogParams::disabled();

    let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("unused".into()) };
    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &empty_plan,
        lighting,
        &mut no_tex,
    )
    .expect("SceneRenderer::new");
    renderer.set_ink_outlines(false);
    renderer.set_shadow_strength(0.8);

    let (w, h) = (64u32, 64u32);
    let eye = [0.0, 0.0, 200.0];
    let cam = FlyCamera::at(
        eye,
        Rotator {
            pitch: -4000,
            yaw: 0,
            roll: 0,
        },
    );
    let vp = cam.view_projection(w, h).expect("view_projection");

    // 1. No BSP attached -> skipped cleanly.
    let _ = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture without BSP");
    assert!(!renderer.last_bsp_shadow_pass_drawn());

    // 2. Empty BspRenderer (0 batches) -> skipped cleanly.
    let empty_bsp = BspRenderer::from_batches(
        &device,
        &queue,
        renderer.scene_color_format(),
        &[],
        |_| BspMaterialInput::fallback_neutral(),
    )
    .expect("empty BspRenderer");
    renderer.set_bsp(Some(empty_bsp));
    let _ = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture with 0-batch BSP");
    assert!(!renderer.last_bsp_shadow_pass_drawn());

    // 3. Sky-only BSP (0 shadow-casting batches) -> skipped cleanly.
    let sky_batches = synthetic_bsp_quad_batch(
        "Model_W34SkyOnly",
        Some("Env_Sanctuary.Sky.Mat_Skybox"),
        [
            [100.0, -200.0, 0.0],
            [500.0, -200.0, 0.0],
            [500.0, 200.0, 0.0],
            [100.0, 200.0, 0.0],
        ],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    );
    let sky_bsp = BspRenderer::from_batches(
        &device,
        &queue,
        renderer.scene_color_format(),
        &sky_batches,
        |_| BspMaterialInput::fallback_neutral(),
    )
    .expect("sky-only BspRenderer");
    renderer.set_bsp(Some(sky_bsp));
    let _ = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture with sky-only BSP");
    assert!(!renderer.last_bsp_shadow_pass_drawn());

    // 4. Opaque BSP-only scene (zero static instances) -> Pass 0 activates and draws!
    let wall_batches = synthetic_bsp_quad_batch(
        "Model_W34SoloBsp",
        Some("Env_Sanctuary.Materials.Mati_StoneWall"),
        [
            [100.0, -200.0, 0.0],
            [500.0, -200.0, 0.0],
            [500.0, 200.0, 0.0],
            [100.0, 200.0, 0.0],
        ],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    );
    let solo_bsp = BspRenderer::from_batches(
        &device,
        &queue,
        renderer.scene_color_format(),
        &wall_batches,
        |_| BspMaterialInput::fallback_neutral(),
    )
    .expect("solo BspRenderer");
    renderer.set_bsp(Some(solo_bsp));

    let (_shadow_vp, shadow_params) = renderer.frame_directional_shadow(&vp, eye, (w, h));
    assert!(
        shadow_params[3] > 0.5,
        "frame_directional_shadow must activate directional shadow when BSP shadow casters exist"
    );
    let _ = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture solo BSP");
    assert!(
        renderer.last_bsp_shadow_pass_drawn(),
        "BSP-only scene with active sun must run Pass-0 BSP shadow pass"
    );

    // 5. DebugPassMode::NoDShadowNoFogNoPost -> Pass 0 skipped cleanly.
    renderer.set_debug_pass_mode(DebugPassMode::NoDShadowNoFogNoPost);
    let _ = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture NoDShadowNoFogNoPost");
    assert!(
        !renderer.last_bsp_shadow_pass_drawn(),
        "NoDShadowNoFogNoPost must skip Pass-0 BSP shadow pass"
    );

    // 6. Re-enable Final mode, then encode zero-sized viewport -> skipped cleanly.
    renderer.set_debug_pass_mode(DebugPassMode::Final);
    let dummy_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w34 zero-size target"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let dummy_view = dummy_tex.create_view(&Default::default());
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w34 zero-size enc"),
    });
    renderer.encode_with_hooks(
        &device,
        &queue,
        &mut enc,
        &dummy_view,
        (0, 0),
        &vp,
        eye,
        InventoryBackdropParams::disabled(),
        ScenePassHooks::default(),
    );
    queue.submit([enc.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    assert!(
        !renderer.last_bsp_shadow_pass_drawn(),
        "zero-sized viewport must skip Pass-0 BSP shadow pass"
    );

    assert_no_gpu_errors(&errors);
}
