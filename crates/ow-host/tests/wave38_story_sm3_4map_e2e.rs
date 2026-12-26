//! Wave 38 E2E tests: 4-map First-Hour Story Cast compiled BL2 `FGPUSkinVertexFactory` SM3
//! shader coverage & parity (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//!
//! Includes:
//! - Pure-CPU synthetic CI tests (zero `wgpu`, zero raw trig, zero forbidden literals):
//!   multi-map story actor SM3 bundle diagnostics, `bHidden` propagation across SM3 & fallback
//!   sections, fallback-reason accounting, and non-finite bone/transform guards.
//! - Optional `#[ignore = "requires local BL2 install"]` 4-map real-install audit measuring
//!   `prepared`, `sm3_archetypes`, `bound_sections/total_sections`, `gpu_skin_vf`, `active_sm3`,
//!   `active_fallback`, per-archetype/per-section fallback reasons, decoded texture counts,
//!   live `bHidden` override behavior, and ZERO `wgpu` validation errors.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Status: **UNVERIFIED** host rendering tests.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::scene::{Scene, SceneAssets};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::{
    StoryActorArchetype, StoryHeldPropKind, load_story_cast_for_map,
};
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::anim::gpu::MAX_BONES;
use ow_host::draw::{DrawPlan, Sm3MaterialData};
use ow_host::frame::{Mat4, perspective_reverse_z, view_matrix};
use ow_host::render::{DEPTH_FORMAT, Lighting, SceneRenderer};
use ow_host::story_actors::{
    StatusEffectVisual, StoryActorDrawInstance, StoryActorLayer, StoryActorSm3MaterialBundle,
    StoryActorSm3SectionFallbackReason, diagnose_story_actor_sm3_mesh_and_bundle,
    load_story_actor_sm3_materials_for_map, story_actor_world_matrix,
    story_actor_world_matrix_with_pitch_roll, story_archetypes_for_map,
    story_sm3_palette_and_place_valid,
};

static GPU_LOCK: Mutex<()> = Mutex::new(());

const FIRST_HOUR_MAPS: &[&str] = &["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];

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

fn synthetic_multi_section_mesh(material_names: &[&str], bone_count: usize) -> (SkeletalMesh, Vec<[f32; 3]>) {
    let mut bones = Vec::with_capacity(bone_count);
    for i in 0..bone_count {
        bones.push(Bone::new(
            format!("Bone_{i}"),
            if i == 0 { None } else { Some(i - 1) },
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, i as f32 * 10.0]),
        ));
    }
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut sections = Vec::new();
    let mut normals = Vec::new();
    for (slot, _) in material_names.iter().enumerate() {
        let base = vertices.len() as u32;
        let first_idx = indices.len();
        let z = slot as f32 * 10.0;
        for (k, pos) in [
            [0.0, 0.0, z],
            [10.0, 0.0, z],
            [0.0, 10.0, z],
        ]
        .iter()
        .enumerate()
        {
            vertices.push(SkinVertex::new(
                *pos,
                [0.5, 0.5],
                base as usize + k,
                vec![Influence::new(0, 1.0)],
            ));
            normals.push([0.0, 0.0, 1.0]);
        }
        indices.extend_from_slice(&[base, base + 1, base + 2]);
        sections.push(SkinSection::new(slot, first_idx, 1));
    }
    let mut mesh = SkeletalMesh::new(
        bones,
        vertices,
        indices,
        sections,
        material_names.iter().map(|s| (*s).to_owned()).collect(),
    );
    mesh.point_count = material_names.len() * 3;
    (mesh, normals)
}

