//! Wave 35 E2E tests: `StoryActorLayer` compiled `FGPUSkinVertexFactory` `Sm3SkinnedRuntime`
//! wiring, automatic per-section / per-instance fallback to `SkinnedMesh`, dynamic `bHidden`
//! visibility overrides (including Claptrap's shovel), `SkelControlLookAt` + animation bone poses,
//! directional shadow casting/receiving, and elemental status coatings.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Status: **UNVERIFIED** host rendering tests
//! (synthetic fixtures + optional `#[ignore = "requires local BL2 install"]` real-install check).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::animation::BoundClip;
use ow_assets::scene::{Scene, SceneAssets};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::{
    StoryActorArchetype, StoryAnimRole, StoryHeldPropKind, load_story_cast_for_map,
};
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::draw::{DrawPlan, Sm3MaterialData};
use ow_host::frame::{Mat4, perspective_reverse_z, view_matrix};
use ow_host::render::{DEPTH_FORMAT, FRONT_FACE, Lighting, SCENE_HDR_FORMAT, SceneRenderer};
use ow_host::sm3_runtime::{Sm3FallbackViews, Sm3FrameUniforms, Sm3ShaderLibrary};
use ow_host::sm3_wgsl::{RefShaderCacheIndex, SM3_END_TOKEN, SM3_PS_VERSION};
use ow_host::story_actors::{
    StatusEffectVisual, StoryActorDrawInstance, StoryActorLayer, StoryActorSm3MaterialBundle,
    load_story_actor_sm3_materials_for_map, story_archetypes_for_map,
};
use ow_package::package::Package;
use ow_package::testkit::{Export, PackageBuilder};

static GPU_LOCK: Mutex<()> = Mutex::new(());

