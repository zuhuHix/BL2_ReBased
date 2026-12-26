//! Wave 11 #3 unit + headless GPU E2E verification suite:
//! 1. Maya's live `Phaselock_TatooGlow` (`0.0 -> 0.8 -> 0.0` bell curve) wired directly from
//!    `ArmsLayer::encode` onto `SkinnedMesh::set_emissive_scale` (`1.0` idle/miss -> ~`3.8` peak ->
//!    `1.0` after cast completes);
//! 2. First-person weapon `FiringGlowImpulse` wired directly from `LoadoutVisuals::encode_with_arms_mode`
//!    onto the active weapon's `SkinnedMesh::set_emissive_scale` (`1.0` idle -> elevated on fire ->
//!    decays cleanly back to `1.0`, and resets cleanly on `set_active` swap);
//! 3. NaN/Inf/negative input & `dt` guards never produce non-finite GPU emissive scales.
//!
//! AI-assisted (Antigravity / Gemini Helium). All fixtures are 100% synthetic (`AGENTS.md` rule 9).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::skeletal_lods::NativeSkeletalMesh;
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::anim::Skeleton;
use ow_host::anim::arms::{
    Arms, ArmsAction, ArmsLayer, NativeHandsClips, NativeWeaponClips,
    PHASELOCK_TATTOO_EMISSIVE_GAIN, PHASELOCK_TATTOO_EMISSIVE_MAX, phaselock_arms_emissive_scale,
};
use ow_host::anim::gpu::SkinnedMaterialInput;
use ow_host::anim::tree::{ClipLibrary, TreeDef};
use ow_host::executor::block_on;
use ow_host::frame::Affine;
use ow_host::loadout::WeaponFamily;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::render::Lighting;
use ow_host::sim::{Simulation, ViewPose};
use ow_host::viewmodel::{
    LoadoutVisuals, WEAPON_EMISSIVE_SCALE_MAX, WeaponVisualSlot,
    native_skeletal_weapon_to_assembled, sanitize_weapon_emissive_scale,
};

type ValidationErrors = Arc<Mutex<Vec<String>>>;

const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const TARGET_SIZE: (u32, u32) = (64, 64);

fn make_origin_view_pose() -> ViewPose {
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 0.0], Rotator::default());
    let mut sim = PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    );
    let snap = sim.step(&[], Duration::ZERO).expect("initial playworld step");
    let mut view = snap.view.expect("view pose");
    view.eye = [0.0; 3];
    view.rotation = Rotator::default();
    view
}

fn request_test_gpu() -> (wgpu::Device, wgpu::Queue, ValidationErrors) {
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
    })
    .expect("headless GPU or software fallback adapter must be available");
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wave11_viewmodel_siren_glow_e2e"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .expect("request_device must succeed");
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    (device, queue, errors)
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

fn create_color_target(device: &wgpu::Device, label: &str) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: TARGET_SIZE.0,
            height: TARGET_SIZE.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TARGET_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn readback_rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
) -> Vec<u8> {
    let (w, h) = TARGET_SIZE;
    let unpadded = w * 4;
    let padded = unpadded.div_ceil(256) * 256;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave11 rgba readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave11 readback encoder"),
    });
    encoder.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("map_async callback must arrive")
        .expect("readback map must succeed");
    let mapped = slice.get_mapped_range().expect("get_mapped_range must succeed");
    let mut out = Vec::with_capacity((unpadded * h) as usize);
    for row in 0..h {
        let start = (row * padded) as usize;
        out.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    staging.unmap();
    out
}

fn mean_rgb_sum(rgba: &[u8]) -> f64 {
    let px_count = (rgba.len() / 4).max(1) as f64;
    let sum: f64 = rgba
        .chunks_exact(4)
        .map(|p| f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2]))
        .sum();
    sum / px_count
}

fn clear_target(encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
    let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("wave11 clear"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        ..Default::default()
    });
}

fn synthetic_emissive_quad_mesh(center_x: f32, half_extent: f32) -> SkeletalMesh {
    let id = [0.0f32, 0.0, 0.0, 1.0];
    let bones = vec![
        Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
        Bone::new(
            "R_Weapon_Bone",
            Some(0),
            BoneTransform::new(id, [center_x, 0.0, 0.0]),
        ),
        Bone::new(
            "L_Weapon_Bone",
            Some(0),
            BoneTransform::new(id, [center_x, 0.0, 0.0]),
        ),
    ];
    let mk_vert = |y: f32, z: f32, u: f32, v: f32, idx: usize| {
        SkinVertex::new([center_x, y, z], [u, v], idx, vec![Influence::new(0, 1.0)])
    };
    let vertices = vec![
        mk_vert(-half_extent, -half_extent, 0.0, 1.0, 0),
        mk_vert(half_extent, -half_extent, 1.0, 1.0, 1),
        mk_vert(half_extent, half_extent, 1.0, 0.0, 2),
        mk_vert(-half_extent, half_extent, 0.0, 0.0, 3),
    ];
    let indices = vec![0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2];
    let sections = vec![SkinSection::new(0, 0, 4)];
    SkeletalMesh::new(bones, vertices, indices, sections, vec!["Mat_Emissive".into()])
}

