//! Wave 9B #6 unit + headless GPU E2E verification suite:
//! 1. Skinned linear shadow penumbra (`anim/gpu.rs`: `rt_shadow = 0.5` -> linear `0.5` sun
//!    attenuation matching UE3 `LightAttenuationTexture` & Wave 8B terrain/CSM, NOT quadratic `0.25`);
//! 2. Alternating left/right oriented snow footprints (`ImpactDecalKind::SnowFootprint`,
//!    `VfxState::spawn_snow_footprint`) bounded inside the 64-slot decal ring buffer, oriented to
//!    walking heading, fading smoothly over ~`12 s`, with strict NaN/Inf guards;
//! 3. Claptrap volumetric eye spotlight cone (`story_actors::EyeSpotlightConeVisual` + `vfx.rs`
//!    additive volumetric beam cone rendered in Wave 8B's `post_ink_translucent` pass), tracking
//!    live `Bone_Lens` / `SkelControlLookAt` aim and cleanly suppressed when `claptrap_blinded`;
//! 4. Weapon shell ejection socket lookup (`viewmodel.rs` `eject_socket_world_position` across all
//!    6 weapon families) + bounded tumbling casings (`spawn_shell_casing`) & rising sustained-fire
//!    barrel heat smoke (`spawn_barrel_heat_smoke`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All fixtures are 100% synthetic (`AGENTS.md` rule 9).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::skeletal_lods::{NativeSkeletalMesh, SkeletalSocket};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::anim::gpu::{SkinnedMaterialSpec, SkinnedMesh};
use ow_host::camera::FlyCamera;
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::frame::{Affine, Mat4, Placement, ToEngine};
use ow_host::loadout::WeaponFamily;
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::postprocess::InventoryBackdropParams;
use ow_host::render::{DEPTH_FORMAT, FogParams, Lighting, ScenePassHooks, SceneRenderer};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::sim::{Simulation, ViewPose};
use ow_host::story_actors::{
    EyeSpotlightConeVisual, StoryActorDrawInstance, StoryActorLayer,
};
use ow_host::vfx::{
    ImpactDecalKind, MAX_CASINGS, MAX_COMBAT_ALPHA_PARTICLES, MAX_IMPACT_DECALS,
    SHOTGUN_HULL_COLOR, SNOW_FOOTPRINT_LIFETIME_SEC, SNOW_FOOTPRINT_STANCE_HALF_WIDTH_UU,
    VFX_VERTEX_BYTES, VfxRenderer, VfxState, build_eye_spotlight_cone_vertices,
    build_impact_decal_vertices, build_vfx_vertices,
};
use ow_host::viewmodel::{
    LoadoutVisuals, WeaponVisualSlot, eject_fallback_local_offset,
    native_skeletal_weapon_to_assembled,
};

