//! Wave 12 #6 synthetic unit + headless-wgpu GPU E2E tests proving that
//! `translucent_without_alpha` opaque-diffuse shader-alpha slots stay alive into
//! `Sm3RuntimeScene` binding when SM3 is enabled, while unbound fallback batches and
//! `blended_undecoded` slots are strictly skipped with zero solid-quad artifacts:
//!   (a) When SM3 is disabled, or a `translucent_without_alpha` batch fails to bind SM3, or
//!       `set_sm3_shaders_enabled(false)` is toggled at runtime, the batch is skipped with zero
//!       opaque solid-quad fallback artifacts.
//!   (b) When SM3 binds a `translucent_without_alpha` slot, the batch is retained and drawn via
//!       SM3 procedural alpha blending — even alongside an unbound `translucent_without_alpha`
//!       slot pruned in the same `DrawPlan` (preserving `Sm3RuntimeScene` batch indexing).
//!   (c) `blended_undecoded` slots remain skipped in all modes (SM3 disabled and SM3 enabled).
//!   (d) Zero `wgpu` validation / uncaptured errors across every scenario.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). 100% synthetic fixtures (`AGENTS.md` Rule 9).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MaterialStatus, MaterialTexture, MeshStatus,
    Placement, Pose, SceneMaterial, SceneMesh, SceneTexture, TextureSource,
};
use ow_assets::texture::{GpuTexture, TextureAsset};
use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::material::{Blend, MaterialInfo, MaterialLibrary};
use ow_host::render::{FogParams, Lighting, SceneRenderer};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::sm3_runtime::Sm3ShaderLibrary;
use ow_host::sm3_wgsl::{RefShaderCacheIndex, SM3_END_TOKEN, SM3_PS_VERSION};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

type ValidationErrors = Arc<Mutex<Vec<String>>>;

const BOUND_SHADER_ALPHA_GUID: [u8; 16] = [0xA1; 16];
const UNBOUND_SHADER_ALPHA_GUID: [u8; 16] = [0xB2; 16];
const SYNTH_PS_ID: [u8; 16] = [0x51; 16];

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

/// Builds a minimal synthetic `ps_3_0` shader that outputs a constant semi-transparent RGBA color
/// (`def c0, r, g, b, a; mov oC0, c0; end`) — modeling a BL2 shader-alpha FX/TitleCard material
/// that computes procedural alpha in its pixel shader despite an opaque DXT1 diffuse texture.
fn synth_ps_const_rgba_bytes(rgba: [f32; 4]) -> Vec<u8> {
    let words: [u32; 11] = [
        SM3_PS_VERSION,
        0x0500_0051, // def (5 operands: dst c0 + 4 f32)
        0xA00F_0000, // dst c0.xyzw
        rgba[0].to_bits(),
        rgba[1].to_bits(),
        rgba[2].to_bits(),
        rgba[3].to_bits(),
        0x0200_0001, // mov (2 operands)
        0x800F_0800, // dst oC0.xyzw
        0xA0E4_0000, // src c0.xyzw
        SM3_END_TOKEN,
    ];
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes
}