#[test]
fn cpu_first_hour_four_maps_have_canonical_story_archetypes() {
    for &map in FIRST_HOUR_MAPS {
        let archetypes = story_archetypes_for_map(map);
        assert!(
            !archetypes.is_empty(),
            "{map} must declare non-empty First-Hour story archetypes"
        );
    }
    assert_eq!(story_archetypes_for_map("Glacial_P").len(), 4);
    assert_eq!(story_archetypes_for_map("SouthernShelf_P").len(), 12);
    assert_eq!(story_archetypes_for_map("Ice_P").len(), 8);
    assert_eq!(story_archetypes_for_map("Sanctuary_P").len(), 14);
    assert!(story_archetypes_for_map("Glacial_P").contains(&StoryActorArchetype::Claptrap));
    assert!(
        story_archetypes_for_map("Glacial_P").contains(&StoryActorArchetype::BossKnuckleDragger)
    );
    assert!(
        story_archetypes_for_map("SouthernShelf_P").contains(&StoryActorArchetype::SirHammerlock)
    );
    assert!(
        story_archetypes_for_map("SouthernShelf_P").contains(&StoryActorArchetype::BigBertha)
    );
    assert!(story_archetypes_for_map("SouthernShelf_P").contains(&StoryActorArchetype::BossBoom));
    assert!(story_archetypes_for_map("SouthernShelf_P").contains(&StoryActorArchetype::BossBewm));
    assert!(
        story_archetypes_for_map("SouthernShelf_P")
            .contains(&StoryActorArchetype::BossCaptainFlynt)
    );
    assert!(story_archetypes_for_map("Ice_P").contains(&StoryActorArchetype::CorporalReiss));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::Roland));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::Lilith));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::Moxxi));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::Marcus));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::DrZed));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::Scooter));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::Tannis));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::Claptrap));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::CitizenMale));
    assert!(story_archetypes_for_map("Sanctuary_P").contains(&StoryActorArchetype::CitizenFemale));
}

#[test]
fn cpu_sm3_bundle_diagnostics_and_fallback_reason_accounting() {
    // 1. Claptrap-like 3-section mesh: cooked Body + cooked Eye + synthetic AntennaBeacon.
    let (ct_mesh, ct_normals) = synthetic_multi_section_mesh(
        &[
            "Char_ClapTrap.Materials.Mati_ClapTrapBody",
            "Common_Materials.Hyperion.Master_HyperionEye",
            "Claptrap_AntennaBeacon_Emissive",
        ],
        4,
    );
    // Without a bundle: cooked sections report MissingMaterialBundle, beacon reports SyntheticAntennaBeacon.
    let diag_no_bundle = diagnose_story_actor_sm3_mesh_and_bundle(
        StoryActorArchetype::Claptrap,
        &ct_mesh,
        &ct_normals,
        None,
    );
    assert!(!diag_no_bundle.has_material_bundle);
    assert_eq!(diag_no_bundle.total_sections, 3);
    assert_eq!(diag_no_bundle.bound_sections, 0);
    assert_eq!(diag_no_bundle.fallback_sections, 3);
    assert_eq!(
        diag_no_bundle.sections[0].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::MissingMaterialBundle)
    );
    assert_eq!(
        diag_no_bundle.sections[1].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::MissingMaterialBundle)
    );
    assert_eq!(
        diag_no_bundle.sections[2].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::SyntheticAntennaBeacon)
    );

    // With partial bundle (slot 0 present, slot 1 None): slot 0 BuildNotAttempted, slot 1 MissingSlotMaterialData, slot 2 SyntheticAntennaBeacon.
    let mut partial_bundle = StoryActorSm3MaterialBundle {
        slot_sm3: vec![Some(Sm3MaterialData::default()), None],
        texture_cache: DetMap::new(),
    };
    partial_bundle
        .texture_cache
        .insert("tex_body".to_owned(), (2, 2, vec![255u8; 16]));
    let diag_partial = diagnose_story_actor_sm3_mesh_and_bundle(
        StoryActorArchetype::Claptrap,
        &ct_mesh,
        &ct_normals,
        Some(&partial_bundle),
    );
    assert!(diag_partial.has_material_bundle);
    assert_eq!(diag_partial.decoded_texture_count, 1);
    assert_eq!(
        diag_partial.sections[0].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::BuildNotAttempted)
    );
    assert_eq!(
        diag_partial.sections[1].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::MissingSlotMaterialData)
    );
    assert_eq!(
        diag_partial.sections[2].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::SyntheticAntennaBeacon)
    );

    // 2. StoryActorLayer CPU ingestion + diagnostics without GPU.
    let (moxxi_mesh, _) = synthetic_multi_section_mesh(
        &[
            "Char_Moxxi.Materials.Mati_MoxxiHead",
            "Char_Moxxi.Materials.Mati_MoxxiBody",
            "Char_Moxxi.Materials.Mat_MoxxiLashes_Dif",
        ],
        3,
    );
    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Moxxi,
        moxxi_mesh,
        DetMap::new(),
        DetMap::new(),
        0.0
    ));
    let mut bundles = DetMap::new();
    bundles.insert(
        StoryActorArchetype::Moxxi,
        StoryActorSm3MaterialBundle {
            slot_sm3: vec![
                Some(Sm3MaterialData::default()),
                Some(Sm3MaterialData::default()),
                None,
            ],
            texture_cache: DetMap::new(),
        },
    );
    layer.ingest_sm3_materials(bundles);
    assert_eq!(layer.sm3_material_bundle_count(), 1);
    let diags = layer.sm3_archetype_diagnostics();
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].archetype, StoryActorArchetype::Moxxi);
    assert_eq!(diags[0].total_sections, 3);
    assert_eq!(
        diags[0].sections[0].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::BuildNotAttempted)
    );
    assert_eq!(
        diags[0].sections[1].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::BuildNotAttempted)
    );
    assert_eq!(
        diags[0].sections[2].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::MissingSlotMaterialData)
    );
}