fn headless_gpu() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
    let instance = wgpu::Instance::default();
    let adapter = ow_host::executor::block_on(instance.request_adapter(
        &wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        },
    ))
    .or_else(|_| {
        ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    })
    .ok()?;
    let (device, queue) =
        ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .ok()?;
    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |err| {
        if let Ok(mut list) = sink.lock() {
            list.push(err.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn words_to_bytes(words: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(words.len() * 4);
    for &w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out
}

/// Builds a minimal valid D3D9 SM3 pixel shader that outputs a bright solid linear color
/// `[r, g, b, 1.0]` (`def c0, r, g, b, 1.0; mov oC0, c0; end`).
fn synthetic_solid_sm3_ps_bytecode(rgb: [f32; 3]) -> Vec<u8> {
    // Opcode 81 (def), length = 5 tokens: dst c0 + 4 float bits.
    let def_op = 81u32 | (5u32 << 24);
    // c0 dst register: type=2 (CONST), num=0, writemask=0xF.
    let c0_dst = 0x8000_0000 | (2u32 << 28) | (0xFu32 << 16);
    // Opcode 1 (mov), length = 2 tokens: dst oC0, src c0.
    let mov_op = 1u32 | (2u32 << 24);
    // oC0 dst register: type=8 (COLOROUT -> low 3 bits = 0, high 2 bits = 1 << 11), mask=0xF.
    let oc0_dst = 0x8000_0000 | (1u32 << 11) | (0xFu32 << 16);
    // c0 src register: type=2, swizzle=0xE4 (xyzw).
    let c0_src = 0x8000_0000 | (2u32 << 28) | (0xE4u32 << 16);

    words_to_bytes(&[
        SM3_PS_VERSION,
        def_op,
        c0_dst,
        rgb[0].to_bits(),
        rgb[1].to_bits(),
        rgb[2].to_bits(),
        1.0f32.to_bits(),
        mov_op,
        oc0_dst,
        c0_src,
        SM3_END_TOKEN,
    ])
}

/// Builds a 100% synthetic in-memory UE3 `Engine.ShaderCache` `Package` and parses it into a
/// [`Sm3ShaderLibrary`] containing `FGPUSkinVertexFactory` BasePass + AdditiveSun pixel shaders
/// for the requested `(base_material_id, material_id, base_rgb, sun_rgb)` entries.
fn build_synthetic_skinned_sm3_library(
    entries: &[([u8; 16], [u8; 16], [f32; 3], [f32; 3])],
) -> Arc<Sm3ShaderLibrary> {
    let mut pb = PackageBuilder::new_empty();
    pb.names([
        "None",
        "FGPUSkinVertexFactory",
        "TBasePassPixelShaderFNoLightMapPolicySkyLight",
        "TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy",
    ]);
    let engine_pkg = pb.add_import("Core", "Package", 0, "Engine");
    let shader_cache_cls = pb.add_import("Core", "Class", engine_pkg, "ShaderCache");
    let fn_gpu_skin = pb.name("FGPUSkinVertexFactory");
    let fn_base_ps = pb.name("TBasePassPixelShaderFNoLightMapPolicySkyLight");
    let fn_sun_ps = pb.name("TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy");

    let push_fname = |buf: &mut Vec<u8>, idx: i32| {
        buf.extend_from_slice(&idx.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());
    };
    let push_fstring = |buf: &mut Vec<u8>, s: &str| {
        let len = (s.len() + 1) as i32;
        buf.extend_from_slice(&len.to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
        buf.push(0);
    };

    let none_bytes = pb.none();

    // Pass 1: build the payload with a placeholder export offset (`0`), then re-emit with the
    // exact final export offset so `SkipOffset` absolute offsets match `Package::data`.
    let build_payload = |export_offset: u32| -> Vec<u8> {
        let mut p = Vec::new();
        // NetIndex (4B) + empty tagged properties (`None` FName = 8B).
        p.extend_from_slice(&0u32.to_le_bytes());
        p.extend(none_bytes);
        // Platform (u8 = 0 PC D3D SM3) + UE3 832/46 extra word (u32 = 0).
        p.push(0u8);
        p.extend_from_slice(&0u32.to_le_bytes());
        // ShaderTypeCRCMap: 0 entries.
        p.extend_from_slice(&0u32.to_le_bytes());

        // Shaders: 2 per entry (BasePass + AdditiveSun).
        let num_shaders = (entries.len() * 2) as u32;
        p.extend_from_slice(&num_shaders.to_le_bytes());
        for (i, &(_, _, base_rgb, sun_rgb)) in entries.iter().enumerate() {
            for (kind_idx, (st_fname, rgb)) in [(fn_base_ps, base_rgb), (fn_sun_ps, sun_rgb)]
                .into_iter()
                .enumerate()
            {
                let mut shader_id = [0u8; 16];
                shader_id[0] = (i as u8).wrapping_add(1);
                shader_id[1] = (kind_idx as u8).wrapping_add(1);
                shader_id[15] = 0xA5;

                let bytecode = synthetic_solid_sm3_ps_bytecode(rgb);
                let mut body = Vec::with_capacity(6 + bytecode.len());
                body.push(0u8); // platform
                body.push(1u8); // frequency = pixel shader
                body.extend_from_slice(&(bytecode.len() as u32).to_le_bytes());
                body.extend_from_slice(&bytecode);

                push_fname(&mut p, st_fname);
                p.extend_from_slice(&shader_id);
                let skip_abs = export_offset + (p.len() as u32) + 4 + (body.len() as u32);
                p.extend_from_slice(&skip_abs.to_le_bytes());
                p.extend_from_slice(&body);
            }
        }

        // VertexFactoryTypeCRCMap: 0 entries.
        p.extend_from_slice(&0u32.to_le_bytes());

        // MaterialShaderMaps: 1 per entry.
        p.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (i, &(base_id, mat_id, _, _)) in entries.iter().enumerate() {
            // StaticParameterSet: base_material_id + 4 empty arrays (switches, masks, normals, terrain).
            p.extend_from_slice(&base_id);
            for _ in 0..4 {
                p.extend_from_slice(&0u32.to_le_bytes());
            }
            // EngineVer, LicenseeVer, UnkVer.
            p.extend_from_slice(&832u32.to_le_bytes());
            p.extend_from_slice(&46u32.to_le_bytes());
            p.extend_from_slice(&0u32.to_le_bytes());

            let mut map_body = Vec::new();
            // Material-level shaders: 0.
            map_body.extend_from_slice(&0u32.to_le_bytes());
            // Mesh shader maps: 1 (`FGPUSkinVertexFactory`) with BasePass + AdditiveSun refs.
            map_body.extend_from_slice(&1u32.to_le_bytes());
            map_body.extend_from_slice(&2u32.to_le_bytes());
            for (kind_idx, st_fname) in [fn_base_ps, fn_sun_ps].into_iter().enumerate() {
                let mut shader_id = [0u8; 16];
                shader_id[0] = (i as u8).wrapping_add(1);
                shader_id[1] = (kind_idx as u8).wrapping_add(1);
                shader_id[15] = 0xA5;
                push_fname(&mut map_body, st_fname);
                map_body.extend_from_slice(&shader_id);
                push_fname(&mut map_body, st_fname);
            }
            push_fname(&mut map_body, fn_gpu_skin);
            // material_id + friendly_name.
            map_body.extend_from_slice(&mat_id);
            push_fstring(&mut map_body, &format!("SynthSkinnedMat_{i}"));

            let skip_abs = export_offset + (p.len() as u32) + 4 + (map_body.len() as u32);
            p.extend_from_slice(&skip_abs.to_le_bytes());
            p.extend_from_slice(&map_body);
        }
        p
    };

    // Determine exact export offset in the finished synthetic package, then rebuild once with
    // exact absolute SkipOffsets.
    let probe_payload = build_payload(0);
    let mut pb_probe = PackageBuilder::new_empty();
    pb_probe.names([
        "None",
        "FGPUSkinVertexFactory",
        "TBasePassPixelShaderFNoLightMapPolicySkyLight",
        "TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy",
    ]);
    let eng_probe = pb_probe.add_import("Core", "Package", 0, "Engine");
    let cls_probe = pb_probe.add_import("Core", "Class", eng_probe, "ShaderCache");
    pb_probe.add_export_with(Export::new(cls_probe, "RefShaderCache", probe_payload));
    let probe_bytes = pb_probe.build();
    let probe_pkg = Package::from_bytes(
        PathBuf::from("SynthCacheProbe.upk"),
        "SynthCacheProbe".to_string(),
        &probe_bytes,
    )
    .expect("parse probe ShaderCache package");
    let exact_offset = probe_pkg.exports[0].offset as u32;

    let final_payload = build_payload(exact_offset);
    pb.add_export_with(Export::new(shader_cache_cls, "RefShaderCache", final_payload));
    let final_bytes = pb.build();
    let final_pkg = Arc::new(
        Package::from_bytes(
            PathBuf::from("SynthCache.upk"),
            "SynthCache".to_string(),
            &final_bytes,
        )
        .expect("parse final ShaderCache package"),
    );
    let index = Arc::new(
        RefShaderCacheIndex::from_package(final_pkg).expect("parse synthetic RefShaderCacheIndex"),
    );
    Arc::new(Sm3ShaderLibrary::from_index(index, None))
}

/// Builds a compact multi-bone, multi-section synthetic skeletal character mesh (front-facing quad
/// panels around `x=0`, `y in [-24, 24]`, `z in [0, 90]`) with optional Claptrap antenna + head
/// bones so `append_claptrap_antenna_beacon`, `SkelControlLookAt`, and multi-section SM3/fallback
/// bindings can all be verified synthetically.
fn synthetic_character_mesh(
    materials: &[&str],
    include_antenna_and_head: bool,
) -> SkeletalMesh {
    let mut bones = vec![
        Bone::new(
            "Root",
            None,
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
        ),
        Bone::new(
            "Head",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 60.0]),
        ),
    ];
    if include_antenna_and_head {
        bones.push(Bone::new(
            "Bone_AntennaC",
            Some(1),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 30.0]),
        ));
    }

    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut sections = Vec::new();
    let panel_count = materials.len().max(1);
    for (slot_idx, _) in materials.iter().enumerate() {
        let base_v = vertices.len() as u32;
        let first_idx = indices.len();
        let z0 = (slot_idx as f32) * (80.0 / panel_count as f32);
        let z1 = ((slot_idx + 1) as f32) * (80.0 / panel_count as f32);
        let bone = if slot_idx == 0 { 0 } else { 1 };
        let corners = [
            ([0.0, -24.0, z0], [0.0, 1.0]),
            ([0.0, 24.0, z0], [1.0, 1.0]),
            ([0.0, 24.0, z1], [1.0, 0.0]),
            ([0.0, -24.0, z1], [0.0, 0.0]),
        ];
        for (k, (pos, uv)) in corners.into_iter().enumerate() {
            vertices.push(SkinVertex::new(
                pos,
                uv,
                vertices.len() + k,
                vec![Influence::new(bone, 1.0)],
            ));
        }
        indices.extend_from_slice(&[base_v, base_v + 1, base_v + 2, base_v, base_v + 2, base_v + 3]);
        sections.push(SkinSection::new(slot_idx, first_idx, 2));
    }

    let mut mesh = SkeletalMesh::new(
        bones,
        vertices,
        indices,
        sections,
        materials.iter().map(|s| (*s).to_string()).collect(),
    );
    mesh.point_count = mesh.vertices.len();
    mesh
}

