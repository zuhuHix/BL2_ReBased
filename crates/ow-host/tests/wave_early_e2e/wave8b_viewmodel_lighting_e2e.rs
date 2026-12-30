//! Wave 8B #4 E2E tests: first-person viewmodel (`ArmsLayer` & `LoadoutVisuals`) dynamic world
//! point/spot lighting and eye-anchored directional sun shadow occlusion.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic meshes and lighting fixtures only
//! (`AGENTS.md` rule 9).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::skeletal_lods::NativeSkeletalMesh;
use ow_core::OrderedMap;
use ow_core::units::Rotator;
use ow_host::anim::arms::{
    Arms, ArmsLayer, VIEWMODEL_EYE_SHADOW_BIAS_MIN, capture_with, eye_anchored_viewmodel_shadow,
};
use ow_host::anim::gpu::SkinnedMaterialSpec;
use ow_host::anim::pose::Skeleton;
use ow_host::anim::tree::{ClipLibrary, TreeDef};
use ow_host::frame::{Affine, Mat4};
use ow_host::lighting::{DynamicLight, MAX_DYNAMIC_LIGHTS, merge_frame_dynamic_lights};
use ow_host::loadout::WeaponFamily;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::render::Lighting;
use ow_host::sim::{Simulation, ViewPose};
use ow_host::viewmodel::{
    LoadoutVisuals, WeaponVisualSlot, native_skeletal_weapon_to_assembled,
};

fn create_headless_device_and_queue() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let adapter = ow_host::executor::block_on(instance.request_adapter(
        &wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        },
    ))
    .ok()
    .or_else(|| {
        ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })?;
    ow_host::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

fn synthetic_view_pose(eye: [f32; 3], rotation: Rotator) -> ViewPose {
    let mover = Mover::spawn(MovementParams::maya(), eye.map(f64::from), rotation);
    let mut sim = PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    );
    let snap = sim.step(&[], Duration::ZERO).expect("initial playworld step");
    let mut view = snap.view.expect("playworld view pose");
    view.eye = eye;
    view.rotation = rotation;
    view
}