#[test]
fn cpu_b_hidden_visibility_overrides_propagate_for_actors_and_held_props() {
    let mut layer = StoryActorLayer::new();
    assert!(layer.is_sm3_enabled());
    assert!(!layer.is_actor_hidden_by_override("claptrap_0"));
    assert!(!layer.is_held_prop_hidden_by_override(StoryHeldPropKind::Shovel));

    layer.set_actor_visibility_override("Glacial_Dynamic.PersistentLevel.Claptrap_0", false);
    assert!(layer.is_actor_hidden_by_override("claptrap_0"));
    assert!(layer.is_actor_hidden_by_override("CLAPTRAP_0"));

    layer.set_actor_visibility_override("Glacial_Dynamic.PersistentLevel.Claptrap_0", true);
    assert!(!layer.is_actor_hidden_by_override("claptrap_0"));

    layer.set_held_prop_visibility(StoryHeldPropKind::Shovel, false);
    assert!(layer.is_held_prop_hidden_by_override(StoryHeldPropKind::Shovel));

    // bHidden overrides stay intact when toggling SM3 rendering on/off.
    layer.set_actor_visibility_override("SouthernShelf_Dynamic.PersistentLevel.Hammerlock_0", false);
    layer.set_sm3_enabled(false);
    assert!(!layer.is_sm3_enabled());
    assert!(layer.is_actor_hidden_by_override("hammerlock_0"));
    layer.set_sm3_enabled(true);
    assert!(layer.is_sm3_enabled());
    assert!(layer.is_actor_hidden_by_override("hammerlock_0"));

    layer.clear_actor_visibility_override("SouthernShelf_Dynamic.PersistentLevel.Hammerlock_0");
    assert!(!layer.is_actor_hidden_by_override("hammerlock_0"));

    layer.reset_actor_visibility_overrides();
    assert!(!layer.is_actor_hidden_by_override("claptrap_0"));
    assert!(!layer.is_held_prop_hidden_by_override(StoryHeldPropKind::Shovel));
}