fn synthetic_idle_clip(bone_count: usize) -> BoundClip {
    let tracks: Vec<Option<Vec<BoneTransform>>> = (0..bone_count)
        .map(|i| {
            let z = if i == 1 { 60.0 } else if i == 2 { 30.0 } else { 0.0 };
            let y_shift = if i == 1 { 6.0 } else { 0.0 };
            Some(vec![
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, z]),
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, y_shift, z]),
            ])
        })
        .collect();
    BoundClip::new("Idle_Synth", 2.0, 2, tracks)
}

fn make_sm3_bundle(slot_guids: &[Option<([u8; 16], [u8; 16])>]) -> StoryActorSm3MaterialBundle {
    let mut bundle = StoryActorSm3MaterialBundle::default();
    for pair in slot_guids {
        let data = pair.map(|(base_id, mat_id)| Sm3MaterialData {
            material_id: Some(mat_id),
            base_material_id: Some(base_id),
            ..Default::default()
        });
        bundle.slot_sm3.push(data);
    }
    bundle
}

fn make_test_globals_resources(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    vp: &Mat4,
    eye: [f32; 3],
    lighting: &Lighting,
) -> (wgpu::BindGroupLayout, wgpu::BindGroup, wgpu::TextureView, wgpu::Sampler, wgpu::Sampler) {
    use wgpu::util::DeviceExt as _;
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wave35 test globals layout"),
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
    // Pack Sm3SkinnedAdapterGlobals (24 * 16 + 2 * 64 = 480 bytes; round up to 512 bytes).
    let mut bytes = vec![0u8; 512];
    let mut off = 0usize;
    for col in &vp.cols {
        for &v in col {
            bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
            off += 4;
        }
    }
    // sun_dir
    for &v in &[lighting.sun_direction[0], lighting.sun_direction[1], lighting.sun_direction[2], 0.0] {
        bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
        off += 4;
    }
    // sun
    for &v in &[lighting.sun[0], lighting.sun[1], lighting.sun[2], 0.0] {
        bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
        off += 4;
    }
    // sky_upper, sky_lower, params
    for arr in [
        [lighting.sky_upper[0], lighting.sky_upper[1], lighting.sky_upper[2], 0.0],
        [lighting.sky_lower[0], lighting.sky_lower[1], lighting.sky_lower[2], 0.0],
        [lighting.exposure, 0.0, 0.0, 0.0],
        [eye[0], eye[1], eye[2], 1.0],
    ] {
        for v in arr {
            bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
            off += 4;
        }
    }
    let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("wave35 test globals buf"),
        contents: &bytes,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wave35 test globals bg"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buf.as_entire_binding(),
        }],
    });
    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("wave35 white 1x1"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &[255, 255, 255, 255],
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let repeat_smp = device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let clamp_smp = device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    (layout, bg, view, repeat_smp, clamp_smp)
}