/// Synthetic flat quad at `x = 30.0`, `y in [-25, 25]`, `z in [-25, 25]` bound to a single bone
/// (`Camera`) at the origin so it fills the center of the viewmodel viewport.
fn synthetic_viewmodel_quad_mesh(bone_name: &str) -> SkeletalMesh {
    let id_q = [0.0, 0.0, 0.0, 1.0];
    let bone = Bone::new(bone_name, None, BoneTransform::new(id_q, [0.0, 0.0, 0.0]));
    let verts = vec![
        SkinVertex::new([30.0, -25.0, -25.0], [0.0, 1.0], 0, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([30.0, 25.0, -25.0], [1.0, 1.0], 1, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([30.0, 25.0, 25.0], [1.0, 0.0], 2, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([30.0, -25.0, 25.0], [0.0, 0.0], 3, vec![Influence::new(0, 1.0)]),
    ];
    let indices = vec![0, 1, 2, 0, 2, 3];
    let sections = vec![SkinSection::new(0, 0, 2)];
    SkeletalMesh::new(
        vec![bone],
        verts,
        indices,
        sections,
        vec!["Mat_Test".to_string()],
    )
}

fn synthetic_arms_layer() -> ArmsLayer {
    let mesh = synthetic_viewmodel_quad_mesh("Camera");
    let skeleton = Skeleton::new(&mesh).expect("synthetic skeleton");
    let normals = vec![[-1.0, 0.0, 0.0]; mesh.vertices.len()];
    let tree = TreeDef::new("Syn.Tree", 0, OrderedMap::new());
    let clips = ClipLibrary::default();
    let arms = Arms::from_native_procedural(mesh, skeleton, tree, clips, normals, 0)
        .expect("synthetic procedural arms");
    ArmsLayer::new(arms).with_material_specs(vec![
        SkinnedMaterialSpec::flat([0.65, 0.65, 0.65]).with_ink_strength(0.0),
    ])
}

fn synthetic_weapon_loadout() -> LoadoutVisuals {
    let mesh = synthetic_viewmodel_quad_mesh("Root");
    let normals = vec![[-1.0, 0.0, 0.0]; mesh.vertices.len()];
    let native = NativeSkeletalMesh::new(
        mesh,
        normals,
        vec!["Mat_Test".to_string()],
        Vec::new(),
        [0.0; 3],
        [50.0; 3],
    );
    let assembled =
        native_skeletal_weapon_to_assembled(&native).expect("synthetic assembled weapon");
    let slot = WeaponVisualSlot::from_assembled(
        "Synthetic Test Pistol",
        WeaponFamily::Pistol,
        assembled,
        vec![SkinnedMaterialSpec::flat([0.65, 0.65, 0.65]).with_ink_strength(0.0)],
    )
    .expect("synthetic weapon slot");
    LoadoutVisuals::new(vec![Some(slot)])
}

/// Creates a 16x16 `Depth32Float` directional shadow map cleared to `clear_depth` (`1.0` = sunlit,
/// `0.1` = occluded by an indoor roof/wall) and a `LessEqual` comparison sampler.
fn create_synthetic_shadow_map(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    clear_depth: f32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("synthetic dir shadow map"),
        size: wgpu::Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("clear synthetic shadow map"),
    });
    {
        let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear shadow depth"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_depth),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }
    queue.submit([enc.finish()]);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("synthetic shadow cmp sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });
    (tex, view, sampler)
}

/// Synthetic orthographic shadow matrix mapping `eye = [0, 0, 0]` to clip `(0.0, 0.0, 0.5, 1.0)`.
fn synthetic_shadow_vp() -> Mat4 {
    Mat4 {
        cols: [
            [0.001, 0.0, 0.0, 0.0],
            [0.0, 0.001, 0.0, 0.0],
            [0.0, 0.0, 0.001, 0.0],
            [0.0, 0.0, 0.5, 1.0],
        ],
    }
}

fn dark_ambient_lighting() -> Lighting {
    let mut lit = Lighting::viewer();
    lit.sun_direction = [-1.0, 0.0, 0.0];
    lit.sun = [0.0, 0.0, 0.0];
    lit.sky_upper = [0.04, 0.04, 0.04];
    lit.sky_lower = [0.04, 0.04, 0.04];
    lit.exposure = 1.0;
    lit
}

fn direct_sun_lighting() -> Lighting {
    let mut lit = Lighting::viewer();
    lit.sun_direction = [-1.0, 0.0, 0.0];
    lit.sun = [1.2, 1.15, 1.05];
    lit.sky_upper = [0.08, 0.08, 0.10];
    lit.sky_lower = [0.06, 0.06, 0.08];
    lit.exposure = 1.0;
    lit
}

/// Mean RGB brightness (`0..=255`) over the central 32x32 crop of a 64x64 RGBA8 capture.
fn center_mean_luma(rgba: &[u8], width: u32, height: u32) -> f64 {
    let mut sum = 0.0f64;
    let mut count = 0u64;
    let x0 = width / 4;
    let x1 = (width * 3) / 4;
    let y0 = height / 4;
    let y1 = (height * 3) / 4;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * width + x) * 4) as usize;
            let r = f64::from(rgba[idx]);
            let g = f64::from(rgba[idx + 1]);
            let b = f64::from(rgba[idx + 2]);
            sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            count += 1;
        }
    }
    sum / (count.max(1) as f64)
}

#[test]
fn eye_anchored_viewmodel_shadow_anchors_eye_and_guards_non_finite_inputs() {
    let vp = synthetic_shadow_vp();
    let params = [0.85, 0.0005, 1.0 / 2048.0, 1.0];
    let eye = [100.0, -50.0, 20.0];
    let (anchored_vp, anchored_params) = eye_anchored_viewmodel_shadow(vp, params, eye);

    // Columns 0..3 must be zeroed so viewmodel world_pos + normal_offset never shifts lookup.
    assert_eq!(anchored_vp.cols[0], [0.0; 4]);
    assert_eq!(anchored_vp.cols[1], [0.0; 4]);
    assert_eq!(anchored_vp.cols[2], [0.0; 4]);
    assert!((anchored_vp.cols[3][0] - 0.1).abs() < 1e-5);
    assert!((anchored_vp.cols[3][1] - (-0.05)).abs() < 1e-5);
    assert!((anchored_vp.cols[3][2] - 0.52).abs() < 1e-5);
    assert!((anchored_vp.cols[3][3] - 1.0).abs() < 1e-5);
    // Minimum bias floor applied cleanly.
    assert!((anchored_params[0] - 0.85).abs() < 1e-6);
    assert!(anchored_params[1] >= VIEWMODEL_EYE_SHADOW_BIAS_MIN);
    assert!((anchored_params[3] - 1.0).abs() < 1e-6);

    // NaN / Inf eye, non-finite matrix, inactive flag, or zero strength degrade to sunlit fallback.
    for bad_eye in [
        [f32::NAN, 0.0, 0.0],
        [0.0, f32::INFINITY, 0.0],
        [0.0, 0.0, f32::NEG_INFINITY],
    ] {
        let (m, p) = eye_anchored_viewmodel_shadow(vp, params, bad_eye);
        assert_eq!(m, Mat4::IDENTITY);
        assert_eq!(p, [0.0; 4]);
    }
    let (m_inactive, p_inactive) =
        eye_anchored_viewmodel_shadow(vp, [0.85, 0.002, 1.0 / 2048.0, 0.0], eye);
    assert_eq!(m_inactive, Mat4::IDENTITY);
    assert_eq!(p_inactive, [0.0; 4]);

    let (m_zero, p_zero) =
        eye_anchored_viewmodel_shadow(vp, [0.0, 0.002, 1.0 / 2048.0, 1.0], eye);
    assert_eq!(m_zero, Mat4::IDENTITY);
    assert_eq!(p_zero, [0.0; 4]);

    let mut bad_vp = vp;
    bad_vp.cols[3][2] = f32::NAN;
    let (m_bad_vp, p_bad_vp) = eye_anchored_viewmodel_shadow(bad_vp, params, eye);
    assert_eq!(m_bad_vp, Mat4::IDENTITY);
    assert_eq!(p_bad_vp, [0.0; 4]);
}