#[test]
fn cpu_non_finite_bone_palette_and_transform_guards() {
    // 1. World transform guards: (feet_pos_uu, yaw_rad, scale, ground_offset_z_uu).
    assert!(story_actor_world_matrix([f32::NAN, 0.0, 0.0], 0.0, 1.0, 0.0).is_none());
    assert!(story_actor_world_matrix([0.0, f32::INFINITY, 0.0], 0.0, 1.0, 0.0).is_none());
    assert!(story_actor_world_matrix([0.0, 0.0, 0.0], f32::NAN, 1.0, 0.0).is_none());
    assert!(story_actor_world_matrix([0.0, 0.0, 0.0], 0.0, f32::NAN, 0.0).is_none());
    assert!(story_actor_world_matrix([0.0, 0.0, 0.0], 0.0, -1.0, 0.0).is_none());
    assert!(story_actor_world_matrix([0.0, 0.0, 0.0], 0.0, 0.0, 0.0).is_none());
    assert!(story_actor_world_matrix([0.0, 0.0, 0.0], 0.0, 1.0, f32::NAN).is_none());
    assert!(story_actor_world_matrix([10.0, 20.0, 30.0], 1.25, 1.0, 0.0).is_some());

    assert!(
        story_actor_world_matrix_with_pitch_roll([0.0, 0.0, 0.0], 0.0, f32::NAN, 0.0, 1.0, 0.0)
            .is_none()
    );
    assert!(
        story_actor_world_matrix_with_pitch_roll([0.0, 0.0, 0.0], 0.0, 0.0, f32::INFINITY, 1.0, 0.0)
            .is_none()
    );

    // 2. Bone palette & placement matrix SM3 upload guards.
    let valid_pal = vec![Mat4::IDENTITY; 4];
    assert!(story_sm3_palette_and_place_valid(4, 12, &valid_pal, &Mat4::IDENTITY));
    assert!(!story_sm3_palette_and_place_valid(0, 12, &[], &Mat4::IDENTITY));
    assert!(!story_sm3_palette_and_place_valid(4, 0, &valid_pal, &Mat4::IDENTITY));
    assert!(!story_sm3_palette_and_place_valid(3, 12, &valid_pal, &Mat4::IDENTITY));
    assert!(!story_sm3_palette_and_place_valid(
        MAX_BONES + 1,
        12,
        &vec![Mat4::IDENTITY; MAX_BONES + 1],
        &Mat4::IDENTITY
    ));
    let mut nan_place = Mat4::IDENTITY;
    nan_place.cols[3][0] = f32::NAN;
    assert!(!story_sm3_palette_and_place_valid(4, 12, &valid_pal, &nan_place));
    let mut inf_pal = valid_pal;
    inf_pal[2].cols[0][0] = f32::INFINITY;
    assert!(!story_sm3_palette_and_place_valid(4, 12, &inf_pal, &Mat4::IDENTITY));

    // 3. Mesh non-finite vertex / normal / bone-limit guards.
    let (mut bad_mesh, bad_normals) = synthetic_multi_section_mesh(&["Mat_Test"], 2);
    bad_mesh.vertices[0].position[1] = f32::NAN;
    let diag_nan = diagnose_story_actor_sm3_mesh_and_bundle(
        StoryActorArchetype::BanditPsycho,
        &bad_mesh,
        &bad_normals,
        None,
    );
    assert_eq!(
        diag_nan.sections[0].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::InvalidMeshOrBoneLimit)
    );

    let (over_bones_mesh, over_bones_normals) =
        synthetic_multi_section_mesh(&["Mat_Test"], MAX_BONES + 1);
    let diag_bones = diagnose_story_actor_sm3_mesh_and_bundle(
        StoryActorArchetype::BanditMarauder,
        &over_bones_mesh,
        &over_bones_normals,
        None,
    );
    assert_eq!(
        diag_bones.sections[0].fallback_reason,
        Some(StoryActorSm3SectionFallbackReason::InvalidMeshOrBoneLimit)
    );

    // 4. Status visual sanitizer guard.
    let slag = StatusEffectVisual::slag(f32::NAN).sanitized();
    assert!(slag.is_neutral());
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_four_map_story_cast_sm3_audit_and_wgpu_validation() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cooked_dir_opt = find_bl2_cooked_dir();
    assert!(
        cooked_dir_opt.is_some(),
        "locate local BL2 CookedPCConsole via OPENWILLOW_BL2"
    );
    let Some(cooked_dir) = cooked_dir_opt else {
        return;
    };
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let mut total_requested = 0usize;
    let mut total_loaded = 0usize;
    let mut total_sm3_archetypes = 0usize;
    let mut total_bound_sections = 0usize;
    let mut total_all_sections = 0usize;
    let mut total_gpu_skin_vf = 0usize;
    let mut total_fallback_sections = 0usize;
    let mut big_bertha_verified = false;

    for &map_name in FIRST_HOUR_MAPS {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let archetypes = story_archetypes_for_map(map_name);
        let cast = load_story_cast_for_map(&cooked_dir, map_name, archetypes);
        let sm3_bundles = load_story_actor_sm3_materials_for_map(&cooked_dir, map_name, archetypes);

        let empty_scene = Scene::empty(map_name, SceneAssets::new(&cooked_dir));
        let plan = DrawPlan::build(&empty_scene);
        let mut no_tex = |_: &str| Err("unused".to_string());
        let renderer_res = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Bgra8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut no_tex,
        );
        assert!(
            renderer_res.is_ok(),
            "SceneRenderer::new failed on {map_name}: {:?}",
            renderer_res.err()
        );
        let Ok(renderer) = renderer_res else {
            return;
        };
        assert!(
            renderer.sm3_shader_library().is_some(),
            "RefShaderCache-PC-D3D-SM3.upk must load on {map_name}"
        );

        let mut layer = StoryActorLayer::new();
        layer.ingest_loaded_cast(cast);
        layer.ingest_sm3_materials(sm3_bundles);

        let eye = [-240.0f32, 0.0, 60.0];
        let view_opt = view_matrix(eye, Rotator::default());
        assert!(view_opt.is_some(), "view_matrix failed");
        let Some(view) = view_opt else {
            return;
        };
        let proj_opt = perspective_reverse_z(60.0, 1280.0 / 720.0, 10.0, 10_000.0);
        assert!(proj_opt.is_some(), "perspective_reverse_z failed");
        let Some(proj) = proj_opt else {
            return;
        };
        let vp = proj.mul(&view);
        let lighting = Lighting::viewer();

        let instances: Vec<StoryActorDrawInstance> = archetypes
            .iter()
            .enumerate()
            .map(|(i, &arch)| {
                StoryActorDrawInstance::new(
                    format!("{map_name}_story_{i}"),
                    arch,
                    [0.0, (i as f32 - 2.0) * 110.0, 0.0],
                    0.0,
                )
            })
            .collect();

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wave38 real hdr color"),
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
            label: Some("wave38 real depth"),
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
            label: Some("wave38 real shadow"),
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
            label: Some("wave38 real 4map story sm3"),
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
                label: Some("wave38 real 4map story sm3 pass"),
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
        let diags = layer.sm3_archetype_diagnostics();
        total_requested += archetypes.len();
        total_loaded += layer.loaded_archetype_count();
        total_sm3_archetypes += stats.sm3_archetypes;
        total_bound_sections += stats.bound_sections;
        total_all_sections += stats.total_sections;
        total_gpu_skin_vf += stats.gpu_skin_vf_sections;
        total_fallback_sections += stats.fallback_sections;
        eprintln!(
            "[WAVE38 AUDIT {map_name}] requested={} loaded={} prepared={} sm3_archetypes={} bound_sections={}/{} gpu_skin_vf={} fallback_sections={} active_sm3={} active_fallback={}",
            archetypes.len(),
            layer.loaded_archetype_count(),
            prepared,
            stats.sm3_archetypes,
            stats.bound_sections,
            stats.total_sections,
            stats.gpu_skin_vf_sections,
            stats.fallback_sections,
            stats.active_sm3_instances,
            stats.active_fallback_instances,
        );
        assert_eq!(
            layer.loaded_archetype_count(),
            archetypes.len(),
            "{map_name} must load all {}/{} story cast archetypes",
            archetypes.len(),
            archetypes.len()
        );
        for d in &diags {
            eprintln!(
                "  [{map_name}] {:?}: bound={}/{} gpu_skin_vf={} decoded_tex={}",
                d.archetype,
                d.bound_sections,
                d.total_sections,
                d.gpu_skin_vf_sections,
                d.decoded_texture_count,
            );
            if map_name == "SouthernShelf_P" && d.archetype == StoryActorArchetype::BigBertha {
                big_bertha_verified = true;
                assert!(
                    d.has_material_bundle,
                    "BigBertha must have a cooked SM3 material bundle"
                );
                assert!(
                    d.total_sections > 0,
                    "BigBertha must expose at least one cooked skeletal section"
                );
                assert_eq!(
                    d.bound_sections, d.total_sections,
                    "BigBertha cooked skeletal mesh must bind 100% of sections to SM3"
                );
                assert_eq!(
                    d.gpu_skin_vf_sections, d.total_sections,
                    "BigBertha sections must bind compiled BL2 FGPUSkinVertexFactory SM3"
                );
                assert!(
                    d.decoded_texture_count > 0,
                    "BigBertha must decode real cooked textures"
                );
            }
            for sec in &d.sections {
                if !sec.is_sm3_bound {
                    eprintln!(
                        "    fallback sec={} slot={} mat='{}' reason={:?}",
                        sec.section_index,
                        sec.material_slot,
                        sec.material_name,
                        sec.fallback_reason,
                    );
                    assert_eq!(
                        sec.fallback_reason,
                        Some(StoryActorSm3SectionFallbackReason::SyntheticAntennaBeacon),
                        "{map_name} {:?} cooked section {} ('{}') unexpectedly fell back",
                        d.archetype,
                        sec.section_index,
                        sec.material_name,
                    );
                }
            }
        }

        // Verify live bHidden override hides an active SM3 actor cleanly with zero wgpu errors.
        if let Some(first_inst) = instances.first() {
            layer.set_actor_visibility_override(&first_inst.id, false);
            let mut hide_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wave38 real bHidden hide"),
            });
            let hidden_prepared = layer.prepare_with_renderer(
                &device,
                &queue,
                &mut hide_enc,
                &renderer,
                (128, 72),
                &vp,
                eye,
                &lighting,
                0.6,
                None,
                &instances,
            );
            queue.submit([hide_enc.finish()]);
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            assert_eq!(
                hidden_prepared + 1,
                prepared,
                "{map_name} bHidden override must hide exactly 1 SM3 actor"
            );
            assert_eq!(
                layer.active_sm3_draw_count() + 1,
                stats.active_sm3_instances,
                "{map_name} active_sm3 count must decrement by 1 while hidden"
            );

            layer.clear_actor_visibility_override(&first_inst.id);
            let mut show_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wave38 real bHidden show"),
            });
            let restored_prepared = layer.prepare_with_renderer(
                &device,
                &queue,
                &mut show_enc,
                &renderer,
                (128, 72),
                &vp,
                eye,
                &lighting,
                0.7,
                None,
                &instances,
            );
            queue.submit([show_enc.finish()]);
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            assert_eq!(
                restored_prepared, prepared,
                "{map_name} clearing bHidden override must restore full SM3 actor count"
            );
        }

        assert!(
            ow_host::executor::block_on(scope.pop()).is_none(),
            "{map_name} StoryActorLayer Sm3SkinnedRuntime must have ZERO wgpu validation errors"
        );
        assert!(errors.lock().map(|e| e.is_empty()).unwrap_or(false));
        assert!(prepared > 0, "{map_name} must prepare at least one story actor");
        assert_eq!(
            stats.sm3_archetypes,
            layer.loaded_archetype_count(),
            "{map_name} every loaded story archetype must bind compiled BL2 SM3 shaders"
        );
        assert_eq!(
            stats.active_fallback_instances, 0,
            "{map_name} must have 0 full-fallback instances"
        );
    }

    assert!(
        big_bertha_verified,
        "SouthernShelf_P audit must verify BigBertha cooked SM3 binding"
    );
    assert_eq!(total_requested, 38, "4-map story cast total requested");
    assert_eq!(total_loaded, 38, "4-map story cast total loaded");
    assert_eq!(total_sm3_archetypes, 38, "4-map story cast total SM3 archetypes");
    eprintln!(
        "[WAVE42 4-MAP TOTAL] requested={total_requested} loaded={total_loaded} sm3_archetypes={total_sm3_archetypes} bound_sections={total_bound_sections}/{total_all_sections} gpu_skin_vf={total_gpu_skin_vf} fallback_sections={total_fallback_sections}"
    );
}