type ValidationErrors = Arc<Mutex<Vec<String>>>;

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
    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wave9_footprints_casings_eye_e2e"),
        required_features,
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
        label: Some("wave9 rgba readback"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave9 copy rgba"),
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

fn create_color_and_depth(
    device: &wgpu::Device,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Texture, wgpu::TextureView) {
    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9 color"),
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
        label: Some("wave9 depth"),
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

/// Orthographic light-space VP projecting world `(x, y, z)` looking from `-X` toward `+X`:
/// - NDC X = `y / half_ext`
/// - NDC Y = `(z - z_center) / half_ext`
/// - NDC Z = `(x - x_near) / (x_far - x_near)` in `[0, 1]`
fn ortho_light_vp_from_neg_x(x_near: f32, x_far: f32, half_ext: f32, z_center: f32) -> Mat4 {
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
        vec!["Mat_Wave9_Quad".into()],
    )
}

/// Synthetic Claptrap skeleton with `Root -> Bone_Body -> Bone_Lens` and a dedicated eye lens
/// section (`Mati_ClapTrapLensScripted`) so `locate_claptrap_eye_anchor` and `SkelControlLookAt`
/// both bind cleanly.
fn synthetic_claptrap_mesh() -> SkeletalMesh {
    let id = [0.0_f32, 0.0, 0.0, 1.0];
    let bones = vec![
        Bone::new("Root", None, BoneTransform::new(id, [0.0, 0.0, 0.0])),
        Bone::new("Bone_Body", Some(0), BoneTransform::new(id, [0.0, 0.0, 50.0])),
        Bone::new("Bone_Lens", Some(1), BoneTransform::new(id, [12.0, 0.0, 38.0])),
    ];
    let body_inf = vec![Influence::new(1, 1.0)];
    let lens_inf = vec![Influence::new(2, 1.0)];
    // Body quad at X=0, Z in 20..80; Lens quad at X=14, Z in 84..92 facing +X.
    let vertices = vec![
        // Body (section 0)
        SkinVertex::new([0.0, -15.0, 20.0], [0.0, 1.0], 0, body_inf.clone()),
        SkinVertex::new([0.0, 15.0, 20.0], [1.0, 1.0], 1, body_inf.clone()),
        SkinVertex::new([0.0, 15.0, 80.0], [1.0, 0.0], 2, body_inf.clone()),
        SkinVertex::new([0.0, -15.0, 80.0], [0.0, 0.0], 3, body_inf),
        // Eye lens (section 1)
        SkinVertex::new([14.0, -4.0, 84.0], [0.0, 1.0], 4, lens_inf.clone()),
        SkinVertex::new([14.0, 4.0, 84.0], [1.0, 1.0], 5, lens_inf.clone()),
        SkinVertex::new([14.0, 4.0, 92.0], [1.0, 0.0], 6, lens_inf.clone()),
        SkinVertex::new([14.0, -4.0, 92.0], [0.0, 0.0], 7, lens_inf),
    ];
    SkeletalMesh::new(
        bones,
        vertices,
        vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
        vec![SkinSection::new(0, 0, 2), SkinSection::new(1, 6, 2)],
        vec![
            "Mati_ClapTrapBody".into(),
            "Mati_ClapTrapLensScripted".into(),
        ],
    )
}

fn synthetic_weapon_slot(
    family: WeaponFamily,
    sockets: Vec<SkeletalSocket>,
) -> WeaponVisualSlot {
    let id = [0.0_f32, 0.0, 0.0, 1.0];
    let mesh = SkeletalMesh::new(
        vec![Bone::new("Body", None, BoneTransform::new(id, [0.0; 3]))],
        vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([0.0, -1.0, 0.0], [0.0, 1.0], 0, vec![Influence::new(0, 1.0)]),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat_SynthWeapon".into()],
    );
    let native = NativeSkeletalMesh::new(
        mesh,
        vec![[0.0, 0.0, 1.0]; 3],
        vec!["Mat_SynthWeapon".into()],
        sockets,
        [0.0; 3],
        [10.0; 3],
    );
    let assembled = native_skeletal_weapon_to_assembled(&native).expect("assembled weapon");
    WeaponVisualSlot::from_assembled("Synth Test Weapon", family, assembled, Vec::new())
        .expect("WeaponVisualSlot::from_assembled")
}

fn unpack_vertex(bytes: &[u8], vertex_idx: usize) -> ([f32; 3], [f32; 2], [f32; 4], [f32; 2]) {
    let o = vertex_idx * VFX_VERTEX_BYTES;
    let f = |i: usize| f32::from_le_bytes(bytes[o + i * 4..o + i * 4 + 4].try_into().unwrap());
    (
        [f(0), f(1), f(2)],
        [f(3), f(4)],
        [f(5), f(6), f(7), f(8)],
        [f(9), f(10)],
    )
}

// =================================================================================================
// 1. Skinned Linear Shadow Penumbra Fix (anim/gpu.rs): rt_shadow = 0.5 -> linear 0.5 attenuation
// =================================================================================================

#[test]
fn skinned_shadow_penumbra_is_linear_half_at_rt_shadow_0_5_gpu() {
    let (device, queue, errors) = request_test_gpu();
    // Linear Rgba8Unorm target so readback bytes directly measure linear radiance!
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (w, h) = (64, 64);

    // Build a 2x2 Depth32Float shadow map where left texel (x=0) is occluded (depth=0.2) and
    // right texel (x=1) is unoccluded (depth=1.0). Sampling at exact UV.x = 0.5 with linear
    // hardware depth comparison and texel=0.0 yields rt_shadow == 0.500!
    let make_shadow_map = |left_depth: f32, right_depth: f32| -> (wgpu::Texture, wgpu::TextureView) {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wave9 2x2 shadow depth"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let mut enc = device.create_command_encoder(&Default::default());
        // Clear whole 2x2 to right_depth, then scissor-clear left half (x=0..1) to left_depth.
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("init shadow clear"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(right_depth),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            // Draw a depth-only quad into left column if left_depth != right_depth.
            if (left_depth - right_depth).abs() > 1e-4 {
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("wave9 left half depth writer"),
                    source: wgpu::ShaderSource::Wgsl(
                        r#"
                        @vertex
                        fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
                            var pts = array<vec2<f32>, 6>(
                                vec2<f32>(-1.0, -1.0),
                                vec2<f32>( 0.0, -1.0),
                                vec2<f32>( 0.0,  1.0),
                                vec2<f32>(-1.0, -1.0),
                                vec2<f32>( 0.0,  1.0),
                                vec2<f32>(-1.0,  1.0),
                            );
                            let p = pts[idx];
                            return vec4<f32>(p.x, p.y, 0.2, 1.0);
                        }
                        "#
                        .into(),
                    ),
                });
                let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("wave9 depth pl"),
                    bind_group_layouts: &[],
                    immediate_size: 0,
                });
                let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("wave9 depth pipe"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Always),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: None,
                    multiview_mask: None,
                    cache: None,
                });
                pass.set_pipeline(&pipe);
                pass.draw(0..6, 0..1);
            }
        }
        queue.submit([enc.finish()]);
        (tex, view)
    };

    let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("wave9 linear cmp sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });

    let (_lit_tex, lit_view) = make_shadow_map(1.0, 1.0);
    let (_half_tex, half_view) = make_shadow_map(0.2, 1.0);

    let mesh = synthetic_quad_mesh(40.0);
    let mut spec = SkinnedMaterialSpec::flat([0.8, 0.8, 0.8]);
    spec.ink_strength = 0.0;
    spec.specular_intensity = 0.0;
    spec.rim_strength = 0.0;
    let mut skinned = SkinnedMesh::new_with_specs(
        &device,
        &queue,
        format,
        &mesh,
        Some(&[[-1.0, 0.0, 0.0]; 4]),
        &[spec],
    )
    .expect("SkinnedMesh::new_with_specs");

    // Place quad at X = 120, Y = 0, Z = 50 -> center maps to shadow UV = (0.5, 0.5), Z = 0.5!
    let world_mat = Placement::new([120.0, 0.0, 50.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let vp = FlyCamera::at([0.0, 0.0, 50.0], Rotator::default())
        .view_projection(w, h)
        .unwrap();
    let shadow_vp = ortho_light_vp_from_neg_x(20.0, 220.0, 100.0, 50.0);

    // Pure directional sun, zero sky ambient, exposure 1.0 so output = albedo * sun_shadow_vis.
    let mut lighting = Lighting::viewer();
    lighting.sun_direction = [-1.0, 0.0, 0.0];
    lighting.sun = [1.0, 1.0, 1.0];
    lighting.sky_upper = [0.0, 0.0, 0.0];
    lighting.sky_lower = [0.0, 0.0, 0.0];
    lighting.exposure = 1.0;
    lighting.fog = FogParams::disabled();

    let mut render_center_linear =
        |shadow_view: &wgpu::TextureView, shadow_strength: f32| -> f32 {
            let (color_tex, color_view, _depth_tex, depth_view) =
                create_color_and_depth(&device, w, h, format);
            // texel = 0.0 so all 9 PCF taps hit exact UV (0.5, 0.5) -> exact hardware linear 0.5.
            skinned.set_directional_shadow_map(&device, shadow_view, &shadow_sampler);
            skinned.set_directional_shadow(shadow_vp, [shadow_strength, 0.001, 0.0, 1.0]);
            let mut enc = device.create_command_encoder(&Default::default());
            skinned
                .skin(&queue, &mut enc, &[Mat4::IDENTITY], &world_mat)
                .unwrap();
            skinned.set_view(&queue, &vp, &lighting);
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("wave9 linear shadow test"),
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
            let rgba = readback_rgba8(&device, &queue, &color_tex, w, h);
            // Average the 2x2 center pixels symmetrically straddling x=31.5/32.5 (Y=0).
            let sample = |x: u32, y: u32| -> f32 {
                let i = ((y * w + x) * 4) as usize;
                f32::from(rgba[i]) / 255.0
            };
            0.25 * (sample(w / 2 - 1, h / 2)
                + sample(w / 2, h / 2)
                + sample(w / 2 - 1, h / 2 - 1)
                + sample(w / 2, h / 2 - 1))
        };

    let full_lit = render_center_linear(&lit_view, 1.0);
    let half_penumbra_s1 = render_center_linear(&half_view, 1.0);
    let half_penumbra_s05 = render_center_linear(&half_view, 0.5);

    assert!(
        full_lit > 0.70,
        "full lit quad expected ~0.8 linear radiance, got {full_lit:?}"
    );
    let ratio_s1 = half_penumbra_s1 / full_lit;
    let ratio_s05 = half_penumbra_s05 / full_lit;
    assert!(
        (ratio_s1 - 0.50).abs() < 0.08,
        "rt_shadow=0.5 with strength=1.0 must produce linear 0.50 attenuation (not 0.25): ratio={ratio_s1:?} (full={full_lit:?}, half={half_penumbra_s1:?})"
    );
    assert!(
        (ratio_s05 - 0.75).abs() < 0.08,
        "rt_shadow=0.5 with strength=0.5 must produce linear 0.75 attenuation (not 0.625): ratio={ratio_s05:?} (full={full_lit:?}, half={half_penumbra_s05:?})"
    );
    assert_no_gpu_errors(&errors);
}

// =================================================================================================
// 2. Snow Footprints: alternating L/R heading orientation, ring cap, 12 s fade, NaN/Inf guards + GPU
// =================================================================================================

#[test]
fn snow_footprints_orient_alternate_stay_bounded_and_fade_over_12s() {
    let mut state = VfxState::new();

    // Strict NaN / Inf guards reject invalid inputs without mutating state.
    assert!(!state.spawn_snow_footprint([f32::NAN, 0.0, 0.0], 0.0, true));
    assert!(!state.spawn_snow_footprint([0.0, f32::INFINITY, 0.0], 0.0, false));
    assert!(!state.spawn_snow_footprint([0.0, 0.0, f32::NEG_INFINITY], 0.0, true));
    assert!(!state.spawn_snow_footprint([0.0, 0.0, 0.0], f32::NAN, true));
    assert!(!state.spawn_snow_footprint([0.0, 0.0, 0.0], f32::INFINITY, false));
    assert_eq!(state.budget_snapshot().impact_decals, 0);

    // Spawn alternating left & right footprints walking along +X (yaw = 0.0).
    let base = [100.0_f32, 200.0, 10.0];
    assert!(state.spawn_snow_footprint(base, 0.0, true));
    assert!(state.spawn_snow_footprint(base, 0.0, false));
    assert_eq!(state.budget_snapshot().impact_decals, 2);

    let (bytes, quads) = build_impact_decal_vertices(&state);
    assert_eq!(quads, 2);
    assert_eq!(bytes.len(), 2 * 4 * VFX_VERTEX_BYTES);

    // Quad 0 = left foot (offset -Y in UE3 left-handed frame), Quad 1 = right foot (+Y).
    let quad_center = |q: usize| -> [f32; 3] {
        let mut sum = [0.0_f32; 3];
        for v in 0..4 {
            let (p, _, _, _) = unpack_vertex(&bytes, q * 4 + v);
            for k in 0..3 {
                sum[k] += p[k] * 0.25;
            }
        }
        sum
    };
    let left_c = quad_center(0);
    let right_c = quad_center(1);
    assert!(
        (left_c[1] - (base[1] - SNOW_FOOTPRINT_STANCE_HALF_WIDTH_UU)).abs() < 1e-3,
        "left footprint at yaw=0 must shift -Y by stance half-width, got {left_c:?}"
    );
    assert!(
        (right_c[1] - (base[1] + SNOW_FOOTPRINT_STANCE_HALF_WIDTH_UU)).abs() < 1e-3,
        "right footprint at yaw=0 must shift +Y by stance half-width, got {right_c:?}"
    );

    // Verify +uv.y corner direction points along +X heading (cos(0)=1, sin(0)=0) and chirality flips.
    let (v0_p, _, v0_col, v0_style) = unpack_vertex(&bytes, 0); // uv (-1, -1)
    let (v3_p, _, _, _) = unpack_vertex(&bytes, 3); // uv (-1, +1)
    let (_, _, _, r_style) = unpack_vertex(&bytes, 4);
    assert!((v0_style[0] - 30.0).abs() < 1e-4, "expected SHAPE_DECAL_SNOW_FOOTPRINT=30");
    assert!(v0_style[1] > 0.0 && r_style[1] < 0.0, "left/right chirality must have opposite signs");
    assert!(
        (v3_p[0] - v0_p[0]) > 20.0 && (v3_p[1] - v0_p[1]).abs() < 1e-3,
        "at yaw=0, +uv.y boot axis must point along +X: v0={v0_p:?} v3={v3_p:?}"
    );

    // Check rotated heading yaw = +PI/2 (+Y forward -> +uv.y points along +Y, left shifts +X).
    let mut rot_state = VfxState::new();
    let yaw_y = std::f32::consts::FRAC_PI_2;
    assert!(rot_state.spawn_snow_footprint(base, yaw_y, true));
    let (rot_bytes, rot_quads) = build_impact_decal_vertices(&rot_state);
    assert_eq!(rot_quads, 1);
    let (rv0, _, _, _) = unpack_vertex(&rot_bytes, 0);
    let (rv3, _, _, _) = unpack_vertex(&rot_bytes, 3);
    assert!(
        (rv3[1] - rv0[1]) > 20.0 && (rv3[0] - rv0[0]).abs() < 1e-2,
        "at yaw=PI/2, +uv.y boot axis must point along +Y: rv0={rv0:?} rv3={rv3:?}"
    );

    // Smooth monotonic fade over 12.0 s lifetime and complete expiry after 12 s.
    let alpha0 = v0_col[3];
    state.step(4.0);
    let (b4, q4) = build_impact_decal_vertices(&state);
    assert_eq!(q4, 2);
    let alpha4 = unpack_vertex(&b4, 0).2[3];
    state.step(4.0); // t = 8.0 s
    let (b8, q8) = build_impact_decal_vertices(&state);
    assert_eq!(q8, 2);
    let alpha8 = unpack_vertex(&b8, 0).2[3];
    state.step(3.5); // t = 11.5 s
    let (b11, q11) = build_impact_decal_vertices(&state);
    assert_eq!(q11, 2);
    let alpha11 = unpack_vertex(&b11, 0).2[3];
    assert!(
        alpha0 > alpha4 && alpha4 > alpha8 && alpha8 > alpha11 && alpha11 > 0.0,
        "footprint alpha must fade monotonically over 12 s: a0={alpha0} a4={alpha4} a8={alpha8} a11={alpha11}"
    );
    state.step(SNOW_FOOTPRINT_LIFETIME_SEC - 11.0); // t = 12.5 s -> expired
    assert_eq!(state.budget_snapshot().impact_decals, 0);
    assert_eq!(build_impact_decal_vertices(&state).1, 0);

    // Bounded ring cap check: spawning 200 footprints stays strictly <= MAX_IMPACT_DECALS (64).
    for i in 0..200u32 {
        assert!(state.spawn_snow_footprint(
            [i as f32 * 18.0, 0.0, 0.0],
            0.0,
            i % 2 == 0,
        ));
    }
    assert_eq!(state.budget_snapshot().impact_decals, MAX_IMPACT_DECALS);
    assert_eq!(build_impact_decal_vertices(&state).1, MAX_IMPACT_DECALS);

    // Direct ImpactDecalKind::SnowFootprint via spawn_impact_decal also uses 12 s lifetime.
    state.clear();
    assert!(state.spawn_impact_decal(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        10.0,
        ImpactDecalKind::SnowFootprint,
    ));
    state.step(11.5);
    assert_eq!(state.budget_snapshot().impact_decals, 1);
    state.step(0.6);
    assert_eq!(state.budget_snapshot().impact_decals, 0);
}

#[test]
fn snow_footprint_renders_tinted_indent_and_clears_after_fade_gpu() {
    let (device, queue, errors) = request_test_gpu();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let (w, h) = (64, 64);

    // Overhead camera at Z=80 looking straight down (-Z) onto ground Z=0.
    let cam = FlyCamera::at([0.0, 0.0, 80.0], Rotator::new(-16384, 0, 0));
    let vp = cam.view_projection(w, h).unwrap();

    let mut renderer = VfxRenderer::new(&device, format).expect("VfxRenderer::new");
    let mut state = VfxState::new();
    assert!(state.spawn_snow_footprint([0.0, 0.0, 0.0], 0.0, true));
    assert!(state.spawn_snow_footprint([0.0, 0.0, 0.0], 0.0, false));

    let render_over_snow = |renderer: &mut VfxRenderer, state: &VfxState| -> Vec<u8> {
        let (color_tex, color_view, _depth_tex, depth_view) =
            create_color_and_depth(&device, w, h, format);
        renderer
            .update(&queue, &vp, [0.0, 0.0, 80.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], state)
            .expect("vfx update");
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wave9 snow footprint pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.90,
                            g: 0.94,
                            b: 0.98,
                            a: 1.0,
                        }),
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
            renderer.draw(&mut pass);
        }
        queue.submit([enc.finish()]);
        readback_rgba8(&device, &queue, &color_tex, w, h)
    };

    let fresh = render_over_snow(&mut renderer, &state);
    // Find darkest footprint pixel (subtly darkened snow-blue indent compared to pure snow clear).
    let mut min_r = 255u8;
    let mut min_px = [255u8; 3];
    for px in fresh.chunks_exact(4) {
        if px[0] < min_r {
            min_r = px[0];
            min_px = [px[0], px[1], px[2]];
        }
    }
    assert!(
        min_px[0] < 235 && min_px[2] >= min_px[0],
        "fresh snow footprint must visibly indent bright snow with snow-blue tint: min_px={min_px:?}"
    );

    state.step(12.5);
    let faded = render_over_snow(&mut renderer, &state);
    let faded_min_r = faded.chunks_exact(4).map(|p| p[0]).min().unwrap_or(0);
    assert!(
        faded_min_r > min_px[0] + 10,
        "after 12.5 s snow footprints must expire cleanly: fresh_min_r={} faded_min_r={}",
        min_px[0],
        faded_min_r
    );
    assert_no_gpu_errors(&errors);
}

