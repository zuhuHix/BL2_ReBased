//! Wave 34 headless GPU + CPU E2E verification suite:
//! - Skinned character HDR lighting parity (`crates/ow-host/src/anim/gpu.rs`):
//!   - WGSL compiles cleanly targeting `Rgba16Float` (`SCENE_HDR_FORMAT`);
//!   - BasePass (`SkyLight + baked ambient`) stays bounded `<= 4.0` (`SKINNED_BASEPASS_HDR_CAP`);
//!   - Additive direct sun specular, dynamic point/spot lights (lanterns, flames, muzzle flashes),
//!     and `Master_Creature` emissives preserve crisp linear HDR headroom `> 4.0 && <= 16.0`
//!     (`SKINNED_HDR_CEILING`, `>= TonemapperRange = 14.0`, `UNVERIFIED` host ceiling) with hue
//!     preservation and finite NaN/Inf/negative sanitization;
//! - Double-fog guard (`SkinnedMesh::set_skip_inline_fog`): skips inline height fog cleanly when
//!   the fullscreen `HeightFog` pass is active while preserving standalone inline fog when disabled;
//! - Skinned animation pose, CPU skinning, and `AnimTree` hardening (`pose.rs`, `skin.rs`,
//!   `anim/tree/eval.rs`, `pawns.rs`) against NaN/Inf/negative/degenerate inputs.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All fixtures are 100% synthetic (`AGENTS.md` rule 9).

use std::sync::{Arc, Mutex};

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_core::OrderedMap;
use ow_core::units::Rotator;
use ow_host::anim::gpu::{
    MasterGunGpuParams, SKINNED_BASEPASS_HDR_CAP, SKINNED_HDR_CEILING, SkinnedMaterialSpec,
    SkinnedMesh,
};
use ow_host::anim::pose::{AnimError, Local, Skeleton, Wrap, keys_at};
use ow_host::anim::skin::{influence_positions, skin};
use ow_host::anim::tree::eval::{blend, directional};
use ow_host::anim::tree::{
    Child, ClipInfo, ClipLibrary, Driver, EvalError, Inputs, Kind, Node, SequenceParams, TreeDef,
};
use ow_host::camera::FlyCamera;
use ow_host::executor::block_on;
use ow_host::frame::{Affine, Mat4, Placement, ToEngine};
use ow_host::lighting::DynamicLight;
use ow_host::render::{DEPTH_FORMAT, FogParams, Lighting, SCENE_HDR_FORMAT};
use ow_host::story_actors::rgba_to_gpu_texture;

/// Serializes all headless `wgpu` tests in this suite (with poison recovery).
static GPU_LOCK: Mutex<()> = Mutex::new(());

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
        label: Some("wave34_skinned_character_lighting_anim_e2e"),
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
/// origin looking along `+X`), single `Root` bone.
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
        vec!["Mat_Wave34_Synth".into()],
    )
}

/// Converts IEEE-754 binary16 (`f16`) bits to `f32`.
fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from((bits >> 15) & 1) << 31;
    let exp = u32::from((bits >> 10) & 0x1f);
    let frac = u32::from(bits & 0x03ff);
    let f32_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            let mut m = frac;
            let mut e: i32 = -14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03ff;
            sign | (((e + 127) as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        sign | 0x7f80_0000 | (frac << 13)
    } else {
        sign | ((exp + 112) << 23) | (frac << 13)
    };
    f32::from_bits(f32_bits)
}