fn synthetic_siren_arms_layer_with_quad() -> ArmsLayer {
    let id = [0.0f32, 0.0, 0.0, 1.0];
    let mesh = synthetic_emissive_quad_mesh(40.0, 20.0);
    let skeleton = Skeleton::new(&mesh).expect("skeleton");
    let make_clip = |name: &str, fps: f32, frames: usize| -> BoundClip {
        let cam = vec![BoneTransform::new(id, [0.0; 3]); frames];
        let rh = vec![BoneTransform::new(id, [40.0, 0.0, 0.0]); frames];
        let lh = vec![BoneTransform::new(id, [40.0, 0.0, 0.0]); frames];
        BoundClip::new(name, fps, frames, vec![Some(cam), Some(rh), Some(lh)])
    };
    let mut by_family = DetMap::new();
    by_family.insert(
        WeaponFamily::Pistol,
        NativeWeaponClips {
            idle: Some(make_clip("Pistol_Idle", 30.0, 6)),
            ..NativeWeaponClips::default()
        },
    );
    let native_clips = NativeHandsClips {
        by_family,
        unarmed_idle: Some(make_clip("1st_Person_Unarmed_Idle", 30.0, 6)),
        phaselock_cast: Some(make_clip("Phase_Lock_Lift", 30.0, 36)),
        phaselock_miss: Some(make_clip("Phase_Lock_Fail", 30.0, 18)),
        anim_set_count: 2,
        sequence_count: 4,
        ..NativeHandsClips::default()
    };
    let arms = Arms::from_native_clips(
        mesh,
        skeleton,
        TreeDef::empty("Syn.W11Siren"),
        ClipLibrary::new(),
        vec![[-1.0, 0.0, 0.0]; 4],
        0,
        native_clips,
    )
    .expect("native siren arms");
    let emissive_mat =
        SkinnedMaterialInput::flat([0.0, 0.0, 0.0]).with_emissive_color([0.02, 0.14, 0.22]);
    ArmsLayer::new(arms)
        .with_materials(vec![emissive_mat])
        .with_target_format(TARGET_FORMAT)
}

fn synthetic_weapon_slot(title: &str, family: WeaponFamily) -> WeaponVisualSlot {
    let mesh = synthetic_emissive_quad_mesh(40.0, 20.0);
    let native = NativeSkeletalMesh::new(
        mesh,
        vec![[-1.0, 0.0, 0.0]; 4],
        vec!["Mat_Emissive".into()],
        Vec::new(),
        [40.0, 0.0, 0.0],
        [1.0, 20.0, 20.0],
    );
    let assembled = native_skeletal_weapon_to_assembled(&native).expect("assembled weapon");
    let emissive_mat =
        SkinnedMaterialInput::flat([0.0, 0.0, 0.0]).with_emissive_color([0.20, 0.10, 0.02]);
    WeaponVisualSlot::from_assembled(title, family, assembled, vec![emissive_mat.into()])
        .expect("synthetic weapon slot")
}

fn render_arms_frame(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    target: &wgpu::TextureView,
    layer: &mut ArmsLayer,
    lighting: &Lighting,
) -> f64 {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave11 arms frame"),
    });
    clear_target(&mut encoder, target);
    layer
        .encode(device, queue, &mut encoder, target, TARGET_SIZE, lighting)
        .expect("arms encode must succeed");
    queue.submit([encoder.finish()]);
    mean_rgb_sum(&readback_rgba8(device, queue, tex))
}

fn render_weapon_frame(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    target: &wgpu::TextureView,
    visuals: &mut LoadoutVisuals,
    view: &ViewPose,
    lighting: &Lighting,
) -> f64 {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave11 weapon frame"),
    });
    clear_target(&mut encoder, target);
    visuals
        .encode_with_arms_mode(
            device,
            queue,
            &mut encoder,
            target,
            TARGET_SIZE,
            view,
            lighting,
            Some(&Affine::IDENTITY),
            true,
            None,
            ([0.0; 3], [0.0; 3]),
        )
        .expect("weapon encode must succeed");
    queue.submit([encoder.finish()]);
    mean_rgb_sum(&readback_rgba8(device, queue, tex))
}

