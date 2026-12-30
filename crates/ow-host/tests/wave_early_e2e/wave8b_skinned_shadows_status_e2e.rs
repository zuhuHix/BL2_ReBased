//! Wave 8B #3 headless GPU + unit E2E verification suite:
//! - Per-actor & per-material elemental status shader coatings (`Slag`, `Burn`, `Shock`,
//!   `Corrosive`, and cyan Fresnel `Shield-Hit` shell), including bit-identical neutral output
//!   and grazing-angle Fresnel boost;
//! - `StoryActorLayer::prepare_with_shadow` directional sun shadow receiving (attenuating direct
//!   sunlight on actors occluded in a `Depth32Float` shadow map while preserving ambient sky);
//! - `SkinnedMesh::draw_shadow` & `StoryActorLayer::draw_shadows` depth-only `vs_shadow_skinned`
//!   shadow casting directly from the already-skinned `dst` vertex buffer into `Depth32Float`,
//!   including bone-pose animation shift, hidden-actor exclusion, and live caster->receiver E2E.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All fixtures are 100% synthetic (`AGENTS.md` rule 9).

use std::sync::{Arc, Mutex};

use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::StoryActorArchetype;
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::anim::gpu::{SkinnedMaterialSpec, SkinnedMesh};
use ow_host::camera::FlyCamera;
use ow_host::executor::block_on;
use ow_host::frame::{Mat4, Placement, ToEngine};
use ow_host::render::{DEPTH_FORMAT, FogParams, Lighting};
use ow_host::story_actors::{
    StatusEffectKind, StatusEffectVisual, StoryActorDrawInstance, StoryActorLayer,
};