fn readback_rgba16f(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
) -> Vec<[f32; 4]> {
    let unpadded = w * 8; // 4 channels * 2 bytes (f16)
    let padded = unpadded.div_ceil(256) * 256;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave34 rgba16f readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave34 copy rgba16f"),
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
    let mut out = Vec::with_capacity((w * h) as usize);
    for row in 0..h as usize {
        let row_start = row * padded as usize;
        for col in 0..w as usize {
            let px = row_start + col * 8;
            let r = f16_to_f32(u16::from_le_bytes([mapped[px], mapped[px + 1]]));
            let g = f16_to_f32(u16::from_le_bytes([mapped[px + 2], mapped[px + 3]]));
            let b = f16_to_f32(u16::from_le_bytes([mapped[px + 4], mapped[px + 5]]));
            let a = f16_to_f32(u16::from_le_bytes([mapped[px + 6], mapped[px + 7]]));
            out.push([r, g, b, a]);
        }
    }
    drop(mapped);
    staging.unmap();
    out
}

fn render_skinned_hdr_center(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    skinned: &mut SkinnedMesh,
    place: &Mat4,
    vp: &Mat4,
    lighting: &Lighting,
    lights: &[DynamicLight],
) -> ([f32; 4], Vec<[f32; 4]>) {
    let (w, h) = (32u32, 32u32);
    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave34 hdr target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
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
        label: Some("wave34 depth"),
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
    let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

    skinned.set_dynamic_lights(queue, lights, lights.len());
    skinned.set_view(queue, vp, lighting);

    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave34 render"),
    });
    skinned
        .skin(queue, &mut enc, &[Mat4::IDENTITY], place)
        .expect("GPU skinning must succeed");
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave34 hdr draw"),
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
        skinned.draw_in(&mut pass);
    }
    queue.submit([enc.finish()]);
    let pixels = readback_rgba16f(device, queue, &color_tex, w, h);
    let center = pixels[(h / 2 * w + w / 2) as usize];
    (center, pixels)
}

#[test]
fn wave34_wgsl_compiles_and_hdr_basepass_bounded_at_4_0() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (device, queue, errors) = request_test_gpu();

    let mesh = synthetic_quad_mesh(60.0);
    let normals = ow_host::anim::gpu::bind_normals(&mesh);
    let mut skinned =
        SkinnedMesh::new(&device, SCENE_HDR_FORMAT, &mesh, &normals).expect("SkinnedMesh compiles");
    skinned.set_color([1.0, 1.0, 1.0]);

    let place = Placement::new([80.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let vp = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default())
        .view_projection(32, 32)
        .unwrap();

    // Extreme SkyLight ambient with zero direct sun: BasePass must stay bounded <= 4.0.
    let mut lighting = Lighting::viewer();
    lighting.sun = [0.0; 3];
    lighting.sky_upper = [20.0, 20.0, 20.0];
    lighting.sky_lower = [20.0, 20.0, 20.0];
    lighting.exposure = 1.0;
    lighting.fog = FogParams::disabled();

    let (center, pixels) =
        render_skinned_hdr_center(&device, &queue, &mut skinned, &place, &vp, &lighting, &[]);

    assert!(
        pixels
            .iter()
            .all(|p| p.iter().all(|c| c.is_finite() && *c >= 0.0)),
        "all HDR pixels must be finite and non-negative"
    );
    let peak = center[0].max(center[1]).max(center[2]);
    assert!(
        peak >= 3.5 && peak <= SKINNED_BASEPASS_HDR_CAP + 0.02,
        "BasePass (SkyLight + ambient) must cap at <= {SKINNED_BASEPASS_HDR_CAP}, got center={center:?}"
    );
    let recorded = errors.lock().unwrap_or_else(|e| e.into_inner());
    assert!(recorded.is_empty(), "unexpected wgpu errors: {recorded:?}");
}