fn render_story_actors_hdr_and_shadow(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layer: &mut StoryActorLayer,
    globals_bg: &wgpu::BindGroup,
    vp: &Mat4,
    eye: [f32; 3],
    lighting: &Lighting,
    instances: &[StoryActorDrawInstance],
    size: (u32, u32),
) -> (usize, Vec<[f32; 4]>) {
    let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave35 shadow depth"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let shadow_view = shadow_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let shadow_cmp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        compare: Some(wgpu::CompareFunction::LessEqual),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave35 hdr color"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SCENE_HDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave35 reverse-z depth"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let sm3_frame = Sm3FrameUniforms {
        view_proj: *vp,
        inv_view_proj: Mat4::IDENTITY,
        viewport_size: [size.0, size.1],
        near_plane: 10.0,
        camera_pos: eye,
        sun_dir: lighting.sun_direction,
        sun_color: lighting.sun,
        sky_upper: lighting.sky_upper,
        sky_lower: lighting.sky_lower,
        raw_sky_upper: lighting.sky_upper,
        raw_sky_lower: lighting.sky_lower,
        lightmap_tint: [1.0, 1.0, 1.0],
        tod_specular_tint: [1.0, 1.0, 1.0],
        sdf_shadow_params: [0.0, 0.0, 0.0],
        rim_color: [0.0, 0.0, 0.0],
        exposure: 1.0,
        time_sec: 1.0,
        receive_dynamic_shadows: true,
        sky_time_of_day_override: None,
        sky_brightness_override: None,
        cloud_brightness_override: None,
        cloud_cap_opacity_override: None,
        sun_spot_brightness_override: None,
        enable_aurora_override: None,
        sky_horizon_color_multiplier_override: None,
    };

    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave35 story sm3 encode"),
    });
    let shadow_binding = Some((
        &shadow_view,
        &shadow_cmp_sampler,
        *vp,
        [0.85, 0.002, 1.0 / 64.0, 1.0],
    ));
    let prepared = layer.prepare_with_sm3_frame(
        device,
        queue,
        &mut enc,
        SCENE_HDR_FORMAT,
        vp,
        lighting,
        shadow_binding,
        Some(&sm3_frame),
        instances,
        Some(0.016),
    );
    layer.draw_shadows_into(queue, &mut enc, &shadow_view, vp, true);
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave35 story sm3 hdr pass"),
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
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        layer.draw_with_sm3(&mut pass, globals_bg, true);
    }

    // Read back Rgba16Float pixels as f32 RGBA.
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let bpr = (size.0 * 8).div_ceil(align) * align;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave35 readback"),
        size: u64::from(bpr) * u64::from(size.1),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &color_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr),
                rows_per_image: Some(size.1),
            },
        },
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("readback channel")
        .expect("readback map ok");
    let mapped = slice.get_mapped_range().expect("mapped readback range");
    let mut pixels = Vec::with_capacity((size.0 * size.1) as usize);
    for y in 0..size.1 as usize {
        let row = &mapped[y * bpr as usize..y * bpr as usize + (size.0 as usize) * 8];
        for px in row.chunks_exact(8) {
            let f = |i: usize| half_bits_to_f32(u16::from_le_bytes([px[i], px[i + 1]]));
            pixels.push([f(0), f(2), f(4), f(6)]);
        }
    }
    drop(mapped);
    staging.unmap();
    (prepared, pixels)
}

fn half_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1F);
    let frac = u32::from(bits & 0x3FF);
    if exp == 0 {
        if frac == 0 {
            f32::from_bits(sign)
        } else {
            let v = (frac as f32) * f32::from_bits(0x3380_0000);
            if sign != 0 { -v } else { v }
        }
    } else if exp == 31 {
        f32::from_bits(sign | 0x7F80_0000 | (frac << 13))
    } else {
        f32::from_bits(sign | ((exp + 112) << 23) | (frac << 13))
    }
}