#[test]
fn emissive_scale_sanitizers_guard_non_finite_and_bounds() {
    assert!((phaselock_arms_emissive_scale(0.0) - 1.0).abs() < 1e-6);
    assert!((phaselock_arms_emissive_scale(-0.5) - 1.0).abs() < 1e-6);
    assert!((phaselock_arms_emissive_scale(f32::NAN) - 1.0).abs() < 1e-6);
    assert!((phaselock_arms_emissive_scale(f32::INFINITY) - 1.0).abs() < 1e-6);
    assert!((phaselock_arms_emissive_scale(f32::NEG_INFINITY) - 1.0).abs() < 1e-6);
    let peak = phaselock_arms_emissive_scale(0.8);
    assert!(
        (peak - (1.0 + 0.8 * PHASELOCK_TATTOO_EMISSIVE_GAIN)).abs() < 1e-5,
        "expected peak glow {}, got {peak}",
        1.0 + 0.8 * PHASELOCK_TATTOO_EMISSIVE_GAIN
    );
    assert!((phaselock_arms_emissive_scale(100.0) - PHASELOCK_TATTOO_EMISSIVE_MAX).abs() < 1e-6);

    assert!((sanitize_weapon_emissive_scale(0.0) - 0.0).abs() < 1e-6);
    assert!((sanitize_weapon_emissive_scale(1.0) - 1.0).abs() < 1e-6);
    assert!((sanitize_weapon_emissive_scale(2.5) - 2.5).abs() < 1e-6);
    assert!((sanitize_weapon_emissive_scale(-1.0) - 1.0).abs() < 1e-6);
    assert!((sanitize_weapon_emissive_scale(f32::NAN) - 1.0).abs() < 1e-6);
    assert!((sanitize_weapon_emissive_scale(f32::INFINITY) - 1.0).abs() < 1e-6);
    assert!((sanitize_weapon_emissive_scale(999.0) - WEAPON_EMISSIVE_SCALE_MAX).abs() < 1e-6);
}

#[test]
fn maya_phaselock_tattoo_glow_drives_gpu_arms_emissive_and_decays() {
    let (device, queue, errors) = request_test_gpu();
    let (tex, target) = create_color_target(&device, "wave11 arms target");
    let view = make_origin_view_pose();
    let lighting = Lighting::viewer();

    let mut layer = synthetic_siren_arms_layer_with_quad();
    layer
        .attach_with_queue(&device, &queue, TARGET_FORMAT)
        .expect("arms attach");
    layer.snapshot(Some(view), Duration::ZERO);

    let idle_mean = render_arms_frame(&device, &queue, &tex, &target, &mut layer, &lighting);
    assert!((layer.last_emissive_scale() - 1.0).abs() < 1e-6);
    assert!(
        idle_mean > 1.0,
        "idle emissive quad must be visible, got {idle_mean}"
    );

    // Trigger PhaselockCast and advance in 50 ms steps (within MAX_CONTINUOUS_FRAME_DT_SECS = 0.1 s)
    // to ~0.5 s midpoint where tattoo_glow peaks (~0.8).
    layer
        .trigger_action(ArmsAction::PhaselockCast)
        .expect("trigger PhaselockCast");
    let mut sim_ms = 0u64;
    let mut peak_mean = idle_mean;
    for _ in 0..10 {
        sim_ms += 50;
        layer.snapshot(Some(view), Duration::from_millis(sim_ms));
        peak_mean = render_arms_frame(&device, &queue, &tex, &target, &mut layer, &lighting);
    }
    let peak_scale = layer.last_emissive_scale();
    assert!(
        peak_scale > 3.5,
        "expected PhaselockCast peak emissive scale > 3.5, got {peak_scale}"
    );
    assert!(
        peak_mean > idle_mean * 1.4,
        "PhaselockCast GPU output must brighten significantly (idle={idle_mean}, peak={peak_mean})"
    );

    // Advance past 1.2 s clip duration -> returns cleanly to idle emissive baseline 1.0.
    let mut settled_mean = peak_mean;
    for _ in 0..20 {
        sim_ms += 50;
        layer.snapshot(Some(view), Duration::from_millis(sim_ms));
        settled_mean = render_arms_frame(&device, &queue, &tex, &target, &mut layer, &lighting);
    }
    assert!(
        (layer.last_emissive_scale() - 1.0).abs() < 1e-6,
        "expected settled emissive scale 1.0, got {}",
        layer.last_emissive_scale()
    );
    assert!(
        (settled_mean - idle_mean).abs() < 1.0,
        "settled arms brightness must return to idle baseline (idle={idle_mean}, settled={settled_mean})"
    );

    // PhaselockMiss must keep tattoo_glow at 0.0 -> emissive scale 1.0.
    layer
        .trigger_action(ArmsAction::PhaselockMiss)
        .expect("trigger PhaselockMiss");
    sim_ms += 50;
    layer.snapshot(Some(view), Duration::from_millis(sim_ms));
    let _miss_mean = render_arms_frame(&device, &queue, &tex, &target, &mut layer, &lighting);
    assert!(
        (layer.last_emissive_scale() - 1.0).abs() < 1e-6,
        "PhaselockMiss must keep emissive scale at 1.0, got {}",
        layer.last_emissive_scale()
    );

    assert_no_gpu_errors(&errors);
}

