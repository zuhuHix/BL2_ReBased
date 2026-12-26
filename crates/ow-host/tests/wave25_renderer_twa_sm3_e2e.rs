//! Wave 25 #1 synthetic unit + headless-wgpu GPU E2E tests covering:
//! 1. `translucent_without_alpha` / `twa_slot_bound_sm3` classification & SM3 slot-bound gating
//!    (opaque-DXT1 shader-alpha FX & TitleCard materials plus untextured SM3-only slots bind
//!    cleanly, while empty/unbound/SM3-off stand-ins are skipped without solid-quad artifacts).
//! 2. Normal / emissive / specular non-stub fallback hygiene (stub flags, unflagged
//!    `Common_Textures.Stub.*` paths, empty paths, and failing candidates never pollute material
//!    channels or emit sRGB-grey normals/emissive).
//! 3. Coarse per-batch SM3 dynamic-light culling cap aligned to `DISCRETE_GPU_MAX_DYNAMIC_LIGHTS`
//!    (`64`) while strictly respecting integrated-GPU (`16`) and default (`32`) budgets.
//! 4. `render/cache.rs` bounds, `NaN`/`Inf`/inverted AABB safety, disk-cache pack-key & manifest
//!    validation, and per-device shader/pipeline cache eviction safety.
//! 5. `sm3_wgsl.rs` malformed bytecode/control-flow/register rejection, deep & `NaN`/`Inf`
//!    `Sm3UniformExpr` graph safety, and live `wgpu`/Naga WGSL validation.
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
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::draw::{DiffuseCandidate, DrawPlan, MaterialSlotExtra, Sm3MaterialData};
use ow_host::executor::block_on;
use ow_host::lighting::{
    DISCRETE_GPU_MAX_DYNAMIC_LIGHTS, DynamicLight, MAX_DYNAMIC_LIGHTS,
};
use ow_host::material::{Blend, MaterialInfo, MaterialLibrary};
use ow_host::render::{
    CachedGpuTexture, CachedTextureFormat, CachedTextureMip, DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS,
    DeviceRenderCache, FogParams, GpuTextureDiskCache, INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS,
    Lighting, SceneRenderer, SourceFileStamp, TwaBatchAction, aabb_intersects_sphere,
    classify_twa_batch_action, clear_device_resource_cache, device_resource_cache_len,
    effective_sm3_batch_light_cap, is_usable_non_stub_candidate, sm3_slot_has_shader_candidate,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::sm3_runtime::Sm3ShaderLibrary;
use ow_host::sm3_wgsl::{
    GlobalShaderCache, RefShaderCacheIndex, SM3_END_TOKEN, SM3_PS_VERSION, SM3_VS_VERSION,
    Sm3Error, Sm3FoldedMathOp, Sm3UniformExpr, Sm3UniformParamLookup, compile_sm3_to_wgsl,
    decode_compiled_shader_blob, encode_compiled_shader_blob,
};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

/// Serializes all headless `wgpu` adapter/device tests so concurrent tests do not race on GPU
/// queues or process-wide device cache counters.
static GPU_LOCK: Mutex<()> = Mutex::new(());

type ValidationErrors = Arc<Mutex<Vec<String>>>;

const FX_ALPHA_GUID: [u8; 16] = [0xC1; 16];
const TITLECARD_ALPHA_GUID: [u8; 16] = [0xC2; 16];
const OPAQUE_SM3_GUID: [u8; 16] = [0xC3; 16];
const UNBOUND_GUID: [u8; 16] = [0xD9; 16];
const SYNTH_PS_FX_ID: [u8; 16] = [0x61; 16];
const SYNTH_PS_TITLE_ID: [u8; 16] = [0x62; 16];
const SYNTH_PS_OPAQUE_ID: [u8; 16] = [0x63; 16];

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

fn op_tok(opcode: u16, control: u8, arg_len: usize) -> u32 {
    u32::from(opcode) | (u32::from(control) << 16) | ((arg_len as u32) << 24)
}

fn reg_tok(reg_type: u8, reg_num: u16) -> u32 {
    let lo3 = u32::from(reg_type & 0x7) << 28;
    let hi2 = u32::from((reg_type >> 3) & 0x3) << 11;
    0x8000_0000 | lo3 | hi2 | u32::from(reg_num & 0x7FF)
}

fn dst_tok(reg_type: u8, reg_num: u16, mask: u8, sat: bool) -> u32 {
    reg_tok(reg_type, reg_num)
        | (u32::from(mask & 0xF) << 16)
        | if sat { 1 << 20 } else { 0 }
}

fn src_tok(reg_type: u8, reg_num: u16, swz: [u8; 4], src_mod: u8) -> u32 {
    let s = u32::from(swz[0] & 3)
        | (u32::from(swz[1] & 3) << 2)
        | (u32::from(swz[2] & 3) << 4)
        | (u32::from(swz[3] & 3) << 6);
    reg_tok(reg_type, reg_num) | (s << 16) | (u32::from(src_mod & 0xF) << 24)
}

fn words_to_bytes(tokens: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(tokens.len() * 4);
    for &w in tokens {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes
}

fn synth_ps_const_rgba_bytes(rgba: [f32; 4]) -> Vec<u8> {
    words_to_bytes(&[
        SM3_PS_VERSION,
        op_tok(81, 0, 5), // def c0
        dst_tok(2, 0, 0xF, false),
        rgba[0].to_bits(),
        rgba[1].to_bits(),
        rgba[2].to_bits(),
        rgba[3].to_bits(),
        op_tok(1, 0, 2), // mov oC0, c0
        dst_tok(8, 0, 0xF, false),
        src_tok(2, 0, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ])
}

/// Builds a synthetic `Sm3ShaderLibrary` binding multiple `(guid, ps_id, friendly_name, ps_bytes)`
/// entries inside a single `Engine.ShaderCache` package.
fn build_multi_sm3_library(entries: &[([u8; 16], [u8; 16], &str, Vec<u8>)]) -> Arc<Sm3ShaderLibrary> {
    let ps_type = "TBasePassPixelShaderFNoLightMapPolicySkyLight";
    let vf_type = "FLocalVertexFactory";

    let build_pkg = |export_offset_abs: u32| -> Arc<Package> {
        let mut b = PackageBuilder::new_empty();
        b.names(["None", ps_type, vf_type]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_cache = b.add_import("Core", "Class", pkg_engine, "ShaderCache");
        let ps_fname = b.fname(ps_type, 0);
        let vf_fname = b.fname(vf_type, 0);

        let mut payload = Vec::new();
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&b.none());

        // Platform(0) + header_extra(0) + ShaderTypeCRCMap(0)
        payload.push(0u8);
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());

        // Shaders array
        payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (_, ps_id, _, ps_bytes) in entries {
            payload.extend_from_slice(&ps_fname);
            payload.extend_from_slice(ps_id);
            let skip_pos = payload.len();
            payload.extend_from_slice(&0u32.to_le_bytes());
            payload.push(0u8);
            payload.push(1u8);
            payload.extend_from_slice(&(ps_bytes.len() as u32).to_le_bytes());
            payload.extend_from_slice(ps_bytes);
            let skip_abs = export_offset_abs + (payload.len() as u32);
            payload[skip_pos..skip_pos + 4].copy_from_slice(&skip_abs.to_le_bytes());
        }

        // VertexFactoryCRCMap(0) + MaterialShaderMaps
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (guid, ps_id, friendly_name, _) in entries {
            payload.extend_from_slice(guid);
            for _ in 0..4 {
                payload.extend_from_slice(&0u32.to_le_bytes());
            }
            payload.extend_from_slice(&832u32.to_le_bytes());
            payload.extend_from_slice(&46u32.to_le_bytes());
            payload.extend_from_slice(&0u32.to_le_bytes());
            let mat_skip_pos = payload.len();
            payload.extend_from_slice(&0u32.to_le_bytes());

            payload.extend_from_slice(&0u32.to_le_bytes()); // material shaders
            payload.extend_from_slice(&1u32.to_le_bytes()); // mesh shader maps
            payload.extend_from_slice(&1u32.to_le_bytes()); // 1 PS
            payload.extend_from_slice(&ps_fname);
            payload.extend_from_slice(ps_id);
            payload.extend_from_slice(&ps_fname);
            payload.extend_from_slice(&vf_fname);

            payload.extend_from_slice(guid);
            let name_len = (friendly_name.len() + 1) as i32;
            payload.extend_from_slice(&name_len.to_le_bytes());
            payload.extend_from_slice(friendly_name.as_bytes());
            payload.push(0u8);

            let mat_skip_abs = export_offset_abs + (payload.len() as u32);
            payload[mat_skip_pos..mat_skip_pos + 4].copy_from_slice(&mat_skip_abs.to_le_bytes());
        }

        b.add_export(cls_cache, "SynthMultiShaderCache", payload);
        let pkg = Package::from_decoded(Default::default(), "SynthMultiCache".into(), b.build())
            .expect("synthetic ShaderCache package must decode");
        Arc::new(pkg)
    };

    let probe = build_pkg(0);
    let export_offset = u32::try_from(probe.exports[0].offset).expect("valid offset");
    let final_pkg = build_pkg(export_offset);
    let index = RefShaderCacheIndex::from_package(final_pkg).expect("parse synthetic ShaderCache");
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
    payload.extend(words(&[1]));
    payload.extend(words(&[0, 8, 8, 0]));
    payload.extend_from_slice(&red_block);
    payload.extend(words(&[4, 4]));
    b.add_export(class, "OpaqueRedBc1", payload);
    let package = Package::from_decoded(Default::default(), "tex_bc1".into(), b.build()).unwrap();
    ow_assets::texture::read_texture_for_gpu(
        &package,
        1,
        4,
        &NoArrayTypes,
        std::path::Path::new("."),
    )
    .expect("read synthetic PF_DXT1 GpuTexture")
}

fn facing_quad_mesh(half_extent: f32) -> MeshAsset {
    let h = half_extent;
    let corners: [([f32; 3], [f32; 2]); 4] = [
        ([0.0, -h, -h], [0.0, 1.0]),
        ([0.0, h, -h], [1.0, 1.0]),
        ([0.0, h, h], [1.0, 0.0]),
        ([0.0, -h, h], [0.0, 0.0]),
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

fn unlit_lighting() -> Lighting {
    let mut l = Lighting::viewer();
    l.fog = FogParams::disabled();
    l
}

fn capture_center_rgba(
    renderer: &mut SceneRenderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> [u8; 4] {
    renderer.set_ink_outlines(false);
    renderer.set_hdr_post_process(false);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(32, 32).expect("valid view_projection");
    let rgba = renderer
        .capture(device, queue, (32, 32), &vp, [0.0; 3])
        .expect("capture must succeed");
    let idx = (16 * 32 + 16) * 4;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

struct QuadSpec<'a> {
    mat_path: &'a str,
    tex_path: Option<&'a str>,
    blend: Blend,
    unlit: bool,
    sm3_guid: Option<[u8; 16]>,
    empty_sm3: bool,
    x_dist: f32,
}

fn build_plan(quads: &[QuadSpec<'_>]) -> DrawPlan {
    let mut scene = Scene::empty("SynthWave25_P", SceneAssets::new(PathBuf::new()));
    scene.meshes.insert(
        "Synth.Quad".to_string(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(facing_quad_mesh(200.0)),
            section_materials: vec![None],
        },
    );
    let mut library = MaterialLibrary::default();

    for (idx, q) in quads.iter().enumerate() {
        let mut mat_textures = Vec::new();
        if let Some(tp) = q.tex_path {
            mat_textures.push(MaterialTexture {
                path: tp.to_string(),
                parameter: Some("Diffuse".to_string()),
                from: TextureSource::Instance,
                depth: 0,
            });
            scene.textures.insert(
                tp.to_string(),
                SceneTexture {
                    class: "Engine.Texture2D".to_string(),
                    holder: None,
                },
            );
        }
        scene.materials.insert(
            q.mat_path.to_string(),
            SceneMaterial {
                class: "Engine.MaterialInstanceConstant".to_string(),
                parent: None,
                textures: mat_textures,
                two_sided: Some(true),
                status: MaterialStatus::Read,
            },
        );
        let mut info = MaterialInfo::empty();
        info.blend = q.blend;
        if q.unlit {
            info.lighting_model = Some("MLM_Unlit".to_string());
        }
        if let Some(guid) = q.sm3_guid {
            info.sm3_material_id = Some(guid);
            info.sm3_base_material_id = Some(guid);
            info.base = Some(q.mat_path.to_string());
        }
        if let Some(tp) = q.tex_path {
            info.cooked_textures.push(tp.to_string());
        }
        library.materials.insert(q.mat_path.to_string(), info);

        scene.placements.insert(
            ExportKey {
                level: 0,
                export: (idx as i32) + 1,
            },
            Placement {
                path: format!(
                    "TheWorld.PersistentLevel.StaticMeshActor_{idx}.StaticMeshComponent0"
                ),
                owner_class: "Engine.StaticMeshActor".to_string(),
                mesh: "Synth.Quad".to_string(),
                pose: Pose::Attached {
                    actor: ActorPose {
                        location: [q.x_dist, 0.0, 0.0],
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
                materials: vec![Some(q.mat_path.to_string())],
            },
        );
    }

    let mut plan = DrawPlan::build_with(&scene, Some(&library));
    for q in quads {
        if q.empty_sm3
            && let Some(slot) = plan.slots.iter_mut().find(|s| s.path == q.mat_path)
        {
            slot.extra = Some(Box::new(MaterialSlotExtra {
                sm3: Some(Box::new(Sm3MaterialData::default())),
                ..MaterialSlotExtra::default()
            }));
        }
        // Keep untextured SM3-only translucent batches alive in synthetic plan if DrawPlan skipped
        // them as untextured blended (`blended_skipped`).
        if q.tex_path.is_none() && q.blend == Blend::Translucent {
            let slot_idx = if let Some(pos) = plan.slots.iter().position(|s| s.path == q.mat_path) {
                pos as u32
            } else {
                let mut slot = plan.slots[0].clone();
                slot.path = q.mat_path.into();
                slot.diffuse.clear();
                slot.constant = None;
                slot.blend = Blend::Translucent;
                slot.unlit = q.unlit;
                slot.extra = q.sm3_guid.map(|g| {
                    Box::new(MaterialSlotExtra {
                        sm3: Some(Box::new(Sm3MaterialData {
                            material_id: Some(g),
                            base_material_id: Some(g),
                            ..Sm3MaterialData::default()
                        })),
                        ..MaterialSlotExtra::default()
                    })
                });
                let idx = plan.slots.len() as u32;
                plan.slots.push(slot);
                idx
            };
            if !plan.batches.iter().any(|b| b.key.material == Some(slot_idx))
                && let Some(mut batch) = plan.batches.first().cloned()
            {
                batch.key.material = Some(slot_idx);
                if let Some(inst) = batch.instances.first_mut() {
                    inst.world.cols[3][0] = q.x_dist;
                }
                plan.batches.push(batch);
            }
        }
    }
    plan
}

// ============================================================================
// 1. TWA Classification & SM3 Slot-Bound Gating
// ============================================================================

#[test]
fn twa_classification_and_sm3_shader_candidate_gating_unit() {
    assert_eq!(
        classify_twa_batch_action(true, false, false),
        TwaBatchAction::Prune
    );
    assert_eq!(
        classify_twa_batch_action(true, true, true),
        TwaBatchAction::Prune
    );
    assert_eq!(
        classify_twa_batch_action(false, false, false),
        TwaBatchAction::KeepStandard
    );
    assert_eq!(
        classify_twa_batch_action(false, false, true),
        TwaBatchAction::KeepStandard
    );
    assert_eq!(
        classify_twa_batch_action(false, true, true),
        TwaBatchAction::KeepSm3Only
    );
    assert_eq!(
        classify_twa_batch_action(false, true, false),
        TwaBatchAction::Prune
    );

    let plan = build_plan(&[QuadSpec {
        mat_path: "Synth.Mat.Base",
        tex_path: Some("Tex.OpaqueBlue"),
        blend: Blend::Opaque,
        unlit: true,
        sm3_guid: None,
        empty_sm3: false,
        x_dist: 300.0,
    }]);
    let mut slot = plan.slots[0].clone();
    assert!(!sm3_slot_has_shader_candidate(&slot));

    // Empty Sm3MaterialData stand-in (both GUIDs None) must be rejected.
    slot.extra = Some(Box::new(MaterialSlotExtra {
        sm3: Some(Box::new(Sm3MaterialData::default())),
        ..MaterialSlotExtra::default()
    }));
    assert!(!sm3_slot_has_shader_candidate(&slot));

    // Decal without inline sm3 data is still eligible (resolved via lookup_decal_sm3_data).
    slot.extra = Some(Box::new(MaterialSlotExtra {
        is_decal: true,
        sm3: None,
        ..MaterialSlotExtra::default()
    }));
    assert!(sm3_slot_has_shader_candidate(&slot));

    // Slot with base_material_id or material_id is eligible.
    slot.extra = Some(Box::new(MaterialSlotExtra {
        sm3: Some(Box::new(Sm3MaterialData {
            base_material_id: Some(FX_ALPHA_GUID),
            ..Sm3MaterialData::default()
        })),
        ..MaterialSlotExtra::default()
    }));
    assert!(sm3_slot_has_shader_candidate(&slot));
}

#[test]
fn twa_sm3_bound_fx_and_titlecard_bind_while_standins_skip_gpu() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    let sm3_lib = build_multi_sm3_library(&[
        (
            FX_ALPHA_GUID,
            SYNTH_PS_FX_ID,
            "Mat_SmokePlume_Synth",
            synth_ps_const_rgba_bytes([0.0, 1.0, 0.0, 0.5]),
        ),
        (
            TITLECARD_ALPHA_GUID,
            SYNTH_PS_TITLE_ID,
            "Master_TitleCard_Synth",
            synth_ps_const_rgba_bytes([1.0, 1.0, 0.0, 0.45]),
        ),
    ]);

    let bg_blue = GpuTexture::Rgba(solid_rgba_texture("BgBlue", [0, 0, 220, 255]));
    let opaque_bc1 = opaque_red_bc1_gpu_texture();
    let mut tex_src = |path: &str| -> Result<GpuTexture, String> {
        match path {
            "Tex.OpaqueBlue" => Ok(bg_blue.clone()),
            "Tex.OpaqueRedBc1" => Ok(opaque_bc1.clone()),
            other => Err(format!("missing synthetic texture {other}")),
        }
    };

    // Scene with:
    //  0. Opaque blue backdrop
    //  1. Opaque-DXT1 FX shader-alpha slot (bound SM3 -> kept)
    //  2. Untextured SM3-only TitleCard translucent slot (bound SM3 -> kept)
    //  3. Empty Sm3MaterialData stand-in (opaque DXT1, no GUIDs -> skipped immediately)
    //  4. Unbound GUID stand-in (opaque DXT1, GUID missing in cache -> pruned after SM3 build)
    let plan = build_plan(&[
        QuadSpec {
            mat_path: "Synth.Bg.OpaqueBlue",
            tex_path: Some("Tex.OpaqueBlue"),
            blend: Blend::Opaque,
            unlit: true,
            sm3_guid: None,
            empty_sm3: false,
            x_dist: 320.0,
        },
        QuadSpec {
            mat_path: "FX_Synth.Materials.Mat_SmokePlume_LoadingMap",
            tex_path: Some("Tex.OpaqueRedBc1"),
            blend: Blend::Translucent,
            unlit: true,
            sm3_guid: Some(FX_ALPHA_GUID),
            empty_sm3: false,
            x_dist: 220.0,
        },
        QuadSpec {
            mat_path: "UI_TitleCard.Materials.Master_TitleCard_Synth",
            tex_path: None,
            blend: Blend::Translucent,
            unlit: true,
            sm3_guid: Some(TITLECARD_ALPHA_GUID),
            empty_sm3: false,
            x_dist: 190.0,
        },
        QuadSpec {
            mat_path: "Synth.StandIn.EmptySm3",
            tex_path: Some("Tex.OpaqueRedBc1"),
            blend: Blend::Translucent,
            unlit: true,
            sm3_guid: None,
            empty_sm3: true,
            x_dist: 160.0,
        },
        QuadSpec {
            mat_path: "Synth.StandIn.UnboundGuid",
            tex_path: Some("Tex.OpaqueRedBc1"),
            blend: Blend::Translucent,
            unlit: true,
            sm3_guid: Some(UNBOUND_GUID),
            empty_sm3: false,
            x_dist: 140.0,
        },
    ]);

    let mut r_on = SceneRenderer::new_with_gpu_textures_and_sm3(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        unlit_lighting(),
        &mut tex_src,
        Some(Some(Arc::clone(&sm3_lib))),
    )
    .expect("SceneRenderer with SM3 enabled");
    assert_eq!(r_on.twa_sm3_bound_batch_count(), 2);
    assert_eq!(r_on.blended_instances(), 2);
    assert_eq!(r_on.upload.translucent_without_alpha, 2);
    assert_eq!(r_on.upload.skipped_instances, 2);

    let px_on = capture_center_rgba(&mut r_on, &device, &queue);
    assert_eq!(r_on.last_visible_blended(), 2);
    // Green FX + yellow TitleCard alpha-blended over blue backdrop => green high, blue preserved.
    assert!(
        px_on[1] > 150 && px_on[2] > 60,
        "bound FX + TitleCard must blend procedurally over blue backdrop, got {px_on:?}"
    );

    // Runtime SM3-off toggle skips BOTH SM3-only TWA batches cleanly with zero solid-quad fallback.
    r_on.set_sm3_shaders_enabled(false);
    assert_eq!(r_on.twa_sm3_bound_batch_count(), 0);
    assert_eq!(r_on.blended_instances(), 0);
    let px_off = capture_center_rgba(&mut r_on, &device, &queue);
    assert_eq!(r_on.last_visible_blended(), 0);
    assert!(
        px_off[2] > 180 && px_off[0] < 20 && px_off[1] < 20,
        "SM3-off toggle must reveal pure blue backdrop only, got {px_off:?}"
    );

    assert_no_gpu_errors(&errors);
}

// ============================================================================
// 2. Normal / Emissive / Specular Non-Stub Fallback Hygiene
// ============================================================================

#[test]
fn fallback_non_stub_candidate_hygiene_unit() {
    let mut plan = build_plan(&[QuadSpec {
        mat_path: "Synth.Mat.Hygiene",
        tex_path: Some("Tex.OpaqueBlue"),
        blend: Blend::Opaque,
        unlit: false,
        sm3_guid: None,
        empty_sm3: false,
        x_dist: 240.0,
    }]);
    let template = plan.slots[0].diffuse[0].clone();

    let mut flagged_stub = template.clone();
    flagged_stub.path = "Env_Ice.Textures.Ice_Nrm".into();
    flagged_stub.stub = true;
    assert!(!is_usable_non_stub_candidate(&flagged_stub));

    let mut unflagged_stub = template.clone();
    unflagged_stub.path = "Common_Textures.Stub.Stub_Nrm".into();
    unflagged_stub.stub = false;
    assert!(!is_usable_non_stub_candidate(&unflagged_stub));

    let mut mixed_case_stub = template.clone();
    mixed_case_stub.path = "Pkg:COMMON_TEXTURES.STUB.Black_Dif".into();
    mixed_case_stub.stub = false;
    assert!(!is_usable_non_stub_candidate(&mixed_case_stub));

    let mut whitespace_only = template.clone();
    whitespace_only.path = "   \t ".into();
    whitespace_only.stub = false;
    assert!(!is_usable_non_stub_candidate(&whitespace_only));

    let mut valid_real = template;
    valid_real.path = "Env_Sanctuary.Textures.Brick_Nrm".into();
    valid_real.stub = false;
    assert!(is_usable_non_stub_candidate(&valid_real));
    plan.slots.clear();
}

#[test]
fn fallback_normal_emissive_specular_hygiene_gpu() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    let mut plan = build_plan(&[QuadSpec {
        mat_path: "Synth.Mat.FallbackHygiene",
        tex_path: Some("Tex.Diffuse"),
        blend: Blend::Opaque,
        unlit: false,
        sm3_guid: None,
        empty_sm3: false,
        x_dist: 220.0,
    }]);

    let make_cand = |base: &DiffuseCandidate, path: &str, priority: i32, stub: bool| {
        let mut c = base.clone();
        c.path = path.into();
        c.priority = priority;
        c.stub = stub;
        c
    };
    let base_cand = plan.slots[0].diffuse[0].clone();

    // Case A: Only stubs, unflagged Common_Textures.Stub.*, and empty paths -> zero uploads,
    // zero texture failures, and emissive stays black (no constant-white blowout).
    plan.slots[0].emissive_color = [1.0, 0.0, 0.0];
    plan.slots[0].normal_candidates = vec![
        make_cand(&base_cand, "Common_Textures.Stub.Flat_Nrm", 10, false),
        make_cand(&base_cand, "   ", 5, false),
        make_cand(&base_cand, "Marked.Stub_Nrm", 1, true),
    ];
    plan.slots[0].emissive_candidates = vec![
        make_cand(&base_cand, "Common_Textures.Stub.Black_Emi", 10, false),
        make_cand(&base_cand, "", 5, false),
    ];
    plan.slots[0].specular_candidates = vec![
        make_cand(&base_cand, "Common_Textures.Stub.Spec_Stub", 10, false),
        make_cand(&base_cand, "\t", 5, false),
    ];

    let diffuse_tex = GpuTexture::Rgba(solid_rgba_texture("Dif", [64, 128, 64, 255]));
    let flat_nrm = GpuTexture::Rgba(solid_rgba_texture("Nrm", [128, 128, 255, 255]));
    let blue_emi = GpuTexture::Rgba(solid_rgba_texture("Emi", [0, 0, 255, 255]));
    let white_spec = GpuTexture::Rgba(solid_rgba_texture("Spec", [255, 255, 255, 255]));

    let mut tex_src = |path: &str| -> Result<GpuTexture, String> {
        match path {
            "Tex.Diffuse" => Ok(diffuse_tex.clone()),
            "Tex.RealNrm" => Ok(flat_nrm.clone()),
            "Tex.RealEmi" => Ok(blue_emi.clone()),
            "Tex.RealSpec" => Ok(white_spec.clone()),
            other => Err(format!("missing {other}")),
        }
    };

    let mut r_stub_only = SceneRenderer::new_with_gpu_textures_and_sm3(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        unlit_lighting(),
        &mut tex_src,
        Some(None),
    )
    .expect("stub-only hygiene renderer");
    assert_eq!(r_stub_only.upload.normal_maps, 0);
    assert_eq!(r_stub_only.upload.emissive_maps, 0);
    assert_eq!(r_stub_only.upload.specular_maps, 0);
    assert_eq!(
        r_stub_only.upload.textures_failed, 0,
        "empty/stub candidates must be filtered before decode attempts"
    );
    let px_stub = capture_center_rgba(&mut r_stub_only, &device, &queue);
    // Red emissive must NOT blow out because all emissive candidates were stubs.
    assert!(
        px_stub[1] > px_stub[0],
        "green diffuse must dominate without red stub emissive blowout, got {px_stub:?}"
    );

    // Case B: Real non-stub candidates present alongside stubs & empty paths -> all 3 channels bind.
    plan.slots[0]
        .normal_candidates
        .push(make_cand(&base_cand, "Tex.RealNrm", 1, false));
    plan.slots[0]
        .emissive_candidates
        .push(make_cand(&base_cand, "Tex.RealEmi", 1, false));
    plan.slots[0]
        .specular_candidates
        .push(make_cand(&base_cand, "Tex.RealSpec", 1, false));

    let mut r_real = SceneRenderer::new_with_gpu_textures_and_sm3(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        unlit_lighting(),
        &mut tex_src,
        Some(None),
    )
    .expect("real non-stub renderer");
    assert_eq!(r_real.upload.normal_maps, 1);
    assert_eq!(r_real.upload.emissive_maps, 1);
    assert_eq!(r_real.upload.specular_maps, 1);
    assert_eq!(r_real.upload.textures_failed, 0);
    let _ = capture_center_rgba(&mut r_real, &device, &queue);

    assert_no_gpu_errors(&errors);
}

// ============================================================================
// 3. 64-Light Batch Selection Cap & GPU Profile Budgets
// ============================================================================

#[test]
fn sm3_batch_light_cap_aligns_discrete_64_and_respects_igpu_default() {
    assert_eq!(effective_sm3_batch_light_cap(0), 0);
    assert_eq!(effective_sm3_batch_light_cap(8), 8);
    assert_eq!(
        effective_sm3_batch_light_cap(INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS),
        16
    );
    assert_eq!(
        effective_sm3_batch_light_cap(DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS),
        32
    );
    assert_eq!(
        effective_sm3_batch_light_cap(DISCRETE_GPU_MAX_DYNAMIC_LIGHTS),
        64
    );
    assert_eq!(
        effective_sm3_batch_light_cap(MAX_DYNAMIC_LIGHTS),
        DISCRETE_GPU_MAX_DYNAMIC_LIGHTS
    );
}

#[test]
fn sm3_batch_light_cap_64_gpu_profiles_e2e() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    let sm3_lib = build_multi_sm3_library(&[(
        OPAQUE_SM3_GUID,
        SYNTH_PS_OPAQUE_ID,
        "Synth_Opaque_SM3",
        synth_ps_const_rgba_bytes([0.3, 0.3, 0.3, 1.0]),
    )]);
    let grey_tex = GpuTexture::Rgba(solid_rgba_texture("Grey", [180, 180, 180, 255]));
    let mut tex_src = |_: &str| -> Result<GpuTexture, String> { Ok(grey_tex.clone()) };

    let plan = build_plan(&[QuadSpec {
        mat_path: "Synth.Mat.OpaqueSm3",
        tex_path: Some("Tex.Grey"),
        blend: Blend::Opaque,
        unlit: false,
        sm3_guid: Some(OPAQUE_SM3_GUID),
        empty_sm3: false,
        x_dist: 240.0,
    }]);

    let mut renderer = SceneRenderer::new_with_gpu_textures_and_sm3(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        unlit_lighting(),
        &mut tex_src,
        Some(Some(sm3_lib)),
    )
    .expect("SM3 opaque renderer");

    // 80 valid finite point lights directly in front of the camera & overlapping the quad.
    let lights: Vec<DynamicLight> = (0..80)
        .map(|i| {
            DynamicLight::point(
                format!("Synth.PointLight_{i:03}"),
                [180.0 + (i as f32) * 0.5, ((i % 9) as f32 - 4.0) * 8.0, 0.0],
                [0.8, 0.7, 0.6],
                1.5,
                300.0,
            )
        })
        .collect();
    renderer.set_dynamic_lights(&queue, &lights);

    // 1. Integrated GPU profile: strictly capped at 16 lights.
    renderer.set_integrated_gpu_profile(true);
    assert_eq!(
        renderer.max_dynamic_lights(),
        INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS
    );
    let _ = capture_center_rgba(&mut renderer, &device, &queue);
    assert_eq!(renderer.dynamic_light_count(), 16);
    assert_eq!(renderer.sm3_batch_light_sphere_count(), 16);

    // 2. Default/Other GPU profile: strictly capped at 32 lights.
    renderer.configure_for_device_type(wgpu::DeviceType::Other);
    assert_eq!(
        renderer.max_dynamic_lights(),
        DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS
    );
    let _ = capture_center_rgba(&mut renderer, &device, &queue);
    assert_eq!(renderer.dynamic_light_count(), 32);
    assert_eq!(renderer.sm3_batch_light_sphere_count(), 32);

    // 3. Discrete GPU profile: aligned to 64 lights in both GPU upload AND SM3 batch spheres!
    renderer.configure_for_device_type(wgpu::DeviceType::DiscreteGpu);
    assert_eq!(
        renderer.max_dynamic_lights(),
        DISCRETE_GPU_MAX_DYNAMIC_LIGHTS
    );
    let _ = capture_center_rgba(&mut renderer, &device, &queue);
    assert_eq!(renderer.dynamic_light_count(), 64);
    assert_eq!(renderer.sm3_batch_light_sphere_count(), 64);

    // 4. Higher manual cap (128): uploads all 80 visible lights, while SM3 coarse batch sphere
    //    culling stays bounded at 64.
    renderer.set_max_dynamic_lights(MAX_DYNAMIC_LIGHTS);
    let _ = capture_center_rgba(&mut renderer, &device, &queue);
    assert_eq!(renderer.dynamic_light_count(), 80);
    assert_eq!(renderer.sm3_batch_light_sphere_count(), 64);

    assert_no_gpu_errors(&errors);
}

// ============================================================================
// 4. Render Cache Bounds, NaN/Inf, Disk-Cache Validation & Eviction Safety
// ============================================================================

#[test]
fn cache_bounds_nan_inf_and_pack_key_safety() {
    // Valid sphere/AABB intersection and disjointness.
    assert!(aabb_intersects_sphere(
        [-10.0, -10.0, -10.0],
        [10.0, 10.0, 10.0],
        [15.0, 0.0, 0.0],
        5.0
    ));
    assert!(!aabb_intersects_sphere(
        [-10.0, -10.0, -10.0],
        [10.0, 10.0, 10.0],
        [16.0, 0.0, 0.0],
        5.0
    ));

    // NaN / Inf / inverted AABB / non-positive radius must ALWAYS return false.
    assert!(!aabb_intersects_sphere(
        [f32::NAN, 0.0, 0.0],
        [10.0, 10.0, 10.0],
        [0.0, 0.0, 0.0],
        100.0
    ));
    assert!(!aabb_intersects_sphere(
        [0.0, 0.0, 0.0],
        [f32::INFINITY, 10.0, 10.0],
        [0.0, 0.0, 0.0],
        100.0
    ));
    assert!(!aabb_intersects_sphere(
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 10.0],
        [f32::NAN, 0.0, 0.0],
        100.0
    ));
    assert!(!aabb_intersects_sphere(
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 10.0],
        [5.0, 5.0, 5.0],
        100.0
    ));
    assert!(!aabb_intersects_sphere(
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 10.0],
        [5.0, 5.0, 5.0],
        0.0
    ));
    assert!(!aabb_intersects_sphere(
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 10.0],
        [5.0, 5.0, 5.0],
        f32::INFINITY
    ));

    // max_dimension == 0 must return None cleanly without panicking.
    let sample_tex = GpuTexture::Rgba(solid_rgba_texture("ZeroMaxDim", [255, 0, 0, 255]));
    assert!(CachedGpuTexture::from_gpu_texture(sample_tex, 0, true).is_none());

    // Disk cache pack key traversal rejection + checksum & staleness validation.
    let tmp_root = std::env::temp_dir().join(format!(
        "ow_wave25_cache_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_root);
    std::fs::create_dir_all(&tmp_root).expect("create temp cache root");
    let src_file = tmp_root.join("synthetic_source.tfc");
    std::fs::write(&src_file, b"synthetic-source-v1").expect("write source stamp file");
    let stamp = SourceFileStamp::from_path(&src_file).expect("capture stamp");

    let cache = GpuTextureDiskCache::at_dir(tmp_root.join("packs"));
    let mut entries = DetMap::new();
    entries.insert(
        "Synth.Tex".into(),
        CachedGpuTexture {
            format: CachedTextureFormat::Rgba8,
            mips: vec![CachedTextureMip {
                width: 1,
                height: 1,
                data: vec![10, 20, 30, 255],
            }],
            opaque: Some(true),
        },
    );

    // Reject path-traversal, empty, and oversized keys.
    for bad_key in [
        "",
        "../escape",
        "dir/sub",
        "dir\\sub",
        "bad.key",
        &"a".repeat(129),
    ] {
        assert!(cache.save_pack(bad_key, &[stamp.clone()], &entries).is_err());
        assert!(cache.load_pack(bad_key, &[stamp.clone()]).is_none());
    }

    // Valid key roundtrips cleanly.
    let saved_path = cache
        .save_pack("texpack_wave25_valid", &[stamp.clone()], &entries)
        .expect("valid pack must save");
    let loaded = cache
        .load_pack("texpack_wave25_valid", &[stamp.clone()])
        .expect("valid pack must load");
    assert_eq!(loaded.len(), 1);

    // Corrupting one payload byte fails checksum.
    let mut raw = std::fs::read(&saved_path).expect("read saved pack");
    let last = raw.len() - 1;
    raw[last] ^= 0xFF;
    std::fs::write(&saved_path, &raw).expect("write corrupt pack");
    assert!(cache.load_pack("texpack_wave25_valid", &[stamp.clone()]).is_none());

    // Re-save valid pack, then mutate source file -> staleness invalidates pack.
    cache
        .save_pack("texpack_wave25_valid", &[stamp.clone()], &entries)
        .expect("resave valid pack");
    std::fs::write(&src_file, b"synthetic-source-v2-modified").expect("modify source");
    assert!(cache.load_pack("texpack_wave25_valid", &[]).is_none());

    let _ = std::fs::remove_dir_all(&tmp_root);
}

#[test]
fn device_resource_cache_eviction_and_clear_safety_gpu() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    clear_device_resource_cache();
    assert_eq!(device_resource_cache_len(), 0);

    let dev_cache = DeviceRenderCache::new(&device, &queue);
    let plan = build_plan(&[QuadSpec {
        mat_path: "Synth.Cache.Quad",
        tex_path: Some("Tex.Cache"),
        blend: Blend::Opaque,
        unlit: true,
        sm3_guid: None,
        empty_sm3: false,
        x_dist: 220.0,
    }]);
    let tex = GpuTexture::Rgba(solid_rgba_texture("CacheTex", [40, 200, 80, 255]));
    let mut tex_src = |_: &str| -> Result<GpuTexture, String> { Ok(tex.clone()) };
    let tmp_cache = GpuTextureDiskCache::at_dir(
        std::env::temp_dir().join(format!("ow_wave25_dev_cache_{}", std::process::id())),
    );
    let mut r = SceneRenderer::new_with_gpu_textures_with_cache(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        unlit_lighting(),
        &mut tex_src,
        &tmp_cache,
        &[],
        Some(&dev_cache),
    )
    .expect("SceneRenderer with explicit DeviceRenderCache");
    let px = capture_center_rgba(&mut r, &device, &queue);
    assert!(px[1] > 150, "expected green cached quad, got {px:?}");

    clear_device_resource_cache();
    assert_eq!(device_resource_cache_len(), 0);
    assert_no_gpu_errors(&errors);
}

// ============================================================================
// 5. `sm3_wgsl.rs` Malformed Input, Expression Graphs & Naga Validation
// ============================================================================

struct EmptyParams;
impl Sm3UniformParamLookup for EmptyParams {
    fn scalar_param(&self, _name: &str) -> Option<f32> {
        None
    }
    fn vector_param(&self, _name: &str) -> Option<[f32; 4]> {
        None
    }
}

#[test]
fn sm3_wgsl_malformed_bytecode_and_control_flow_rejected_safely() {
    // 1. Empty / non-multiple-of-4 / truncated stream.
    assert!(matches!(
        compile_sm3_to_wgsl(&[]),
        Err(Sm3Error::InvalidBytecodeLength(0))
    ));
    assert!(matches!(
        compile_sm3_to_wgsl(&[1, 2, 3]),
        Err(Sm3Error::InvalidBytecodeLength(3))
    ));
    assert!(matches!(
        compile_sm3_to_wgsl(&words_to_bytes(&[SM3_PS_VERSION, op_tok(0, 0, 0)])),
        Err(Sm3Error::Truncated { .. })
    ));

    // 2. Top-level `break` outside any loop must be rejected (would fail Naga).
    let stray_break = words_to_bytes(&[
        SM3_PS_VERSION,
        op_tok(44, 0, 0), // break
        SM3_END_TOKEN,
    ]);
    assert!(matches!(
        compile_sm3_to_wgsl(&stray_break),
        Err(Sm3Error::UnbalancedControlFlow(_))
    ));

    // 3. Mismatched `rep .. endloop` must be rejected.
    let rep_endloop = words_to_bytes(&[
        SM3_PS_VERSION,
        op_tok(38, 0, 1), // rep i0
        src_tok(7, 0, [0, 1, 2, 3], 0),
        op_tok(29, 0, 0), // endloop (mismatch!)
        SM3_END_TOKEN,
    ]);
    assert!(matches!(
        compile_sm3_to_wgsl(&rep_endloop),
        Err(Sm3Error::UnbalancedControlFlow(_))
    ));

    // 4. Excessive control-flow nesting depth (> 64) must be rejected cleanly.
    let mut deep_if = vec![SM3_PS_VERSION];
    for _ in 0..70 {
        deep_if.push(op_tok(40, 0, 1)); // if b0
        deep_if.push(src_tok(14, 0, [0, 1, 2, 3], 0));
    }
    for _ in 0..70 {
        deep_if.push(op_tok(43, 0, 0)); // endif
    }
    deep_if.push(SM3_END_TOKEN);
    assert!(matches!(
        compile_sm3_to_wgsl(&words_to_bytes(&deep_if)),
        Err(Sm3Error::UnbalancedControlFlow(_))
    ));

    // 5. Out-of-bounds registers (oC9, s99, r200, def c3000, defb b20).
    let oob_oc = words_to_bytes(&[
        SM3_PS_VERSION,
        op_tok(1, 0, 2),
        dst_tok(8, 9, 0xF, false), // oC9
        src_tok(2, 0, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ]);
    assert!(matches!(
        compile_sm3_to_wgsl(&oob_oc),
        Err(Sm3Error::RegisterOutOfBounds { reg_kind: "oC", .. })
    ));

    let oob_sampler = words_to_bytes(&[
        SM3_PS_VERSION,
        op_tok(66, 0, 3), // texld oC0, v0, s99
        dst_tok(8, 0, 0xF, false),
        src_tok(1, 0, [0, 1, 2, 3], 0),
        src_tok(10, 99, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ]);
    assert!(matches!(
        compile_sm3_to_wgsl(&oob_sampler),
        Err(Sm3Error::RegisterOutOfBounds { reg_kind: "s", .. })
    ));

    let oob_temp = words_to_bytes(&[
        SM3_PS_VERSION,
        op_tok(1, 0, 2),
        dst_tok(0, 200, 0xF, false), // r200
        src_tok(2, 0, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ]);
    assert!(matches!(
        compile_sm3_to_wgsl(&oob_temp),
        Err(Sm3Error::RegisterOutOfBounds { reg_kind: "r", .. })
    ));

    let bad_texld_sampler_bank = words_to_bytes(&[
        SM3_PS_VERSION,
        op_tok(66, 0, 3), // texld oC0, v0, r0 (wrong bank!)
        dst_tok(8, 0, 0xF, false),
        src_tok(1, 0, [0, 1, 2, 3], 0),
        src_tok(0, 0, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ]);
    assert!(matches!(
        compile_sm3_to_wgsl(&bad_texld_sampler_bank),
        Err(Sm3Error::UnsupportedRegisterType { .. })
    ));

    // 6. Fragment-only Misc (vPos) in Vertex shader must be rejected.
    let vs_with_vpos = words_to_bytes(&[
        SM3_VS_VERSION,
        op_tok(1, 0, 2),
        dst_tok(4, 0, 0xF, false), // oPos
        src_tok(17, 0, [0, 1, 2, 3], 0), // Misc vPos
        SM3_END_TOKEN,
    ]);
    assert!(matches!(
        compile_sm3_to_wgsl(&vs_with_vpos),
        Err(Sm3Error::UnsupportedRegisterType { .. })
    ));

    // 7. Malformed GlobalShaderCache claiming 400_000 types in a tiny 25-byte buffer -> Err without OOM.
    let mut forged_gsc = Vec::new();
    forged_gsc.extend_from_slice(b"BMSG");
    forged_gsc.extend_from_slice(&832u32.to_le_bytes());
    forged_gsc.extend_from_slice(&46u32.to_le_bytes());
    forged_gsc.push(0u8);
    forged_gsc.extend_from_slice(&400_000u32.to_le_bytes());
    forged_gsc.extend_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        GlobalShaderCache::parse(&forged_gsc),
        Err(Sm3Error::CacheFormat(_))
    ));

    // 8. Corrupt OWSM3W01 disk-cache blob rejected cleanly.
    let valid_compiled =
        compile_sm3_to_wgsl(&synth_ps_const_rgba_bytes([0.2, 0.4, 0.6, 0.8])).expect("valid PS");
    let mut blob = encode_compiled_shader_blob(&valid_compiled);
    assert!(decode_compiled_shader_blob(&blob).is_some());
    blob[20] ^= 0x55;
    assert!(decode_compiled_shader_blob(&blob).is_none());
}

#[test]
fn sm3_uniform_expr_deep_and_nan_inf_graphs_never_panic() {
    // Build a 256-deep nested expression graph (4x MAX_UNIFORM_EXPR_DEPTH) -> zero stack overflow.
    let mut expr = Sm3UniformExpr::Constant {
        value: [1.5, -2.5, 0.5, 4.0],
        value_type: 0,
    };
    for _ in 0..256 {
        expr = Sm3UniformExpr::Abs(Box::new(expr));
    }
    let deep_val = expr.eval_vec4(&EmptyParams, 1.0, 1.0);
    assert!(deep_val.iter().all(|v| v.is_finite()));

    // Degenerate arithmetic / NaN / Inf / division by zero / huge AppendVector count.
    let nan_const = Sm3UniformExpr::Constant {
        value: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0],
        value_type: 0,
    };
    let zero_const = Sm3UniformExpr::Constant {
        value: [0.0; 4],
        value_type: 0,
    };
    let div_zero = Sm3UniformExpr::FoldedMath {
        a: Box::new(nan_const.clone()),
        b: Box::new(zero_const.clone()),
        op: Sm3FoldedMathOp::Div,
    };
    assert_eq!(div_zero.eval_vec4(&EmptyParams, f32::NAN, f32::INFINITY), [0.0; 4]);

    let fmod_zero = Sm3UniformExpr::Fmod(Box::new(nan_const.clone()), Box::new(zero_const));
    assert_eq!(fmod_zero.eval_vec4(&EmptyParams, 1.0, 1.0), [0.0; 4]);

    let clamped = Sm3UniformExpr::Clamp {
        input: Box::new(nan_const.clone()),
        min: Box::new(Sm3UniformExpr::Constant {
            value: [10.0, f32::INFINITY, 5.0, 0.0],
            value_type: 0,
        }),
        max: Box::new(Sm3UniformExpr::Constant {
            value: [-10.0, f32::NEG_INFINITY, 1.0, 0.0],
            value_type: 0,
        }),
    };
    assert!(clamped.eval_vec4(&EmptyParams, 1.0, 1.0).iter().all(|v| v.is_finite()));

    let appended = Sm3UniformExpr::AppendVector {
        a: Box::new(nan_const.clone()),
        b: Box::new(Sm3UniformExpr::Sine {
            input: Box::new(Sm3UniformExpr::Time),
            is_cosine: false,
        }),
        num_components_a: 999,
    };
    assert!(appended.eval_vec4(&EmptyParams, f32::INFINITY, f32::NAN).iter().all(|v| v.is_finite()));
}

#[test]
fn sm3_wgsl_edge_case_shaders_validate_with_naga_gpu() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, _queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no wgpu adapter available");
        return;
    };

    // Edge-case PS exercising:
    //  - mova in fragment stage (must still declare `a0` & `_ow_ti`)
    //  - setp with temp dst + breakp inside rep (must still declare `p0` & `_ow_tb`)
    //  - non-uniform ifc containing texld (lowered to textureSampleLevel)
    //  - texkill + vPos + vFace
    let edge_ps = words_to_bytes(&[
        SM3_PS_VERSION,
        // dcl_2d s0
        op_tok(31, 0, 2),
        0x8000_0000 | (2u32 << 27),
        dst_tok(10, 0, 0xF, false),
        // def c0, 0.5, 0.5, 0.5, 0.5
        op_tok(81, 0, 5),
        dst_tok(2, 0, 0xF, false),
        0.5f32.to_bits(),
        0.5f32.to_bits(),
        0.5f32.to_bits(),
        0.5f32.to_bits(),
        // defi i0, 2, 0, 1, 0
        op_tok(48, 0, 5),
        dst_tok(7, 0, 0xF, false),
        2,
        0,
        1,
        0,
        // mova r0, v0 (exercises `uses_addr_a0` even when reg_type != AddrOrTex)
        op_tok(46, 0, 2),
        dst_tok(0, 0, 0xF, false),
        src_tok(1, 0, [0, 1, 2, 3], 0),
        // setp_gt r0, v0, c0 (exercises `uses_pred_p0` even when reg_type != Predicate)
        op_tok(94, 1, 3),
        dst_tok(0, 0, 0xF, false),
        src_tok(1, 0, [0, 1, 2, 3], 0),
        src_tok(2, 0, [0, 1, 2, 3], 0),
        // rep i0; breakp p0; endrep
        op_tok(38, 0, 1),
        src_tok(7, 0, [0, 1, 2, 3], 0),
        op_tok(96, 0, 1),
        src_tok(19, 0, [0, 0, 0, 0], 0),
        op_tok(39, 0, 0),
        // ifc_gt v0, c0 (non-uniform); texld r1, v0, s0; endif
        op_tok(41, 1, 2),
        src_tok(1, 0, [0, 1, 2, 3], 0),
        src_tok(2, 0, [0, 1, 2, 3], 0),
        op_tok(66, 0, 3),
        dst_tok(0, 1, 0xF, false),
        src_tok(1, 0, [0, 1, 2, 3], 0),
        src_tok(10, 0, [0, 1, 2, 3], 0),
        op_tok(43, 0, 0),
        // add r1, r1, vPos; mul r1, r1, vFace; texkill r1; mov oC0, r1
        op_tok(2, 0, 3),
        dst_tok(0, 1, 0xF, false),
        src_tok(0, 1, [0, 1, 2, 3], 0),
        src_tok(17, 0, [0, 1, 2, 3], 0),
        op_tok(5, 0, 3),
        dst_tok(0, 1, 0xF, false),
        src_tok(0, 1, [0, 1, 2, 3], 0),
        src_tok(17, 1, [0, 0, 0, 0], 0),
        op_tok(65, 0, 1),
        dst_tok(0, 1, 0xF, false),
        op_tok(1, 0, 2),
        dst_tok(8, 0, 0xF, false),
        src_tok(0, 1, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ]);
    let compiled_ps = compile_sm3_to_wgsl(&edge_ps).expect("edge-case PS must compile");

    // Edge-case VS exercising relative constant addressing with non-AddrOrTex rel token (`r0`)
    // -> `note_rel` must still declare `a0` so WGSL validates cleanly under Naga!
    let edge_vs = words_to_bytes(&[
        SM3_VS_VERSION,
        op_tok(1, 0, 3), // mov oPos, c0[rel]
        dst_tok(4, 0, 0xF, false),
        src_tok(2, 0, [0, 1, 2, 3], 0) | (1 << 13),
        src_tok(0, 0, [0, 0, 0, 0], 0), // non-standard rel bank `Temp` -> lowered to `a0.x`
        SM3_END_TOKEN,
    ]);
    let compiled_vs = compile_sm3_to_wgsl(&edge_vs).expect("edge-case VS must compile");

    for (label, wgsl) in [
        ("wave25_edge_ps", compiled_ps.wgsl.as_str()),
        ("wave25_edge_vs", compiled_vs.wgsl.as_str()),
    ] {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
        let err = block_on(scope.pop());
        assert!(
            err.is_none(),
            "Naga/wgpu validation failed for {label}: {err:?}\nWGSL:\n{wgsl}"
        );
    }

    assert_no_gpu_errors(&errors);
}