// =================================================================================================
// 3. Claptrap Volumetric Eye Spotlight Cone: Bone_Lens aim, blind suppression, post_ink_translucent
// =================================================================================================

#[test]
fn claptrap_eye_spotlight_cone_tracks_look_at_and_suppresses_when_blinded() {
    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        synthetic_claptrap_mesh(),
        DetMap::new(),
        DetMap::new(),
        0.0,
    ));

    let claptrap = StoryActorDrawInstance::new(
        "claptrap_hero",
        StoryActorArchetype::Claptrap,
        [0.0, 0.0, 0.0],
        0.0,
    );

    // 1. Unblinded Claptrap emits exactly 1 finite forward optic spotlight cone along +X.
    let _ = layer.evaluate_cpu_frame(&[claptrap.clone()], Some(0.016));
    let cones = layer.active_eye_spotlight_cones();
    assert_eq!(cones.len(), 1, "unblinded Claptrap must emit 1 eye spotlight cone");
    let c0 = cones[0];
    assert!(c0.is_valid());
    assert!(
        c0.forward[0] > 0.95 && c0.forward[1].abs() < 0.1 && c0.forward[2].abs() < 0.1,
        "neutral unblinded Claptrap cone must point along +X, got {:?}",
        c0.forward
    );

    // 2. Setting a look-at target above & to the right tilts live Bone_Lens cone aim toward +Y/+Z.
    layer.set_actor_look_at_target("claptrap_hero", Some([140.0, 90.0, 165.0]));
    for _ in 0..30 {
        let _ = layer.evaluate_cpu_frame(&[claptrap.clone()], Some(0.05));
    }
    let aimed_cones = layer.active_eye_spotlight_cones();
    assert_eq!(aimed_cones.len(), 1);
    let aimed = aimed_cones[0];
    assert!(aimed.is_valid());
    assert!(
        aimed.forward[1] > 0.15 && aimed.forward[2] > 0.15,
        "SkelControlLookAt must aim Claptrap's eye spotlight cone toward +Y/+Z target, got {:?}",
        aimed.forward
    );

    // 3. Blinding Claptrap (Eye-Rip `claptrap_blinded == true`) cleanly suppresses the cone to 0!
    layer.set_claptrap_blinded(true);
    let _ = layer.evaluate_cpu_frame(&[claptrap.clone()], Some(0.016));
    assert_eq!(
        layer.active_eye_spotlight_cones().len(),
        0,
        "claptrap_blinded == true must emit 0 eye spotlight cones"
    );

    // 4. Unblinding restores the cone; BlindIdle role also suppresses it.
    layer.set_claptrap_blinded(false);
    let mut blind_role = claptrap.clone();
    blind_role.anim_role = StoryAnimRole::BlindIdle;
    let _ = layer.evaluate_cpu_frame(&[blind_role], Some(0.016));
    assert_eq!(
        layer.active_eye_spotlight_cones().len(),
        0,
        "BlindIdle role must suppress eye spotlight cone"
    );
    let _ = layer.evaluate_cpu_frame(&[claptrap], Some(0.016));
    assert_eq!(
        layer.active_eye_spotlight_cones().len(),
        1,
        "unblinded Idle Claptrap must restore eye spotlight cone"
    );

    // 5. Invalid/NaN/Inf cones are rejected cleanly by build_eye_spotlight_cone_vertices.
    let bad_cones = [
        EyeSpotlightConeVisual {
            origin: [f32::NAN, 0.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            length_uu: 120.0,
            half_angle_rad: 0.24,
            color_rgba: [0.2, 0.9, 1.2, 0.25],
        },
        EyeSpotlightConeVisual {
            origin: [0.0; 3],
            forward: [0.0; 3],
            length_uu: 120.0,
            half_angle_rad: 0.24,
            color_rgba: [0.2, 0.9, 1.2, 0.25],
        },
        EyeSpotlightConeVisual {
            origin: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            length_uu: -10.0,
            half_angle_rad: 0.24,
            color_rgba: [0.2, 0.9, 1.2, 0.25],
        },
        EyeSpotlightConeVisual {
            origin: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            length_uu: 120.0,
            half_angle_rad: 2.0,
            color_rgba: [0.2, 0.9, 1.2, 0.25],
        },
    ];
    let (bad_bytes, bad_quads) = build_eye_spotlight_cone_vertices(
        [0.0, -100.0, 50.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        &bad_cones,
    )
    .expect("valid camera vectors");
    assert_eq!(bad_quads, 0);
    assert!(bad_bytes.is_empty());
}

#[test]
fn claptrap_eye_spotlight_cone_renders_in_post_ink_translucent_unfogged_and_uninked_gpu() {
    let (device, queue, errors) = request_test_gpu();
    let size = (96u32, 96u32);
    let cam = FlyCamera::at([0.0, 0.0, 88.0], Rotator::default());
    let vp = cam.view_projection(size.0, size.1).unwrap();

    // Dense HeightFog + EdgeApply ink sky (same Wave 8B post_ink_translucent contract).
    let mut fog = FogParams::disabled();
    fog.color = [0.03, 0.05, 0.09];
    fog.start = 0.0;
    fog.end = 1_500.0;
    fog.max_opacity = 0.94;
    fog.height = 10_000.0;
    fog.height_falloff = 0.0001;
    fog.density = 0.005;
    fog.is_slab = true;
    fog.extinction_distance = 100_000.0;
    let mut lighting = Lighting::viewer().with_fog(fog);
    lighting.sun = [1.0, 0.95, 0.90];
    lighting.sun_direction = [0.3, 0.2, 0.9];

    let scene = Scene::empty("SynthWave9_P", SceneAssets::new(PathBuf::new()));
    let plan = DrawPlan::build(&scene);
    let mut none_tex = |_: &str| -> Result<ow_assets::texture::TextureAsset, String> {
        Err("no tex".into())
    };
    let mut scene_renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        lighting,
        &mut none_tex,
    )
    .expect("SceneRenderer::new");
    let mut vfx_renderer =
        VfxRenderer::new(&device, wgpu::TextureFormat::Rgba16Float).expect("VfxRenderer::new");

    let mut actor_layer = StoryActorLayer::new();
    assert!(actor_layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        synthetic_claptrap_mesh(),
        DetMap::new(),
        DetMap::new(),
        0.0,
    ));
    // Place Claptrap to the left of center looking right (+Y) across the camera center ray!
    let claptrap = StoryActorDrawInstance::new(
        "claptrap_beam",
        StoryActorArchetype::Claptrap,
        [180.0, -70.0, 0.0],
        std::f32::consts::FRAC_PI_2,
    );

    let mut render_scene = |blinded: bool| -> (Vec<u8>, usize) {
        actor_layer.set_claptrap_blinded(blinded);
        let _ = actor_layer.evaluate_cpu_frame(&[claptrap.clone()], Some(0.016));
        let cones = actor_layer.active_eye_spotlight_cones().to_vec();
        let empty_vfx = VfxState::new();
        vfx_renderer
            .update_with_ambient_actor_fx_and_cones(
                &queue,
                &vp,
                [0.0, 0.0, 88.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                &empty_vfx,
                None,
                &[],
                &[],
                &cones,
            )
            .expect("vfx update with cones");
        let staged = vfx_renderer.active_eye_cone_quad_count();

        let (target, view, _dtex, _dview) =
            create_color_and_depth(&device, size.0, size.1, wgpu::TextureFormat::Rgba8UnormSrgb);
        let mut enc = device.create_command_encoder(&Default::default());
        let mut post_ink = |pass: &mut wgpu::RenderPass<'_>| {
            vfx_renderer.draw(pass);
        };
        scene_renderer.encode_with_hooks(
            &device,
            &queue,
            &mut enc,
            &view,
            size,
            &vp,
            [0.0, 0.0, 88.0],
            InventoryBackdropParams::disabled(),
            ScenePassHooks {
                post_ink_translucent: Some(&mut post_ink),
                ..ScenePassHooks::default()
            },
        );
        queue.submit([enc.finish()]);
        (readback_rgba8(&device, &queue, &target, size.0, size.1), staged)
    };

    let (unblinded_rgba, unblinded_quads) = render_scene(false);
    let (blinded_rgba, blinded_quads) = render_scene(true);
    assert_eq!(unblinded_quads, 1, "unblinded Claptrap must stage 1 spotlight cone quad");
    assert_eq!(blinded_quads, 0, "blinded Claptrap must stage 0 spotlight cone quads");

    // Compare total cyan/green brightness across the frame: unblinded beam adds luminous cyan
    // energy in post_ink_translucent without getting crushed by fog or darkened by black ink.
    let sum_channel = |buf: &[u8], ch: usize| -> u64 {
        buf.chunks_exact(4).map(|p| u64::from(p[ch])).sum()
    };
    let lit_g = sum_channel(&unblinded_rgba, 1);
    let lit_b = sum_channel(&unblinded_rgba, 2);
    let blind_g = sum_channel(&blinded_rgba, 1);
    let blind_b = sum_channel(&blinded_rgba, 2);
    assert!(
        lit_b > blind_b + 200 && lit_g > blind_g + 100,
        "unblinded eye spotlight cone must add visible cyan glow in post_ink_translucent: lit=(G:{lit_g}, B:{lit_b}) blind=(G:{blind_g}, B:{blind_b})"
    );
    assert_no_gpu_errors(&errors);
}

