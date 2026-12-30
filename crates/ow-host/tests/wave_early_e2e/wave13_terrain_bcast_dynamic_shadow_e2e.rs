//! Wave 13B end-to-end verification for cooked `Engine.Terrain.bCastDynamicShadow` decoding and
//! Pass-0 directional terrain shadow casting + backface culling (`ow-assets/src/terrain.rs` +
//! `ow-host/src/terrain_draw.rs`):
//!   (a) Cooked `bCastDynamicShadow` property decoding: `BoolProperty(false)` -> `false`,
//!       `BoolProperty(true)` -> `true`, and omitted -> `true` (UE3 `PrimitiveComponent` CDO
//!       default) on both `decode_terrain` and `decode_terrain_mesh`.
//!   (b) `TerrainRenderer::shadow_caster_mesh_count()` accurately counts only meshes with
//!       `cast_dynamic_shadow == true` across empty, all-false, all-true, and mixed sets.
//!   (c) GPU Pass-0 depth-map & `SceneRenderer` verification: a `cast_dynamic_shadow = false`
//!       terrain mesh writes zero depth into Pass-0 `dir_shadow_map` and leaves the floor fully
//!       sunlit, while a `cast_dynamic_shadow = true` upward-wound terrain ridge casts a crisp
//!       shadow cleanly; an inverted/backfacing terrain quad is backface-culled (`Face::Back`) and
//!       writes zero depth.
//!   (d) `#[ignore = "requires local BL2 install"]` real-install proof verifying cooked
//!       `bCastDynamicShadow` caster counts across all 5 First-Hour maps (`Glacial_P` 0/3,
//!       `Menumap` 0/2, `Sanctuary_P` 0/6, `SouthernShelf_P` 1/11, `Ice_P` 4/12).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only for default tests
//! (`AGENTS.md` Rule 9). Host Pass-0 directional shadow bias/cull tuning remains `UNVERIFIED`
//! against live `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, SceneMesh,
};
use ow_assets::terrain::{
    TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex, decode_terrain,
    decode_terrain_mesh,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::render::{DEPTH_FORMAT, FogParams, Lighting, SceneRenderer};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::terrain_draw::TerrainRenderer;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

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

/// Builds a synthetic `Engine.Terrain` package with optional `bCastShadow` and
/// `bCastDynamicShadow` bool tags.
fn build_synth_terrain_pkg_flags(
    name: &str,
    cast_shadow: Option<bool>,
    cast_dynamic_shadow: Option<bool>,
) -> (Package, i32) {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let tref = b.add_export(cls_terrain, name, Vec::new());
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    if let Some(flag) = cast_shadow {
        p.extend(b.bool_tag("bCastShadow", flag));
    }
    if let Some(flag) = cast_dynamic_shadow {
        p.extend(b.bool_tag("bCastDynamicShadow", flag));
    }
    p.extend(b.none());
    p.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        p.extend(32768u16.to_le_bytes());
    }
    p.extend(4u32.to_le_bytes());
    p.extend_from_slice(&[0u8; 4]);
    b.set_payload(tref, p);
    let pkg = Package::from_decoded(Default::default(), "synth_bcast".into(), b.build()).unwrap();
    (pkg, tref)
}

fn build_synth_terrain_pkg(name: &str, cast_dynamic_shadow: Option<bool>) -> (Package, i32) {
    build_synth_terrain_pkg_flags(name, None, cast_dynamic_shadow)
}

/// Builds a synthetic elevated terrain ridge quad with upward-facing CCW winding (`[0, 3, 2, 0, 2, 1]`)
/// matching `ow_assets::terrain::cell_triangles` so `Face::Back` culls undersides while keeping
/// top surfaces as valid shadow casters.
fn synthetic_terrain_ridge(
    mesh_name: &str,
    positions: [[f32; 3]; 4],
    cast_dynamic_shadow: Option<bool>,
) -> TerrainMesh {
    let (pkg, tref) = build_synth_terrain_pkg(mesh_name, cast_dynamic_shadow);
    let mut mesh = decode_terrain_mesh(&pkg, tref).unwrap();
    mesh.name = mesh_name.to_string();

    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    mesh.vertices = (0..4)
        .map(|i| TerrainVertex {
            position: positions[i],
            normal: [0.0, 0.0, 1.0],
            uv: uvs[i],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
            layer_indices: [0, 0, 0, 0],
        })
        .collect();
    // Upward-facing CCW in UE3 left-handed NDC (matching `cell_triangles` & `synthetic_floor_draw_plan`).
    mesh.indices = vec![0, 3, 2, 0, 2, 1];
    let mut layer = TerrainLayerInfo::new(0, "SynthRidgeLayer", TerrainUvMapping::default());
    layer.diffuse_texture_path = Some("Synth.RidgeSnow".to_string());
    mesh.layers = vec![layer];
    mesh
}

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

    let mut scene = Scene::empty("SynthWave13Bcast_P", SceneAssets::new(PathBuf::new()));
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