fn request_test_gpu() -> (wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>) {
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
        label: Some("wave8b_skinned_shadows_status_e2e"),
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

/// Synthetic front-facing quad in the YZ plane at X = 0 (outward normal `-X` toward camera at
/// origin looking along `+X`), single `Root` bone so bone palette transforms move it cleanly.
fn synthetic_quad_mesh(half_size: f32) -> SkeletalMesh {
    let bones = vec![Bone::new("Root", None, BoneTransform::IDENTITY)];
    let inf = vec![Influence::new(0, 1.0)];
    let vertices = vec![
        SkinVertex::new([0.0, -half_size, -half_size], [0.0, 1.0], 0, inf.clone()),
        SkinVertex::new([0.0, half_size, -half_size], [1.0, 1.0], 1, inf.clone()),
        SkinVertex::new([0.0, half_size, half_size], [1.0, 0.0], 2, inf.clone()),
        SkinVertex::new([0.0, -half_size, half_size], [0.0, 0.0], 3, inf),
    ];
    SkeletalMesh::new(
        bones,
        vertices,
        vec![0, 1, 2, 0, 2, 3],
        vec![SkinSection::new(0, 0, 2)],
        vec!["Mat_Wave8B_Synth".into()],
    )
}

/// Synthetic vertical quad centered vertically above feet (`Z in 10..90`) for `StoryActorLayer`.
fn synthetic_actor_panel_mesh(half_w: f32, z_lo: f32, z_hi: f32) -> SkeletalMesh {
    let bones = vec![Bone::new("Root", None, BoneTransform::IDENTITY)];
    let inf = vec![Influence::new(0, 1.0)];
    let vertices = vec![
        SkinVertex::new([0.0, -half_w, z_lo], [0.0, 1.0], 0, inf.clone()),
        SkinVertex::new([0.0, half_w, z_lo], [1.0, 1.0], 1, inf.clone()),
        SkinVertex::new([0.0, half_w, z_hi], [1.0, 0.0], 2, inf.clone()),
        SkinVertex::new([0.0, -half_w, z_hi], [0.0, 0.0], 3, inf),
    ];
    SkeletalMesh::new(
        bones,
        vertices,
        vec![0, 1, 2, 0, 2, 3],
        vec![SkinSection::new(0, 0, 2)],
        vec!["Mat_Wave8B_Actor".into()],
    )
}

fn readback_rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
) -> Vec<u8> {
    let unpadded = w * 4;
    let padded = unpadded.div_ceil(256) * 256;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave8b rgba readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave8b copy rgba"),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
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
    queue.submit([enc.finish()]);
    let slice = staging.slice(..);
    let ready = Arc::new(Mutex::new(None));
    let done = Arc::clone(&ready);
    slice.map_async(wgpu::MapMode::Read, move |r| {
        if let Ok(mut g) = done.lock() {
            *g = Some(r);
        }
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    ready.lock().unwrap().take().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h as usize {
        let start = row * padded as usize;
        out.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    staging.unmap();
    out
}

fn readback_depth32(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
) -> Vec<f32> {
    let unpadded = w * 4;
    let padded = unpadded.div_ceil(256) * 256;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave8b depth readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave8b copy depth"),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::DepthOnly,
        },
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
    queue.submit([enc.finish()]);
    let slice = staging.slice(..);
    let ready = Arc::new(Mutex::new(None));
    let done = Arc::clone(&ready);
    slice.map_async(wgpu::MapMode::Read, move |r| {
        if let Ok(mut g) = done.lock() {
            *g = Some(r);
        }
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    ready.lock().unwrap().take().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((w * h) as usize);
    for row in 0..h as usize {
        let start = row * padded as usize;
        for col in 0..w as usize {
            let o = start + col * 4;
            out.push(f32::from_le_bytes([
                mapped[o],
                mapped[o + 1],
                mapped[o + 2],
                mapped[o + 3],
            ]));
        }
    }
    drop(mapped);
    staging.unmap();
    out
}

fn create_color_and_depth(
    device: &wgpu::Device,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Texture, wgpu::TextureView) {
    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave8b color"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let color_view = color_tex.create_view(&Default::default());
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave8b depth"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_view = depth_tex.create_view(&Default::default());
    (color_tex, color_view, depth_tex, depth_view)
}

fn create_shadow_target(
    device: &wgpu::Device,
    dim: u32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave8b shadow depth"),
        size: wgpu::Extent3d {
            width: dim,
            height: dim,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("wave8b shadow cmp sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });
    (tex, view, sampler)
}

/// Simple orthographic light-space VP projecting world `(x, y, z)` looking from `-X` toward `+X`:
/// - NDC X = `y / half_ext`
/// - NDC Y = `(z - z_center) / half_ext`
/// - NDC Z = `(x - x_near) / (x_far - x_near)` in `[0, 1]` (smaller X = closer to sun!)
fn ortho_light_vp_from_neg_x(
    x_near: f32,
    x_far: f32,
    half_ext: f32,
    z_center: f32,
) -> Mat4 {
    let inv_xy = 1.0 / half_ext;
    let inv_x = 1.0 / (x_far - x_near);
    Mat4 {
        cols: [
            [0.0, 0.0, inv_x, 0.0],
            [inv_xy, 0.0, 0.0, 0.0],
            [0.0, inv_xy, 0.0, 0.0],
            [0.0, -z_center * inv_xy, -x_near * inv_x, 1.0],
        ],
    }
}

fn make_lighting(sun: [f32; 3], sky_upper: [f32; 3], sky_lower: [f32; 3]) -> Lighting {
    let mut l = Lighting::viewer();
    l.sun_direction = [-1.0, 0.0, 0.0];
    l.sun = sun;
    l.sky_upper = sky_upper;
    l.sky_lower = sky_lower;
    l.exposure = 1.0;
    l.fog = FogParams::disabled();
    l
}

fn neutral_daylight() -> Lighting {
    make_lighting([0.95, 0.95, 0.95], [0.22, 0.22, 0.22], [0.18, 0.18, 0.18])
}

fn center_rgb(rgba: &[u8], w: u32, h: u32) -> [u8; 3] {
    let i = ((h / 2) * w + (w / 2)) as usize * 4;
    [rgba[i], rgba[i + 1], rgba[i + 2]]
}

fn luma(rgb: [u8; 3]) -> f32 {
    0.2126 * f32::from(rgb[0]) + 0.7152 * f32::from(rgb[1]) + 0.0722 * f32::from(rgb[2])
}

// =================================================================================================
// 1. Neutral status coating produces bit-identical RGB to baseline
// =================================================================================================

#[test]
fn neutral_status_coating_is_bit_identical_to_baseline_gpu() {
    let (device, queue, errors) = request_test_gpu();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let (w, h) = (64, 64);
    let vp = FlyCamera::at([0.0, 0.0, 50.0], Rotator::default())
        .view_projection(w, h)
        .unwrap();
    let lighting = neutral_daylight();

    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::BanditPsycho,
        synthetic_actor_panel_mesh(30.0, 10.0, 90.0),
        DetMap::new(),
        DetMap::new(),
        0.0,
    ));
    let instances = [StoryActorDrawInstance::new(
        "bandit_neutral",
        StoryActorArchetype::BanditPsycho,
        [120.0, 0.0, 0.0],
        0.0,
    )];

    let render_once = |layer: &mut StoryActorLayer| -> Vec<u8> {
        let (color_tex, color_view, _depth_tex, depth_view) =
            create_color_and_depth(&device, w, h, format);
        let mut enc = device.create_command_encoder(&Default::default());
        let prepared = layer.prepare(&device, &queue, &mut enc, format, &vp, &lighting, &instances);
        assert_eq!(prepared, 1);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("neutral baseline pass"),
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
            layer.draw(&mut pass);
        }
        queue.submit([enc.finish()]);
        readback_rgba8(&device, &queue, &color_tex, w, h)
    };

    let baseline = render_once(&mut layer);
    assert!(
        luma(center_rgb(&baseline, w, h)) > 20.0,
        "actor center pixel must be visibly rendered, got {:?}",
        center_rgb(&baseline, w, h)
    );

    // Explicit neutral visual must be bit-identical.
    layer.set_actor_status_visual("bandit_neutral", StatusEffectVisual::neutral());
    let explicit_neutral = render_once(&mut layer);
    assert_eq!(
        explicit_neutral, baseline,
        "explicit StatusEffectVisual::neutral() must be bit-identical to baseline"
    );

    // Setting Slag then clearing back to neutral must restore bit-identical output (pool reuse safe).
    layer.set_actor_status_visual("bandit_neutral", StatusEffectVisual::slag(0.9));
    let slagged = render_once(&mut layer);
    assert_ne!(slagged, baseline, "Slag visual must modify rendered actor pixels");

    layer.clear_actor_status_visual("bandit_neutral");
    let restored = render_once(&mut layer);
    assert_eq!(
        restored, baseline,
        "clearing status visual must restore bit-identical baseline output"
    );
    assert!(
        errors.lock().unwrap().is_empty(),
        "unexpected wgpu errors: {:?}",
        errors.lock().unwrap()
    );
}

// =================================================================================================
// 2. Elemental status coatings (Slag/Burn/Shock/Corrosive) & Fresnel Shield-Hit shift channels
// =================================================================================================

#[test]
fn elemental_status_coatings_and_shield_hit_fresnel_shift_expected_channels_gpu() {
    let (device, queue, errors) = request_test_gpu();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let (w, h) = (64, 64);
    let vp = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default())
        .view_projection(w, h)
        .unwrap();
    let lighting = neutral_daylight();
    let place = Placement::new([80.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let mesh = synthetic_quad_mesh(30.0);

    // Build a flat neutral grey skinned mesh so channel shifts are unmistakable.
    let spec = SkinnedMaterialSpec::flat([0.35, 0.35, 0.35])
        .with_ink_strength(0.0)
        .with_specular_intensity(0.0)
        .with_rim_strength(0.0);
    let mut gpu = SkinnedMesh::new_with_specs(
        &device,
        &queue,
        format,
        &mesh,
        Some(&[[-1.0, 0.0, 0.0]; 4]),
        &[spec],
    )
    .expect("SkinnedMesh builds");

    let render_status = |visual: StatusEffectVisual, normal: [f32; 3]| -> [u8; 3] {
        let m = SkinnedMesh::new_with_specs(
            &device,
            &queue,
            format,
            &mesh,
            Some(&[normal; 4]),
            &[SkinnedMaterialSpec::flat([0.35, 0.35, 0.35])
                .with_ink_strength(0.0)
                .with_specular_intensity(0.0)
                .with_rim_strength(0.0)],
        )
        .unwrap();
        let (status_tint, fresnel_rim) = visual.to_gpu_uniforms();
        let mut m = m;
        m.set_status_tint(status_tint);
        m.set_fresnel_rim(fresnel_rim);
        let (color_tex, color_view, _depth_tex, depth_view) =
            create_color_and_depth(&device, w, h, format);
        let mut enc = device.create_command_encoder(&Default::default());
        m.skin(&queue, &mut enc, &[Mat4::IDENTITY], &place).unwrap();
        m.set_view(&queue, &vp, &lighting);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("status pass"),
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
            m.draw_in(&mut pass);
        }
        queue.submit([enc.finish()]);
        let rgba = readback_rgba8(&device, &queue, &color_tex, w, h);
        center_rgb(&rgba, w, h)
    };

    let front_n = [-1.0, 0.0, 0.0];
    let base = render_status(StatusEffectVisual::neutral(), front_n);
    let slag = render_status(StatusEffectVisual::slag(0.9), front_n);
    let burn = render_status(StatusEffectVisual::burn(0.9), front_n);
    let shock = render_status(StatusEffectVisual::shock(0.9), front_n);
    let corrosive = render_status(StatusEffectVisual::corrosive(0.9), front_n);
    let shield_front = render_status(StatusEffectVisual::shield_hit(0.9), front_n);

    // Baseline neutral grey: R ~ G ~ B.
    assert!(
        base[0] > 100 && base[0].abs_diff(base[1]) <= 2 && base[1].abs_diff(base[2]) <= 2,
        "baseline must be neutral grey, got {base:?}"
    );
    // Slag (purple): B & R strongly exceed G!
    assert!(
        slag[2] > base[2] + 15 && slag[2] > slag[1] + 40 && slag[0] > slag[1] + 25,
        "Slag coating must shift actor strongly purple (B & R >> G): base={base:?} slag={slag:?}"
    );
    // Burn (fiery orange-red): R strongly exceeds G & B!
    assert!(
        burn[0] > base[0] + 15 && burn[0] > burn[1] + 40 && burn[1] > burn[2] + 25,
        "Burn coating must shift actor strongly fiery orange-red (R >> G >> B): base={base:?} burn={burn:?}"
    );
    // Shock (electric cyan): B & G strongly exceed R!
    assert!(
        shock[2] > base[2] + 15 && shock[2] > shock[0] + 45 && shock[1] > shock[0] + 30,
        "Shock coating must shift actor electric cyan (B > G >> R): base={base:?} shock={shock:?}"
    );
    // Corrosive (acid green): G strongly exceeds R & B!
    assert!(
        corrosive[1] > base[1] + 15 && corrosive[1] > corrosive[0] + 25 && corrosive[1] > corrosive[2] + 50,
        "Corrosive coating must shift actor acid green (G >> R & B): base={base:?} corrosive={corrosive:?}"
    );
    // Shield-hit Fresnel (cyan): B & G rise cleanly over baseline!
    assert!(
        shield_front[2] > base[2] + 10 && shield_front[1] > base[1] + 5 && shield_front[2] > shield_front[0] + 10,
        "Shield-hit Fresnel must shift actor cyan: base={base:?} shield_front={shield_front:?}"
    );

    // Grazing-angle quad (`ndotv ~ 0.25`) must show a strictly stronger Fresnel boost than head-on!
    let grazing_n = [-0.25, 0.968_245_8, 0.0];
    let base_grazing = render_status(StatusEffectVisual::neutral(), grazing_n);
    let shield_grazing = render_status(StatusEffectVisual::shield_hit(0.9), grazing_n);
    let front_delta_b = i32::from(shield_front[2]) - i32::from(base[2]);
    let grazing_delta_b = i32::from(shield_grazing[2]) - i32::from(base_grazing[2]);
    assert!(
        grazing_delta_b > front_delta_b + 15,
        "Fresnel shield-hit shell must intensify strongly at grazing angles: front_dB={front_delta_b} grazing_dB={grazing_delta_b} (base_g={base_grazing:?} shield_g={shield_grazing:?})"
    );

    // Also verify per-material `SkinnedMaterialSpec::with_status_tint` produces the exact same Slag shift!
    let (slag_tint, _) = StatusEffectVisual::slag(0.9).to_gpu_uniforms();
    let mat_slag_spec = SkinnedMaterialSpec::flat([0.35, 0.35, 0.35])
        .with_ink_strength(0.0)
        .with_specular_intensity(0.0)
        .with_rim_strength(0.0)
        .with_status_tint(slag_tint);
    let mat_slag_mesh = SkinnedMesh::new_with_specs(
        &device,
        &queue,
        format,
        &mesh,
        Some(&[front_n; 4]),
        &[mat_slag_spec],
    )
    .unwrap();
    let (c_tex, c_view, _d_tex, d_view) = create_color_and_depth(&device, w, h, format);
    let mut enc = device.create_command_encoder(&Default::default());
    mat_slag_mesh
        .skin(&queue, &mut enc, &[Mat4::IDENTITY], &place)
        .unwrap();
    mat_slag_mesh.set_view(&queue, &vp, &lighting);
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("mat slag pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &c_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &d_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        mat_slag_mesh.draw_in(&mut pass);
    }
    queue.submit([enc.finish()]);
    let mat_slag_px = center_rgb(&readback_rgba8(&device, &queue, &c_tex, w, h), w, h);
    assert_eq!(
        mat_slag_px, slag,
        "SkinMaterial.status_tint and per-instance actor_status_tint must render identically"
    );

    // Keep gpu mutable-setter API exercised cleanly as well.
    gpu.set_status_tint([0.6, 0.1, 0.9, 0.5]);
    assert_eq!(gpu.status_tint(), [0.6, 0.1, 0.9, 0.5]);
    gpu.set_fresnel_rim([0.1, 0.8, 1.0, 0.7]);
    assert_eq!(gpu.fresnel_rim(), [0.1, 0.8, 1.0, 0.7]);

    assert!(
        errors.lock().unwrap().is_empty(),
        "unexpected wgpu errors: {:?}",
        errors.lock().unwrap()
    );
}

// =================================================================================================
// 3. prepare_with_shadow attenuates direct sun contribution when occluded in dir_shadow_map
// =================================================================================================

#[test]
fn prepare_with_shadow_attenuates_direct_sun_when_occluded_gpu() {
    let (device, queue, errors) = request_test_gpu();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let (w, h) = (64, 64);
    let vp = FlyCamera::at([0.0, 0.0, 50.0], Rotator::default())
        .view_projection(w, h)
        .unwrap();
    // Strong direct sun from -X onto the actor's -X face, low ambient sky so shadow attenuation is dramatic.
    let lighting = make_lighting([1.20, 1.20, 1.20], [0.12, 0.12, 0.12], [0.10, 0.10, 0.10]);

    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        synthetic_actor_panel_mesh(30.0, 10.0, 90.0),
        DetMap::new(),
        DetMap::new(),
        0.0,
    ));
    let instances = [StoryActorDrawInstance::new(
        "claptrap_indoors",
        StoryActorArchetype::Claptrap,
        [120.0, 0.0, 0.0],
        0.0,
    )];

    let shadow_dim = 64u32;
    let (_unocc_tex, unocc_view, unocc_samp) = create_shadow_target(&device, shadow_dim);
    let (_occ_tex, occ_view, occ_samp) = create_shadow_target(&device, shadow_dim);
    // Clear unoccluded shadow map to 1.0 (far) and occluded shadow map to 0.2 (roof closer to sun).
    {
        let mut enc = device.create_command_encoder(&Default::default());
        let _ = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear unoccluded shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &unocc_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let _ = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear occluded shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &occ_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.2),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        queue.submit([enc.finish()]);
    }

    // Actor is at X = 120, Z in 10..90 (center Z = 50) -> maps to shadow UV ~(0.5, 0.5), Z = 0.5.
    let shadow_vp = ortho_light_vp_from_neg_x(20.0, 220.0, 100.0, 50.0);
    let shadow_params = [1.0, 0.001, 1.0 / (shadow_dim as f32), 1.0];

    let render_with = |layer: &mut StoryActorLayer,
                       binding: Option<(&wgpu::TextureView, &wgpu::Sampler, Mat4, [f32; 4])>|
     -> [u8; 3] {
        let (color_tex, color_view, _depth_tex, depth_view) =
            create_color_and_depth(&device, w, h, format);
        let mut enc = device.create_command_encoder(&Default::default());
        let count = layer.prepare_with_shadow(
            &device,
            &queue,
            &mut enc,
            format,
            &vp,
            &lighting,
            binding,
            &instances,
        );
        assert_eq!(count, 1);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow receiver pass"),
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
            layer.draw(&mut pass);
        }
        queue.submit([enc.finish()]);
        let rgba = readback_rgba8(&device, &queue, &color_tex, w, h);
        center_rgb(&rgba, w, h)
    };

    let px_no_shadow = render_with(&mut layer, None);
    let px_lit = render_with(
        &mut layer,
        Some((&unocc_view, &unocc_samp, shadow_vp, shadow_params)),
    );
    let px_occluded = render_with(
        &mut layer,
        Some((&occ_view, &occ_samp, shadow_vp, shadow_params)),
    );

    let y_no_shadow = luma(px_no_shadow);
    let y_lit = luma(px_lit);
    let y_occ = luma(px_occluded);

    assert!(
        (y_no_shadow - y_lit).abs() <= 2.0,
        "unoccluded shadow map must match unbound direct sun: unbound={px_no_shadow:?} lit={px_lit:?}"
    );
    assert!(
        y_occ < y_lit * 0.65 && y_occ > 5.0,
        "occluded actor must receive strongly attenuated direct sun while retaining sky ambient: lit={px_lit:?} (Y={y_lit}) occluded={px_occluded:?} (Y={y_occ})"
    );
    assert!(
        errors.lock().unwrap().is_empty(),
        "unexpected wgpu errors: {:?}",
        errors.lock().unwrap()
    );
}