// =================================================================================================
// 4. Weapon Ejection Socket Lookup + Shell Casings & Barrel Heat Smoke across all 6 Weapon Families
// =================================================================================================

#[test]
fn eject_socket_lookup_and_fallback_work_for_all_6_weapon_families() {
    let world = Placement::new([100.0, 50.0, 80.0], Rotator::new(0, 16384, 0), 1.0, [1.0; 3])
        .affine()
        .unwrap();

    // 1. Cooked "Shell" / "*_Shell" socket resolves accurately.
    let cooked_shell = synthetic_weapon_slot(
        WeaponFamily::Pistol,
        vec![SkeletalSocket::new(
            "Pistol_Body_Bandit_Shell",
            "Body",
            [4.5, -7.0, 3.0],
            Rotator::default(),
            [1.0; 3],
        )],
    );
    assert!(
        cooked_shell.find_eject_socket().is_some(),
        "cooked Pistol_Body_Bandit_Shell socket must resolve"
    );
    let pos_shell = cooked_shell
        .eject_socket_world_position(&world)
        .expect("cooked shell world pos");
    // +90 deg yaw maps local (4.5, -7.0, 3.0) -> world (+7.0, +4.5, +3.0) relative to [100, 50, 80].
    assert!(
        (pos_shell[0] - 107.0).abs() < 1e-2
            && (pos_shell[1] - 54.5).abs() < 1e-2
            && (pos_shell[2] - 83.0).abs() < 1e-2,
        "cooked Shell socket world pos mismatch: {pos_shell:?}"
    );

    // 2. Cooked "Eject" socket resolves accurately and ignores "Muzzle".
    let cooked_eject = synthetic_weapon_slot(
        WeaponFamily::AssaultRifle,
        vec![
            SkeletalSocket::new("Muzzle", "Body", [0.0, -32.0, 2.0], Rotator::default(), [1.0; 3]),
            SkeletalSocket::new("Eject", "Body", [5.0, -11.0, 4.0], Rotator::default(), [1.0; 3]),
        ],
    );
    let eject_sock = cooked_eject.find_eject_socket().expect("Eject socket");
    assert_eq!(eject_sock.socket.socket_name, "Eject");
    let pos_eject = cooked_eject.eject_socket_world_position(&world).unwrap();
    assert!((pos_eject[0] - 111.0).abs() < 1e-2 && (pos_eject[1] - 55.0).abs() < 1e-2);

    // 3. Socketless fallback handles all 6 weapon families cleanly and rejects NaN/Inf world affine.
    let families = [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::Shotgun,
        WeaponFamily::AssaultRifle,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ];
    let bad_world = Affine {
        rows: world.rows,
        translation: [f64::NAN, 0.0, 0.0],
    };
    let make_view = |eye: [f32; 3]| -> ViewPose {
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 64.0], Rotator::default());
        let mut sim = PlayWorld::new(
            CollisionWorld::new(Vec::new()),
            mover,
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        let snap = sim.step(&[], Duration::ZERO).expect("initial playworld step");
        let mut view = snap.view.expect("view pose");
        view.eye = eye;
        view.rotation = Rotator::default();
        view
    };
    let view = make_view([10.0, 20.0, 64.0]);
    let bad_view = make_view([f32::INFINITY, 0.0, 0.0]);

    for family in families {
        let slot = synthetic_weapon_slot(family, Vec::new());
        assert!(slot.find_eject_socket().is_none());
        let fallback_pos = slot
            .eject_socket_world_position(&world)
            .expect("socketless fallback must succeed");
        let expected_local = eject_fallback_local_offset(family);
        let expected_world = world.point(expected_local.map(f64::from));
        for k in 0..3 {
            assert!(
                (f64::from(fallback_pos[k]) - expected_world[k]).abs() < 1e-3,
                "fallback mismatch for {family:?} axis {k}: got {fallback_pos:?} expected {expected_world:?}"
            );
        }
        assert!(
            slot.eject_socket_world_position(&bad_world).is_none(),
            "non-finite weapon_world must return None for {family:?}"
        );

        let vis = LoadoutVisuals::new(vec![Some(slot)]);
        let cam_fallback = vis
            .eject_socket_world_position(&view)
            .expect("LoadoutVisuals fallback must succeed");
        assert!(cam_fallback.iter().all(|c| c.is_finite()));
        assert!(
            vis.eject_socket_world_position(&bad_view).is_none(),
            "non-finite ViewPose eye must return None"
        );
    }
}