#[test]
fn wave34_hdr_specular_dynamic_lights_and_creature_emissive_headroom_up_to_16() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (device, queue, errors) = request_test_gpu();

    let mesh = synthetic_quad_mesh(60.0);
    let normals = ow_host::anim::gpu::bind_normals(&mesh);
    let place = Placement::new([80.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let vp = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default())
        .view_projection(32, 32)
        .unwrap();

    let white_tex = rgba_to_gpu_texture(
        "wave34_white",
        4,
        4,
        &std::iter::repeat_n([255u8, 255, 255, 255], 16)
            .flatten()
            .collect::<Vec<_>>(),
        16,
    )
    .expect("white texture");

    // 1. Direct sunlit metallic specular (normal = -X, view = -X, sun = -X -> R.L = 1.0):
    // Must reach crisp linear HDR headroom > 4.0 && <= 16.0 (not soft-clamped at 0.85!).
    {
        let mut spec_mat = SkinnedMaterialSpec::flat([0.2, 0.2, 0.2]);
        spec_mat.gpu_diffuse = Some(white_tex.clone());
        spec_mat.base.diffuse_tint = [0.05, 0.05, 0.05];
        spec_mat.specular_intensity = 2.0;
        spec_mat.specular_power = 16.0;
        spec_mat.metallic = 1.0;
        spec_mat.ink_strength = 0.0;

        let mut skinned = SkinnedMesh::new_with_specs(
            &device,
            &queue,
            SCENE_HDR_FORMAT,
            &mesh,
            Some(&normals),
            &[spec_mat],
        )
        .expect("specular SkinnedMesh");

        let mut lighting = Lighting::viewer();
        lighting.sun_direction = [-1.0, 0.0, 0.0];
        lighting.sun = [8.0, 7.0, 5.0];
        lighting.sky_upper = [0.0; 3];
        lighting.sky_lower = [0.0; 3];
        lighting.exposure = 1.0;
        lighting.fog = FogParams::disabled();

        let (center, pixels) =
            render_skinned_hdr_center(&device, &queue, &mut skinned, &place, &vp, &lighting, &[]);
        assert!(pixels.iter().all(|p| p.iter().all(|c| c.is_finite())));
        let peak = center[0].max(center[1]).max(center[2]);
        assert!(
            peak > 4.0 && peak <= SKINNED_HDR_CEILING + 0.05,
            "sunlit specular must preserve linear HDR headroom (4.0..=16.0), got center={center:?}"
        );
    }

    // 2. Dynamic point light (e.g. Hammerlock's lantern / Flynt's flames / muzzle flash):
    // Must reach linear HDR headroom > 4.0 && <= 16.0 (not compressed below 2.85!).
    {
        let mut skinned =
            SkinnedMesh::new(&device, SCENE_HDR_FORMAT, &mesh, &normals).expect("dyn light mesh");
        skinned.set_color([1.0, 1.0, 1.0]);

        let mut lighting = Lighting::viewer();
        lighting.sun = [0.0; 3];
        lighting.sky_upper = [0.0; 3];
        lighting.sky_lower = [0.0; 3];
        lighting.exposure = 1.0;
        lighting.fog = FogParams::disabled();

        let flame = DynamicLight::point("Wave34.Flame", [40.0, 0.0, 0.0], [10.0, 6.0, 2.0], 1.0, 600.0);
        let (center, pixels) = render_skinned_hdr_center(
            &device,
            &queue,
            &mut skinned,
            &place,
            &vp,
            &lighting,
            &[flame],
        );
        assert!(pixels.iter().all(|p| p.iter().all(|c| c.is_finite())));
        let peak = center[0].max(center[1]).max(center[2]);
        assert!(
            peak > 4.0 && peak <= SKINNED_HDR_CEILING + 0.05,
            "dynamic point light must preserve linear HDR headroom (4.0..=16.0), got center={center:?}"
        );
        assert!(
            center[0] > center[1] && center[1] > center[2],
            "dynamic light hue must be preserved: {center:?}"
        );
    }

    // 3. Master_Creature emissive (`masks_horizontal_split = true`):
    // Genuine emissive mask (light_mask.b = 1.0) reaches HDR headroom > 4.0 && <= 16.0,
    // and extreme spikes cap hue-preservingly at 16.0 instead of 1.35.
    {
        let mut mask_rgba = Vec::with_capacity(8 * 4 * 4);
        for _y in 0..4 {
            for x in 0..8 {
                if x < 4 {
                    mask_rgba.extend_from_slice(&[0, 0, 255, 255]); // left half (u * 0.5): light_mask.b = 1.0
                } else {
                    mask_rgba.extend_from_slice(&[255, 0, 0, 255]); // right half (u * 0.5 + 0.5): zone_mask
                }
            }
        }
        let masks_tex =
            rgba_to_gpu_texture("wave34_creature_masks", 8, 4, &mask_rgba, 16).expect("masks tex");

        let make_creature = |emis_rgb: [f32; 3]| -> SkinnedMesh {
            let mg = MasterGunGpuParams {
                enabled: true,
                emissive_color: emis_rgb,
                detail_channel: 3,
                diffuse_scale: 1.0,
                ..MasterGunGpuParams::default()
            };
            let mut spec = SkinnedMaterialSpec::flat([1.0, 1.0, 1.0]);
            spec.gpu_diffuse = Some(white_tex.clone());
            spec.gpu_masks = Some(masks_tex.clone());
            spec.masks_horizontal_split = true;
            spec.masks_srgb = true;
            spec.master_gun = Some(mg);
            spec.ink_strength = 0.0;
            SkinnedMesh::new_with_specs(
                &device,
                &queue,
                SCENE_HDR_FORMAT,
                &mesh,
                Some(&normals),
                &[spec],
            )
            .expect("creature SkinnedMesh")
        };

        let mut dark = Lighting::viewer();
        dark.sun = [0.0; 3];
        dark.sky_upper = [0.0; 3];
        dark.sky_lower = [0.0; 3];
        dark.exposure = 1.0;
        dark.fog = FogParams::disabled();

        // Mid-high HDR creature emissive ([10.0, 3.0, 0.5]) -> > 4.0 and <= 16.0.
        let mut creature_mid = make_creature([10.0, 3.0, 0.5]);
        let (mid_px, _) =
            render_skinned_hdr_center(&device, &queue, &mut creature_mid, &place, &vp, &dark, &[]);
        assert!(
            mid_px[0] > 8.0 && mid_px[0] <= SKINNED_HDR_CEILING + 0.05,
            "creature emissive must preserve linear HDR headroom > 4.0, got {mid_px:?}"
        );
        assert!(
            mid_px[0] > mid_px[1] && mid_px[1] > mid_px[2],
            "creature emissive hue must be preserved: {mid_px:?}"
        );

        // Extreme HDR spike ([60.0, 15.0, 3.0]) -> hue-preserving clamp at 16.0.
        let mut creature_spike = make_creature([60.0, 15.0, 3.0]);
        let (spike_px, _) = render_skinned_hdr_center(
            &device,
            &queue,
            &mut creature_spike,
            &place,
            &vp,
            &dark,
            &[],
        );
        assert!(
            (spike_px[0] - SKINNED_HDR_CEILING).abs() < 0.15,
            "extreme creature emissive must clamp at {SKINNED_HDR_CEILING}, got {spike_px:?}"
        );
        assert!(
            spike_px[0] > spike_px[1] && spike_px[1] > spike_px[2],
            "clamped emissive must preserve hue: {spike_px:?}"
        );
    }

    let recorded = errors.lock().unwrap_or_else(|e| e.into_inner());
    assert!(recorded.is_empty(), "unexpected wgpu errors: {recorded:?}");
}