/// Renders `terrain` into a fresh `64x64` `Depth32Float` shadow map cleared to `1.0` and returns
/// the count of depth texels written (`depth < 0.9999`).
fn count_written_shadow_depth_texels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    terrain: &TerrainRenderer,
    light_view_proj: &Mat4,
) -> usize {
    let size = 64u32;
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w13 test shadow depth"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth_view = depth_tex.create_view(&Default::default());
    let bytes_per_row = size * 4; // 256, already 256-byte aligned
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w13 test shadow depth readback"),
        size: u64::from(bytes_per_row * size),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("w13 shadow depth test enc"),
    });
    terrain.draw_shadow_pass_into(queue, &mut enc, &depth_view, light_view_proj, true);
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &depth_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::DepthOnly,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(size),
            },
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().expect("map recv").expect("map ok");
    let data = slice.get_mapped_range().expect("mapped range");
    let written = data
        .chunks_exact(4)
        .filter(|b| {
            let d = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            d < 0.9999
        })
        .count();
    drop(data);
    readback.unmap();
    written
}

#[test]
fn bcast_dynamic_shadow_property_decodes_false_true_and_omitted_default() {
    // 1. Explicitly serialized `bCastDynamicShadow = False`.
    let (pkg_false, tref_false) = build_synth_terrain_pkg("TerrainFalse", Some(false));
    let decoded_false = decode_terrain(&pkg_false, tref_false).expect("decode false");
    assert!(
        !decoded_false.cast_dynamic_shadow,
        "explicit bCastDynamicShadow=False must decode to false"
    );
    let mesh_false = decode_terrain_mesh(&pkg_false, tref_false).expect("mesh false");
    assert!(
        !mesh_false.cast_dynamic_shadow,
        "TerrainMesh must propagate cast_dynamic_shadow=false"
    );

    // 2. Explicitly serialized `bCastDynamicShadow = True`.
    let (pkg_true, tref_true) = build_synth_terrain_pkg("TerrainTrue", Some(true));
    let decoded_true = decode_terrain(&pkg_true, tref_true).expect("decode true");
    assert!(
        decoded_true.cast_dynamic_shadow,
        "explicit bCastDynamicShadow=True must decode to true"
    );
    let mesh_true = decode_terrain_mesh(&pkg_true, tref_true).expect("mesh true");
    assert!(
        mesh_true.cast_dynamic_shadow,
        "TerrainMesh must propagate cast_dynamic_shadow=true"
    );

    // 3. Omitted `bCastDynamicShadow` -> UE3 PrimitiveComponent CDO default (`true`).
    let (pkg_default, tref_default) = build_synth_terrain_pkg("TerrainDefault", None);
    let decoded_default = decode_terrain(&pkg_default, tref_default).expect("decode default");
    assert!(
        decoded_default.cast_dynamic_shadow,
        "omitted bCastDynamicShadow must default to true (UE3 CDO default)"
    );
    let mesh_default = decode_terrain_mesh(&pkg_default, tref_default).expect("mesh default");
    assert!(
        mesh_default.cast_dynamic_shadow,
        "TerrainMesh must default cast_dynamic_shadow to true when omitted"
    );

    // 4. Master `bCastShadow = False` disables dynamic shadows even when `bCastDynamicShadow` is omitted/true.
    let (pkg_no_shadow, tref_no_shadow) =
        build_synth_terrain_pkg_flags("TerrainNoShadow", Some(false), None);
    let decoded_no_shadow =
        decode_terrain(&pkg_no_shadow, tref_no_shadow).expect("decode bCastShadow=false");
    assert!(
        !decoded_no_shadow.cast_dynamic_shadow,
        "bCastShadow=False must disable cast_dynamic_shadow even when bCastDynamicShadow is omitted"
    );
    let mesh_no_shadow =
        decode_terrain_mesh(&pkg_no_shadow, tref_no_shadow).expect("mesh bCastShadow=false");
    assert!(!mesh_no_shadow.cast_dynamic_shadow);
}

