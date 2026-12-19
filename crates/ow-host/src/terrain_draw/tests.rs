//! CPU packing tests and offscreen `wgpu` GPU smoke test for `terrain_draw`
//! (AGENTS.md rule 9: synthetic invented data only).

use super::*;
use crate::camera::FlyCamera;
use crate::executor::block_on;
use crate::frame::Mat4;
use ow_assets::terrain::{
    INFO_FLAG_HOLE, ORDINARY_PREFIX, TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh,
    TerrainUvMapping, TerrainVertex, WeightSource, decode_terrain_mesh,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

type GpuErrors = Arc<Mutex<Vec<String>>>;

fn headless() -> Option<(wgpu::Device, wgpu::Queue, GpuErrors)> {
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

fn read_f32(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// Synthetic 2x2 + 1x1 `PF_A8R8G8B8` solid colour texture decoded through `ow_assets::texture::read_texture`.
fn solid_texture(name: &str, rgba: [u8; 4]) -> TextureAsset {
    // PF_A8R8G8B8 stores B, G, R, A bytes.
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

#[test]
fn packs_vertices_indices_frame_uniforms_and_layer_params_with_exact_sizes() {
    let verts = [
        TerrainVertex {
            position: [10.0, 20.0, 30.0],
            normal: [0.0, 0.0, 1.0],
            uv: [1.5, 2.5],
            layer_weights: [0.6, 0.4, 0.0, 0.0],
            layer_indices: [0, 1, 2, 3],
        },
        TerrainVertex {
            position: [40.0, 50.0, 60.0],
            normal: [0.0, 1.0, 0.0],
            uv: [3.0, 4.0],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
            layer_indices: [0, 0, 0, 0],
        },
        TerrainVertex {
            position: [70.0, 80.0, 90.0],
            normal: [1.0, 0.0, 0.0],
            uv: [5.0, 6.0],
            layer_weights: [0.25, 0.25, 0.25, 0.25],
            layer_indices: [3, 2, 1, 0],
        },
    ];
    let vbytes = pack_terrain_vertices(&verts).unwrap();
    assert_eq!(vbytes.len(), 3 * TERRAIN_VERTEX_BYTES);
    assert_eq!(read_f32(&vbytes, 0), 10.0);
    assert_eq!(read_f32(&vbytes, 8), 30.0);
    assert_eq!(read_f32(&vbytes, 24), 1.5);
    assert_eq!(read_f32(&vbytes, 32), 0.6);
    assert_eq!(read_u32(&vbytes, 48), 0);
    assert_eq!(read_u32(&vbytes, 52), 1);
    assert_eq!(read_u32(&vbytes, 60), 3);

    let ibytes = pack_terrain_indices(&[0, 1, 2], verts.len()).unwrap();
    assert_eq!(ibytes.len(), 12);
    assert_eq!(read_u32(&ibytes, 8), 2);

    let camera = TerrainCameraUniform {
        view_proj: Mat4::IDENTITY,
        camera_pos: [100.0, 200.0, 300.0],
    };
    let lighting = TerrainLightingUniform::viewer().with_fog([0.5, 0.6, 0.7], 500.0, 4000.0, 0.8);
    let fbytes = pack_frame_uniforms(&camera, &lighting).unwrap();
    assert_eq!(fbytes.len(), TERRAIN_FRAME_UNIFORM_BYTES);
    assert_eq!(read_f32(&fbytes, 64), 100.0);
    assert_eq!(read_f32(&fbytes, 76), lighting.exposure);
    assert_eq!(read_f32(&fbytes, 92), 500.0);
    assert_eq!(read_f32(&fbytes, 108), 4000.0);
    assert_eq!(read_f32(&fbytes, 124), 0.8);
    assert_eq!(read_f32(&fbytes, 144), 0.5);

    let layers = [TerrainLayerInfo::new(
        0,
        "Snow",
        TerrainUvMapping {
            scale: [0.5, 0.25],
            pan: [0.1, -0.2],
            rotation_deg: 90.0,
        },
    )];
    let lbytes = pack_layer_params(&layers).unwrap();
    assert_eq!(lbytes.len(), TERRAIN_LAYER_PARAMS_BYTES);
    assert_eq!(read_f32(&lbytes, 0), 0.5);
    assert_eq!(read_f32(&lbytes, 4), 0.25);
    assert_eq!(read_f32(&lbytes, 8), 0.1);
    assert_eq!(read_f32(&lbytes, 12), -0.2);
    // Slot 0 rotation: cos(90 deg) ~ 0, sin(90 deg) ~ 1.
    assert!(read_f32(&lbytes, 64).abs() < 1e-6);
    assert!((read_f32(&lbytes, 68) - 1.0).abs() < 1e-6);
    // Unused slot 1 defaults to scale [1, 1], rot (1, 0).
    assert_eq!(read_f32(&lbytes, 16), 1.0);
    assert_eq!(read_f32(&lbytes, 80), 1.0);
    assert_eq!(read_f32(&lbytes, 84), 0.0);
}

#[test]
fn rejects_non_finite_data_and_bad_indices_before_upload() {
    let bad_vert = [TerrainVertex {
        position: [f32::NAN, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        uv: [0.0, 0.0],
        layer_weights: [1.0, 0.0, 0.0, 0.0],
        layer_indices: [0; 4],
    }];
    assert_eq!(
        pack_terrain_vertices(&bad_vert),
        Err(TerrainDrawError::NonFiniteData("vertex attribute"))
    );

    assert_eq!(
        pack_terrain_indices(&[0, 1], 3),
        Err(TerrainDrawError::NonTriangleIndexCount(2))
    );
    assert_eq!(
        pack_terrain_indices(&[0, 1, 9], 3),
        Err(TerrainDrawError::IndexOutOfRange {
            index: 9,
            vertex_count: 3
        })
    );

    let bad_cam = TerrainCameraUniform {
        view_proj: Mat4::IDENTITY,
        camera_pos: [0.0, f32::INFINITY, 0.0],
    };
    assert_eq!(
        pack_frame_uniforms(&bad_cam, &TerrainLightingUniform::viewer()),
        Err(TerrainDrawError::NonFiniteData("frame uniform"))
    );

    let bad_layers = [TerrainLayerInfo::new(
        0,
        "Bad",
        TerrainUvMapping {
            scale: [1.0, 1.0],
            pan: [0.0, 0.0],
            rotation_deg: f32::NAN,
        },
    )];
    assert_eq!(
        pack_layer_params(&bad_layers),
        Err(TerrainDrawError::NonFiniteData("layer UV mapping"))
    );
}

/// Builds a synthetic 2x2-patch terrain package with two weighted diffuse layers and one hole cell,
/// decoded end-to-end through `ow_assets::terrain::decode_terrain_mesh`.
fn synthetic_decoded_terrain_mesh() -> TerrainMesh {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let cls_setup = b.add_import("Engine", "Class", 0, "TerrainLayerSetup");
    let cls_tmat = b.add_import("Engine", "Class", 0, "TerrainMaterial");
    let cls_mic = b.add_import("Engine", "Class", 0, "MaterialInstanceConstant");
    let cls_tex = b.add_import("Engine", "Class", 0, "Texture2D");
    let cls_wm = b.add_import("Engine", "Class", 0, "TerrainWeightMapTexture");

    let mut setups = Vec::new();
    let mut tmats = Vec::new();
    let mut wms = Vec::new();
    for (i, tex_name) in ["Tex_Red_Dif", "Tex_Green_Dif"].iter().enumerate() {
        let tex_ref = b.add_export(cls_tex, tex_name, vec![0u8; 4]);
        let mut param = Vec::new();
        param.extend(b.name_tag("ParameterName", "p_Diffuse"));
        param.extend(b.object_tag("ParameterValue", tex_ref));
        param.extend(b.none());
        let mut mic_p = vec![0u8; ORDINARY_PREFIX];
        mic_p.extend(b.array_tag("TextureParameterValues", 1, &param));
        mic_p.extend(b.none());
        let mic_ref = b.add_export(cls_mic, &format!("Mat_{i}"), mic_p);
        let mut tm_p = vec![0u8; ORDINARY_PREFIX];
        tm_p.extend(b.object_tag("Material", mic_ref));
        tm_p.extend(b.float_tag("MappingScale", 1.0));
        tm_p.extend(b.none());
        let tm_ref = b.add_export(cls_tmat, &format!("TM_{i}"), tm_p);
        tmats.push(tm_ref);
        let mut fm = Vec::new();
        fm.extend(b.object_tag("Material", tm_ref));
        fm.extend(b.none());
        let mut setup_p = vec![0u8; ORDINARY_PREFIX];
        setup_p.extend(b.array_tag("Materials", 1, &fm));
        setup_p.extend(b.none());
        setups.push(b.add_export(cls_setup, &format!("Setup_{i}"), setup_p));
        wms.push(b.add_export(cls_wm, &format!("WM_{i}"), vec![0u8; 4]));
    }

    let tref = b.add_export(cls_terrain, "Terrain_GpuSmoke", Vec::new());
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 2));
    p.extend(b.int_tag("NumPatchesY", 2));
    // Place flat terrain at Z=0 spanning X=[0..400], Y=[-200..200].
    let loc: Vec<u8> = [0.0f32, -200.0, 0.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let scale: Vec<u8> = [200.0f32, 200.0, 200.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    p.extend(b.struct_tag("Location", "Vector", &loc));
    p.extend(b.struct_tag("DrawScale3D", "Vector", &scale));
    let mut lbody = Vec::new();
    for (i, &sref) in setups.iter().enumerate() {
        lbody.extend(b.str_tag("Name", &format!("L{i}")));
        lbody.extend(b.object_tag("Setup", sref));
        lbody.extend(b.int_tag("AlphaMapIndex", i as i32));
        lbody.extend(b.bool_tag("Hidden", false));
        lbody.extend(b.none());
    }
    p.extend(b.array_tag("Layers", 2, &lbody));
    p.extend(b.none());

    // 3x3 flat heights at Z=0 (32768), with cell (1, 1) as a hole.
    p.extend(9u32.to_le_bytes());
    for _ in 0..9 {
        p.extend(32768u16.to_le_bytes());
    }
    let info = [0, 0, 0, 0, INFO_FLAG_HOLE, 0, 0, 0, 0];
    p.extend(9u32.to_le_bytes());
    p.extend_from_slice(&info);

    // Cooked WeightedMaterials: 50/50 split between layer 0 (red) and layer 1 (green).
    p.extend(2u32.to_le_bytes());
    for i in 0..2 {
        p.extend(9u32.to_le_bytes());
        p.extend_from_slice(&[128u8; 9]);
        p.extend(3i32.to_le_bytes());
        p.extend(3i32.to_le_bytes());
        p.extend(tref.to_le_bytes());
        p.extend(tmats[i].to_le_bytes());
    }
    p.extend(2u32.to_le_bytes());
    for &wref in &wms {
        p.extend(wref.to_le_bytes());
    }
    b.set_payload(tref, p);

    let pkg = Package::from_decoded(Default::default(), "gpu_smoke".into(), b.build()).unwrap();
    let mesh = decode_terrain_mesh(&pkg, tref).unwrap();
    assert_eq!(mesh.weight_source, WeightSource::WeightedMaterials);
    assert_eq!(mesh.skipped_hole_cells, 1);
    mesh
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn renders_blended_two_layer_terrain_offscreen_with_reverse_z_and_fog() {
    let (device, queue, errors) = headless().expect("no GPU adapter or software fallback");
    let mesh = synthetic_decoded_terrain_mesh();

    let mut tex_source = |path: &str| -> Result<TextureAsset, String> {
        match path {
            "Tex_Red_Dif" => Ok(solid_texture(path, [240, 20, 20, 255])),
            "Tex_Green_Dif" => Ok(solid_texture(path, [20, 240, 20, 255])),
            other => Err(format!("missing synthetic texture {other}")),
        }
    };

    let renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        std::slice::from_ref(&mesh),
        &mut tex_source,
    )
    .unwrap();
    assert_eq!(renderer.mesh_count(), 1);
    assert_eq!(renderer.stats().textures_uploaded, 2);
    assert_eq!(renderer.stats().textures_fallback, 0);
    assert_eq!(renderer.stats().triangles, 6);

    // Camera above cell (0, 0) looking down at -45 deg pitch along +X (pitch = -8192 rotator units).
    let eye = [100.0, -100.0, 200.0];
    let cam = FlyCamera::at(eye, Rotator::new(-8192, 0, 0));
    let vp = cam.view_projection(32, 32).unwrap();
    let camera_uniform = TerrainCameraUniform {
        view_proj: vp,
        camera_pos: eye,
    };
    let lighting = TerrainLightingUniform {
        sun_direction: [0.0, 0.0, 1.0],
        sun_color: [0.7, 0.7, 0.7],
        sky_upper: [0.3, 0.3, 0.3],
        sky_lower: [0.2, 0.2, 0.2],
        exposure: 1.0,
        fog_color: [0.0, 0.0, 0.9],
        fog_start: 0.0,
        fog_end: 0.0,
        fog_max_opacity: 0.0,
        fog_height: crate::render::DEFAULT_FOG_HEIGHT,
        fog_height_falloff: 0.0,
        fog_density: 0.0,
        fog_inscatter_strength: 0.0,
        fog_is_slab: false,
        fog_extinction_distance: 100_000.0,
        fog_secondary: None,
        rim_color: None,
    };

    let rgba = renderer
        .capture(&device, &queue, (32, 32), &camera_uniform, &lighting)
        .unwrap();
    let centre = &rgba[(16 * 32 + 16) * 4..][..4];
    // 50/50 red + green blended pixel: R and G both strong, B low (distinct from blue sky CLEAR).
    assert!(
        centre[0] > 120 && centre[1] > 120 && centre[2] < 80,
        "expected blended red+green terrain pixel at centre, got {centre:?}"
    );

    // With strong blue distance fog starting at 50 uu and ending at 300 uu, B increases sharply.
    let foggy = lighting.with_fog([0.0, 0.0, 0.9], 50.0, 300.0, 0.9);
    let rgba_fog = renderer
        .capture(&device, &queue, (32, 32), &camera_uniform, &foggy)
        .unwrap();
    let centre_fog = &rgba_fog[(16 * 32 + 16) * 4..][..4];
    assert!(
        centre_fog[2] > centre[2].saturating_add(60),
        "expected blue distance fog shift: clear={centre:?}, fog={centre_fog:?}"
    );

    // Fallback path: missing textures upload cleanly without GPU errors.
    let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("absent".into()) };
    let fallback_renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        std::slice::from_ref(&mesh),
        &mut no_tex,
    )
    .unwrap();
    assert_eq!(fallback_renderer.stats().textures_fallback, 2);
    let _ = fallback_renderer
        .capture(&device, &queue, (16, 16), &camera_uniform, &lighting)
        .unwrap();

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn terrain_uniforms_pack_shared_fog_params_and_rim_color() {
    let fog = crate::render::FogParams::height_fog(
        [0.60, 0.80, 1.05],
        1_200.0,
        1.35e-4,
        9_836.0,
        0.000_15,
        0.86,
        0.45,
    );
    let lighting = TerrainLightingUniform::viewer()
        .with_fog_params(&fog)
        .with_rim_color(Some([0.47, 0.586, 0.828]));
    let cam = TerrainCameraUniform {
        view_proj: Mat4::IDENTITY,
        camera_pos: [0.0, 0.0, 7_820.0],
    };
    let bytes = pack_frame_uniforms(&cam, &lighting).unwrap();
    assert_eq!(bytes.len(), TERRAIN_FRAME_UNIFORM_BYTES);
    assert!((read_f32(&bytes, 176) - 0.47).abs() < 1e-6);
    assert!((read_f32(&bytes, 180) - 0.586).abs() < 1e-6);
    assert!((read_f32(&bytes, 184) - 0.828).abs() < 1e-6);
    assert!((read_f32(&bytes, 188) - crate::render::DEFAULT_RIM_COLOR_BLEND).abs() < 1e-6);

    let bad_rim = lighting.with_rim_color(Some([f32::NAN, 0.5, 0.5]));
    assert!(matches!(
        pack_frame_uniforms(&cam, &bad_rim),
        Err(TerrainDrawError::NonFiniteData(_))
    ));
}

#[test]
fn with_fog_params_twilight_harmonization_is_noop_when_inactive_and_balances_blue_when_active() {
    let mut static_fog = crate::render::FogParams::default();
    static_fog.sky_twilight_weight = 0.0;
    static_fog.lightmap_tint = Some([0.35, 0.58, 1.0]);
    let base = TerrainLightingUniform::viewer();
    let static_out = base.with_fog_params(&static_fog);
    assert_eq!(static_out.sky_upper, base.sky_upper);
    assert_eq!(static_out.sun_color, base.sun_color);

    let mut twilight_fog = crate::render::FogParams::default();
    twilight_fog.sky_twilight_weight = 0.85;
    twilight_fog.lightmap_tint = Some([0.35, 0.58, 1.0]);
    let mut cold = base;
    cold.sky_upper = [0.01, 0.16, 0.85];
    cold.sun_color = [0.19, 0.72, 2.25];
    let balanced = cold.with_fog_params(&twilight_fog);
    assert!(
        balanced.sky_upper[0] > cold.sky_upper[0],
        "twilight harmonization must lift near-zero red bounce on terrain: {:?} vs {:?}",
        balanced.sky_upper,
        cold.sky_upper
    );
    assert!(
        balanced.sky_upper[2] < cold.sky_upper[2] && balanced.sun_color[2] < cold.sun_color[2],
        "twilight harmonization must tame over-saturated blue on unlightmapped terrain"
    );
}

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
    let package = Package::from_decoded(Default::default(), "synth_tbc".into(), b.build()).unwrap();
    ow_assets::texture::read_texture_for_gpu(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

fn headless_with_bc() -> Option<(wgpu::Device, wgpu::Queue, GpuErrors)> {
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
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

/// Builds a synthetic `grid_x x grid_y` patch terrain mesh spanning `[x0..x0 + grid_x*step, y0..y0 + grid_y*step]`.
fn synthetic_grid_terrain(
    x0: f32,
    y0: f32,
    grid_x: usize,
    grid_y: usize,
    step_uu: f32,
    diffuse_path: &str,
) -> TerrainMesh {
    let mut mesh = synthetic_decoded_terrain_mesh();
    let vx_count = grid_x + 1;
    let vy_count = grid_y + 1;
    let mut verts = Vec::with_capacity(vx_count * vy_count);
    for iy in 0..vy_count {
        for ix in 0..vx_count {
            let x = x0 + (ix as f32) * step_uu;
            let y = y0 + (iy as f32) * step_uu;
            let z = ((ix + iy) % 4) as f32 * 25.0;
            verts.push(TerrainVertex {
                position: [x, y, z],
                normal: [0.0, 0.0, 1.0],
                uv: [ix as f32, iy as f32],
                layer_weights: [1.0, 0.0, 0.0, 0.0],
                layer_indices: [0, 0, 0, 0],
            });
        }
    }
    let mut indices = Vec::with_capacity(grid_x * grid_y * 6);
    for iy in 0..grid_y {
        for ix in 0..grid_x {
            let v00 = (iy * vx_count + ix) as u32;
            let v10 = (iy * vx_count + ix + 1) as u32;
            let v01 = ((iy + 1) * vx_count + ix) as u32;
            let v11 = ((iy + 1) * vx_count + ix + 1) as u32;
            // UE3 front-facing CCW in NDC for upward (+Z) floor normal (world cross product along -Z).
            indices.extend_from_slice(&[v00, v11, v10, v00, v01, v11]);
        }
    }
    let mut layer = TerrainLayerInfo::new(0, "SynthGrid", TerrainUvMapping::default());
    layer.diffuse_texture_path = Some(diffuse_path.to_string());
    let bounds = TerrainAabb::from_positions(verts.iter().map(|v| v.position)).unwrap();
    mesh.vertices = verts;
    mesh.indices = indices;
    mesh.layers = vec![layer];
    mesh.bounds_min = bounds.min;
    mesh.bounds_max = bounds.max;
    mesh.triangle_count = grid_x * grid_y * 2;
    mesh
}

#[test]
fn terrain_frustum_extraction_reverse_z_infinite_and_finite_culls_without_false_culls() {
    use crate::frame::{perspective_reverse_z, view_matrix};

    let cam = FlyCamera::at([0.0, 0.0, 200.0], Rotator::default());
    let vp_inf = cam.view_projection(1280, 720).unwrap();
    let f_inf = extract_frustum(&vp_inf);

    // Chunk in front passes; very far terrain chunk (60_000 uu) passes on infinite reverse-Z!
    let ahead = TerrainAabb {
        min: [500.0, -500.0, 0.0],
        max: [2_500.0, 500.0, 300.0],
    };
    let horizon = TerrainAabb {
        min: [60_000.0, -1_000.0, 0.0],
        max: [62_000.0, 1_000.0, 400.0],
    };
    assert!(ahead.intersects_frustum(&f_inf));
    assert!(
        horizon.intersects_frustum(&f_inf),
        "infinite reverse-Z must never false-cull far terrain chunks"
    );

    // Behind-camera, off-left, off-right, off-top, off-bottom chunks all cull.
    let behind = TerrainAabb {
        min: [-3_000.0, -500.0, 0.0],
        max: [-500.0, 500.0, 300.0],
    };
    let off_left = TerrainAabb {
        min: [500.0, -6_000.0, 0.0],
        max: [1_500.0, -4_000.0, 300.0],
    };
    let off_right = TerrainAabb {
        min: [500.0, 4_000.0, 0.0],
        max: [1_500.0, 6_000.0, 300.0],
    };
    let off_top = TerrainAabb {
        min: [500.0, -200.0, 4_000.0],
        max: [1_500.0, 200.0, 5_000.0],
    };
    let off_bottom = TerrainAabb {
        min: [500.0, -200.0, -5_000.0],
        max: [1_500.0, 200.0, -4_000.0],
    };
    assert!(!behind.intersects_frustum(&f_inf));
    assert!(!off_left.intersects_frustum(&f_inf));
    assert!(!off_right.intersects_frustum(&f_inf));
    assert!(!off_top.intersects_frustum(&f_inf));
    assert!(!off_bottom.intersects_frustum(&f_inf));

    // Overlapping chunk straddling right frustum edge passes.
    let overlapping = TerrainAabb {
        min: [500.0, 0.0, 0.0],
        max: [1_500.0, 6_000.0, 300.0],
    };
    assert!(overlapping.intersects_frustum(&f_inf));

    // Finite reverse-Z culls past far plane without false-culling in-range chunks.
    let view = view_matrix([0.0, 0.0, 200.0], Rotator::default()).unwrap();
    let proj_fin = perspective_reverse_z(90.0, 16.0 / 9.0, 10.0, 10_000.0).unwrap();
    let f_fin = extract_frustum(&proj_fin.mul(&view));
    assert!(ahead.intersects_frustum(&f_fin));
    assert!(!horizon.intersects_frustum(&f_fin));

    // Non-finite view_proj degrades conservatively.
    let mut bad = vp_inf;
    bad.cols[3][3] = f32::NAN;
    assert!(behind.intersects_frustum(&extract_frustum(&bad)));
}

#[test]
fn terrain_chunk_splitting_preserves_all_triangles_and_builds_tight_aabbs() {
    // Small 2x2 terrain stays 1 chunk.
    let small = synthetic_decoded_terrain_mesh();
    let small_chunks = build_terrain_chunks(&small.vertices, &small.indices).unwrap();
    assert_eq!(small_chunks.chunks.len(), 1);
    assert_eq!(small_chunks.index_bytes.len(), small.indices.len() * 4);

    // Large 16x16 terrain (512 triangles) spanning 8192 x 8192 uu splits into 16 tight 2048 uu chunks.
    let large = synthetic_grid_terrain(0.0, 0.0, 16, 16, 512.0, "SynthGrid_Dif");
    let packed = build_terrain_chunks(&large.vertices, &large.indices).unwrap();
    assert_eq!(packed.chunks.len(), 16, "expected 4x4 grid of 2048 uu chunks");
    assert_eq!(packed.index_bytes.len(), large.indices.len() * 4);
    let total_indices: u32 = packed.chunks.iter().map(|c| c.index_count).sum();
    assert_eq!(total_indices as usize, large.indices.len());

    // Verify contiguous non-overlapping index slices and tight AABBs covering every chunk vertex.
    let mut expected_cursor = 0u32;
    for chunk in &packed.chunks {
        assert_eq!(chunk.first_index, expected_cursor);
        expected_cursor += chunk.index_count;
        assert!(chunk.bounds.is_valid());
        assert!(
            chunk.bounds.max_xy_extent() <= TERRAIN_CHUNK_CELL_SIZE_UU + 512.0,
            "chunk XY AABB should stay tight: {:?}",
            chunk.bounds
        );
        let start = chunk.first_index as usize;
        let end = start + chunk.index_count as usize;
        for idx_pos in start..end {
            let vi = read_u32(&packed.index_bytes, idx_pos * 4) as usize;
            let p = large.vertices[vi].position;
            for k in 0..3 {
                assert!(
                    p[k] >= chunk.bounds.min[k] && p[k] <= chunk.bounds.max[k],
                    "vertex {vi} axis {k} outside its chunk AABB"
                );
            }
        }
    }
}

#[test]
fn terrain_texture_dedup_keys_and_bc_mip_chain_validate_format_and_alignment() {
    let snow_a = solid_texture("Snow_A", [220, 225, 230, 255]);
    let snow_b = solid_texture("Snow_B", [220, 225, 230, 255]);
    let rock = solid_texture("Rock", [110, 105, 100, 255]);

    let ka_srgb = rgba_texture_cache_key(&snow_a, 1024, true).unwrap();
    let kb_srgb = rgba_texture_cache_key(&snow_b, 1024, true).unwrap();
    let ka_lin = rgba_texture_cache_key(&snow_a, 1024, false).unwrap();
    let k_rock = rgba_texture_cache_key(&rock, 1024, true).unwrap();

    assert_eq!(ka_srgb, kb_srgb, "byte-identical textures must produce the same cache key");
    assert_ne!(ka_srgb, ka_lin, "sRGB and linear textures must not share a key");
    assert_ne!(ka_srgb, k_rock);

    let red_bc1: [u8; 8] = [0x00, 0xf8, 0, 0, 0, 0, 0, 0];
    let red_bc1_8 = red_bc1.repeat(4);
    let GpuTexture::Compressed(bc1) = synthetic_bc_gpu_texture(
        "TerrainBc1",
        "PF_DXT1",
        &[(&red_bc1_8, 8, 8), (&red_bc1, 4, 4), (&red_bc1, 2, 2), (&red_bc1, 1, 1)],
    ) else {
        panic!("expected Compressed BC1");
    };
    assert_eq!(usable_bc_mip_chain(&bc1, 4096), vec![0, 1, 2, 3]);
    assert!(usable_bc_mip_chain(&bc1, 2).is_empty());
    let k_bc1 = bc_texture_cache_key(&bc1, 4096, true).unwrap();
    assert_eq!(k_bc1.compressed_format, Some(1));

    let green_bc3: [u8; 16] = [0xff, 0xff, 0, 0, 0, 0, 0, 0, 0xe0, 0x07, 0, 0, 0, 0, 0, 0];
    let green_bc3_8 = green_bc3.repeat(4);
    let GpuTexture::Compressed(bc3) = synthetic_bc_gpu_texture(
        "TerrainBc3",
        "PF_DXT5",
        &[(&green_bc3_8, 8, 8), (&green_bc3, 4, 4)],
    ) else {
        panic!("expected Compressed BC3");
    };
    let k_bc3 = bc_texture_cache_key(&bc3, 4096, true).unwrap();
    assert_eq!(k_bc3.compressed_format, Some(3));
    assert_ne!(k_bc1, k_bc3);
}

#[test]
fn terrain_gpu_texture_dedup_bc_compression_and_chunk_frustum_culling() {
    let Some((device, queue, errors)) = headless() else {
        return;
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;

    // 1. Texture deduplication across 3 terrain meshes (same path AND aliased path with identical
    //    pixel payload, plus shared companion *_Nrm map).
    let m0 = synthetic_grid_terrain(0.0, 0.0, 2, 2, 128.0, "SharedSnow_Dif");
    let m1 = synthetic_grid_terrain(500.0, 0.0, 2, 2, 128.0, "SharedSnow_Dif");
    let m2 = synthetic_grid_terrain(1_000.0, 0.0, 2, 2, 128.0, "AliasSnow_Dif");
    let shared_dif = solid_texture("SharedSnow_Dif", [200, 210, 220, 255]);
    let shared_nrm = solid_texture("SharedSnow_Nrm", FLAT_TERRAIN_NORMAL);
    let mut decode_calls = 0usize;
    let mut dedup_source = |path: &str| -> Result<TextureAsset, String> {
        decode_calls += 1;
        match path {
            "SharedSnow_Dif" | "AliasSnow_Dif" => Ok(shared_dif.clone()),
            "SharedSnow_Nrm" | "AliasSnow_Nrm" => Ok(shared_nrm.clone()),
            other => Err(format!("absent {other}")),
        }
    };
    let dedup_renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        format,
        &[m0, m1, m2],
        &mut dedup_source,
    )
    .unwrap();
    assert_eq!(dedup_renderer.stats().textures_uploaded, 1);
    assert_eq!(dedup_renderer.stats().normal_maps_uploaded, 1);
    assert_eq!(dedup_renderer.stats().textures_deduplicated, 4);
    assert_eq!(dedup_renderer.texture_cache_len(), 2);
    assert_eq!(
        decode_calls, 4,
        "path cache must skip re-decoding SharedSnow_Dif/Nrm for second mesh"
    );

    // 2. Hierarchical per-mesh & per-chunk frustum culling during live `capture(...)`.
    let big_mesh = synthetic_grid_terrain(-4_096.0, -4_096.0, 16, 16, 512.0, "SnowRed_Dif");
    let offscreen_mesh = synthetic_grid_terrain(-16_000.0, -1_000.0, 2, 2, 256.0, "SnowRed_Dif");
    let mut red_source = |path: &str| -> Result<TextureAsset, String> {
        match path {
            "SnowRed_Dif" => Ok(solid_texture(path, [230, 30, 30, 255])),
            other => Err(format!("absent {other}")),
        }
    };
    let cull_renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        format,
        &[big_mesh, offscreen_mesh],
        &mut red_source,
    )
    .unwrap();
    assert_eq!(cull_renderer.mesh_count(), 2);
    assert_eq!(cull_renderer.chunk_count(), 17); // 16 chunks + 1 offscreen mesh chunk

    let lighting = TerrainLightingUniform {
        sun_direction: [0.0, 0.0, 1.0],
        sun_color: [1.0, 1.0, 1.0],
        sky_upper: [0.2, 0.2, 0.2],
        sky_lower: [0.2, 0.2, 0.2],
        exposure: 1.0,
        fog_color: [0.0, 0.0, 0.0],
        fog_start: 0.0,
        fog_end: 0.0,
        fog_max_opacity: 0.0,
        fog_height: crate::render::DEFAULT_FOG_HEIGHT,
        fog_height_falloff: 0.0,
        fog_density: 0.0,
        fog_inscatter_strength: 0.0,
        fog_is_slab: false,
        fog_extinction_distance: 100_000.0,
        fog_secondary: None,
        rim_color: None,
    };

    // Camera at center looking +X and pitched down -25 deg: draws forward chunks, culls rear chunks & offscreen mesh.
    let eye = [0.0, 0.0, 400.0];
    let cam_fwd = FlyCamera::at(eye, Rotator::new(-4_500, 0, 0));
    let cam_fwd_u = TerrainCameraUniform {
        view_proj: cam_fwd.view_projection(32, 32).unwrap(),
        camera_pos: eye,
    };
    let rgba_fwd = cull_renderer
        .capture(&device, &queue, (32, 32), &cam_fwd_u, &lighting)
        .unwrap();
    let stats_fwd = cull_renderer.last_cull_stats();
    assert_eq!(stats_fwd.total_meshes, 2);
    assert_eq!(stats_fwd.drawn_meshes, 1);
    assert_eq!(stats_fwd.culled_meshes, 1);
    assert_eq!(stats_fwd.total_chunks, 17);
    assert!(
        stats_fwd.drawn_chunks > 0 && stats_fwd.culled_chunks >= 9,
        "expected rear terrain chunks + offscreen mesh to cull: {stats_fwd:?}"
    );
    assert_eq!(stats_fwd.drawn_chunks + stats_fwd.culled_chunks, stats_fwd.total_chunks);
    assert_eq!(
        stats_fwd.drawn_triangles + stats_fwd.culled_triangles,
        cull_renderer.stats().triangles as u64
    );
    let px_center = &rgba_fwd[(16 * 32 + 16) * 4..][..4];
    assert!(
        px_center[0] > 120 && px_center[0] > px_center[2].saturating_add(50),
        "visible terrain chunks must render red at center: {px_center:?}"
    );

    // Camera looking straight up into sky (+80 deg pitch): all terrain chunks below eye cull cleanly.
    let cam_up = FlyCamera::at([0.0, 0.0, 1_000.0], Rotator::new(14_500, 0, 0));
    let cam_up_u = TerrainCameraUniform {
        view_proj: cam_up.view_projection(32, 32).unwrap(),
        camera_pos: [0.0, 0.0, 1_000.0],
    };
    let _ = cull_renderer
        .capture(&device, &queue, (32, 32), &cam_up_u, &lighting)
        .unwrap();
    let stats_up = cull_renderer.last_cull_stats();
    assert_eq!(stats_up.drawn_chunks, 0);
    assert_eq!(stats_up.culled_chunks, 17);
    assert_eq!(stats_up.drawn_meshes, 0);
    assert_eq!(stats_up.culled_meshes, 2);

    // 3. Native BC1/BC3 GPU upload + CPU RGBA8 fallback on terrain.
    let red_bc1: [u8; 8] = [0x00, 0xf8, 0, 0, 0, 0, 0, 0];
    let red_bc1_8 = red_bc1.repeat(4);
    let bc1_tex = synthetic_bc_gpu_texture(
        "TerrainRedBc1",
        "PF_DXT1",
        &[(&red_bc1_8, 8, 8), (&red_bc1, 4, 4), (&red_bc1, 2, 2), (&red_bc1, 1, 1)],
    );
    let small_mesh = synthetic_grid_terrain(0.0, -200.0, 2, 2, 200.0, "TerrainRedBc1");
    let mut bc_source = |path: &str| -> Result<GpuTexture, String> {
        match path {
            "TerrainRedBc1" => Ok(bc1_tex.clone()),
            other => Err(format!("absent {other}")),
        }
    };
    let fb_renderer = TerrainRenderer::from_meshes_with_gpu_textures(
        &device,
        &queue,
        format,
        std::slice::from_ref(&small_mesh),
        &mut bc_source,
    )
    .unwrap();
    assert_eq!(fb_renderer.stats().bc_textures_uploaded, 0);
    let cam_small = FlyCamera::at([100.0, 0.0, 200.0], Rotator::new(-8_192, 0, 0));
    let cam_small_u = TerrainCameraUniform {
        view_proj: cam_small.view_projection(32, 32).unwrap(),
        camera_pos: [100.0, 0.0, 200.0],
    };
    let rgba_fb = fb_renderer
        .capture(&device, &queue, (32, 32), &cam_small_u, &lighting)
        .unwrap();
    let px_fb = &rgba_fb[(16 * 32 + 16) * 4..][..4];
    assert!(
        px_fb[0] > 140 && px_fb[1] < 20,
        "BC1 CPU RGBA8 fallback on terrain must render red: {px_fb:?}"
    );

    if let Some((bc_device, bc_queue, bc_errors)) = headless_with_bc() {
        let native_renderer = TerrainRenderer::from_meshes_with_gpu_textures(
            &bc_device,
            &bc_queue,
            format,
            std::slice::from_ref(&small_mesh),
            &mut bc_source,
        )
        .unwrap();
        assert_eq!(native_renderer.stats().bc_textures_uploaded, 1);
        assert!(
            native_renderer.stats().texture_bytes * 4 < fb_renderer.stats().texture_bytes,
            "native BC1 terrain texture must use < 1/4 VRAM of RGBA8: bc={} rgba={}",
            native_renderer.stats().texture_bytes,
            fb_renderer.stats().texture_bytes
        );
        let rgba_bc = native_renderer
            .capture(&bc_device, &bc_queue, (32, 32), &cam_small_u, &lighting)
            .unwrap();
        let px_bc = &rgba_bc[(16 * 32 + 16) * 4..][..4];
        assert!(
            px_bc[0] > 140 && px_bc[1] < 20,
            "native BC1 terrain texture must render red: {px_bc:?}"
        );
        let errs_bc = bc_errors.lock().unwrap();
        assert!(errs_bc.is_empty(), "BC device wgpu validation errors: {:?}", *errs_bc);
    }

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}