#[test]
fn arms_and_weapons_upload_merged_dynamic_lights_and_sanitize_non_finite() {
    let Some((device, queue)) = create_headless_device_and_queue() else {
        return;
    };
    let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;

    let mut arms = synthetic_arms_layer();
    arms.attach_with_queue(&device, &queue, fmt)
        .expect("arms attach");
    let mut weapons = synthetic_weapon_loadout();
    weapons
        .attach(&device, &queue, fmt)
        .expect("weapons attach");

    let eye = [0.0, 0.0, 0.0];
    let static_lights = vec![DynamicLight::point(
        "Map.FireBarrel_0",
        [18.0, 6.0, 0.0],
        [1.0, 0.45, 0.12],
        4.0,
        500.0,
    )];
    let transient_lights = vec![
        DynamicLight::point(
            "Transient.MuzzleFlash",
            [12.0, 0.0, 0.0],
            [1.0, 0.85, 0.45],
            6.0,
            320.0,
        ),
        DynamicLight::point(
            "Transient.PhaselockOrb",
            [20.0, -8.0, 4.0],
            [0.35, 0.55, 1.0],
            5.0,
            420.0,
        ),
    ];
    let merged = merge_frame_dynamic_lights(
        &static_lights,
        &transient_lights,
        eye,
        MAX_DYNAMIC_LIGHTS,
    );
    assert_eq!(merged.len(), 3);

    let arms_count = arms.set_dynamic_lights(&queue, &merged, MAX_DYNAMIC_LIGHTS);
    let weapons_count = weapons.set_dynamic_lights(&queue, &merged, MAX_DYNAMIC_LIGHTS);
    assert_eq!(arms_count, 3);
    assert_eq!(weapons_count, 3);
    assert_eq!(arms.dynamic_light_count(), 3);
    assert_eq!(weapons.dynamic_light_count(), 3);
    assert!(!weapons.needs_dynamic_light_seed());

    // Non-finite / invalid lights must be sanitized away cleanly with zero panics.
    let bad_lights = vec![
        DynamicLight::point("Bad.NaNPos", [f32::NAN, 0.0, 0.0], [1.0; 3], 3.0, 200.0),
        DynamicLight::point("Bad.InfBright", [10.0, 0.0, 0.0], [1.0; 3], f32::INFINITY, 200.0),
        DynamicLight::point("Bad.ZeroRadius", [10.0, 0.0, 0.0], [1.0; 3], 3.0, 0.0),
        DynamicLight::point("Good.Lamp", [10.0, 0.0, 0.0], [1.0, 0.9, 0.7], 2.5, 250.0),
    ];
    assert_eq!(arms.set_dynamic_lights(&queue, &bad_lights, MAX_DYNAMIC_LIGHTS), 1);
    assert_eq!(weapons.set_dynamic_lights(&queue, &bad_lights, MAX_DYNAMIC_LIGHTS), 1);
}