// =================================================================================================
// 4. draw_shadow writes non-clear skinned vertex depth values into Depth32Float (and respects poses)
// =================================================================================================

#[test]
fn draw_shadow_writes_skinned_vertex_depths_and_tracks_bone_pose_gpu() {
    let (device, queue, errors) = request_test_gpu();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let dim = 64u32;
    let (shadow_tex, shadow_view, _shadow_samp) = create_shadow_target(&device, dim);
    let light_vp = ortho_light_vp_from_neg_x(20.0, 220.0, 100.0, 50.0);

    // 4a. Direct SkinnedMesh::draw_shadow with animated bone translation proving `dst` buffer is read.
    let mesh = synthetic_actor_panel_mesh(25.0, 25.0, 75.0);
    let skinned = SkinnedMesh::new_with_specs(
        &device,
        &queue,
        format,
        &mesh,
        Some(&[[-1.0, 0.0, 0.0]; 4]),
        &[SkinnedMaterialSpec::flat([0.5, 0.5, 0.5])],
    )
    .unwrap();
    let world_place = Placement::new([120.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();

    // First cast at bind pose (centered at Y = 0 -> NDC X = 0 -> pixel X = 32, depth = 0.5).
    {
        let mut enc = device.create_command_encoder(&Default::default());
        skinned
            .skin(&queue, &mut enc, &[Mat4::IDENTITY], &world_place)
            .unwrap();
        skinned.draw_shadow_into(&queue, &mut enc, &shadow_view, &light_vp, true);
        queue.submit([enc.finish()]);
    }
    let depths_center = readback_depth32(&device, &queue, &shadow_tex, dim, dim);
    let px = |buf: &[f32], x: u32, y: u32| buf[(y * dim + x) as usize];
    let center_d = px(&depths_center, dim / 2, dim / 2);
    let corner_d = px(&depths_center, 2, 2);
    assert!(
        (center_d - 0.5).abs() < 0.05,
        "center shadow depth must land near 0.5, got {center_d}"
    );
    assert!(
        (corner_d - 1.0).abs() < 1e-5,
        "corner outside actor silhouette must remain clear 1.0, got {corner_d}"
    );

    // Now translate the bone palette by +50 uu along +Y -> silhouette shifts right (X ~ 48), center clears!
    let mut shifted_bone = Mat4::IDENTITY;
    shifted_bone.cols[3][1] = 50.0;
    {
        let mut enc = device.create_command_encoder(&Default::default());
        skinned
            .skin(&queue, &mut enc, &[shifted_bone], &world_place)
            .unwrap();
        skinned.draw_shadow_into(&queue, &mut enc, &shadow_view, &light_vp, true);
        queue.submit([enc.finish()]);
    }
    let depths_shifted = readback_depth32(&device, &queue, &shadow_tex, dim, dim);
    let shifted_center = px(&depths_shifted, dim / 2, dim / 2);
    let shifted_right = px(&depths_shifted, (dim * 3) / 4, dim / 2);
    assert!(
        (shifted_center - 1.0).abs() < 1e-5,
        "after bone shift +50Y, old center must be clear 1.0, got {shifted_center}"
    );
    assert!(
        (shifted_right - 0.5).abs() < 0.05,
        "after bone shift +50Y, shifted silhouette must write depth ~0.5 at x=48, got {shifted_right}"
    );

    // 4b. StoryActorLayer::draw_shadows casts visible actors and skips hidden (`visible = false`) actors.
    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::BossKnuckleDragger,
        synthetic_actor_panel_mesh(30.0, 20.0, 80.0),
        DetMap::new(),
        DetMap::new(),
        0.0,
    ));
    let vp = FlyCamera::at([0.0, 0.0, 50.0], Rotator::default())
        .view_projection(dim, dim)
        .unwrap();
    let lighting = neutral_daylight();

    let mut inst = StoryActorDrawInstance::new(
        "kd_caster",
        StoryActorArchetype::BossKnuckleDragger,
        [120.0, 0.0, 0.0],
        0.0,
    );
    inst.scale_mul = 1.0;

    // Visible actor writes non-clear depths.
    {
        let mut enc = device.create_command_encoder(&Default::default());
        let prepared = layer.prepare(&device, &queue, &mut enc, format, &vp, &lighting, &[inst.clone()]);
        assert_eq!(prepared, 1);
        layer.draw_shadows_into(&queue, &mut enc, &shadow_view, &light_vp, true);
        queue.submit([enc.finish()]);
    }
    let visible_depths = readback_depth32(&device, &queue, &shadow_tex, dim, dim);
    let non_clear_visible = visible_depths.iter().filter(|&&d| d < 0.99).count();
    assert!(
        non_clear_visible >= 100,
        "visible StoryActorLayer actor must write non-clear silhouette depths, got {non_clear_visible} texels"
    );

    // Hidden actor writes ZERO depth texels.
    inst.visible = false;
    {
        let mut enc = device.create_command_encoder(&Default::default());
        let prepared = layer.prepare(&device, &queue, &mut enc, format, &vp, &lighting, &[inst]);
        assert_eq!(prepared, 0);
        // Explicitly clear shadow map and invoke draw_shadows inside pass -> must remain 100% clear.
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hidden shadow pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &shadow_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            layer.draw_shadows(&mut pass);
        }
        queue.submit([enc.finish()]);
    }
    let hidden_depths = readback_depth32(&device, &queue, &shadow_tex, dim, dim);
    let non_clear_hidden = hidden_depths.iter().filter(|&&d| d < 0.999).count();
    assert_eq!(
        non_clear_hidden, 0,
        "hidden actor must write 0 depth texels into directional shadow map"
    );
    assert!(
        errors.lock().unwrap().is_empty(),
        "unexpected wgpu errors: {:?}",
        errors.lock().unwrap()
    );
}