#[test]
fn wave34_non_finite_lighting_inputs_sanitize_cleanly_on_gpu() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (device, queue, errors) = request_test_gpu();

    let mesh = synthetic_quad_mesh(60.0);
    let normals = ow_host::anim::gpu::bind_normals(&mesh);
    let mut skinned =
        SkinnedMesh::new(&device, SCENE_HDR_FORMAT, &mesh, &normals).expect("SkinnedMesh");
    skinned.set_color([f32::NAN, f32::INFINITY, -2.0]);
    skinned.set_emissive_scale(f32::NAN);

    let place = Placement::new([80.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let vp = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default())
        .view_projection(32, 32)
        .unwrap();

    let mut bad_lighting = Lighting::viewer();
    bad_lighting.sun_direction = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    bad_lighting.sun = [f32::INFINITY, f32::NAN, -10.0];
    bad_lighting.sky_upper = [f32::NAN, 50.0, f32::INFINITY];
    bad_lighting.sky_lower = [-5.0, f32::NAN, 0.0];
    bad_lighting.exposure = f32::NAN;
    bad_lighting.fog = FogParams::disabled();

    let (center, pixels) = render_skinned_hdr_center(
        &device,
        &queue,
        &mut skinned,
        &place,
        &vp,
        &bad_lighting,
        &[],
    );
    assert!(
        pixels
            .iter()
            .all(|p| p.iter().all(|c| c.is_finite() && *c >= 0.0 && *c <= SKINNED_HDR_CEILING + 0.05)),
        "non-finite lighting must produce finite bounded pixels, center={center:?}"
    );
    let recorded = errors.lock().unwrap_or_else(|e| e.into_inner());
    assert!(recorded.is_empty(), "unexpected wgpu errors: {recorded:?}");
}