#[test]
fn arms_gpu_render_responds_to_dynamic_point_light_and_eye_shadow_occlusion() {
    let Some((device, queue)) = create_headless_device_and_queue() else {
        return;
    };
    let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
    let size = (64, 64);
    let view = synthetic_view_pose([0.0, 0.0, 0.0], Rotator::default());

    let mut arms = synthetic_arms_layer();
    arms.attach_with_queue(&device, &queue, fmt)
        .expect("arms attach");
    arms.snapshot(Some(view), Duration::ZERO);

    // 1. Dynamic point light test: dark ambient + zero sun vs bright nearby point light.
    let dark_lighting = dark_ambient_lighting();
    arms.set_dynamic_lights(&queue, &[], MAX_DYNAMIC_LIGHTS);
    let dark_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        arms.encode(&device, &queue, enc, target, size, &dark_lighting)
    })
    .expect("capture dark arms");

    let fire_light = [DynamicLight::point(
        "Test.MuzzleFlash",
        [10.0, 0.0, 0.0],
        [1.0, 0.75, 0.35],
        5.0,
        400.0,
    )];
    arms.set_dynamic_lights(&queue, &fire_light, MAX_DYNAMIC_LIGHTS);
    let lit_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        arms.encode(&device, &queue, enc, target, size, &dark_lighting)
    })
    .expect("capture point-lit arms");

    let dark_luma = center_mean_luma(&dark_rgba, size.0, size.1);
    let lit_luma = center_mean_luma(&lit_rgba, size.0, size.1);
    assert!(
        lit_luma > dark_luma + 40.0,
        "nearby dynamic point light must visibly brighten arms (dark={dark_luma}, lit={lit_luma})"
    );

    // 2. Eye-anchored directional shadow test: sunlit vs shadowed dir_shadow_map.
    arms.set_dynamic_lights(&queue, &[], MAX_DYNAMIC_LIGHTS);
    let sunny_lighting = direct_sun_lighting();
    let shadow_vp = synthetic_shadow_vp();
    let shadow_params = [1.0, 0.002, 1.0 / 16.0, 1.0];

    // Unbound shadow map must stay gracefully sunlit (1.0 fallback) even after set_directional_shadow.
    arms.set_directional_shadow(shadow_vp, shadow_params, view.eye);
    assert_eq!(arms.directional_shadow_params(), [0.0; 4]);
    let unbound_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        arms.encode(&device, &queue, enc, target, size, &sunny_lighting)
    })
    .expect("capture unbound shadow arms");

    let (_sun_tex, sun_view, sun_sampler) = create_synthetic_shadow_map(&device, &queue, 1.0);
    arms.set_directional_shadow_map(&device, &sun_view, &sun_sampler);
    arms.set_directional_shadow(shadow_vp, shadow_params, view.eye);
    let sunlit_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        arms.encode(&device, &queue, enc, target, size, &sunny_lighting)
    })
    .expect("capture sunlit arms");

    let (_sh_tex, sh_view, sh_sampler) = create_synthetic_shadow_map(&device, &queue, 0.1);
    arms.set_directional_shadow_map(&device, &sh_view, &sh_sampler);
    arms.set_directional_shadow(shadow_vp, shadow_params, view.eye);
    let shadowed_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        arms.encode(&device, &queue, enc, target, size, &sunny_lighting)
    })
    .expect("capture shadowed arms");

    let unbound_luma = center_mean_luma(&unbound_rgba, size.0, size.1);
    let sunlit_luma = center_mean_luma(&sunlit_rgba, size.0, size.1);
    let shadowed_luma = center_mean_luma(&shadowed_rgba, size.0, size.1);
    assert!(
        (unbound_luma - sunlit_luma).abs() < 2.0,
        "unbound shadow map must match sunlit fallback (unbound={unbound_luma}, sunlit={sunlit_luma})"
    );
    assert!(
        shadowed_luma + 35.0 < sunlit_luma,
        "shadowed eye in dir_shadow_map must visibly dim arms sun contribution (sunlit={sunlit_luma}, shadowed={shadowed_luma})"
    );

    // 3. NaN eye degrades safely back to sunlit without panicking.
    arms.set_directional_shadow(shadow_vp, shadow_params, [f32::NAN, 0.0, 0.0]);
    assert_eq!(arms.directional_shadow_params(), [0.0; 4]);
    let nan_eye_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        arms.encode(&device, &queue, enc, target, size, &sunny_lighting)
    })
    .expect("capture arms after NaN eye");
    let nan_luma = center_mean_luma(&nan_eye_rgba, size.0, size.1);
    assert!(
        (nan_luma - sunlit_luma).abs() < 2.0,
        "NaN eye must degrade to sunlit fallback (nan={nan_luma}, sunlit={sunlit_luma})"
    );
}