#[test]
fn story_actors_sm3_binding_partial_fallback_and_zero_wgpu_errors() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    // Synthetic SM3 library with 2 valid FGPUSkinVertexFactory materials:
    // - Claptrap chassis/lens (bright gold + warm sun)
    // - Knuckle Dragger hide (vivid cyan-blue + cool sun)
    // Hammerlock's material GUID is intentionally omitted to verify clean fallback to SkinnedMesh!
    let guid_ct_body = [0x11u8; 16];
    let guid_ct_lens = [0x22u8; 16];
    let guid_kd_body = [0x33u8; 16];
    let guid_missing = [0x99u8; 16];
    let lib = build_synthetic_skinned_sm3_library(&[
        (guid_ct_body, guid_ct_body, [0.90, 0.70, 0.10], [0.20, 0.15, 0.05]),
        (guid_ct_lens, guid_ct_lens, [0.05, 0.45, 0.85], [0.05, 0.10, 0.15]),
        (guid_kd_body, guid_kd_body, [0.15, 0.75, 0.85], [0.10, 0.20, 0.25]),
    ]);

    let eye = [-180.0f32, 0.0, 45.0];
    let view = view_matrix(eye, Rotator::default()).expect("view");
    let proj = perspective_reverse_z(60.0, 1.0, 5.0, 5000.0).expect("proj");
    let vp = proj.mul(&view);
    let lighting = Lighting::viewer();
    let (globals_layout, globals_bg, white_view, repeat_smp, clamp_smp) =
        make_test_globals_resources(&device, &queue, &vp, eye, &lighting);
    let fallbacks = Sm3FallbackViews {
        grey_srgb: &white_view,
        white_linear: &white_view,
        light_attenuation: &white_view,
        scene_color: &white_view,
        scene_depth: &white_view,
        repeat_sampler: &repeat_smp,
        clamp_sampler: &clamp_smp,
        samplers_uv: None,
    };

    let mut layer = StoryActorLayer::new();
    // Claptrap has 2 cooked slots + auto-appended synthetic antenna beacon -> tests partial SM3!
    let ct_mesh = synthetic_character_mesh(&["Mati_ClapTrapBody", "Mati_ClapTrapLensScripted"], true);
    let mut ct_clips = DetMap::new();
    ct_clips.insert(StoryAnimRole::Idle, synthetic_idle_clip(ct_mesh.bones.len()));
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        ct_mesh,
        ct_clips,
        DetMap::new(),
        0.0
    ));
    // Knuckle Dragger has 1 cooked slot -> 100% full SM3 coverage!
    let kd_mesh = synthetic_character_mesh(&["Mati_KnuckleDragger"], false);
    assert!(layer.register_mesh_template(
        StoryActorArchetype::BossKnuckleDragger,
        kd_mesh,
        DetMap::new(),
        DetMap::new(),
        0.0
    ));
    // Sir Hammerlock has 1 slot with a missing GUID -> 100% automatic fallback to SkinnedMesh!
    let hl_mesh = synthetic_character_mesh(&["Mati_SirHammerlock_Body"], false);
    assert!(layer.register_mesh_template(
        StoryActorArchetype::SirHammerlock,
        hl_mesh,
        DetMap::new(),
        DetMap::new(),
        0.0
    ));

    let mut bundles = DetMap::new();
    bundles.insert(
        StoryActorArchetype::Claptrap,
        make_sm3_bundle(&[
            Some((guid_ct_body, guid_ct_body)),
            Some((guid_ct_lens, guid_ct_lens)),
        ]),
    );
    bundles.insert(
        StoryActorArchetype::BossKnuckleDragger,
        make_sm3_bundle(&[Some((guid_kd_body, guid_kd_body))]),
    );
    bundles.insert(
        StoryActorArchetype::SirHammerlock,
        make_sm3_bundle(&[Some((guid_missing, guid_missing))]),
    );
    layer.ingest_sm3_materials(bundles);
    assert_eq!(layer.sm3_material_bundle_count(), 3);

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let stats = layer.bind_sm3_with_library(
        &device,
        &queue,
        &globals_layout,
        &lib,
        SCENE_HDR_FORMAT,
        DEPTH_FORMAT,
        FRONT_FACE,
        &fallbacks,
    );
    assert_eq!(stats.sm3_archetypes, 2, "Claptrap and Knuckle Dragger must bind SM3");
    assert_eq!(stats.bound_sections, 3, "2 Claptrap cooked sections + 1 KD section");
    assert_eq!(stats.gpu_skin_vf_sections, 3, "all 3 bound sections use FGPUSkinVertexFactory");
    assert!(layer.has_sm3_archetype(StoryActorArchetype::Claptrap));
    assert!(layer.has_sm3_archetype(StoryActorArchetype::BossKnuckleDragger));
    assert!(
        !layer.has_sm3_archetype(StoryActorArchetype::SirHammerlock),
        "missing GUID must cleanly fall back to SkinnedMesh"
    );

    let instances = vec![
        StoryActorDrawInstance::new("claptrap_0", StoryActorArchetype::Claptrap, [0.0, -35.0, 0.0], 0.0),
        StoryActorDrawInstance::new("knuckle_dragger", StoryActorArchetype::BossKnuckleDragger, [0.0, 0.0, 0.0], 0.0),
        StoryActorDrawInstance::new("hammerlock_0", StoryActorArchetype::SirHammerlock, [0.0, 35.0, 0.0], 0.0),
    ];

    let (prepared, pixels) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &instances,
        (64, 64),
    );
    assert_eq!(prepared, 3);
    assert!(layer.has_ready_draws());
    assert_eq!(layer.active_sm3_draw_count(), 2, "Claptrap + KD draw via Sm3SkinnedRuntime");
    assert_eq!(layer.active_fallback_draw_count(), 1, "Hammerlock draws via fallback SkinnedMesh");
    assert!(pixels.iter().all(|p| p.iter().all(|c| c.is_finite())));
    let lit_pixels = pixels.iter().filter(|p| p[0] + p[1] + p[2] > 0.05).count();
    assert!(lit_pixels > 50, "expected rendered story actor pixels, got {lit_pixels}");

    // Toggling SM3 off routes every actor cleanly to fallback SkinnedMesh without dropping any.
    layer.set_sm3_enabled(false);
    let (prepared_fb, _) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &instances,
        (64, 64),
    );
    assert_eq!(prepared_fb, 3);
    assert_eq!(layer.active_sm3_draw_count(), 0);
    assert_eq!(layer.active_fallback_draw_count(), 3);

    // Toggling SM3 back on restores SM3 drawing immediately.
    layer.set_sm3_enabled(true);
    let (prepared_sm3_again, _) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &instances,
        (64, 64),
    );
    assert_eq!(prepared_sm3_again, 3);
    assert_eq!(layer.active_sm3_draw_count(), 2);
    assert_eq!(layer.active_fallback_draw_count(), 1);

    assert!(
        ow_host::executor::block_on(scope.pop()).is_none(),
        "zero wgpu validation errors allowed"
    );
    assert!(
        errors.lock().map(|e| e.is_empty()).unwrap_or(false),
        "zero uncaptured wgpu errors allowed: {:?}",
        errors.lock()
    );
}