#[test]
fn shell_casing_and_barrel_heat_smoke_spawners_cover_all_6_families_bounds_and_nan_guards() {
    let mut state = VfxState::new();

    // Strict NaN / Inf / <=0 guards.
    assert!(!state.spawn_shell_casing([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], WeaponFamily::Pistol));
    assert!(!state.spawn_shell_casing([0.0; 3], [0.0, f32::INFINITY, 0.0], WeaponFamily::Shotgun));
    assert!(!state.spawn_barrel_heat_smoke([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], 0.8));
    assert!(!state.spawn_barrel_heat_smoke([0.0; 3], [f32::NEG_INFINITY, 0.0, 0.0], 0.8));
    assert!(!state.spawn_barrel_heat_smoke([0.0; 3], [1.0, 0.0, 0.0], 0.0));
    assert!(!state.spawn_barrel_heat_smoke([0.0; 3], [1.0, 0.0, 0.0], -0.4));
    assert!(!state.spawn_barrel_heat_smoke([0.0; 3], [1.0, 0.0, 0.0], f32::NAN));
    assert!(state.is_empty());

    // All 5 shell-ejecting weapon families produce tumbling casings; Shotgun uses crimson hull tint.
    for family in [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::SniperRifle,
    ] {
        state.clear();
        assert!(state.spawn_shell_casing([50.0, 10.0, 60.0], [1.0, 0.0, 0.0], family));
        assert_eq!(state.budget_snapshot().casings, 1, "{family:?} must spawn 1 casing");
        let (b0, q0) = build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state)
            .unwrap();
        assert_eq!(q0, 1);
        let (_, _, col, style0) = unpack_vertex(&b0, 0);
        assert!((style0[0] - 8.0).abs() < 1e-4, "expected SHAPE_CASING=8");
        assert!(col[0] > col[2] && col[1] > col[2], "{family:?} brass casing must be warm gold");
        state.step(0.05);
        let (b1, _) = build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state)
            .unwrap();
        let (_, _, _, style1) = unpack_vertex(&b1, 0);
        assert!(
            (style1[1] - style0[1]).abs() > 0.2,
            "{family:?} casing must visibly tumble over 0.05 s"
        );
    }

    // Shotgun emits red/crimson shotgun hull.
    state.clear();
    assert!(state.spawn_shell_casing([50.0, 10.0, 60.0], [1.0, 0.0, 0.0], WeaponFamily::Shotgun));
    assert_eq!(state.budget_snapshot().casings, 1);
    let (sg_bytes, sg_quads) =
        build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state).unwrap();
    assert_eq!(sg_quads, 1);
    let (_, _, sg_col, _) = unpack_vertex(&sg_bytes, 0);
    assert!(
        (sg_col[0] - SHOTGUN_HULL_COLOR[0]).abs() < 1e-3 && sg_col[0] > sg_col[1] * 4.0,
        "shotgun hull must use crimson SHOTGUN_HULL_COLOR, got {sg_col:?}"
    );

    // Launcher vents rear exhaust smoke (combat alpha) rather than brass casings.
    state.clear();
    assert!(state.spawn_shell_casing([50.0, 10.0, 60.0], [1.0, 0.0, 0.0], WeaponFamily::Launcher));
    assert_eq!(state.budget_snapshot().casings, 0);
    assert_eq!(state.budget_snapshot().combat_alpha_particles, 1);

    // Sustained-fire barrel heat smoke scales wisp count with heat intensity and rises smoothly.
    state.clear();
    assert!(state.spawn_barrel_heat_smoke([60.0, 0.0, 60.0], [1.0, 0.0, 0.0], 0.30));
    assert_eq!(state.budget_snapshot().combat_alpha_particles, 1);
    assert!(state.spawn_barrel_heat_smoke([60.0, 0.0, 60.0], [1.0, 0.0, 0.0], 0.90));
    assert_eq!(state.budget_snapshot().combat_alpha_particles, 3);
    state.step(1.5);
    assert_eq!(
        state.budget_snapshot().combat_alpha_particles,
        0,
        "barrel heat smoke must expire cleanly within 1.5 s"
    );

    // Strict bounded pool caps under sustained spam.
    for i in 0..300u32 {
        assert!(state.spawn_shell_casing(
            [50.0, i as f32 * 0.1, 60.0],
            [1.0, 0.0, 0.0],
            WeaponFamily::AssaultRifle,
        ));
    }
    assert_eq!(state.budget_snapshot().casings, MAX_CASINGS);

    for i in 0..1200u32 {
        assert!(state.spawn_barrel_heat_smoke(
            [60.0, i as f32 * 0.05, 60.0],
            [1.0, 0.0, 0.0],
            1.0,
        ));
    }
    assert_eq!(
        state.budget_snapshot().combat_alpha_particles,
        MAX_COMBAT_ALPHA_PARTICLES
    );
}