/// Builds a 100% synthetic in-memory `Sm3ShaderLibrary` containing a single `Engine.ShaderCache`
/// export that binds `BOUND_SHADER_ALPHA_GUID` (`FLocalVertexFactory` /
/// `TBasePassPixelShaderFNoLightMapPolicySkyLight`) to `ps_bytecode`.
fn build_synthetic_sm3_library(ps_bytecode: &[u8]) -> Arc<Sm3ShaderLibrary> {
    let ps_type = "TBasePassPixelShaderFNoLightMapPolicySkyLight";
    let vf_type = "FLocalVertexFactory";
    let friendly_name = "Synth_ShaderAlpha_FX";

    let build_pkg = |export_offset_abs: u32| -> Arc<Package> {
        let mut b = PackageBuilder::new_empty();
        b.names(["None", ps_type, vf_type]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_cache = b.add_import("Core", "Class", pkg_engine, "ShaderCache");
        let ps_fname = b.fname(ps_type, 0);
        let vf_fname = b.fname(vf_type, 0);

        let mut payload = Vec::new();
        // NetIndex(4) + empty tagged property list ("None" FName).
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&b.none());

        // Platform (u8 = 0 PC SM3) + header_extra (u32 = 0) + ShaderTypeCRCMap count (0).
        payload.push(0u8);
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());

        // Shaders array: 1 pixel shader entry.
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&ps_fname);
        payload.extend_from_slice(&SYNTH_PS_ID);
        let shader_skip_patch_pos = payload.len();
        payload.extend_from_slice(&0u32.to_le_bytes()); // patched below
        // FShader body fast-path: [platform: u8, frequency: u8 = 1 (PS), code_len: u32, code...]
        payload.push(0u8);
        payload.push(1u8);
        payload.extend_from_slice(&(ps_bytecode.len() as u32).to_le_bytes());
        payload.extend_from_slice(ps_bytecode);
        let shader_end_rel = payload.len();
        let shader_skip_abs = export_offset_abs + (shader_end_rel as u32);
        payload[shader_skip_patch_pos..shader_skip_patch_pos + 4]
            .copy_from_slice(&shader_skip_abs.to_le_bytes());

        // VertexFactoryCRCMap count (0) + MaterialShaderMaps count (1).
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes());

        // FStaticParameterSet: BaseMaterialId(16) + 4 zero-length arrays (switches, masks, normal, terrain).
        payload.extend_from_slice(&BOUND_SHADER_ALPHA_GUID);
        for _ in 0..4 {
            payload.extend_from_slice(&0u32.to_le_bytes());
        }
        // engine_ver, licensee_ver, unk_ver
        payload.extend_from_slice(&832u32.to_le_bytes());
        payload.extend_from_slice(&46u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        let mat_skip_patch_pos = payload.len();
        payload.extend_from_slice(&0u32.to_le_bytes()); // patched below

        // Material-level shaders count (0).
        payload.extend_from_slice(&0u32.to_le_bytes());
        // Mesh shader maps count (1: FLocalVertexFactory with 1 PS).
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&ps_fname);
        payload.extend_from_slice(&SYNTH_PS_ID);
        payload.extend_from_slice(&ps_fname);
        payload.extend_from_slice(&vf_fname);

        // MaterialId(16) + FriendlyName FString (len incl. NUL + ASCII bytes + NUL).
        payload.extend_from_slice(&BOUND_SHADER_ALPHA_GUID);
        let name_len = (friendly_name.len() + 1) as i32;
        payload.extend_from_slice(&name_len.to_le_bytes());
        payload.extend_from_slice(friendly_name.as_bytes());
        payload.push(0u8);

        let mat_end_rel = payload.len();
        let mat_skip_abs = export_offset_abs + (mat_end_rel as u32);
        payload[mat_skip_patch_pos..mat_skip_patch_pos + 4]
            .copy_from_slice(&mat_skip_abs.to_le_bytes());

        b.add_export(cls_cache, "SynthRefShaderCache", payload);
        let pkg = Package::from_decoded(Default::default(), "SynthShaderCache".into(), b.build())
            .expect("synthetic ShaderCache package must decode");
        Arc::new(pkg)
    };

    // Pass 1 measures exact export_offset; Pass 2 writes exact absolute SkipOffsets.
    let probe_pkg = build_pkg(0);
    let export_offset = u32::try_from(probe_pkg.exports[0].offset).expect("non-negative export offset");
    let final_pkg = build_pkg(export_offset);
    let index = RefShaderCacheIndex::from_package(final_pkg)
        .expect("RefShaderCacheIndex::from_package must parse synthetic cache");
    assert_eq!(index.shaders.len(), 1);
    assert_eq!(index.material_maps.len(), 1);
    Arc::new(Sm3ShaderLibrary::from_index(Arc::new(index), None))
}