#[test]
fn story_actors_bhidden_visibility_overrides_and_shovel_skip() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let guid_ct = [0x44u8; 16];
    let lib = build_synthetic_skinned_sm3_library(&[(
        guid_ct,
        guid_ct,
        [0.95, 0.75, 0.12],
        [0.15, 0.10, 0.05],
    )]);

    let eye = [-180.0f32, 0.0, 45.0];
    let view = view_matrix(eye, Rotator::default()).expect("view");
    let proj = perspective_reverse_z(60.0, 1.0, 5.0, 5000.0).expect("proj");
    let vp = proj.mul(&view);
    let lighting = Lighting::viewer();
    let (globals_layout, globals_bg, white_view, repeat_smp, clamp_smp) =
        make_test_globals_resources(&device, &queue, &vp, eye, &lighting);
    let fallbacks = Sm3FallbackViews {
        grey_srgb: &white_view,
        white_linear: &white_view,
        light_attenuation: &white_view,
        scene_color: &white_view,
        scene_depth: &white_view,
        repeat_sampler: &repeat_smp,
        clamp_sampler: &clamp_smp,
        samplers_uv: None,
    };

    let mut layer = StoryActorLayer::new();
    let ct_mesh = synthetic_character_mesh(&["Mati_ClapTrapBody"], false);
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        ct_mesh,
        DetMap::new(),
        DetMap::new(),
        0.0
    ));
    let mut bundles = DetMap::new();
    bundles.insert(
        StoryActorArchetype::Claptrap,
        make_sm3_bundle(&[Some((guid_ct, guid_ct))]),
    );
    layer.ingest_sm3_materials(bundles);
    let stats = layer.bind_sm3_with_library(
        &device,
        &queue,
        &globals_layout,
        &lib,
        SCENE_HDR_FORMAT,
        DEPTH_FORMAT,
        FRONT_FACE,
        &fallbacks,
    );
    assert_eq!(stats.bound_sections, 1);

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

    // 1. Instance `visible = false` skips drawing completely (zero pixels, zero SM3 draws).
    let mut hidden_inst =
        StoryActorDrawInstance::new("claptrap_glacial", StoryActorArchetype::Claptrap, [0.0, 0.0, 0.0], 0.0);
    hidden_inst.visible = false;
    let (prep_hidden, px_hidden) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &[hidden_inst.clone()],
        (32, 32),
    );
    assert_eq!(prep_hidden, 0);
    assert!(!layer.has_ready_draws());
    assert_eq!(layer.active_sm3_draw_count(), 0);
    assert!(px_hidden.iter().all(|p| p[0] == 0.0 && p[1] == 0.0 && p[2] == 0.0));

    // 2. Dynamic `bHidden` override (`set_actor_visibility_override(..., false)`) hides actor
    // even while `inst.visible == true`, and restoring visibility brings SM3 draws right back!
    hidden_inst.visible = true;
    layer.set_actor_visibility_override("Glacial_Dynamic.TheWorld:PersistentLevel.claptrap_glacial", false);
    assert!(layer.is_actor_hidden_by_override("claptrap_glacial"));
    let (prep_bhidden, px_bhidden) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &[hidden_inst.clone()],
        (32, 32),
    );
    assert_eq!(prep_bhidden, 0);
    assert_eq!(layer.active_sm3_draw_count(), 0);
    assert!(px_bhidden.iter().all(|p| p[0] == 0.0 && p[1] == 0.0 && p[2] == 0.0));

    layer.set_actor_visibility_override("claptrap_glacial", true);
    assert!(!layer.is_actor_hidden_by_override("claptrap_glacial"));

    // 3. Held-prop `bHidden` override for Claptrap's shovel suppresses ONLY the shovel while
    // keeping Claptrap himself rendered via `Sm3SkinnedRuntime`!
    layer.set_actor_visibility_override("Glacial_Dynamic.PersistentLevel.Prop_Shovel_0", false);
    assert!(layer.is_held_prop_hidden_by_override(StoryHeldPropKind::Shovel));
    let (prep_visible, px_visible) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &[hidden_inst],
        (32, 32),
    );
    assert_eq!(prep_visible, 1);
    assert_eq!(layer.active_sm3_draw_count(), 1);
    assert_eq!(layer.active_held_prop_draw_count(), 0);
    assert!(px_visible.iter().any(|p| p[0] + p[1] + p[2] > 0.2));

    layer.reset_actor_visibility_overrides();
    assert!(!layer.is_held_prop_hidden_by_override(StoryHeldPropKind::Shovel));

    assert!(ow_host::executor::block_on(scope.pop()).is_none());
    assert!(errors.lock().map(|e| e.is_empty()).unwrap_or(false));
}

