//! Wave 11 #9 end-to-end headless GPU verification for live Pass-0 terrain shadow casting in
//! [`ow_host::render::SceneRenderer`] (`crates/ow-host/src/render/renderer.rs`):
//!   (a) A tall synthetic terrain ridge placed between the directional sun and a flat static-mesh
//!       receiver floor casts a real visible shadow onto the floor through `SceneRenderer`'s live
//!       Pass-0 (`directional_shadow_pass`) -> base-pass pipeline — shadowed floor pixels are
//!       measurably darker than unshadowed pixels, and brighten back when shadows are disabled.
//!   (b) Zero `wgpu` validation / uncaptured errors (zero read/write hazard on `dir_shadow_map`).
//!   (c) Disabling directional shadows (`set_shadow_strength(0.0)`,
//!       `DebugPassMode::NoDShadowNoFogNoPost`), detaching terrain, attaching an empty
//!       `TerrainRenderer` (0 meshes), or rendering a zero-sized viewport skips the terrain shadow
//!       pass cleanly (`last_terrain_shadow_pass_drawn() == false`), while a terrain-only scene
//!       (no static mesh instances) still activates Pass 0 cleanly.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only (`AGENTS.md` Rule 9).
//! Host Pass-0 directional shadow bias/cull tuning remains `UNVERIFIED` against live
//! `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, SceneMesh,
};
use ow_assets::terrain::{
    TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex,
    decode_terrain_mesh,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::postprocess::InventoryBackdropParams;
use ow_host::render::{DebugPassMode, FogParams, Lighting, ScenePassHooks, SceneRenderer};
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

    let mut scene = Scene::empty("SynthWave11TerrainShdw_P", SceneAssets::new(PathBuf::new()));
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

/// Builds a synthetic elevated terrain ridge/slab quad that intercepts directional sunlight
/// travelling from `-Y, +Z` toward `+Y, -Z` and casts a shadow onto the floor at `z = 0`.
fn synthetic_terrain_ridge(mesh_name: &str, positions: [[f32; 3]; 4]) -> TerrainMesh {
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
    let pkg = Package::from_decoded(Default::default(), "synth_ridge".into(), b.build()).unwrap();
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
    // Upward-facing CCW in UE3 left-handed NDC (matching `cell_triangles` and `synthetic_floor_draw_plan`).
    mesh.indices = vec![0, 3, 2, 0, 2, 1];
    let mut layer = TerrainLayerInfo::new(0, "SynthRidgeLayer", TerrainUvMapping::default());
    layer.diffuse_texture_path = Some("Synth.RidgeSnow".to_string());
    mesh.layers = vec![layer];
    mesh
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
        "projected pixel ({px}, {py}) out of bounds for {width}x{height} (ndc=({ndc_x}, {ndc_y}))"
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
fn terrain_ridge_casts_live_pass0_shadow_onto_static_floor_gpu() {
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

    // Raised terrain ridge slab at z = 250, x in [100, 900], y in [-400, -150].
    // Under sun_direction = [0, -0.7071, +0.7071], this casts a crisp shadow onto the z = 0 floor
    // across y in [-150, +100], while y in [+180, +380] remains fully sunlit.
    let ridge_mesh = synthetic_terrain_ridge(
        "SynthRidgeCaster",
        [
            [100.0, -400.0, 250.0],
            [900.0, -400.0, 250.0],
            [900.0, -150.0, 250.0],
            [100.0, -150.0, 250.0],
        ],
    );
    let mut tex_loader = |path: &str| -> Result<TextureAsset, String> {
        if path == "Synth.RidgeSnow" {
            Ok(solid_tex("SynthRidgeSnow", [220, 225, 230, 255]))
        } else {
            Err(format!("unused tex {path}"))
        }
    };
    let terrain = TerrainRenderer::from_meshes(
        &device,
        &queue,
        renderer.scene_color_format(),
        &[ridge_mesh],
        &mut tex_loader,
    )
    .expect("TerrainRenderer::from_meshes");
    renderer.set_terrain(Some(terrain));
    assert!(
        !renderer.last_terrain_shadow_pass_drawn(),
        "diagnostic flag must start false before first frame"
    );

    // Camera elevated on +Y side looking down toward the floor across both shadowed (y = -20)
    // and unshadowed (y = +260) floor points, with the terrain ridge (y <= -150) clear of the
    // camera-to-floor sightlines.
    let (w, h) = (128u32, 128u32);
    let eye = [120.0, 120.0, 260.0];
    // Pitch ~ -32 deg in UE3 units (65536 / 360 * -32 = -5825).
    let cam = FlyCamera::at(
        eye,
        Rotator {
            pitch: -5825,
            yaw: 0,
            roll: 0,
        },
    );
    let vp = cam.view_projection(w, h).expect("view_projection");

    let shadowed_world = [500.0, -20.0, 0.0];
    let lit_world = [500.0, 260.0, 0.0];
    let (sx, sy) = project_world_to_pixel(&vp, shadowed_world, w, h);
    let (ux, uy) = project_world_to_pixel(&vp, lit_world, w, h);

    // 1. Live Pass-0 terrain shadow casting enabled.
    let shadowed_frame = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture with terrain shadow pass");
    assert!(
        renderer.last_terrain_shadow_pass_drawn(),
        "SceneRenderer must report terrain shadow pass drawn when shadows and terrain are active"
    );
    let shadow_luma = sample_luma(&shadowed_frame, w, sx, sy);
    let lit_luma = sample_luma(&shadowed_frame, w, ux, uy);
    assert!(
        lit_luma > shadow_luma + 35.0 && shadow_luma < lit_luma * 0.75,
        "terrain ridge must cast a measurably darker real-time shadow onto the static floor: \
         shadow_luma={shadow_luma:?} at ({sx},{sy}), lit_luma={lit_luma:?} at ({ux},{uy})"
    );

    // 2. Disable directional shadows -> terrain shadow pass skipped and floor pixel brightens back.
    renderer.set_shadow_strength(0.0);
    let unshadowed_frame = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture with shadows disabled");
    assert!(
        !renderer.last_terrain_shadow_pass_drawn(),
        "terrain shadow pass must be skipped when shadow_strength == 0.0"
    );
    let recovered_luma = sample_luma(&unshadowed_frame, w, sx, sy);
    let recovered_lit_luma = sample_luma(&unshadowed_frame, w, ux, uy);
    assert!(
        recovered_luma > shadow_luma + 35.0 && (recovered_luma - recovered_lit_luma).abs() < 8.0,
        "disabling directional shadows must restore shadowed floor pixel to full sunlight: \
         shadow_luma={shadow_luma:?}, recovered={recovered_luma:?}, lit={recovered_lit_luma:?}"
    );

    assert_no_gpu_errors(&errors);
}

#[test]
fn disabling_shadows_or_empty_terrain_skips_pass0_cleanly_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    // Terrain-only scene (empty DrawPlan, 0 static mesh instances).
    let empty_scene = Scene::empty(
        "SynthWave11TerrainOnly_P",
        SceneAssets::new(PathBuf::new()),
    );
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

    // 1. No terrain attached -> skipped cleanly.
    let _ = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture without terrain");
    assert!(!renderer.last_terrain_shadow_pass_drawn());

    // 2. Empty TerrainRenderer (0 meshes) -> skipped cleanly.
    let empty_terrain = TerrainRenderer::from_meshes(
        &device,
        &queue,
        renderer.scene_color_format(),
        &[],
        &mut no_tex,
    )
    .expect("empty TerrainRenderer");
    renderer.set_terrain(Some(empty_terrain));
    let _ = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture with 0-mesh terrain");
    assert!(!renderer.last_terrain_shadow_pass_drawn());

    // 3. Non-empty terrain attached on a terrain-only scene (no static instances) -> Pass 0 runs!
    let ridge_mesh = synthetic_terrain_ridge(
        "SynthSoloTerrain",
        [
            [100.0, -200.0, 0.0],
            [500.0, -200.0, 0.0],
            [500.0, 200.0, 0.0],
            [100.0, 200.0, 0.0],
        ],
    );
    let mut tex_loader = |_: &str| Ok(solid_tex("SynthSoloSnow", [210, 210, 215, 255]));
    let terrain = TerrainRenderer::from_meshes(
        &device,
        &queue,
        renderer.scene_color_format(),
        &[ridge_mesh],
        &mut tex_loader,
    )
    .expect("solo TerrainRenderer");
    renderer.set_terrain(Some(terrain));

    let (_shadow_vp, shadow_params) = renderer.frame_directional_shadow(&vp, eye, (w, h));
    assert!(
        shadow_params[3] > 0.5,
        "frame_directional_shadow must activate directional shadow when terrain meshes exist"
    );
    let _ = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture solo terrain");
    assert!(
        renderer.last_terrain_shadow_pass_drawn(),
        "terrain-only scene with active sun must run Pass-0 terrain shadow pass"
    );

    // 4. DebugPassMode::NoDShadowNoFogNoPost -> Pass 0 skipped cleanly.
    renderer.set_debug_pass_mode(DebugPassMode::NoDShadowNoFogNoPost);
    let _ = renderer
        .capture(&device, &queue, (w, h), &vp, eye)
        .expect("capture NoDShadowNoFogNoPost");
    assert!(
        !renderer.last_terrain_shadow_pass_drawn(),
        "NoDShadowNoFogNoPost must skip Pass-0 terrain shadow pass"
    );

    // 5. Re-enable Final mode, then encode zero-sized viewport -> skipped cleanly.
    renderer.set_debug_pass_mode(DebugPassMode::Final);
    let dummy_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w11 zero-size target"),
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
        label: Some("w11 zero-size enc"),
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
        !renderer.last_terrain_shadow_pass_drawn(),
        "zero-sized viewport must skip Pass-0 terrain shadow pass"
    );

    assert_no_gpu_errors(&errors);
}