#[test]
fn wave34_skip_inline_fog_prevents_double_fogging_while_preserving_standalone_fog() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (device, queue, errors) = request_test_gpu();

    // Place a large quad at 900 uu (> SKINNED_HEIGHT_FOG_MIN_DIST_UU = 140.0) so inline height fog applies.
    let mesh = synthetic_quad_mesh(400.0);
    let normals = ow_host::anim::gpu::bind_normals(&mesh);
    let mut skinned =
        SkinnedMesh::new(&device, SCENE_HDR_FORMAT, &mesh, &normals).expect("SkinnedMesh");
    skinned.set_color([0.85, 0.65, 0.15]);

    let place = Placement::new([900.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let vp = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default())
        .view_projection(32, 32)
        .unwrap();

    let active_fog = FogParams::height_fog([0.10, 0.25, 0.90], 0.0, 0.0012, 5000.0, 0.0005, 0.85, 0.0);

    let mut base_lighting = Lighting::viewer();
    base_lighting.sun_direction = [-1.0, 0.0, 0.0];
    base_lighting.sun = [1.0, 1.0, 1.0];
    base_lighting.sky_upper = [0.2, 0.2, 0.2];
    base_lighting.sky_lower = [0.2, 0.2, 0.2];
    base_lighting.exposure = 1.0;
    base_lighting.fog = FogParams::disabled();

    // 1. Reference unfogged render.
    skinned.set_skip_inline_fog(false);
    assert!(!skinned.skip_inline_fog());
    let (unfogged_px, _) = render_skinned_hdr_center(
        &device,
        &queue,
        &mut skinned,
        &place,
        &vp,
        &base_lighting,
        &[],
    );

    // 2. Standalone inline fog (skip_inline_fog = false) with active fog: visibly shifted toward blue fog.
    let mut fogged_lighting = base_lighting;
    fogged_lighting.fog = active_fog;
    skinned.set_skip_inline_fog(false);
    let (inline_fog_px, _) = render_skinned_hdr_center(
        &device,
        &queue,
        &mut skinned,
        &place,
        &vp,
        &fogged_lighting,
        &[],
    );
    assert!(
        inline_fog_px[2] > unfogged_px[2] + 0.15,
        "standalone inline fog must tint distant character blue: unfogged={unfogged_px:?} fogged={inline_fog_px:?}"
    );

    // 3. Fullscreen HeightFog active (skip_inline_fog = true): skips inline fog to prevent double-fogging.
    skinned.set_skip_inline_fog(true);
    assert!(skinned.skip_inline_fog());
    let (skipped_px, _) = render_skinned_hdr_center(
        &device,
        &queue,
        &mut skinned,
        &place,
        &vp,
        &fogged_lighting,
        &[],
    );
    for ch in 0..3 {
        assert!(
            (skipped_px[ch] - unfogged_px[ch]).abs() < 1e-3,
            "skip_inline_fog=true must match unfogged reference on channel {ch}: skipped={skipped_px:?} unfogged={unfogged_px:?}"
        );
    }

    let recorded = errors.lock().unwrap_or_else(|e| e.into_inner());
    assert!(recorded.is_empty(), "unexpected wgpu errors: {recorded:?}");
}