#[test]
fn story_actors_sm3_look_at_status_coatings_and_blind_swap() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let guid_ct = [0x55u8; 16];
    let guid_kd = [0x66u8; 16];
    let lib = build_synthetic_skinned_sm3_library(&[
        (guid_ct, guid_ct, [0.90, 0.70, 0.10], [0.15, 0.12, 0.04]),
        (guid_kd, guid_kd, [0.20, 0.65, 0.90], [0.10, 0.15, 0.20]),
    ]);

    let eye = [-200.0f32, 0.0, 50.0];
    let view = view_matrix(eye, Rotator::default()).expect("view");
    let proj = perspective_reverse_z(60.0, 1.0, 5.0, 5000.0).expect("proj");
    let vp = proj.mul(&view);
    let lighting = Lighting::viewer();
    let (globals_layout, globals_bg, white_view, repeat_smp, clamp_smp) =
        make_test_globals_resources(&device, &queue, &vp, eye, &lighting);
    let fallbacks = Sm3FallbackViews {
        grey_srgb: &white_view,
        white_linear: &white_view,
        light_attenuation: &white_view,
        scene_color: &white_view,
        scene_depth: &white_view,
        repeat_sampler: &repeat_smp,
        clamp_sampler: &clamp_smp,
        samplers_uv: None,
    };

    let mut layer = StoryActorLayer::new();
    let ct_mesh = synthetic_character_mesh(&["Mati_ClapTrapBody", "Mati_ClapTrapLensScripted"], true);
    let mut ct_clips = DetMap::new();
    ct_clips.insert(StoryAnimRole::Idle, synthetic_idle_clip(ct_mesh.bones.len()));
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        ct_mesh,
        ct_clips,
        DetMap::new(),
        0.0
    ));
    let kd_mesh = synthetic_character_mesh(&["Mati_KnuckleDragger"], false);
    assert!(layer.register_mesh_template(
        StoryActorArchetype::BossKnuckleDragger,
        kd_mesh,
        DetMap::new(),
        DetMap::new(),
        0.0
    ));

    let mut bundles = DetMap::new();
    bundles.insert(
        StoryActorArchetype::Claptrap,
        make_sm3_bundle(&[Some((guid_ct, guid_ct)), Some((guid_ct, guid_ct))]),
    );
    bundles.insert(
        StoryActorArchetype::BossKnuckleDragger,
        make_sm3_bundle(&[Some((guid_kd, guid_kd))]),
    );
    layer.ingest_sm3_materials(bundles);
    let _ = layer.bind_sm3_with_library(
        &device,
        &queue,
        &globals_layout,
        &lib,
        SCENE_HDR_FORMAT,
        DEPTH_FORMAT,
        FRONT_FACE,
        &fallbacks,
    );

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut ct = StoryActorDrawInstance::new("claptrap_0", StoryActorArchetype::Claptrap, [0.0, -35.0, 0.0], 0.0);
    ct.anim_time_sec = 0.25;
    let kd = StoryActorDrawInstance::new("knuckle_dragger", StoryActorArchetype::BossKnuckleDragger, [0.0, 35.0, 0.0], 0.0);
    layer.set_actor_look_at_target("claptrap_0", Some([-150.0, 20.0, 80.0]));

    // 1. Both neutral: both draw via Sm3SkinnedRuntime!
    let (prep0, _) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &[ct.clone(), kd.clone()],
        (48, 48),
    );
    assert_eq!(prep0, 2);
    assert_eq!(layer.active_sm3_draw_count(), 2);
    assert_eq!(layer.active_fallback_draw_count(), 0);

    // 2. Apply Slag status coating to Knuckle Dragger: KD routes seamlessly to fallback SkinnedMesh
    // (preserving GPU status glaze + Fresnel rim), while Claptrap stays on Sm3SkinnedRuntime!
    layer.set_actor_status_visual("knuckle_dragger", StatusEffectVisual::slag(0.9));
    let (prep1, _) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &[ct.clone(), kd.clone()],
        (48, 48),
    );
    assert_eq!(prep1, 2);
    assert_eq!(layer.active_sm3_draw_count(), 1);
    assert_eq!(layer.active_fallback_draw_count(), 1);

    // 3. Clearing status coating returns Knuckle Dragger immediately to Sm3SkinnedRuntime!
    layer.clear_actor_status_visual("knuckle_dragger");
    let (prep2, _) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &[ct.clone(), kd.clone()],
        (48, 48),
    );
    assert_eq!(prep2, 2);
    assert_eq!(layer.active_sm3_draw_count(), 2);
    assert_eq!(layer.active_fallback_draw_count(), 0);

    // 4. Blinding Claptrap swaps him cleanly onto his dimmed blind-eye fallback pool (suppressing
    // his eye spotlight cone) while Knuckle Dragger stays on Sm3SkinnedRuntime!
    layer.set_claptrap_blinded(true);
    let (prep3, _) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &[ct.clone(), kd.clone()],
        (48, 48),
    );
    assert_eq!(prep3, 2);
    assert_eq!(layer.active_sm3_draw_count(), 1);
    assert_eq!(layer.active_fallback_draw_count(), 1);
    assert!(layer.active_eye_spotlight_cones().is_empty());

    // 5. Unblinding Claptrap returns both actors to Sm3SkinnedRuntime.
    layer.set_claptrap_blinded(false);
    let (prep4, _) = render_story_actors_hdr_and_shadow(
        &device,
        &queue,
        &mut layer,
        &globals_bg,
        &vp,
        eye,
        &lighting,
        &[ct, kd],
        (48, 48),
    );
    assert_eq!(prep4, 2);
    assert_eq!(layer.active_sm3_draw_count(), 2);
    assert_eq!(layer.active_fallback_draw_count(), 0);

    assert!(ow_host::executor::block_on(scope.pop()).is_none());
    assert!(errors.lock().map(|e| e.is_empty()).unwrap_or(false));
}