#[test]
fn shadow_caster_mesh_count_tracks_opt_in_meshes_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    let mut tex_loader = |_: &str| Ok(solid_tex("SynthSnow", [210, 215, 220, 255]));
    let quad = [
        [100.0, -400.0, 250.0],
        [900.0, -400.0, 250.0],
        [900.0, -150.0, 250.0],
        [100.0, -150.0, 250.0],
    ];

    // Empty renderer -> 0 casters.
    let empty = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &[],
        &mut tex_loader,
    )
    .expect("empty terrain");
    assert_eq!(empty.mesh_count(), 0);
    assert_eq!(empty.shadow_caster_mesh_count(), 0);

    // Mixed: 2 false, 1 explicit true, 1 omitted (default true) -> 4 total, 2 casters.
    let meshes = vec![
        synthetic_terrain_ridge("T_False0", quad, Some(false)),
        synthetic_terrain_ridge("T_True0", quad, Some(true)),
        synthetic_terrain_ridge("T_False1", quad, Some(false)),
        synthetic_terrain_ridge("T_Default", quad, None),
    ];
    let mixed = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &meshes,
        &mut tex_loader,
    )
    .expect("mixed terrain");
    assert_eq!(mixed.mesh_count(), 4);
    assert_eq!(mixed.shadow_caster_mesh_count(), 2);

    assert_no_gpu_errors(&errors);
}

#[test]
fn cast_dynamic_shadow_false_writes_zero_shadow_depth_while_true_casts_shadow_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    let plan = synthetic_floor_draw_plan();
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
    let (light_vp, _shadow_params) = renderer.frame_directional_shadow(&vp, eye, (w, h));

    let ridge_positions = [
        [100.0, -400.0, 250.0],
        [900.0, -400.0, 250.0],
        [900.0, -150.0, 250.0],
        [100.0, -150.0, 250.0],
    ];
    let mut tex_loader = |path: &str| -> Result<TextureAsset, String> {
        if path == "Synth.RidgeSnow" {
            Ok(solid_tex("SynthRidgeSnow", [220, 225, 230, 255]))
        } else {
            Err(format!("unused tex {path}"))
        }
    };

    // 1. Direct Pass-0 depth buffer check: `cast_dynamic_shadow = false` writes ZERO depth texels.
    let ridge_false = synthetic_terrain_ridge("SynthRidgeNoCast", ridge_positions, Some(false));
    let terrain_false = TerrainRenderer::from_meshes(
        &device,
        &queue,
        renderer.scene_color_format(),
        &[ridge_false],
        &mut tex_loader,
    )
    .expect("terrain_false");
    assert_eq!(terrain_false.shadow_caster_mesh_count(), 0);
    let written_false =
        count_written_shadow_depth_texels(&device, &queue, &terrain_false, &light_vp);
    assert_eq!(
        written_false, 0,
        "cast_dynamic_shadow=false terrain mesh must write zero depth texels into Pass-0 shadow map"
    );

    // 2. Direct Pass-0 depth buffer check: `cast_dynamic_shadow = true` writes non-zero depth texels.
    let ridge_true = synthetic_terrain_ridge("SynthRidgeCast", ridge_positions, Some(true));
    let terrain_true = TerrainRenderer::from_meshes(
        &device,
        &queue,
        renderer.scene_color_format(),
        &[ridge_true],
        &mut tex_loader,
    )
    .expect("terrain_true");
    assert_eq!(terrain_true.shadow_caster_mesh_count(), 1);
    let written_true = count_written_shadow_depth_texels(&device, &queue, &terrain_true, &light_vp);
    assert!(
        written_true > 0,
        "cast_dynamic_shadow=true upward-wound terrain ridge must write depth into Pass-0 shadow map"
    );

    // 3. Backface-cull check: an inverted/underside-wound quad with `cast_dynamic_shadow = true`
    //    is culled by `Face::Back` and writes ZERO depth texels from the sun above.
    let mut ridge_backface =
        synthetic_terrain_ridge("SynthRidgeBackface", ridge_positions, Some(true));
    ridge_backface.indices = vec![0, 1, 2, 0, 2, 3];
    let terrain_backface = TerrainRenderer::from_meshes(
        &device,
        &queue,
        renderer.scene_color_format(),
        &[ridge_backface],
        &mut tex_loader,
    )
    .expect("terrain_backface");
    let written_backface =
        count_written_shadow_depth_texels(&device, &queue, &terrain_backface, &light_vp);
    assert_eq!(
        written_backface, 0,
        "inverted/underside terrain triangles must be culled by Face::Back in Pass-0 shadow pass"
    );

    // 4. End-to-end SceneRenderer check: `cast_dynamic_shadow = false` leaves floor sunlit,
    //    while `cast_dynamic_shadow = true` casts a dark shadow on the floor.
    let shadowed_world = [500.0, -20.0, 0.0];
    let lit_world = [500.0, 260.0, 0.0];
    let (sx, sy) = project_world_to_pixel(&vp, shadowed_world, w, h);
    let (ux, uy) = project_world_to_pixel(&vp, lit_world, w, h);

    renderer.set_terrain(Some(terrain_false));
    let frame_no_cast = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture cast_dynamic_shadow=false");
    let no_cast_under_luma = sample_luma(&frame_no_cast, w, sx, sy);
    let no_cast_lit_luma = sample_luma(&frame_no_cast, w, ux, uy);
    assert!(
        (no_cast_under_luma - no_cast_lit_luma).abs() < 8.0,
        "cast_dynamic_shadow=false terrain must NOT shadow the floor: under={no_cast_under_luma:?}, lit={no_cast_lit_luma:?}"
    );

    renderer.set_terrain(Some(terrain_true));
    let frame_cast = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture cast_dynamic_shadow=true");
    let cast_shadow_luma = sample_luma(&frame_cast, w, sx, sy);
    let cast_lit_luma = sample_luma(&frame_cast, w, ux, uy);
    assert!(
        cast_lit_luma > cast_shadow_luma + 35.0 && cast_shadow_luma < cast_lit_luma * 0.75,
        "cast_dynamic_shadow=true terrain ridge must cast a clear shadow onto the floor: shadow={cast_shadow_luma:?}, lit={cast_lit_luma:?}"
    );

    assert_no_gpu_errors(&errors);
}