#[test]
fn wave34_pose_skinning_and_anim_tree_survive_nan_and_degenerate_inputs() {
    // 1. keys_at guards zero frames and non-finite positions cleanly.
    assert_eq!(keys_at(0.0, 0, Wrap::Loop), None);
    assert_eq!(keys_at(0.0, 0, Wrap::Clamp), None);
    assert_eq!(keys_at(f64::NAN, 10, Wrap::Loop), None);
    assert_eq!(keys_at(f64::INFINITY, 10, Wrap::Clamp), None);

    // 2. Skeleton rejects zero-norm quaternions and NaN translations with Err(Degenerate).
    let zero_quat_mesh = SkeletalMesh::new(
        vec![Bone::new(
            "Root",
            None,
            BoneTransform::new([0.0, 0.0, 0.0, 0.0], [0.0; 3]),
        )],
        vec![],
        vec![],
        vec![],
        vec![],
    );
    assert_eq!(
        Skeleton::new(&zero_quat_mesh).unwrap_err(),
        AnimError::Degenerate { bone: 0 }
    );

    let nan_trans_mesh = SkeletalMesh::new(
        vec![Bone::new(
            "Root",
            None,
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [f32::NAN, 0.0, 0.0]),
        )],
        vec![],
        vec![],
        vec![],
        vec![],
    );
    assert_eq!(
        Skeleton::new(&nan_trans_mesh).unwrap_err(),
        AnimError::Degenerate { bone: 0 }
    );

    // 3. CPU skinning rejects out-of-range bone indices, negative/NaN weights, and NaN matrices.
    let bad_bone_mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vec![SkinVertex::new(
            [1.0, 2.0, 3.0],
            [0.0, 0.0],
            0,
            vec![Influence::new(99, 1.0)],
        )],
        vec![],
        vec![],
        vec![],
    );
    assert_eq!(
        skin(&bad_bone_mesh, &[Affine::IDENTITY]),
        Err(AnimError::VertexBone { vertex: 0 })
    );

    let neg_weight_mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vec![SkinVertex::new(
            [1.0, 2.0, 3.0],
            [0.0, 0.0],
            0,
            vec![Influence::new(0, -0.5)],
        )],
        vec![],
        vec![],
        vec![],
    );
    assert_eq!(
        skin(&neg_weight_mesh, &[Affine::IDENTITY]),
        Err(AnimError::NotFinite { vertex: 0 })
    );

    let nan_weight_mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        vec![SkinVertex::new(
            [1.0, 2.0, 3.0],
            [0.0, 0.0],
            0,
            vec![Influence::new(0, f32::NAN)],
        )],
        vec![],
        vec![],
        vec![],
    );
    assert_eq!(
        skin(&nan_weight_mesh, &[Affine::IDENTITY]),
        Err(AnimError::NotFinite { vertex: 0 })
    );

    let mut nan_mat = Affine::IDENTITY;
    nan_mat.rows[0][0] = f64::NAN;
    let valid_mesh = synthetic_quad_mesh(10.0);
    assert_eq!(
        skin(&valid_mesh, &[nan_mat]),
        Err(AnimError::NotFinite { vertex: 0 })
    );
    assert!(influence_positions(&valid_mesh, &[nan_mat], 0).is_empty());

    // 4. AnimTree directional() and blend() survive NaN, Inf, negative weights, zero-norm quats,
    // and mismatched pose lengths without panicking or emitting NaN.
    let dir_nan = directional(f64::NAN, 4);
    assert_eq!(dir_nan, vec![1.0, 0.0, 0.0, 0.0]);
    let dir_inf = directional(f64::INFINITY, 4);
    assert_eq!(dir_inf, vec![1.0, 0.0, 0.0, 0.0]);

    let degen_pose = vec![
        Local::of(&BoneTransform::new([0.0, 0.0, 0.0, 0.0], [f32::NAN, 1.0, 2.0])),
        Local::of(&BoneTransform::new([f32::NAN; 4], [f32::INFINITY, 0.0, 0.0])),
    ];
    let short_pose = vec![Local::of(&BoneTransform::new(
        [0.0, 0.0, 0.0, 1.0],
        [5.0, 6.0, 7.0],
    ))];
    let blended = blend(&[
        (degen_pose.clone(), f64::NAN),
        (short_pose.clone(), -1.0),
        (short_pose, 1.0),
    ]);
    assert_eq!(blended.len(), 2);
    for l in &blended {
        assert!(l.rotation.iter().all(|c| c.is_finite()));
        assert!(l.translation.iter().all(|c| c.is_finite()));
        let norm_sq: f64 = l.rotation.iter().map(|c| c * c).sum();
        assert!((norm_sq - 1.0).abs() < 1e-6, "blended quat must be unit: {:?}", l.rotation);
    }

    // 5. Driver refuses negative/NaN dt and non-finite inputs, and survives NaN node params cleanly.
    let skel = Skeleton::new(&valid_mesh).expect("valid skeleton");
    let clip = BoundClip::new(
        "Idle",
        30.0,
        2,
        vec![Some(vec![BoneTransform::IDENTITY, BoneTransform::IDENTITY])],
    );
    let mut clips = ClipLibrary::new();
    clips.add_set("Synth", vec![ClipInfo::new(clip, 0.0, vec![])]); // zero rate_scale hazard
    let mut nodes: OrderedMap<i32, Node> = OrderedMap::new();
    nodes.insert(
        1,
        Node::new("Root", "Engine.AnimTree", Kind::Root, vec![Child::new("A", Some(2))]),
    );
    nodes.insert(
        2,
        Node::new(
            "Add",
            "Engine.AnimNodeAdditiveBlending",
            Kind::Additive {
                child2_weight: f32::NAN,
            },
            vec![Child::new("Base", Some(3)), Child::new("Delta", Some(3))],
        ),
    );
    let mut seq_params = SequenceParams::new(Some("Idle".into()), f32::NAN, true, true);
    seq_params.start_time = f32::NAN;
    seq_params.auto_start = true;
    nodes.insert(
        3,
        Node::new("Seq", "Engine.AnimNodeSequence", Kind::Sequence(seq_params), vec![]),
    );
    let tree = TreeDef::new("SynthTree", 1, nodes);

    let mut bad_inputs = Inputs::default();
    bad_inputs.speed = f32::NAN;
    assert_eq!(
        Driver::new(&tree, &clips, &skel, bad_inputs).err(),
        Some(EvalError::BadInput("speed"))
    );

    let mut driver = Driver::new(&tree, &clips, &skel, Inputs::default()).expect("Driver::new");
    assert_eq!(driver.tick(-0.1), Err(EvalError::BadStep));
    assert_eq!(driver.tick(f64::NAN), Err(EvalError::BadStep));
    driver.tick(0.05).expect("valid tick survives NaN node params");
    let locals = driver.locals().expect("locals survive zero rate_scale & NaN child2_weight");
    assert_eq!(locals.len(), 1);
    assert!(locals[0].rotation.iter().all(|c| c.is_finite()));
    assert!(locals[0].translation.iter().all(|c| c.is_finite()));
}