fn find_bl2_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let cooked = root.join("WillowGame").join("CookedPCConsole");
        if cooked.join("Glacial_P.upk").is_file() {
            return Some(cooked);
        }
        if root.join("Glacial_P.upk").is_file() {
            return Some(root);
        }
    }
    None
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_glacial_story_actors_sm3_skinned_binding_and_draw() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cooked_dir =
        find_bl2_cooked_dir().expect("locate local BL2 CookedPCConsole via OPENWILLOW_BL2");
    let archetypes = story_archetypes_for_map("Glacial_P");
    assert!(!archetypes.is_empty());

    let cast = load_story_cast_for_map(&cooked_dir, "Glacial_P", archetypes);
    assert!(
        cast.contains_key(&StoryActorArchetype::Claptrap),
        "Glacial_P cast must include Claptrap"
    );
    let sm3_bundles = load_story_actor_sm3_materials_for_map(&cooked_dir, "Glacial_P", archetypes);
    assert!(
        !sm3_bundles.is_empty(),
        "Glacial_P must resolve story actor SM3 material bundles"
    );

    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let empty_scene = Scene::empty("Glacial_P", SceneAssets::new(&cooked_dir));
    let plan = DrawPlan::build(&empty_scene);
    let mut no_tex = |_: &str| Err("unused".to_string());
    let renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        &plan,
        Lighting::viewer(),
        &mut no_tex,
    )
    .expect("SceneRenderer::new");
    assert!(
        renderer.sm3_shader_library().is_some(),
        "RefShaderCache-PC-D3D-SM3.upk must load on real BL2 install"
    );

    let mut layer = StoryActorLayer::new();
    layer.ingest_loaded_cast(cast);
    layer.ingest_sm3_materials(sm3_bundles);

    let eye = [-240.0f32, 0.0, 60.0];
    let view = view_matrix(eye, Rotator::default()).expect("view");
    let proj = perspective_reverse_z(60.0, 1280.0 / 720.0, 10.0, 10_000.0).expect("proj");
    let vp = proj.mul(&view);
    let lighting = Lighting::viewer();

    let instances: Vec<StoryActorDrawInstance> = archetypes
        .iter()
        .enumerate()
        .map(|(i, &arch)| {
            StoryActorDrawInstance::new(
                format!("glacial_story_{i}"),
                arch,
                [0.0, (i as f32 - 1.5) * 120.0, 0.0],
                0.0,
            )
        })
        .collect();

    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave35 real hdr color"),
        size: wgpu::Extent3d {
            width: 128,
            height: 72,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: renderer.scene_color_format(),
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave35 real depth"),
        size: wgpu::Extent3d {
            width: 128,
            height: 72,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave35 real shadow"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let shadow_view = shadow_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave35 real glacial story sm3"),
    });
    let prepared = layer.prepare_with_renderer(
        &device,
        &queue,
        &mut enc,
        &renderer,
        (128, 72),
        &vp,
        eye,
        &lighting,
        0.5,
        None,
        &instances,
    );
    layer.draw_shadows_into(&queue, &mut enc, &shadow_view, &vp, true);
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave35 real glacial story sm3 pass"),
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
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        layer.draw_with_sm3(&mut pass, renderer.globals_bind_group(), true);
    }
    queue.submit([enc.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());

    let stats = layer.sm3_stats();
    eprintln!(
        "[WAVE35 REAL INSTALL Glacial_P StoryActorLayer Sm3SkinnedRuntime] prepared={} sm3_archetypes={} bound_sections={}/{} gpu_skin_vf={} active_sm3={} active_fallback={} claptrap_sm3={}",
        prepared,
        stats.sm3_archetypes,
        stats.bound_sections,
        stats.total_sections,
        stats.gpu_skin_vf_sections,
        stats.active_sm3_instances,
        stats.active_fallback_instances,
        layer.has_sm3_archetype(StoryActorArchetype::Claptrap),
    );
    assert!(
        ow_host::executor::block_on(scope.pop()).is_none(),
        "Glacial_P StoryActorLayer Sm3SkinnedRuntime must have ZERO wgpu validation errors"
    );
    assert!(errors.lock().map(|e| e.is_empty()).unwrap_or(false));
    assert!(prepared > 0);
    assert!(
        stats.sm3_archetypes > 0 && stats.bound_sections > 0,
        "Glacial_P StoryActorLayer must bind compiled FGPUSkinVertexFactory shaders"
    );
    assert!(
        layer.has_sm3_archetype(StoryActorArchetype::Claptrap),
        "Claptrap must bind compiled FGPUSkinVertexFactory shaders on Glacial_P"
    );
}