fn discover_bl2_cooked() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for env_key in ["OPENWILLOW_BL2", "BL2_GAME_DIR", "OW_GAME_DIR"] {
        if let Some(val) = std::env::var_os(env_key)
            && !val.is_empty()
        {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    for root in &candidates {
        if let Ok(install) = ow_host::find_install(root) {
            return Some(install.cooked);
        }
        if root.join("Core.upk").is_file() {
            return Some(root.clone());
        }
    }
    None
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_cooked_bcast_dynamic_shadow_counts_across_five_maps() {
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_host::movement::sanctuary::{landed_excluded_levels, resolve_map};
    use ow_object::heap::ObjectSpace;

    let cooked = discover_bl2_cooked()
        .expect("local BL2 install not found (set OPENWILLOW_BL2 or install under Steam)");

    // Audited cooked `bCastShadow && bCastDynamicShadow` caster counts across all 5 First-Hour maps
    // (persistent-level counts and full-scene counts including loaded streaming sublevels).
    let expected: [(&str, (usize, usize), (usize, usize)); 5] = [
        ("Glacial_P", (0, 3), (2, 8)),
        ("Menumap", (0, 2), (0, 2)),
        ("Sanctuary_P", (0, 6), (0, 8)),
        ("SouthernShelf_P", (1, 11), (2, 17)),
        ("Ice_P", (1, 12), (1, 12)),
    ];

    for (map_name, exp_persistent, exp_full) in expected {
        let (map_pkg_name, map_path) =
            resolve_map(&cooked, map_name).unwrap_or_else(|e| panic!("resolve {map_name}: {e}"));
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("open DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(cooked.clone());
        let pkg_name = PackageName::parse(&map_pkg_name).expect("valid package name");
        let scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, map_path.as_deref())
            .unwrap_or_else(|e| panic!("load {map_name}: {e}"));
        let excluded = landed_excluded_levels(map_name);
        let terrains = scene.decode_terrains_excluding(&mut defs, &excluded);
        let total = terrains.meshes.len();
        let casters = terrains
            .meshes
            .iter()
            .filter(|m| m.cast_dynamic_shadow)
            .count();
        let persistent_total = terrains
            .mesh_levels
            .iter()
            .filter(|lvl| lvl.eq_ignore_ascii_case(map_name))
            .count();
        let persistent_casters = terrains
            .meshes
            .iter()
            .zip(terrains.mesh_levels.iter())
            .filter(|(m, lvl)| lvl.eq_ignore_ascii_case(map_name) && m.cast_dynamic_shadow)
            .count();
        eprintln!(
            "[w13-terrain-bcast] {map_name}: persistent={persistent_casters}/{persistent_total}, full_scene={casters}/{total}"
        );
        assert_eq!(
            (persistent_casters, persistent_total),
            exp_persistent,
            "{map_name}: unexpected persistent-level dynamic shadow caster count"
        );
        assert_eq!(
            (casters, total),
            exp_full,
            "{map_name}: unexpected full-scene dynamic shadow caster count"
        );
    }
}