fn solid_rgba_texture(name: &str, rgba: [u8; 4]) -> TextureAsset {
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

/// Builds a synthetic 4x4 opaque `PF_DXT1` (BC1) bright-red [`GpuTexture`] through the real
/// `ow-assets` reader (`c0 = 0xF800 > c1 = 0x0000`, all indices 0 => alpha = 255 everywhere).
fn opaque_red_bc1_gpu_texture() -> GpuTexture {
    let red_block: [u8; 8] = [0x00, 0xF8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_DXT1", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[3]));
    for size in [4u32, 2, 1] {
        let bytes = red_block.len() as u32;
        payload.extend(words(&[0, bytes, bytes, 0]));
        payload.extend_from_slice(&red_block);
        payload.extend(words(&[size, size]));
    }
    b.add_export(class, "OpaqueRedBc1", payload);
    let package = Package::from_decoded(Default::default(), "bc1_tex".into(), b.build()).unwrap();
    ow_assets::texture::read_texture_for_gpu(
        &package,
        1,
        4,
        &NoArrayTypes,
        std::path::Path::new("."),
    )
    .expect("read synthetic PF_DXT1 GpuTexture")
}

/// A vertical quad in the local YZ plane facing `-X` (toward a camera at the origin looking `+X`).
fn facing_quad_mesh_asset(half: f32) -> MeshAsset {
    let corners: [([f32; 3], [f32; 2]); 4] = [
        ([0.0, -half, -half], [0.0, 1.0]),
        ([0.0, half, -half], [1.0, 1.0]),
        ([0.0, half, half], [1.0, 0.0]),
        ([0.0, -half, half], [0.0, 0.0]),
    ];
    let mut lod = MeshLod::default();
    lod.uv_set_count = 1;
    lod.index_width = 4;
    lod.vertices = corners
        .into_iter()
        .map(|(position, uv)| {
            let mut v = MeshVertex::default();
            v.position = position;
            v.normal = [-1.0, 0.0, 0.0];
            v.uvs = vec![uv];
            v
        })
        .collect();
    lod.indices = vec![0, 1, 2, 0, 2, 3];
    let mut section = MeshSection::default();
    section.first_index = 0;
    section.face_count = 2;
    section.min_vertex = 0;
    section.max_vertex = 3;
    lod.sections = vec![section];

    let mut asset = MeshAsset::default();
    asset.lods.push(lod);
    asset
}

struct SynthLayerSpec<'a> {
    mat_path: &'a str,
    tex_path: &'a str,
    blend: Blend,
    sm3_guid: Option<[u8; 16]>,
    x_dist: f32,
}

fn build_plan_from_layers(layers: &[SynthLayerSpec<'_>]) -> DrawPlan {
    let mut scene = Scene::empty("SynthWave12Sm3Alpha_P", SceneAssets::new(PathBuf::new()));
    scene.meshes.insert(
        "Synth.Quad".to_string(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(facing_quad_mesh_asset(200.0)),
            section_materials: vec![None],
        },
    );
    let mut library = MaterialLibrary::default();

    // Background opaque blue quad at x = 300.
    let bg_mat = "Synth.Materials.OpaqueBg";
    let bg_tex = "Tex.OpaqueBlue";
    scene.textures.insert(
        bg_tex.to_string(),
        SceneTexture {
            class: "Engine.Texture2D".to_string(),
            holder: None,
        },
    );
    scene.materials.insert(
        bg_mat.to_string(),
        SceneMaterial {
            class: "Engine.Material".to_string(),
            parent: None,
            textures: vec![MaterialTexture {
                path: bg_tex.to_string(),
                parameter: Some("Diffuse".to_string()),
                from: TextureSource::Instance,
                depth: 0,
            }],
            two_sided: Some(true),
            status: MaterialStatus::Read,
        },
    );
    let mut bg_info = MaterialInfo::empty();
    bg_info.blend = Blend::Opaque;
    bg_info.lighting_model = Some("MLM_Unlit".to_string());
    library.materials.insert(bg_mat.to_string(), bg_info);

    let add_placement = |scene: &mut Scene, export: i32, x: f32, mat: &str| {
        scene.placements.insert(
            ExportKey { level: 0, export },
            Placement {
                path: format!("TheWorld.PersistentLevel.StaticMeshActor_{export}.StaticMeshComponent0"),
                owner_class: "Engine.StaticMeshActor".to_string(),
                mesh: "Synth.Quad".to_string(),
                pose: Pose::Attached {
                    actor: ActorPose {
                        location: [x, 0.0, 0.0],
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
                materials: vec![Some(mat.to_string())],
            },
        );
    };
    add_placement(&mut scene, 1, 300.0, bg_mat);

    for (i, layer) in layers.iter().enumerate() {
        scene.textures.insert(
            layer.tex_path.to_string(),
            SceneTexture {
                class: "Engine.Texture2D".to_string(),
                holder: None,
            },
        );
        scene.materials.insert(
            layer.mat_path.to_string(),
            SceneMaterial {
                class: "Engine.Material".to_string(),
                parent: None,
                textures: vec![MaterialTexture {
                    path: layer.tex_path.to_string(),
                    parameter: Some("Diffuse".to_string()),
                    from: TextureSource::Instance,
                    depth: 0,
                }],
                two_sided: Some(true),
                status: MaterialStatus::Read,
            },
        );
        let mut info = MaterialInfo::empty();
        info.blend = layer.blend;
        info.lighting_model = Some("MLM_Unlit".to_string());
        if let Some(guid) = layer.sm3_guid {
            info.sm3_material_id = Some(guid);
            info.sm3_base_material_id = Some(guid);
            info.base = Some(layer.mat_path.to_string());
        }
        library.materials.insert(layer.mat_path.to_string(), info);
        add_placement(&mut scene, (i as i32) + 2, layer.x_dist, layer.mat_path);
    }

    DrawPlan::build_with(&scene, Some(&library))
}

fn capture_center_rgba(
    renderer: &mut SceneRenderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> [u8; 4] {
    renderer.set_ink_outlines(false);
    renderer.set_hdr_post_process(false);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(32, 32).expect("finite view_proj");
    let rgba = renderer
        .capture(device, queue, (32, 32), &vp, [0.0; 3])
        .expect("headless capture");
    let off = (16 * 32 + 16) * 4;
    [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
}

fn unlit_lighting() -> Lighting {
    let mut l = Lighting::viewer();
    l.fog = FogParams::disabled();
    l
}

#[test]
fn translucent_without_alpha_bound_by_sm3_renders_and_disabled_or_unbound_skips_cleanly_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    // Synthetic SM3 shader outputs procedural 50%-alpha bright green (0.0, 1.0, 0.0, 0.5)
    // while the diffuse texture is opaque red BC1 (alpha = 255 everywhere).
    let ps_bytes = synth_ps_const_rgba_bytes([0.0, 1.0, 0.0, 0.5]);
    let sm3_lib = build_synthetic_sm3_library(&ps_bytes);

    let bg_blue_tex = GpuTexture::Rgba(solid_rgba_texture("BgBlue", [0, 0, 220, 255]));
    let fg_red_bc1 = opaque_red_bc1_gpu_texture();

    let mut tex_source = |path: &str| -> Result<GpuTexture, String> {
        match path {
            "Tex.OpaqueBlue" => Ok(bg_blue_tex.clone()),
            "Tex.OpaqueRedBc1" => Ok(fg_red_bc1.clone()),
            other => Err(format!("missing synthetic texture {other}")),
        }
    };

    // ------------------------------------------------------------------
    // (a1) SM3 disabled: opaque-DXT1 `translucent_without_alpha` slot is
    //      skipped at upload time with ZERO red solid-quad artifact.
    // ------------------------------------------------------------------
    let plan_bound_candidate = build_plan_from_layers(&[SynthLayerSpec {
        mat_path: "FX_Synth.Materials.Mat_SmokePlume_Synth",
        tex_path: "Tex.OpaqueRedBc1",
        blend: Blend::Translucent,
        sm3_guid: Some(BOUND_SHADER_ALPHA_GUID),
        x_dist: 180.0,
    }]);
    let mut r_off = SceneRenderer::new_with_gpu_textures_and_sm3(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan_bound_candidate,
        unlit_lighting(),
        &mut tex_source,
        Some(None),
    )
    .expect("SceneRenderer with SM3 disabled");
    assert_eq!(r_off.upload.translucent_without_alpha, 1);
    assert_eq!(r_off.upload.skipped_instances, 1);
    assert_eq!(r_off.blended_instances(), 0);
    let px_off = capture_center_rgba(&mut r_off, &device, &queue);
    assert_eq!(r_off.last_visible_blended(), 0);
    assert!(
        px_off[2] > 180 && px_off[0] < 20 && px_off[1] < 20,
        "SM3-disabled capture must show pure blue background (zero opaque-red quad), got {px_off:?}"
    );

    // ------------------------------------------------------------------
    // (a2) SM3 enabled, but `translucent_without_alpha` slot fails to bind
    //      SM3 (missing GUID in ShaderCache): pruned right after SM3 build,
    //      ZERO red solid-quad fallback artifact!
    // ------------------------------------------------------------------
    let plan_unbound = build_plan_from_layers(&[SynthLayerSpec {
        mat_path: "FX_Synth.Materials.Mat_UnboundShaderAlpha",
        tex_path: "Tex.OpaqueRedBc1",
        blend: Blend::Translucent,
        sm3_guid: Some(UNBOUND_SHADER_ALPHA_GUID),
        x_dist: 180.0,
    }]);
    let mut r_unbound = SceneRenderer::new_with_gpu_textures_and_sm3(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan_unbound,
        unlit_lighting(),
        &mut tex_source,
        Some(Some(Arc::clone(&sm3_lib))),
    )
    .expect("SceneRenderer with SM3 enabled (unbound slot)");
    assert_eq!(r_unbound.upload.translucent_without_alpha, 1);
    assert_eq!(r_unbound.upload.skipped_instances, 1);
    assert_eq!(r_unbound.blended_instances(), 0);
    let px_unbound = capture_center_rgba(&mut r_unbound, &device, &queue);
    assert_eq!(r_unbound.last_visible_blended(), 0);
    assert!(
        px_unbound[2] > 180 && px_unbound[0] < 20 && px_unbound[1] < 20,
        "unbound translucent_without_alpha slot must stay skipped (pure blue bg), got {px_unbound:?}"
    );

    // ------------------------------------------------------------------
    // (b) SM3 enabled and `translucent_without_alpha` slot BINDS SM3:
    //     retained and drawn via SM3 procedural alpha (50% green over blue),
    //     and runtime `set_sm3_shaders_enabled(false)` skips it cleanly!
    // ------------------------------------------------------------------
    let mut r_bound = SceneRenderer::new_with_gpu_textures_and_sm3(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan_bound_candidate,
        unlit_lighting(),
        &mut tex_source,
        Some(Some(Arc::clone(&sm3_lib))),
    )
    .expect("SceneRenderer with SM3 enabled (bound slot)");
    assert_eq!(
        r_bound.upload.translucent_without_alpha, 0,
        "SM3-bound translucent_without_alpha slot must not be counted as skipped"
    );
    assert_eq!(r_bound.upload.skipped_instances, 0);
    assert_eq!(r_bound.blended_instances(), 1);
    let sm3_stats = r_bound
        .sm3_runtime_stats()
        .expect("Sm3RuntimeScene must be built");
    assert_eq!(sm3_stats.bound_materials, 1);
    assert_eq!(sm3_stats.bound_batches, 1);

    let px_bound = capture_center_rgba(&mut r_bound, &device, &queue);
    assert_eq!(r_bound.last_visible_blended(), 1);
    // SM3 emitted linear (0.0, 1.0, 0.0, 0.5) alpha-blended over blue background => strong green
    // AND preserved blue, with zero red from the opaque BC1 diffuse!
    assert!(
        px_bound[1] > 140 && px_bound[2] > 100 && px_bound[0] < 20,
        "SM3-bound translucent_without_alpha slot must alpha-blend procedural green over blue bg, got {px_bound:?}"
    );

    // Toggling SM3 off at runtime must NEVER fall back to opaque red Wave 8 rendering!
    r_bound.set_sm3_shaders_enabled(false);
    assert_eq!(r_bound.blended_instances(), 0);
    let px_toggled_off = capture_center_rgba(&mut r_bound, &device, &queue);
    assert_eq!(r_bound.last_visible_blended(), 0);
    assert!(
        px_toggled_off[2] > 180 && px_toggled_off[0] < 20 && px_toggled_off[1] < 20,
        "runtime set_sm3_shaders_enabled(false) must skip SM3-only shader-alpha batch (no solid-red fallback), got {px_toggled_off:?}"
    );

    assert_no_gpu_errors(&errors);
}

#[test]
fn mixed_bound_and_unbound_twa_plus_blended_undecoded_preserves_sm3_indexing_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    let ps_bytes = synth_ps_const_rgba_bytes([0.0, 1.0, 0.0, 0.5]);
    let sm3_lib = build_synthetic_sm3_library(&ps_bytes);
    let bg_blue_tex = GpuTexture::Rgba(solid_rgba_texture("BgBlue", [0, 0, 220, 255]));
    let fg_red_bc1 = opaque_red_bc1_gpu_texture();

    let mut tex_source = |path: &str| -> Result<GpuTexture, String> {
        match path {
            "Tex.OpaqueBlue" => Ok(bg_blue_tex.clone()),
            "Tex.OpaqueRedBc1" => Ok(fg_red_bc1.clone()),
            other => Err(format!("undecodable synthetic texture {other}")),
        }
    };

    // Scene contains:
    //  - background: opaque blue (x = 300)
    //  - layer 1: unbound `translucent_without_alpha` (x = 220, opaque BC1, missing GUID) -> PRUNED
    //  - layer 2: bound `translucent_without_alpha` (x = 180, opaque BC1, valid GUID) -> KEPT + SM3
    //  - layer 3: `blended_undecoded` (x = 140, missing texture, even with valid GUID!) -> PRE-SKIPPED
    let plan = build_plan_from_layers(&[
        SynthLayerSpec {
            mat_path: "FX_Synth.Materials.Mat_UnboundFirst",
            tex_path: "Tex.OpaqueRedBc1",
            blend: Blend::Translucent,
            sm3_guid: Some(UNBOUND_SHADER_ALPHA_GUID),
            x_dist: 220.0,
        },
        SynthLayerSpec {
            mat_path: "FX_Synth.Materials.Mat_BoundSecond",
            tex_path: "Tex.OpaqueRedBc1",
            blend: Blend::Translucent,
            sm3_guid: Some(BOUND_SHADER_ALPHA_GUID),
            x_dist: 180.0,
        },
        SynthLayerSpec {
            mat_path: "FX_Synth.Materials.Mat_UndecodedBlended",
            tex_path: "Tex.DoesNotExist",
            blend: Blend::Translucent,
            sm3_guid: Some(BOUND_SHADER_ALPHA_GUID),
            x_dist: 140.0,
        },
    ]);

    // 1. SM3 enabled: layer 3 pre-skipped (`blended_undecoded`), layer 1 pruned (`translucent_without_alpha`),
    //    layer 2 retained & drawn via SM3 with intact batch index!
    let mut r_on = SceneRenderer::new_with_gpu_textures_and_sm3(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        unlit_lighting(),
        &mut tex_source,
        Some(Some(Arc::clone(&sm3_lib))),
    )
    .expect("mixed SceneRenderer with SM3 enabled");
    assert_eq!(r_on.upload.blended_undecoded, 1);
    assert_eq!(r_on.upload.translucent_without_alpha, 1);
    assert_eq!(r_on.upload.skipped_instances, 2);
    assert_eq!(r_on.blended_instances(), 1);
    let px_on = capture_center_rgba(&mut r_on, &device, &queue);
    assert_eq!(r_on.last_visible_blended(), 1);
    assert!(
        px_on[1] > 140 && px_on[2] > 100 && px_on[0] < 20,
        "bound layer 2 must still render green-over-blue after pruning earlier layer 1, got {px_on:?}"
    );

    // 2. SM3 disabled: layer 3 pre-skipped (`blended_undecoded`), layers 1 & 2 both skipped
    //    (`translucent_without_alpha == 2`), total `skipped_instances == 3`, 0 blended drawn.
    let mut r_off = SceneRenderer::new_with_gpu_textures_and_sm3(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        unlit_lighting(),
        &mut tex_source,
        Some(None),
    )
    .expect("mixed SceneRenderer with SM3 disabled");
    assert_eq!(r_off.upload.blended_undecoded, 1);
    assert_eq!(r_off.upload.translucent_without_alpha, 2);
    assert_eq!(r_off.upload.skipped_instances, 3);
    assert_eq!(r_off.blended_instances(), 0);
    let px_off = capture_center_rgba(&mut r_off, &device, &queue);
    assert_eq!(r_off.last_visible_blended(), 0);
    assert!(
        px_off[2] > 180 && px_off[0] < 20 && px_off[1] < 20,
        "SM3-disabled mixed scene must draw pure blue background only, got {px_off:?}"
    );

    assert_no_gpu_errors(&errors);
}