#[test]
fn weapon_firing_glow_impulse_drives_gpu_emissive_decays_and_resets_on_swap() {
    let (device, queue, errors) = request_test_gpu();
    let (tex, target) = create_color_target(&device, "wave11 weapon target");
    let view = make_origin_view_pose();
    let lighting = Lighting::viewer();

    let mut visuals = LoadoutVisuals::new(vec![
        Some(synthetic_weapon_slot("Syn Pistol", WeaponFamily::Pistol)),
        Some(synthetic_weapon_slot("Syn SMG", WeaponFamily::Smg)),
    ])
    .with_target_format(TARGET_FORMAT);
    visuals
        .attach(&device, &queue, TARGET_FORMAT)
        .expect("loadout attach");

    let idle_mean =
        render_weapon_frame(&device, &queue, &tex, &target, &mut visuals, &view, &lighting);
    assert!((visuals.last_uploaded_emissive_scale() - 1.0).abs() < 1e-6);
    assert!(
        idle_mean > 1.0,
        "idle weapon emissive quad must be visible, got {idle_mean}"
    );

    // Fire 6 shots: +0.25 each => glow_impulse_scale = 1.5, emissive_scale = 2.5.
    for _ in 0..6 {
        visuals.on_weapon_fired();
    }
    let fired_mean =
        render_weapon_frame(&device, &queue, &tex, &target, &mut visuals, &view, &lighting);
    assert!(
        (visuals.last_uploaded_emissive_scale() - 2.5).abs() < 1e-5,
        "expected uploaded weapon emissive scale 2.5, got {}",
        visuals.last_uploaded_emissive_scale()
    );
    assert!(
        fired_mean > idle_mean * 1.25,
        "fired weapon GPU output must brighten significantly (idle={idle_mean}, fired={fired_mean})"
    );

    // Non-finite / negative dt ticks must leave glow finite and unchanged.
    assert!(visuals.tick_glow_impulse(f32::NAN).is_none());
    assert!(visuals.tick_glow_impulse(f32::INFINITY).is_none());
    assert!(visuals.tick_glow_impulse(-0.5).is_none());
    assert!((visuals.emissive_scale() - 2.5).abs() < 1e-5);

    // Advance past 0.2 s hold + linear decay back to baseline 1.0.
    visuals.tick_glow_impulse(2.0);
    let cooled_mean =
        render_weapon_frame(&device, &queue, &tex, &target, &mut visuals, &view, &lighting);
    assert!((visuals.last_uploaded_emissive_scale() - 1.0).abs() < 1e-6);
    assert!(
        (cooled_mean - idle_mean).abs() < 1.0,
        "cooled weapon brightness must return to baseline (idle={idle_mean}, cooled={cooled_mean})"
    );

    // Elevated glow must reset cleanly to 1.0 on weapon swap.
    visuals.on_weapon_fired();
    visuals.on_weapon_fired();
    assert!(visuals.emissive_scale() > 1.4);
    visuals.set_active(1);
    assert!((visuals.emissive_scale() - 1.0).abs() < 1e-6);
    assert!((visuals.last_uploaded_emissive_scale() - 1.0).abs() < 1e-6);
    let swapped_mean =
        render_weapon_frame(&device, &queue, &tex, &target, &mut visuals, &view, &lighting);
    assert!((swapped_mean - idle_mean).abs() < 1.0);

    // Even if someone mutates the public final_glow_scale to NaN, encode sanitizes to 1.0.
    visuals.glow_impulse_mut().final_glow_scale = f32::NAN;
    let _sanitized_mean =
        render_weapon_frame(&device, &queue, &tex, &target, &mut visuals, &view, &lighting);
    assert!((visuals.last_uploaded_emissive_scale() - 1.0).abs() < 1e-6);

    assert_no_gpu_errors(&errors);
}