#[test]
fn weapon_gpu_render_responds_to_dynamic_point_light_and_eye_shadow_occlusion() {
    let Some((device, queue)) = create_headless_device_and_queue() else {
        return;
    };
    let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
    let size = (64, 64);
    let view = synthetic_view_pose([0.0, 0.0, 0.0], Rotator::default());
    let bone_world = Affine::IDENTITY;

    let mut weapons = synthetic_weapon_loadout();
    weapons
        .attach(&device, &queue, fmt)
        .expect("weapons attach");

    // 1. Dynamic point light test on weapon receiver.
    let dark_lighting = dark_ambient_lighting();
    weapons.set_dynamic_lights(&queue, &[], MAX_DYNAMIC_LIGHTS);
    let dark_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        weapons.encode_with_arms_mode(
            &device,
            &queue,
            enc,
            target,
            size,
            &view,
            &dark_lighting,
            Some(&bone_world),
            true,
            None,
            ([0.0; 3], [0.0; 3]),
        )
    })
    .expect("capture dark weapon");

    let phaselock_light = [DynamicLight::point(
        "Test.PhaselockOrb",
        [10.0, 0.0, 0.0],
        [0.45, 0.65, 1.0],
        5.5,
        400.0,
    )];
    weapons.set_dynamic_lights(&queue, &phaselock_light, MAX_DYNAMIC_LIGHTS);
    let lit_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        weapons.encode_with_arms_mode(
            &device,
            &queue,
            enc,
            target,
            size,
            &view,
            &dark_lighting,
            Some(&bone_world),
            true,
            None,
            ([0.0; 3], [0.0; 3]),
        )
    })
    .expect("capture point-lit weapon");

    let dark_luma = center_mean_luma(&dark_rgba, size.0, size.1);
    let lit_luma = center_mean_luma(&lit_rgba, size.0, size.1);
    assert!(
        lit_luma > dark_luma + 40.0,
        "nearby Phaselock/muzzle dynamic light must visibly brighten weapon (dark={dark_luma}, lit={lit_luma})"
    );

    // 2. Eye-anchored directional sun shadow occlusion on weapon.
    weapons.set_dynamic_lights(&queue, &[], MAX_DYNAMIC_LIGHTS);
    let sunny_lighting = direct_sun_lighting();
    let shadow_vp = synthetic_shadow_vp();
    let shadow_params = [1.0, 0.002, 1.0 / 16.0, 1.0];

    let (_sun_tex, sun_view, sun_sampler) = create_synthetic_shadow_map(&device, &queue, 1.0);
    weapons.set_directional_shadow_map(&device, &sun_view, &sun_sampler);
    weapons.set_directional_shadow(shadow_vp, shadow_params, view.eye);
    let sunlit_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        weapons.encode_with_arms_mode(
            &device,
            &queue,
            enc,
            target,
            size,
            &view,
            &sunny_lighting,
            Some(&bone_world),
            true,
            None,
            ([0.0; 3], [0.0; 3]),
        )
    })
    .expect("capture sunlit weapon");

    let (_sh_tex, sh_view, sh_sampler) = create_synthetic_shadow_map(&device, &queue, 0.1);
    weapons.set_directional_shadow_map(&device, &sh_view, &sh_sampler);
    weapons.set_directional_shadow(shadow_vp, shadow_params, view.eye);
    let shadowed_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        weapons.encode_with_arms_mode(
            &device,
            &queue,
            enc,
            target,
            size,
            &view,
            &sunny_lighting,
            Some(&bone_world),
            true,
            None,
            ([0.0; 3], [0.0; 3]),
        )
    })
    .expect("capture shadowed weapon");

    let sunlit_luma = center_mean_luma(&sunlit_rgba, size.0, size.1);
    let shadowed_luma = center_mean_luma(&shadowed_rgba, size.0, size.1);
    assert!(
        shadowed_luma + 35.0 < sunlit_luma,
        "shadowed eye in dir_shadow_map must visibly dim weapon sun contribution (sunlit={sunlit_luma}, shadowed={shadowed_luma})"
    );

    // 3. Inf eye degrades safely back to sunlit without panicking.
    weapons.set_directional_shadow(shadow_vp, shadow_params, [0.0, f32::INFINITY, 0.0]);
    assert_eq!(weapons.directional_shadow_params(), [0.0; 4]);
    let inf_eye_rgba = capture_with(&device, &queue, fmt, size, &mut |enc, target| {
        weapons.encode_with_arms_mode(
            &device,
            &queue,
            enc,
            target,
            size,
            &view,
            &sunny_lighting,
            Some(&bone_world),
            true,
            None,
            ([0.0; 3], [0.0; 3]),
        )
    })
    .expect("capture weapon after Inf eye");
    let inf_luma = center_mean_luma(&inf_eye_rgba, size.0, size.1);
    assert!(
        (inf_luma - sunlit_luma).abs() < 2.0,
        "Inf eye must degrade to sunlit fallback (inf={inf_luma}, sunlit={sunlit_luma})"
    );
}