// =================================================================================================
// 5. End-to-end: skinned shadow caster shadows a skinned receiver + status despawn/decay lifecycle
// =================================================================================================

#[test]
fn skinned_caster_shadows_skinned_receiver_and_despawn_clears_status_gpu() {
    let (device, queue, errors) = request_test_gpu();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let (w, h) = (64, 64);
    let shadow_dim = 64u32;
    let (_shadow_tex, shadow_view, shadow_samp) = create_shadow_target(&device, shadow_dim);

    // Camera sits at X = 0 looking +X; receiver stands at X = 140, caster stands at X = 90 (closer to sun at -X).
    let vp = FlyCamera::at([0.0, 0.0, 50.0], Rotator::default())
        .view_projection(w, h)
        .unwrap();
    let lighting = make_lighting([1.30, 1.30, 1.30], [0.12, 0.12, 0.12], [0.10, 0.10, 0.10]);
    let shadow_vp = ortho_light_vp_from_neg_x(20.0, 220.0, 100.0, 50.0);
    let shadow_params = [1.0, 0.001, 1.0 / (shadow_dim as f32), 1.0];

    let mut caster_layer = StoryActorLayer::new();
    assert!(caster_layer.register_mesh_template(
        StoryActorArchetype::BanditPsycho,
        synthetic_actor_panel_mesh(40.0, 5.0, 95.0),
        DetMap::new(),
        DetMap::new(),
        0.0,
    ));
    let mut receiver_layer = StoryActorLayer::new();
    assert!(receiver_layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        synthetic_actor_panel_mesh(30.0, 10.0, 90.0),
        DetMap::new(),
        DetMap::new(),
        0.0,
    ));

    let caster = [StoryActorDrawInstance::new(
        "bandit_blocker",
        StoryActorArchetype::BanditPsycho,
        [90.0, 0.0, 0.0],
        0.0,
    )];
    let receiver = [StoryActorDrawInstance::new(
        "claptrap_receiver",
        StoryActorArchetype::Claptrap,
        [140.0, 0.0, 0.0],
        0.0,
    )];

    let mut render_receiver = |cast_blocker: bool| -> [u8; 3] {
        let (color_tex, color_view, _depth_tex, depth_view) =
            create_color_and_depth(&device, w, h, format);
        let mut enc = device.create_command_encoder(&Default::default());
        if cast_blocker {
            let n = caster_layer.prepare_with_shadow(
                &device,
                &queue,
                &mut enc,
                format,
                &vp,
                &lighting,
                Some((&shadow_view, &shadow_samp, shadow_vp, shadow_params)),
                &caster,
            );
            assert_eq!(n, 1);
            caster_layer.draw_shadows_into(&queue, &mut enc, &shadow_view, &shadow_vp, true);
        } else {
            let _ = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear empty shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &shadow_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
        }
        let rn = receiver_layer.prepare_with_shadow(
            &device,
            &queue,
            &mut enc,
            format,
            &vp,
            &lighting,
            Some((&shadow_view, &shadow_samp, shadow_vp, shadow_params)),
            &receiver,
        );
        assert_eq!(rn, 1);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("receiver draw"),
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
            receiver_layer.draw(&mut pass);
        }
        queue.submit([enc.finish()]);
        center_rgb(&readback_rgba8(&device, &queue, &color_tex, w, h), w, h)
    };

    let lit_px = render_receiver(false);
    let shadowed_px = render_receiver(true);
    assert!(
        luma(shadowed_px) < luma(lit_px) * 0.65,
        "live skinned shadow caster must visibly shadow downstream receiver: lit={lit_px:?} shadowed={shadowed_px:?}"
    );

    // Despawn & automatic status decay check on StoryActorLayer.
    receiver_layer.set_actor_status_visual(
        "claptrap_receiver",
        StatusEffectVisual::burn(0.8).with_coat_decay_per_sec(1.0),
    );
    assert_eq!(
        receiver_layer.actor_status_visual("claptrap_receiver").kind,
        StatusEffectKind::Burn
    );
    let mut enc = device.create_command_encoder(&Default::default());
    receiver_layer.prepare_with_dt(
        &device,
        &queue,
        &mut enc,
        format,
        &vp,
        &lighting,
        &receiver,
        0.5,
    );
    queue.submit([enc.finish()]);
    let after_decay = receiver_layer.actor_status_visual("claptrap_receiver");
    assert!(
        (after_decay.coat_strength - 0.3).abs() < 1e-4,
        "prepare_with_dt must advance status decay smoothly, got {after_decay:?}"
    );

    // Despawning the actor (empty instance list) automatically clears its status visual!
    let mut enc2 = device.create_command_encoder(&Default::default());
    receiver_layer.prepare(&device, &queue, &mut enc2, format, &vp, &lighting, &[]);
    queue.submit([enc2.finish()]);
    assert!(
        receiver_layer
            .actor_status_visual("claptrap_receiver")
            .is_neutral(),
        "despawning actor must automatically clear its status visual"
    );
    assert!(
        errors.lock().unwrap().is_empty(),
        "unexpected wgpu errors: {:?}",
        errors.lock().unwrap()
    );
}
